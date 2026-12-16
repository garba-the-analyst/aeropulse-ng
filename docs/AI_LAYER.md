# AI Layer — design (status: service + guardrails implemented and tested; model not yet selected or trained)

**Purpose.** Assist the ATC officer: explain conflicts, weather changes, runway/drone findings and system faults, and answer procedure questions with citations. It **advises only** — it never issues clearances or instructions, and never controls anything.

## What exists today
| Piece | Where | Status |
|---|---|---|
| Wire types + second-line guardrails (Rust) | `src-tauri/src/layers/ai.rs` | Built, tested |
| Retrieval store (SQLite FTS5, BM25, authority weighting, evidence gate, citations) | `python-sidecar/ai/rag.py` | Built, tested (synthetic documents only) |
| Resource governor (FULL → REDUCED → EXTRACTIVE → OFF, with hysteresis) | `python-sidecar/ai/governor.py` | Built, tested with injected samples; not yet measured on a Pi 5 |
| Advisor (facts + evidence → guard-railed advisory; deterministic fallback) | `python-sidecar/ai/advisor.py` | Built, tested with stub models |
| llama.cpp server backend (JSON-schema constrained output) | `python-sidecar/ai/backends.py` | Built; tested against a fake server only — never run against a real model |
| Pi 5 benchmark tool (tokens/s, latency, peak RAM, temperature, throttle flags, % of model outputs accepted by the guardrails) | `python-sidecar/ai/bench.py` | Built; tested against a fake server. **No Raspberry Pi 5 benchmark has been run — there is no Pi here. Run it on the Pi (instructions in the file header).** |
| systemd unit, fine-tuning pipeline | — | **Not built** |
| Verified knowledge base (real regulations/SOPs) | — | **Not built** — must be supplied and version-controlled by BOLTE/authority; no regulation text is fabricated |

## Hard rules (enforced in code, in both Python and Rust)
1. No clearance/instruction wording.
2. Every number in an advisory must appear in the engine's facts or in a cited passage.
3. Every citation must resolve to a passage in the knowledge base.
4. If no evidence clears the gate, the answer says so instead of improvising.
5. Any model failure, invalid JSON or guardrail violation falls back to a deterministic extractive answer.
6. Model ceiling 3.0 B parameters (`MAX_MODEL_PARAMS_B`), enforced when the advisor is constructed.
7. The AI runs in a **separate process**; a slow or crashed model cannot stall the radar picture.

## Model plan (to be confirmed by benchmarking on the actual Pi 5)
Candidates at ≤3 B with permissive licences: Qwen 3.5 2B (primary), Qwen 3.5 0.8B (fallback), Gemma 4 E2B (effective-parameter count is ambiguous — verify). **Flags:** Llama 3.2 3B's licence/AUP likely restricts military use — avoid for a defence company; Granite 4.1 3B and SmolLM3-3B exceed 3 B; Qwen2.5-3B has a research-only licence. No Pi 5 benchmark was found; expect roughly a few to ~8 tokens/s for a 2 B 4-bit model — **measure before promising anything**.
Approach: small model + LoRA fine-tune for the advisory format and domain vocabulary, **strong RAG for facts**, constrained JSON output, deterministic engine computes every number, the model only explains and prioritises.

## Resource management (Raspberry Pi 5)
Governor inputs: `MemAvailable`, SoC temperature, load per core. Degrades immediately, recovers one step at a time after sustained calm. Production unit file should set `MemoryMax`, `CPUQuota`, `Nice` so the AI can never starve the radar process.

## Bug found and fixed while building the benchmark
The deterministic fallback answer quoted passage ids such as `[DOC-1#1]`; the number guardrail read the `1` as an invented number and could reject the fallback itself. Citation tags are now excluded from the number check and a regression test covers it.

## Honest limits
The AI has not been evaluated on real operational data. Before any operational use it needs a golden-set evaluation against the verified knowledge base, reviewed by qualified ATC/engineering staff.
