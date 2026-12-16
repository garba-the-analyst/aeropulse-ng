# Intelligence Layer — design (status: journal + analytics built and tested)

**Purpose.** Keep a tamper-evident record of aircraft movement, paths, transmissions and communications so it can be replayed in simulation, analysed, and used to train AI.

## System of record: hash-chained journal
`src-tauri/src/layers/intelligence/journal.rs` — append-only NDJSON, segmented (`seg-NNNNNN.ndjson`, sealed segments gzip-compressed). Each record: `{q, t, k, s, d, p, h}` = sequence, time (ms), kind, source, data, previous hash, hash (SHA-256 over `prev|q|t|k|s|body`).
* Edits, deletions or reordering break the chain and are detected (`verify_dir`).
* A torn last line (power loss) is recovered on open, not treated as tampering.
* Pruning to a disk budget removes oldest sealed segments and records `PRUNED.json` so the remaining chain still verifies.
* Kinds: track, transmission, communication, alert, advisory, operator_action, layer_health, weather, runway_check, aircraft_inspection, system.
* **Provenance on every record** (`hw` hardware, `sim` simulated, `osint` online test, `rec` recorded external, `int` internal). Simulated or online data can never be mistaken for real receiver data.

## Analytics and training export (Python)
`python-sidecar/intelligence/` independently re-verifies the chain (a Python implementation checked against a journal written by the Rust code), loads it into DuckDB, and exports Parquet for training/analytics. Exports are **hardware-only by default**; mixing sources must be requested explicitly. Simulation exports carry an `aeropulse_export` marker, and the Recorded-feed loader refuses them, so AeroPulse can't replay its own output as if it were external recorded traffic.

## Runtime integration (built)
The engine loop records, through `layers/bridge.rs`: measured track samples (max one per aircraft per second; dead-reckoned/coasting positions are not recorded as observations), each new conflict alert once, and feed-source switches — all tagged with the active feed's provenance. Journal write failures never reach the radar loop; they show as Intelligence-layer health. Directory: `AEROPULSE_JOURNAL_DIR` (default `./aeropulse-journal`; `off` disables). Sealed segments are pruned to a 2 GB budget. **Note:** with the default settings simulated data is also journaled (labelled `sim`) — exports exclude it unless asked.

## Not yet done
Audio storage for voice communications, retention/encryption-at-rest policy, and mesh sharing of intelligence.
