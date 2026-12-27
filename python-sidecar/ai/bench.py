"""Pi 5 model benchmark + advisory-quality check.  RUN THIS ON THE RASPBERRY PI.

    llama-server -m <model.gguf> -c 2048 -t 4 --port 8081 &
    python3 -m ai.bench --model-name qwen3.5-2b-q4 --params-b 2.0 --runs 10 --out bench.json

Measures, per run: prompt-processing and generation speed (tokens/s, from the server's own
timings), wall-clock latency of a full advisory, server memory high-water mark (VmHWM), SoC
temperature before/after, and the Pi's throttle flags (``vcgencmd get_throttled``). It also
reports how often the model's JSON passes the guardrails vs falls back to the extractive answer —
the number that actually matters for operators. Results are written as JSON; nothing is judged
here: compare against the acceptance targets in docs/AI_LAYER.md.
Run it with the radar process running too, otherwise the numbers are optimistic.
"""
from __future__ import annotations

import argparse
import json
import statistics
import subprocess
import time
from pathlib import Path

from . import governor as gov
from .advisor import Advisor
from .backends import LlamaServerBackend
from .rag import KnowledgeBase

# SYNTHETIC benchmark scenario and document (not a real procedure).
_DOC = ("Synthetic rule alpha: when two aircraft are predicted to lose separation, the controller reviews the conflict alert.\n\n"
        "Synthetic rule beta: runway inspection findings are reported to the airport duty manager within 15 minutes.")
_REQS = [
    {"id": "b1", "kind": "conflict", "facts": {"pair": "NGA101/NGA202", "min_separation_nm": "2.1", "time_to_cpa_s": "95"}, "max_tokens": 160},
    {"id": "b2", "kind": "runway_status", "facts": {"runway": "04", "finding": "debris reported", "size_cm": "12"}, "max_tokens": 160},
    {"id": "b3", "kind": "system_fault", "facts": {"component": "receiver_feed", "state": "failed"}, "max_tokens": 160},
]


def _temp() -> float | None:
    try:
        return int(Path("/sys/class/thermal/thermal_zone0/temp").read_text()) / 1000
    except (OSError, ValueError):
        return None


def _throttled() -> str | None:
    try:
        return subprocess.run(["vcgencmd", "get_throttled"], capture_output=True, text=True, timeout=3).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return None


def _server_hwm_mb() -> float | None:
    try:
        pid = subprocess.run(["pgrep", "-n", "llama-server"], capture_output=True, text=True).stdout.split()[0]
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith("VmHWM:"):
                return int(line.split()[1]) / 1024
    except (OSError, IndexError, ValueError):
        pass
    return None


def run(args) -> dict:
    kb = KnowledgeBase()
    kb.add_document("SYN-1", _DOC, authority=1, version="bench")
    backend = LlamaServerBackend(args.url, timeout_s=args.timeout)
    adv = Advisor(kb, generate=backend, model_name=args.model_name, model_params_b=args.params_b)
    rows, modes = [], {}
    t_before = _temp()
    calm = gov.Sample(4000, None, 0.1) if getattr(args, "no_governor", False) else None
    samples = []
    for i in range(args.runs):
        if calm is None:
            s0 = gov.read_sample()
            samples.append({"mem_available_mb": round(s0.mem_available_mb), "temp_c": s0.temp_c, "load_1m_per_core": round(s0.load_1m_per_core, 2)})
        req = _REQS[i % len(_REQS)]
        t0 = time.perf_counter()
        out = adv.advise(req, calm)
        wall = time.perf_counter() - t0
        tm = backend.last_timings
        modes[out["mode"]] = modes.get(out["mode"], 0) + 1
        rows.append({"wall_s": wall, "mode": out["mode"], "prompt_tps": tm.get("prompt_per_second"), "gen_tps": tm.get("predicted_per_second"), "gen_tokens": tm.get("predicted_n")})
    def col(k):
        v = [r[k] for r in rows if r[k] is not None]
        return {"median": statistics.median(v), "min": min(v), "max": max(v)} if v else None
    return {
        "model": args.model_name, "params_b": args.params_b, "runs": args.runs,
        "wall_s": col("wall_s"), "prompt_tokens_per_s": col("prompt_tps"), "gen_tokens_per_s": col("gen_tps"),
        "modes": modes, "model_output_accepted_pct": 100.0 * modes.get("full", 0) / max(1, args.runs),
        "server_peak_rss_mb": _server_hwm_mb(), "temp_c_before": t_before, "temp_c_after": _temp(), "throttled": _throttled(),
        "governor_bypassed": calm is not None, "governor_samples": samples[:3],
        "note": "Governor may force extractive mode under pressure; 'modes' shows what actually happened. governor_samples shows what it saw.",
    }


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--url", default="http://127.0.0.1:8081")
    ap.add_argument("--model-name", required=True)
    ap.add_argument("--params-b", type=float, required=True)
    ap.add_argument("--runs", type=int, default=10)
    ap.add_argument("--timeout", type=float, default=120.0)
    ap.add_argument("--out", default="bench.json")
    ap.add_argument("--no-governor", action="store_true", help="bench the model even if the machine looks busy (development PCs)")
    a = ap.parse_args()
    res = run(a)
    Path(a.out).write_text(json.dumps(res, indent=2))
    print(json.dumps(res, indent=2))


if __name__ == "__main__":
    main()
