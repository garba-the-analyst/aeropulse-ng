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

    SYSTEM = ("You are a cautious aviation systems assistant. You advise only and never give clearances or instructions. "
              "Reply with the requested JSON and nothing else.")

    def __init__(self, base_url: str = "http://127.0.0.1:8081", timeout_s: float = 60.0, chat_format: str = "chatml-nothink"):
        if chat_format not in ("raw", "chatml-nothink"):
            raise ValueError("chat_format must be 'raw' or 'chatml-nothink'")
        self.base, self.timeout, self.chat_format = base_url.rstrip("/"), timeout_s, chat_format
        self.last_timings: dict = {}

    def wrap(self, prompt: str) -> str:
        """Qwen3.5 non-thinking mode: ChatML with an empty think block, so no tokens are spent on reasoning.
        (The JSON-schema grammar already makes free-form reasoning text impossible; this also stops the model
        from trying, which is where latency is lost on a Pi.)"""
        if self.chat_format == "raw":
            return prompt
        return (f"<|im_start|>system\n{self.SYSTEM}<|im_end|>\n<|im_start|>user\n{prompt}<|im_end|>\n"
                "<|im_start|>assistant\n<think>\n\n</think>\n\n")

    def complete(self, prompt: str, max_tokens: int) -> dict:
        body = json.dumps({"prompt": self.wrap(prompt), "n_predict": max_tokens, "temperature": 0.1, "top_k": 20, "top_p": 0.8,
                           "json_schema": self.SCHEMA, "cache_prompt": True, "stop": ["<|im_end|>"]}).encode()
        req = urllib.request.Request(self.base + "/completion", body, {"Content-Type": "application/json"})
        with urllib.request.urlopen(req, timeout=self.timeout) as r:
            data = json.loads(r.read())
        self.last_timings = data.get("timings", {})
        return data

    def __call__(self, prompt: str, max_tokens: int) -> str:
        return self.complete(prompt, max_tokens)["content"]
