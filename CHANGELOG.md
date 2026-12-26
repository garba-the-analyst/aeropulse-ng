# Changelog

Format follows [Keep a Changelog](https://keepachangelog.com/). The version is kept
identical in `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`
and `python-sidecar/pyproject.toml`; run `bash scripts/check-versions.sh` before a release.

## [Unreleased]

### Added (Intelligence + AI layers build-out)
- **Intelligence**: daily chained seals (optional HMAC), verifiable usage log, pattern analysis (hardware-only by default), self-contained HTML report with inline SVG, troubleshooting incident bundles, CLI (`python -m intelligence`). Fixed: overnight re-appearance of an airframe was counted as a day-long coverage gap.
- **AI**: help assistant (`/ask`), alert manager (de-dup, escalation, speech budget), speech backends (espeak-ng/Piper command or silent), new situation kinds (drone_fault, positioning_fault, data_quality, integrity_failure), KB ingestion with mandatory provenance, product-docs KB, evaluation harness with hard gates.
- **Host**: Rust `AiClient` (loopback std-only HTTP on a worker thread, host-side guardrail re-validation, rate limits, journalling), IPC `get_ai_overview` / `ai_ask` / `ai_alerts` / `ai_acknowledge` / `log_operator_action`, session start/stop events, UI "AI Advisor" panel.
- Docs: AI_LAYER, INTELLIGENCE_LAYER, AI_TRAINING_PLAN; systemd unit templates in `deploy/systemd/`.
- Not done: any run with a real model or on a Pi 5; real KB content; LoRA fine-tune.

### Added (architecture staging — scaffolds are labelled as such; see docs/)
- **Layer framework** (`src-tauri/src/layers/`): five layers + platform, health registry (critical vs non-critical, heartbeat deadlines, scaffolds never look healthy), SHA-256 file-integrity manifests, IPC `get_layer_health`.
- **Intelligence layer**: hash-chained, segmented, tamper-evident NDJSON journal with provenance on every record; analytics; Python verifier + DuckDB/Parquet export (hardware-only by default, exports marked so the Recorded feed refuses them).
- **AI layer**: guardrails (advise-only, numbers from facts, resolvable citations, 3 B-parameter ceiling), SQLite FTS5 retrieval with evidence gate and citations, Pi resource governor, deterministic fallback. Model, fine-tuning and verified knowledge base are **not** yet built.
- **Runway-clearance and aircraft-inspection drone layers**: operator-confirmed state machines and telemetry/preflight checks (scaffold; no drone link exists).
- **Mesh protocol scaffold**: authenticated, replay-protected envelope and egress/ingress policy; no radio chosen.
- **Feed separation**: exactly one active source (hardware / simulated / OSINT test / recorded), mandatory banners, epoch-gated ingestion. OSINT providers adsb.fi (default), airplanes.live, adsb.lol, OpenSky; needs `osint-live` build and lab acknowledgement. Recorded feed accepts external files only.
- **GPS and compass positioning**: WGS-84 geometry, NMEA, tilt-compensated compass, station position averaging, ESP32 node protocol and serial reader, IPC commands, health. ESP32 firmware is specification only.
- Engine integration: runtime records tracks/alerts/feed switches to the journal and reports component health every second.
- ESP32 node firmware core (`firmware/esp32-sensor-node/node-core`, host-tested, byte-identical to the Pi decoder); ESP32-S3 binding written but unverified; no IMU driver yet.
- AI backend for llama.cpp and a Pi 5 benchmark tool (not yet run on a Pi).
- UI: feed banner in System Status; OSINT configuration sends `lab_ack`.

### Changed
- Documentation updated for TRACON (Total Radar Coverage of Nigeria) context and the five-layer scope.

### Planned
- Five-layer scope: AI layer and intelligence layer (in implementation); runway-drone and aircraft-drone layers (researched, awaiting implementation).
- Four-screen operator workspace: controls/info, radar, runway clearance and drones, adaptive screen.
- Positioning: supplements TRACON (Total Radar Coverage of Nigeria) and local radar; designed to grow into a Nigerian-built surveillance backbone.
- Correct supersonic (Mode S velocity subtype 2) speed scaling (4 kt step).
- Wire the live receiver feed into the desktop runtime.
- Validate on real 1090 MHz traffic.

## [2.5.0]

### Added
- **Device monitoring and notifications.** Every project device (RTL-SDR/Airspy/HackRF/LimeSDR/SDRplay
  receivers, u-blox GPS, USB-serial adapters, USB audio, microphones, headphones) raises a
  "<device> was connected" / "<device> was disconnected" notification, an alert-log entry and a
  connection-log line. USB is enumerated in the Rust core (cross-platform, no libusb); a disconnect
  is confirmed after two missed scans so a bus glitch does not raise a false alarm.
- **Devices & Connections page** (button, `D`, command palette; also in the Operations Display):
  a schematic with the workstation in the centre, each USB device and its link (USB speed,
  bus/port), receivers mapped to their channel role (SDR-1 ADS-B, SDR-2 ACARS, SDR-3 VHF guard),
  declared antennas wired to the receiver they feed with live message-rate link state,
  microphones/headphones on the audio system, a device table and a connection log.
- Demo devices mode (clearly labelled "simulated") for presentations without hardware.
- **Launch animation:** the AeroPulse wordmark appears, an aircraft flies through the letters
  (each lights as it passes), loops back and draws the arc around the "A", settling in its place.
  Respects reduced-motion; instant first paint before the app loads.

### Notes
- Passive antennas cannot be detected electrically: they are declared by the operator and their
  link state is inferred from the receiver's message rate. Audio devices use the system media API;
  labels need the "Identify audio devices" permission.

## [2.4.0]

### Added
- Operator UI overhaul: boot screen, toast notifications with acknowledge-to-clear
  for critical alerts, status bar and alert log, command palette (Ctrl/Cmd+K),
  skeleton loaders, guided tour, reduced-motion support.
- Live receiver ingestion path (AVR text and BEAST binary over TCP) with reconnect,
  stale-feed detection and counted drops; headless bench runner options
  (`--source`, `--format`, `--duration`).
- One-command installer build scripts for Windows and Linux; Linux CI workflow.
- Installer metadata, End-User Licence Agreement, Privacy Policy and Help document.

### Changed
- Engine caps on tracks and pending events; wall-clock engine time.
- Source-switching and replay/OSINT logic moved into testable modules.

### Fixed
- Replay timestamps and trace base times, status misreporting, unbounded engine
  structures, clock drift, OSINT configuration validation.

### Known limitations
- Not validated on live radio traffic; desktop build not verified in CI-less environment.
- Supersonic velocity subtype scaling (see Planned).
