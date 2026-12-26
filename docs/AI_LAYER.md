# AI Layer — design and status

**Purpose.** Assist the ATC officer and the engineers across every layer (Sky, runway drone, aircraft drone, intelligence, platform). It **advises only** — it never issues clearances or instructions and never controls anything. Runs fully offline on the Raspberry Pi 5 (≤ 3 B-parameter model + local knowledge base).

## The three required purposes
| # | Purpose | How it works | Code |
|---|---|---|---|
| 1 | **Decision support and suggestions** | The deterministic engine computes the facts (separation, TCPA, squawk, drone fault …); the AI explains, prioritises and cites the reference passage. Output is a validated advisory with evidence quotes. | `ai/advisor.py`, `layers/ai_client.rs` |
| 2 | **Intelligent alerts with AI speech** | Advisories feed an alert manager: severity set by code, de-duplication, escalation, repeat of unacknowledged warnings, speech budget (6/min), no speech for `info`. Spoken text is a fixed template plus the validated headline — never free model text. | `ai/alerts.py`, `ai/speech.py` |
| 3 | **Help, technical support, troubleshooting** | `/ask`: grounded Q&A over the knowledge base (product manuals + reference material). Answers are quotes with citations; off-KB questions are refused. Works with the Intelligence layer's incident bundles. | `ai/assistant.py`, `ai/ingest.py` |

Situation kinds: conflict, emergency, weather_change, runway_status, drone_finding, traffic_load, system_fault, drone_fault, positioning_fault, data_quality, integrity_failure. The AI never advises about its own failure (its health is shown directly).

## Architecture
`Rust engine → AiClient (worker thread, loopback HTTP) → Python AI service → [retrieval → (optional) llama.cpp model] → advisory → Rust guardrails again → journal + UI`.
* The radar loop only does a cheap trigger check twice a second and a non-blocking `try_send`; all I/O is on the worker thread.
* Triggers: new STCA alert, new emergency squawk (7500/7600/7700), health transition to Failed. Rate-limited to 10 requests/min.
* The service binds to 127.0.0.1 only; optional bearer token `AEROPULSE_AI_TOKEN`; 16 KB body cap; one generation at a time.
* Environment: `AEROPULSE_AI_PORT` (default 8765, `off` disables), `AEROPULSE_AI_TOKEN`, `AEROPULSE_KB_KEY` (KB signature).

## Hard rules (enforced in both Python and Rust)
1. No clearance/instruction wording. 2. Every number comes from the engine facts or a cited passage id. 3. Every citation resolves to a KB passage whose quote is attached to the advisory. 4. No evidence → it says so. 5. Any model failure/invalid JSON/violation → deterministic extractive answer; if even that fails validation → a fixed minimal advisory. 6. Model ceiling 3.0 B parameters. 7. Separate process, resource governor (full → reduced → extractive → off). 8. Severity is decided by code per situation kind, never by the model. 9. Facts are sanitised (a spoofed callsign carrying instructions is replaced by "withheld"). 10. Host re-validates every advisory; rejected ones are counted and never displayed. 11. Only the model's *choice of passage ids* is accepted; quotes come from the KB.

## Knowledge base
Manifest-based, SHA-256 per document, optional HMAC signature, unlisted files ignored and reported, golden-query retrieval self-test, `synthetic` flag (shows as Degraded health and a UI banner). **The shipped sample KB is synthetic test material; no real regulation text is fabricated.**
* `python -m ai.ingest import <dir> <kb>` — md/txt/pdf with mandatory provenance sidecar (`id, title, authority, version, licence, source_url`).
* `python -m ai.ingest product docs <kb> --version X` — AeroPulse's own manuals as a KB (built and checked: 10 documents, 101 passages from `docs/`).
* Suggested sources to collect (verify each licence yourself; ICAO documents are copyrighted and must be licensed): FAA Aeronautical Information Manual, Pilot's Handbook of Aeronautical Knowledge, Airplane Flying Handbook (US-government works), NASA Systems Engineering Handbook, NCAA Nigeria regulations and your own SOPs (supplied by BOLTE/authority), drone/UAS regulations from NCAA, component datasheets you hold the right to use.

## Model plan (confirm by benchmarking on a real Pi 5)
Candidates ≤ 3 B with permissive licences: Qwen 3.5 2B (primary), Qwen 3.5 0.8B (fallback), Gemma 4 E2B (parameter count ambiguous — verify). Avoid Llama 3.2 3B (licence/AUP likely restricts military use); Granite 4.1 3B and SmolLM3-3B exceed 3 B; Qwen2.5-3B is research-only. Details, fine-tuning method and acceptance gates: `docs/AI_TRAINING_PLAN.md`.

## Evaluation
`python -m ai.evaluate --kb <kb> [--llama URL --model-name N --params-b 2]` — hard gates (must be 100 %): guardrail pass, citation validity, no clearance wording, refusal behaviour. Informational: model-used rate, fallback rate, latency. Currently run only on the extractive fallback with the synthetic KB (all gates pass). **Never run with a real model.**

## Model settings (applied in code, never run with the real files)
Pinned in `models/MODELS.json`: primary Qwen3.5-2B Q4_K_M, fallback Qwen3.5-0.8B Q4_K_M (both Apache-2.0, Unsloth GGUF). Serving: context 2048, 3 threads, one slot, loopback only. Backend: Qwen non-thinking ChatML (empty think block), JSON-schema-constrained output, temperature 0.1, top_k 20, top_p 0.8 (`--chat-format chatml-nothink`, default). The non-thinking prompt format follows Qwen3 convention and is **unverified for Qwen3.5** — `python -m ai.evaluate` will show it if it misbehaves; `--chat-format raw` is the escape hatch.
`bash scripts/setup_ai_models.sh` downloads the files and pins their SHA-256 (compare with the Hugging Face page); `bash scripts/run_ai_stack.sh primary|fallback` starts llama-server and runs the benchmark and evaluation gates on the Pi.

## Deployment
`deploy/systemd/aeropulse-ai.service` and `aeropulse-llama.service` (MemoryMax, CPUQuota, Nice so the AI cannot starve the radar). Untested on a Pi.

## Suggested additional purposes (not built — for your decision)
1. **Shift-handover briefing** from the Intelligence layer's session summary (facts only). 2. **Post-event explanation / debrief**: replay an incident and explain the sequence with evidence. 3. **Drone pre-flight and inspection checklist assistant** (operator-confirmed steps, never automatic sign-off). 4. **Data-quality and spoofing explainer**: why a track was flagged (position jump, impossible speed, squawk anomalies). 5. **Plain-language weather summaries** from supplied METAR/AWOS data only. 6. **Trainee coaching in simulation mode** (clearly labelled SIM). 7. **Regulatory Q&A** strictly from the verified KB, with citation or refusal. 8. **Maintenance advisor**: component health trends → "inspect X" suggestions. 9. **Multilingual output** (Hausa, Yoruba, Igbo, French) — accuracy and safety risks; needs native-speaker review before use. 10. **Voice query** (offline speech-to-text) — not before the text path is proven.

## Honest status
Built and tested: guardrails (Py+Rust), retrieval, governor, advisor, alerts, speech interface, help assistant, service, host client, UI panel, ingestion, evaluation harness. **Not done:** any run with a real model; any Pi 5 benchmark; real knowledge-base content; LoRA fine-tune; speech engine verified on the Pi (espeak-ng/Piper presence is detected, not tested here); operational validation by qualified ATC staff.
