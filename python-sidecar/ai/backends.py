"""Model backend: a local llama.cpp ``llama-server`` (OpenAI-free, stdlib HTTP only)."""
from __future__ import annotations

import json
import urllib.request


class LlamaServerBackend:
    """``generate(prompt, max_tokens) -> str`` for :class:`ai.advisor.Advisor`.

    Starts nothing: run ``llama-server -m model.gguf -c 2048 -t 4 --port 8081`` separately (systemd).
    Uses the server's JSON-schema/grammar support so the reply is always parseable JSON.
    """

    SCHEMA = {
        "type": "object",
        "properties": {
            "headline": {"type": "string"}, "rationale": {"type": "string"},
            "suggested_actions": {"type": "array", "items": {"type": "string"}},
            "citations": {"type": "array", "items": {"type": "string"}},
            "confidence": {"type": "number"},
        },
        "required": ["headline", "rationale", "suggested_actions", "citations", "confidence"],
    }

    def __init__(self, base_url: str = "http://127.0.0.1:8081", timeout_s: float = 60.0):
        self.base, self.timeout = base_url.rstrip("/"), timeout_s
        self.last_timings: dict = {}

    def complete(self, prompt: str, max_tokens: int) -> dict:
        body = json.dumps({"prompt": prompt, "n_predict": max_tokens, "temperature": 0.1, "json_schema": self.SCHEMA, "cache_prompt": True}).encode()
        req = urllib.request.Request(self.base + "/completion", body, {"Content-Type": "application/json"})
        with urllib.request.urlopen(req, timeout=self.timeout) as r:
            data = json.loads(r.read())
        self.last_timings = data.get("timings", {})
        return data

    def __call__(self, prompt: str, max_tokens: int) -> str:
        return self.complete(prompt, max_tokens)["content"]
