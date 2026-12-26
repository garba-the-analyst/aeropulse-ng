import json
import sys
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from ai import bench  # noqa: E402
from ai.advisor import Advisor  # noqa: E402
from ai.backends import LlamaServerBackend  # noqa: E402
from ai.rag import KnowledgeBase  # noqa: E402


class _Fake(BaseHTTPRequestHandler):
    def do_POST(self):
        n = int(self.headers["Content-Length"])
        req = json.loads(self.rfile.read(n))
        assert "json_schema" in req and req["n_predict"] > 0
        content = json.dumps({"headline": "Conflict pair", "rationale": "Minimum separation 2.1 nm in 95 s.", "suggested_actions": ["Review the alert"], "citations": ["SYN-1#1"], "confidence": 0.7})
        body = json.dumps({"content": content, "timings": {"prompt_per_second": 40.0, "predicted_per_second": 6.5, "predicted_n": 50}}).encode()
        self.send_response(200); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)

    def log_message(self, *a):
        pass


def test_backend_and_bench_against_fake_server():
    srv = HTTPServer(("127.0.0.1", 0), _Fake)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{srv.server_port}"
    kb = KnowledgeBase()
    kb.add_document("SYN-1", "Synthetic rule alpha: when two aircraft are predicted to lose separation, the controller reviews the conflict alert.", authority=1, version="t")
    from ai import governor as gov
    a = Advisor(kb, generate=LlamaServerBackend(url), model_name="fake", model_params_b=2.0)
    out = a.advise({"id": "x", "kind": "conflict", "facts": {"min_separation_nm": "2.1", "time_to_cpa_s": "95"}}, gov.Sample(3000, 50, 0.1))
    assert out["mode"] == "full"
    class A: pass
    args = A(); args.url = url; args.model_name = "fake"; args.params_b = 2.0; args.runs = 3; args.timeout = 5
    res = bench.run(args)
    assert res["gen_tokens_per_s"]["median"] == 6.5 and res["runs"] == 3
    srv.shutdown()


def test_qwen_nothink_wrapping_and_raw_option():
    from ai.backends import LlamaServerBackend
    w = LlamaServerBackend().wrap("PROMPT")
    assert w.startswith("<|im_start|>system") and "PROMPT" in w and w.endswith("<think>\n\n</think>\n\n")
    assert LlamaServerBackend(chat_format="raw").wrap("PROMPT") == "PROMPT"
    import pytest
    with pytest.raises(ValueError):
        LlamaServerBackend(chat_format="x")
