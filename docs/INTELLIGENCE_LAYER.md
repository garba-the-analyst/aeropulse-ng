# Intelligence Layer — design and status

**Purpose.** Keep a tamper-evident record of what the system saw, said and did, and turn it into insight: sessions, patterns, visualisation, troubleshooting evidence, usage accountability.

## The five required purposes
| # | Purpose | Implementation |
|---|---|---|
| 1 | **Record and store daily sessions and data, hashed against tamper** | Rust hash-chained journal (`layers/intelligence/journal.rs`) + **daily seals** (`intelligence/sessions.py`): per-day record count, head hash, previous seal hash; optional HMAC (`AEROPULSE_SEAL_KEY`). `verify_seals` reports ok / journal_pruned / journal_mismatch / seal_chain_broken / hmac_invalid. |
| 2 | **Analyse patterns** | `intelligence/patterns.py`: traffic by hour/weekday, entry sectors, density grid, tracks, conflicts, emergency squawks, system incidents, operator prefixes, coverage gaps. One streaming pass; refuses to analyse a broken chain; hardware-only by default, excluded sources counted, never mixed. |
| 3 | **Visualise** | `intelligence/report.py`: self-contained HTML (inline SVG, no external URLs, untrusted callsigns escaped) with an integrity banner and data-scope statement. |
| 4 | **Troubleshoot (with the AI layer)** | `intelligence/troubleshoot.py`: incident bundle = the evidence window around a fault (health transitions, alerts, operator actions) with no root-cause claims; the AI layer's help assistant explains it from the KB. Advisories themselves are journalled. |
| 5 | **Tamper-proof usage logs** | `intelligence/usage_log.py`: who did what, when (operator actions, session start/stop, feed switches, config changes), exported as a verifiable report (SHA-256, optional HMAC). Operator actions are journalled **before** being applied; an action that cannot be logged is refused. |

CLI: `python -m intelligence verify|seal|seals|usage|report|incident|parquet <journal_dir> …`.

## Journal format
Append-only NDJSON segments; record `{q,t,k,s,d,p,h}` (sequence, ms time, kind, source, data, prev hash, hash = SHA-256 of `prev|q|t|k|s|body`). Kinds: track, tx, comm, alert, advisory, op, health, wx, runway, inspect, sys. Provenance on every record: `hw`, `sim`, `osint`, `rec`, `int`. Torn last line is recovered; pruning to a 2 GB budget keeps the chain verifiable (`PRUNED.json`). Python and Rust verifiers are cross-checked on a Rust-written fixture.

## Runtime integration
Rust records measured tracks (≤1/s/aircraft; coasting positions are not observations), new conflict alerts, feed switches, advisories (`record_advisory`), operator actions (`log_operator_action`, `ai_acknowledge`), `session_start`/`session_stop`. A start without a stop = unclean shutdown (visible in the usage log). Journal failures never stall the radar loop; they show as Intelligence health.

## What tamper-evidence does and does not give you
Detects edits, deletions, reordering and (with the daily seal chain) truncation or replacement of a whole day — **provided the latest seal head is kept somewhere the operator of the machine cannot rewrite** (print it, email it, store it on the mesh/another host). A person with full root access who rewrites the journal *and* all seals can forge a consistent history unless HMAC keys are held off-box. Hash chains prove integrity, not truth: a spoofed ADS-B message is recorded faithfully.

## Suggested additional capabilities (not built — for your decision)
Civil: shift-handover briefing; post-event debrief/replay; coverage and sector-planning analysis; maintenance/health-trend prediction; training scenarios generated from real (hardware) data; evidence packages for incident investigation with chain-of-custody export; noise/ops statistics for the airport authority.
Defence: dark-target and geofence-violation pattern analysis; spoofing/anomaly indicators; tamper-evident chain-of-custody export; data-classification labels and release controls; policy-gated sharing over the mesh; after-action review packages.

## Honest status
Built and tested (Python 68+ tests, Rust 275): chain, seals, usage log, patterns, report, incident bundles, CLI, Rust recorders. **Not done:** retention/encryption-at-rest, off-box seal anchoring service, audio storage, scheduled daily sealing inside the app (run `python -m intelligence seal` from cron/systemd timer for now), storage-space and background chain-verification health checks, mesh sharing, report viewer inside the UI.
