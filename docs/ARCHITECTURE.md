# AeroPulse-NG — Architecture

Design rationale for the surveillance pipeline, the trade-offs behind it, and the
roadmap. Module-level detail lives in each directory's README; this document is
the connective tissue.

---

## Scope and status (15 December 2026, v2.5.0)

**The problem.** Nigerian air traffic control depends on one national radar network, TRACON. It is ageing: NAMA's own management has said the equipment is past its typical ten-year life, components are obsolete, spare parts are hard to obtain and much of it runs without back-up. An overhaul has been approved, but a single imported system remains a single point of failure, and the many airfields outside its main coverage have far fewer eyes: small, inland, military, forward and maritime airfields.

**Positioning.** AeroPulse-NG supplements TRACON and local radar today, and is designed to grow into a state-of-the-art, Nigerian-built surveillance backbone: first for Nigeria, then for Africa. The team is also researching how to reduce Nigerian air traffic control's dependence on imported technology. It is a supplement, not a replacement, and it does not claim certification or approval.

| Layer | Status |
|---|---|
| 1. Sky | Built as a software prototype; awaiting hardware to test on real aircraft |
| 2. Runway drone | Researched in depth; awaiting implementation |
| 3. Aircraft drone | Researched in depth; awaiting implementation |
| 4. AI | Being implemented now |
| 5. Intelligence | Being implemented now |

**Technology.** Rust and Python core, JavaScript user interface; runs offline on a laptop or a single-board computer; receives aircraft broadcasts through low-cost radio receivers.
**Operator workspace (target).** Operator workspace of four screens: (1) controls and information, (2) radar, (3) runway clearance and drones, (4) an adaptive screen that shows whatever the situation needs.
**Intended airfields.** International, inland, military (including forward operating bases), maritime and small airfields.
**Status.** Software version of the sky layer built and verified on simulated signals; hardware is being sourced for field testing, approval and feedback. The drone layers are researched and await implementation; the AI and intelligence layers are being implemented. All AI cards, analytics and traffic shown in demonstrations are illustrative.

*Sources: ThisDay (17 Oct 2022) on the NAMA TRACON rehabilitation; Arise News (10 Apr 2026) quoting NAMA's Managing Director on ageing equipment and spare parts.*

## 1. Guiding Constraints

1. **Air-gapped by contract.** No feature may require internet at build *or*
   runtime. Consequence: no map tiles (vector-drawn PPI instead), no NTP
   (operator clock is authoritative), no package downloads post-clone.
2. **One decode path.** Synthetic traffic is encoded into genuine DF17 frames —
   CRC parity included — and pushed through the production decoder. Bench demos,
   unit tests and (future) real RF all execute identical code below the antenna.
3. **Deterministic core, async shell.** `SurveillanceEngine` is a pure state
   machine driven by explicit `now_ms` stamps: replays are bit-reproducible and
   every subsystem is unit-testable without tokio. The Tauri runtime owns clocks
   and I/O.
4. **Presentation converts once.** Engine internals stay native (Kalman filter constant-velocity metres/m·s⁻¹;
   DO-260B wire values in ft/kt). SI-metric formatting happens exclusively in
   `src/lib/units.ts` + the headless formatter, per the NCAA/Annex-5 policy. The filter is linear; `ekf.rs` is a historic module name.

## 2. Data Flow

```text
IngestEvent{Raw1090Frame|AcarsBytes|SquawkReport|SurfaceObservation|UpperAirSample}
        │  (queued; drained AFTER the prediction pass)
        ▼
┌─ tick(now_ms) ────────────────────────────────────────────────────────┐
│ 1 predict(dt) for every TrackState          ← dead-reckoning happens │
│ 2 drain queue → decode_frame → CPR pair → Kalman (CV) fuse_*  here │
│ 3 periodic scans (sub-sampled from 60 Hz):                           │
│     STCA @15 Hz · anomaly @1 Hz · geofence @2 Hz                     │
│ 4 materialise Track[] (+FDB text, leader lines, alert composition)    │
│ 5 publish Arc<EngineSnapshot> on broadcast bus                       │
└───────────────────────────────────────────────────────────────────────┘
```

**Why queue-then-drain?** An earlier revision fused directly inside `ingest()`
while `tick()` also predicted — double propagation ran filters at 2× truth speed
and the acquisition gate then locked out every correction (tracks froze mid-air).
The fix is structural: measurements must fuse against a state propagated exactly
once to their epoch.

## 3. Key Decisions

| Decision | Rationale | Alternative rejected |
|---|---|---|
| Hand-rolled 6×6 linalg (`kinematics/linalg.rs`) | zero transitive native deps on air-gapped hosts; bit-exact reproducibility | nalgebra (excellent, but adds ~200 crates' worth of surface to audit) |
| Bulk-rebuild R\*-tree per STCA pass | ≤2 000 tracks rebuild in tens of µs — cheaper than incremental rebalancing bookkeeping; queries stay log-n | k-d tree / uniform grid (worse with corridor AABBs) |
| Joseph-form covariance update | numerical stability under the wide dynamic range of σ² during acquisition | simple `(I−KH)P` form (drifted negative in long sims) |
| Acquisition gate warm-up (12 fixes) | constant-velocity assumption is wrong before velocity converges; without warm-up the gate rejected reality and adopted it never | sequential initialisation via two-fix differencing (more state, marginal gain) |
| Squawk via side-channel event | squawk is not carried in DF17 ES; modelling DF4/5 interrogation replies was out of scope | synthesising full surveillance-reply frames |
| JSON IPC at 60 Hz rather than shared memory | webview boundary simplicity; payload ≤ ~40 KB/frame measured with demo fleet; zero-copy migration path documented below | SharedArrayBuffer ring (premature) |
| Canvas2D renderer | 60 fps sustained with headroom at demo scale; WebGL/Pixi adds dependency weight for no present benefit | Pixi/WebGL now (revisit >2 000 tracks or GPU particle effects) |

### Zero-copy IPC migration path

The snapshot already separates flat numeric arrays (leader lines, positions)
from strings. Moving to true zero-copy = serialise numeric planes into an
`ArrayBuffer` ring exposed via Tauri's `tauri::ipc::InvokeResponseBody::Raw`,
with the metadata frame travelling as today's JSON. Frontend consumes through
`Float32Array` views. Estimated effort: 2–3 days; trigger when track counts
regularly exceed ~1 500.

## 4. Threat / Alert Composition

Final displayed alert is a priority fold:

```
squawk emergency family  >  dark/silence verdicts  >  geofence hold-down  >  manual override  >  none
```

Geofence entries are one-shot events with a 30 s hold-down so a single crossing
is visible on subsequent snapshots without re-trigger spam. Anomaly verdicts are
transition-only; recovery emits a clearing verdict that resets symbology.

## 5. Weather Fusion Chain

Priority for surface fields: **AWOS (sidecar) > D-ATIS extraction > METAR
extraction** — first writer wins a `None`, AWOS always overwrites. Upper-air
nodes accumulate in a 512-slot deque (15 min TTL) feeding IDW sampling:
weight `1/((d/1000+0.25)² · (1+alt_penalty))`, wind blended as vectors (never
averaging degrees), pressure blended toward ISA by altitude mismatch, confidence
from source diversity × inverse range. Dust-layer estimate: visibility-driven
base + convective thermal bump above 28 °C surface temperature.

## 6. Testing Philosophy

Every mathematical claim in this repository is executable:

* CRC implementations validated against externally published frames.
* CPR solver proven by synthesis round-trips across zone boundaries **and**
  against moving-target pairs (the case static fixtures miss).
* Kalman filter (constant-velocity, linear) convergence asserted under seeded noise; gating behaviour asserted both
   directions (accepts truth, rejects gross outliers).
* Engine integration runs 110 simulated seconds end-to-end asserting identity
  resolution, STCA engagement timing, weather arrival and coasting semantics.

Run everything: `./scripts/verify.sh`.

## 7. Coverage Model (Low-Altitude Physics)

### 7.1 Line-of-Sight Horizon
The radio horizon for a receiver at height `h_r` (ft AGL) observing a target at height `h_t` (ft AGL) over smooth Earth is:

```
LOS_NM = 1.06 × (√h_r + √h_t)
```

| Antenna height | Target 500 ft | Target 1 000 ft | Target 2 000 ft |
|----------------|---------------|-----------------|-----------------|
| 30 ft (mast, ≈9 m) | 30 NM    | 39 NM           | 53 NM           |
| 100 ft (tower, ≈30 m) | 34 NM | 44 NM           | 58 NM           |
| 300 ft (hill, ≈91 m) | 42 NM | 52 NM           | 66 NM           |

Terrain and clutter reduce these radii by 15–30 % in built-up / hilly areas. The demo site at DNKN (antenna ~30 m AGL ≈100 ft, flat terrain) achieves ~44 NM at 1 000 ft AGL (computed theoretical bound for smooth Earth). Values are LOS_NM = 1.06 × (√h_r + √h_t) — not field-measured.

### 7.2 Station Spacing for Continuous Coverage
Continuous coverage down to 1 000 ft AGL requires a ground station every **40–80 NM** (≈ 40 NM average radius per station). For a Nigeria-scale deployment this implies ~25 stations. Any claim of "software compensating for sparse coverage" is physically unsupported; the only engineering mitigations are:
- **MLAT** (multilateration): triangulate a Mode S reply across ≥3 synchronised receivers (NAMA Niger Delta project follows this).
- **Passive radar**: exploit FM/TV/cellular illuminators for non-cooperative targets (see §8).

### 7.3 Demo Coverage Statement
The competition demo runs a single RTL-SDR at DNKN (12.0486° N, 8.5222° E, antenna ~30 m AGL ≈100 ft). Its declared envelope (computed theoretical bound, smooth-Earth, 1.06 factor):
- 44 NM @ 1 000 ft AGL (flat terrain, no clutter)
- 34 NM @ 500 ft AGL
- Terrain penalty: –15 % urban, –30 % hilly

This is a **computed theoretical bound**, not a field-measured figure and not a marketing claim; real-world clutter and multipath will reduce it.

---

## 8. Extended Mode S Decoding (Air-Gapped, Zero External Keys)

The decoder (`src-tauri/src/hardware/mode_s_decoder.rs`) supports:

| DF | Layout | Status | Notes |
|----|--------|--------|-------|
| **17** | 112-bit Extended Squitter | Implemented+tested | Position (CPR), velocity (TC19), identity, status — primary surveillance source; CRC-24 + single-bit repair, Gillham/Q-bit altitude |
| **18** | 112-bit ES (TIS-B/ADS-R) | Implemented+tested | Relayed ADS-B payload; same processing as DF17, CF field reserved |
| **11** | 56-bit All-call reply | Implemented+tested | ICAO + capability; confirms Mode S transponder presence; seeds IcaoCache for AP validation |
| **20** | 112-bit Comm-B Altitude Reply | Implemented | Elicited barometric altitude via BDS; altitude consistency check vs ADS-B (Δ threshold TBD); BDS parser pending scheduling |
| **21** | 112-bit Comm-B Identity Reply | Implemented | Elicited callsign via BDS; confirms identity for non-ADS-B Mode S targets; BDS parser pending scheduling |
| **0 / 4 / 5 / 16** | 56/112-bit air-air & surveillance | Implemented | RI + optional altitude; indicates ACAS/TCAS equipage (not a military classifier) — any civil/military TCAS aircraft may reply |
| *(DF20/21 BDS 4,4/4,5)* | Comm-B registers | Roadmap | BDS 4,4 wind & BDS 4,5 temp codecs exist and are round-trip tested; live DF20/21 interrogation scheduling not yet wired |

**Altitude consistency check:** When both DF17/18 ADS-B altitude and DF20 Comm-B altitude are available for the same ICAO within the fusion window, the engine compares them; a persistent divergence flags a track anomaly (threshold configurable). DF20 alone is not a primary altitude source.

**Air-gap guarantee:** All decoding runs locally on 1090 MHz I/Q; no network keys, no external databases, no cryptographic material. Non-cooperative detection (DF0/4/5/16/20/21) is purely passive reception of elicited replies — the aircraft replies to an ATC interrogator; we merely listen. ACAS/TCAS equipage is not used as a proxy for military classification.

**Non-cooperative roadmap:** To detect targets with **no transponder at all**, the architecture supports a parallel **passive-RF SDR chain** (GNU Radio `gr-pcl` cross-correlation against FM/TV/cellular illuminators) producing `Track` structs that fuse into the existing Kalman filter / STCA. This is a post-NDAIE research item; the decoder interfaces are already shaped for it.

---

## 9. Roadmap — Honest Prototype Gap List

Prototype displays and safety math are implemented and tested; the items below are **not yet implemented** and are roadmap-only. Audio and spectrum panels are simulated prototypes until hardware arrives.

| # | Item | Status | Notes |
|---|---|---|---|
| 1 | RTL-SDR I/Q front-end | Roadmap | libusb transfers → DC/PPM correction → Manchester sync → `decode_frame()`; registry & decoder interfaces already shaped for it |
| 2 | Live FFT tap | Stub (simulated) | Spectrum plot synthesised from message-rate telemetry; replace with magnitudes from (1); plot component accepts any `[f32]` bins |
| 3 | Physical AWOS bring-up | Roadmap | Sentence parser + checksum ready; needs field cable and port characterisation |
| 4 | DF20/21 Comm-B uplink scheduling | Roadmap | BDS codecs (BDS 4,4/4,5) complete & round-trip tested; interrogator cadence TBD |
| 5 | Alert/weather persistence | Partial | DuckDB schema exists; `track_positions` writer wired and tested; `stca_alerts`/`weather_observations` writers wired via NDJSON but field-validation pending (roadmap) |
| 6 | Audio panel | Stub (simulated only) | VHF frequency is derived per-aircraft (deterministic hash), static is synthetic white noise, PTT is UI-only with safety interlocks (no real TX); see `src/components/comms/AudioRoutingPanel.tsx` |
| 7 | Zero-copy IPC | Roadmap | §3 migration path; current JSON IPC (~40 KB/frame) sufficient for demo scale |
| 8 | Multi-site handover, RBAC views, offline vector tiles | Roadmap | Operational-scale features; vector PPI today, no map tiles |
| 9 | Passive-RF SDR chain (FM/TV/5G) | Roadmap | GNU Radio `gr-pcl` bistatic cross-correlation → Track fusion; decoder interfaces ready |
| 10 | Military classification | Heuristic only | Callsign prefix `NAF`/`NGA`/`MIL` heuristic for display (see `engine.rs: infer_class`); not authoritative, not derived from ACAS or ICAO registry |


## Layer architecture documents
Design status of each new layer (built vs scaffold vs not started) is stated in its own document:
[AI layer](AI_LAYER.md) · [Intelligence layer](INTELLIGENCE_LAYER.md) · [Health and integrity](HEALTH_AND_INTEGRITY.md) · [Mesh network](MESH_NETWORK.md) · [Feed sources](FEED_SOURCES.md) · [Positioning and ESP32 nodes](POSITIONING_AND_NODES.md) · [ESP32 node spec](../firmware/esp32-sensor-node/README.md)
