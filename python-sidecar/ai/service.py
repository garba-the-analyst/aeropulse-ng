"""Local AI advisory service (HTTP on loopback only).

    python -m ai.service --kb ai/kb_sample --port 8765 [--llama http://127.0.0.1:8081 --model-name X --params-b 2]

Endpoints (JSON):  POST /advise   body = AdvisoryRequest      -> Advisory
                   GET  /upgrades                              -> completed fast-path model upgrades (drained)
                   GET  /status                                -> AiServiceStatus
Fast path: a request with "fast": true returns the deterministic (extractive) advisory immediately;
the model version is generated in the background and collected by the host from GET /upgrades.
Security: binds 127.0.0.1 only (refuses anything else); optional bearer token via AEROPULSE_AI_TOKEN;
request bodies are size-limited and schema-checked; one generation at a time; no outbound network
except the configured local llama.cpp server.
The service never decides anything operational: it returns advice that the host validates again.
"""
from __future__ import annotations

import argparse
import hmac
import json
import os
import threading
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from . import governor as gov
from . import selftest
from . import assistant
from .advisor import Advisor, SEVERITY
from .alerts import AlertManager
from .speech import default_speech
from .backends import LlamaServerBackend
from .kb_loader import KbError, load
from .rag import KnowledgeBase

MAX_BODY = 16 * 1024
KINDS = set(SEVERITY)


def _rss_mb() -> float:
    try:
        for line in Path("/proc/self/status").read_text().splitlines():
            if line.startswith("VmRSS:"):
                return int(line.split()[1]) / 1024
    except OSError:
        pass
    return 0.0


def _mem_limit_mb() -> float:
    for p in ("/sys/fs/cgroup/memory.max", "/sys/fs/cgroup/memory/memory.limit_in_bytes"):
        try:
            v = Path(p).read_text().strip()
            if v.isdigit() and int(v) < 1 << 50:
                return int(v) / 1048576
        except OSError:
            pass
    return 0.0


class AiService:
    def __init__(self, kb_dir: str | None, llama_url: str | None = None, model_name: str = "none", params_b: float = 0.0, speech=None, chat_format: str = "chatml-nothink"):
        self.kb_error: str | None = None
        self.synthetic = False
        self.golden: list[dict] = []
        self.kb = KnowledgeBase()
        if kb_dir:
            try:
                loaded = load(kb_dir)
                self.kb, self.synthetic, self.golden, self.kb_name = loaded.kb, loaded.synthetic, loaded.golden, loaded.name
            except KbError as e:
                self.kb_error = str(e)  # fail closed: empty KB, status reports unverified
        else:
            self.kb_error = "no knowledge base configured"
        self.llama_url = llama_url
        self.backend = LlamaServerBackend(llama_url, chat_format=chat_format) if llama_url else None
        self.advisor = Advisor(self.kb, generate=self.backend, model_name=model_name, model_params_b=params_b)
        self.model_name, self.params_b = model_name, params_b
        self.lock = threading.Lock()
        self.speech = speech or default_speech()
        self.alerts = AlertManager(self.speech)
        self._selftest = selftest.run(self.kb, self.golden) if self.golden and not self.kb_error else None
        self._backend_ok, self._backend_checked = False, 0.0
        self._upgrades: dict[str, dict] = {}
        self._upgrades_lock = threading.Lock()  # never held during generation: polling must not block on it

    def backend_alive(self) -> bool:
        if not self.llama_url:
            return False
        if time.time() - self._backend_checked > 5:
            try:
                with urllib.request.urlopen(self.llama_url.rstrip("/") + "/health", timeout=1) as r:
                    self._backend_ok = r.status == 200
            except OSError:
                self._backend_ok = False
            self._backend_checked = time.time()
        return self._backend_ok

    def status(self) -> dict:
        sample = gov.read_sample()
        return {"online": True, "mode": self.advisor.gov.mode, "model_name": self.model_name, "model_params_b": self.params_b,
                "model_loaded": self.backend_alive(), "kb_passages": self.kb.count(), "kb_verified": self.kb_error is None,
                "kb_synthetic": self.synthetic, "kb_error": self.kb_error,
                "retrieval_selftest_pass": None if self._selftest is None else self._selftest["pass"],
                "mem_used_mb": round(_rss_mb(), 1), "mem_limit_mb": round(_mem_limit_mb(), 1), "cpu_temp_c": sample.temp_c,
                "last_latency_ms": self.advisor.last_latency_ms}

    def advise(self, req: dict) -> dict:
        if req.get("fast"):
            return self.advise_fast(req)
        with self.lock:
            adv = self.advisor.advise(req)
        # Spoken/visual alerting is driven by the validated advisory only; subject groups repeats of one situation.
        self.alerts.submit(adv, subject=req.get("subject", "") or "")
        return adv

    def advise_fast(self, req: dict) -> dict:
        """Fast path: validated deterministic advisory now; model upgrade in the background, collected via take_upgrades()."""
        with self.lock:
            initial = self.advisor.advise_initial(req)
        self.alerts.submit(initial, subject=req.get("subject", "") or "")
        if initial.get("upgrade_pending"):
            threading.Thread(target=self._run_upgrade, args=(req,), daemon=True, name="ai-upgrade").start()
        return initial

    def _run_upgrade(self, req: dict) -> None:
        try:
            # Not under self.lock: later fast initials must not wait behind this generation.
            # The advisor serialises governor updates and model calls itself.
            up = self.advisor.advise_upgrade(req)
        except Exception as e:  # a background upgrade must never take the service down
            print(f"fast-path upgrade failed for {req.get('id')}: {type(e).__name__}", flush=True)
            return
        if up is not None:  # no alerts.submit here: the initial already alerted; the upgrade only replaces the display text
            with self._upgrades_lock:
                self._upgrades[req["id"]] = up

    def take_upgrades(self) -> list[dict]:
        with self._upgrades_lock:
            ups = list(self._upgrades.values())
            self._upgrades.clear()
            return ups

    def ask(self, question: str) -> dict:
        with self.lock:
            return assistant.ask(self.kb, question)


def validate_request(obj) -> dict:
    if not isinstance(obj, dict):
        raise ValueError("body must be an object")
    if not isinstance(obj.get("id"), str) or not 0 < len(obj["id"]) <= 64:
        raise ValueError("id must be a string of 1..64 characters")
    if obj.get("kind") not in KINDS:
        raise ValueError("unknown kind")
    facts = obj.get("facts")
    if not isinstance(facts, dict) or len(facts) > 24 or not all(isinstance(k, str) and isinstance(v, (str, int, float)) for k, v in facts.items()):
        raise ValueError("facts must be an object of up to 24 scalar values")
    mt = obj.get("max_tokens", 256)
    if not isinstance(mt, int) or not 16 <= mt <= 512:
        raise ValueError("max_tokens must be 16..512")
    subj = obj.get("subject", "")
    if not isinstance(subj, str) or len(subj) > 64 or not subj.replace("-", "").replace("_", "").replace(".", "").replace(":", "").isalnum() and subj:
        raise ValueError("subject must be up to 64 letters, digits or - _ . :")
    fast = obj.get("fast", False)
    if not isinstance(fast, bool):
        raise ValueError("fast must be a boolean")
    return {"subject": subj, "id": obj["id"], "kind": obj["kind"], "facts": {k: str(v) for k, v in facts.items()}, "max_tokens": mt, "fast": fast}


def make_handler(svc: AiService, token: str | None):
    class H(BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def _send(self, code: int, obj) -> None:
            body = json.dumps(obj).encode()
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def _authorised(self) -> bool:
            if not token:
                return True
            return hmac.compare_digest(self.headers.get("Authorization", ""), f"Bearer {token}")

        def do_GET(self):
            if not self._authorised():
                return self._send(401, {"error": "unauthorised"})
            if self.path == "/status":
                return self._send(200, svc.status())
            if self.path == "/alerts":
                return self._send(200, {"alerts": svc.alerts.active(), "suppressed_speech": svc.alerts.suppressed_speech})
            if self.path == "/upgrades":
                return self._send(200, {"upgrades": svc.take_upgrades()})
            self._send(404, {"error": "not found"})

        def do_POST(self):
            if not self._authorised():
                return self._send(401, {"error": "unauthorised"})
            if self.path not in ("/advise", "/ask", "/ack"):
                return self._send(404, {"error": "not found"})
            try:
                n = int(self.headers.get("Content-Length", "0"))
                if n <= 0 or n > MAX_BODY:
                    return self._send(413, {"error": "body size"})
                raw = json.loads(self.rfile.read(n))
                if self.path == "/ask":
                    if not isinstance(raw, dict) or not isinstance(raw.get("question"), str):
                        raise ValueError("question must be a string")
                    return self._send(200, svc.ask(raw["question"]))
                if self.path == "/ack":
                    if not isinstance(raw, dict) or not isinstance(raw.get("key"), str) or not isinstance(raw.get("operator"), str):
                        raise ValueError("key and operator must be strings")
                    ok = svc.alerts.acknowledge(raw["key"][:128], raw["operator"][:64].strip())
                    return self._send(200 if ok else 404, {"acknowledged": ok})
                req = validate_request(raw)
            except (ValueError, json.JSONDecodeError) as e:
                return self._send(400, {"error": str(e)})
            try:
                self._send(200, svc.advise(req))
            except Exception as e:  # never leak a stack trace or crash the server
                self._send(500, {"error": type(e).__name__})
    return H


def serve(svc: AiService, port: int, host: str = "127.0.0.1", token: str | None = None) -> ThreadingHTTPServer:
    if host not in ("127.0.0.1", "localhost", "::1"):
        raise ValueError("the AI service only binds to loopback")
    return ThreadingHTTPServer((host, port), make_handler(svc, token))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--kb", default=None)
    ap.add_argument("--port", type=int, default=8765)
    ap.add_argument("--llama", default=None)
    ap.add_argument("--model-name", default="none")
    ap.add_argument("--params-b", type=float, default=0.0)
    ap.add_argument("--chat-format", default="chatml-nothink", choices=["raw", "chatml-nothink"])
    a = ap.parse_args()
    svc = AiService(a.kb, a.llama, a.model_name, a.params_b, chat_format=a.chat_format)
    srv = serve(svc, a.port, token=os.environ.get("AEROPULSE_AI_TOKEN"))
    print(f"AI service on 127.0.0.1:{a.port} kb_error={svc.kb_error}", flush=True)
    srv.serve_forever()


if __name__ == "__main__":
    main()
