# NDAIE 2026 Semi-Finals — Speaker Script

**Entry:** AeroPulse-NG · Offline Tactical Radar & Airspace Surveillance for African Skies
**Category:** Flight Planning & Air Traffic Management · **Stage:** Feature-complete prototype (v2.4.0)
**Use:** Virtual presentation. This is the *core 5-minute* script. Cut/expand paths are at the end.

**Rules of delivery**
- Speak numbers, not adjectives: "USD 150 of hardware", "9.26 km / 305 m separation minima", "120-second lookahead".
- Never overclaim: the engine is a **feature-complete prototype bench-run on synthetic feed**; the real SDR/DSP front end is the declared gap. Judges reward honesty at semifinals.
- Flip slides on the [SLIDE] cues. Do not read the slide.

---

## Scope and status update (15 December 2026, v2.5.0)

**Problem.** Nigerian air traffic control depends on one national radar network, TRACON. It is ageing: NAMA's own management has said the equipment is past its typical ten-year life, components are obsolete, spare parts are hard to obtain and much of it runs without back-up. An overhaul has been approved, but a single imported system remains a single point of failure, and the many airfields outside its main coverage have far fewer eyes: small, inland, military, forward and maritime airfields.

**Positioning.** AeroPulse-NG supplements TRACON and local radar today, and is designed to grow into a state-of-the-art, Nigerian-built surveillance backbone: first for Nigeria, then for Africa. The team is also researching how to reduce Nigerian air traffic control's dependence on imported technology. It is a supplement, not a replacement, and it does not claim certification or approval.

**Status.** Software version of the sky layer built and verified on simulated signals; hardware is being sourced for field testing, approval and feedback. The drone layers are researched and await implementation; the AI and intelligence layers are being implemented. All AI cards, analytics and traffic shown in demonstrations are illustrative.

*Historical semi-finals material; this update prevails where it differs.*

## Timing map (core ≈ 5:00 + Q&A)

| Clock | Segment | Slide | Mode |
|---|---|---|---|
| 0:00–0:25 | Cold open | 1 – Title | Slides |
| 0:25–1:05 | Problem | 2 – The Problem | Slides |
| 1:05–2:05 | Solution | 3 – The Solution | Slides |
| 2:05–2:55 | Architecture | 4 – Architecture Highlights | Slides |
| 2:55–3:20 | Rubric alignment | 5 – Evaluation Rubric | Slides |
| 3:20–4:30 | **Live demo** | 6 stays as fallback | Browser demo |
| 4:30–4:45 | Safety scope | 7 – Q&A slide | Slides |
| 4:45–5:00 | Roadmap | 8 – Next Steps | Slides |
| 5:00 | Close | 9 – Ready | Slides |

---

## Script

### Slide 1 — Cold open [0:00–0:25]

> "Good ___, judges. AeroPulse-NG turns **USD 150 of commodity radio hardware** and an ordinary computer into a tactical radar workstation for Nigerian airspace — with **zero internet dependency**, ever. Today I'll show you the problem, the engine that solves it, and a live scripted scenario playing on the actual product."

*Delivery: pause one full second after the USD 150 line. That number does the work.*

### Slide 2 — Problem [0:25–1:05]

> "Nigeria's airspace picture is built on imported surveillance radar. Installations cost **millions of dollars per site**, demand specialist foreign maintenance — and still leave **low-altitude corridors, secondary aerodromes and terrain-shadowed sectors under-covered**. When a radar head or the connectivity fails — precisely in Harmattan haze or a diversion surge — controllers lose the traffic picture exactly when risk peaks. And transponder-silent or non-cooperative aircraft widen that gap further. This is a sovereignty problem as much as a cost problem."

### Slide 3 — Solution [1:05–2:05]

> "AeroPulse-NG ingests real aviation telemetry over the air: **ADS-B / Mode S on 1090 MHz** and **ACARS on 131.55 MHz**. A six-state **Kalman filter** stabilises each track and dead-reckons through radio dropouts. An **R\*-tree conflict engine runs continuous short-term conflict alerting against ICAO Doc 4444 minima — 9.26 km and 305 metres — across a 120-second lookahead**. Three independent weather sources fuse into one 3-D wind and temperature matrix tuned for Harmattan operations. Defence overlays flag emergency squawks, dark targets and geofence incursions, and solve intercept geometry. Everything renders on dual 60-fps displays in SI-metric units — NCAA's ICAO Annex 5 alignment. And none of it touches the internet."

*If pressed for time later, this is the paragraph that earns >99% capital-reduction: keep it tight, don't rush the minima numbers.*

### Slide 4 — Architecture [2:05–2:55]

> "Three engineering decisions make this credible, not just a mock-up. **One decode path**: synthetic traffic is encoded into genuine DF17 frames and pushed through the *production* decoder — the demo cannot show anything the hardware path couldn't. **Bit-reproducible core**: the engine is a deterministic state machine, so every replay is bit-exact — which is also how we built session replay. **Zero native dependencies**: the linear algebra is hand-rolled, so the air-gap contract holds even at build time. A Python sidecar records to DuckDB and reads the AWOS surface mast — and it can crash without taking surveillance down."

### Slide 5 — Rubric alignment [2:55–3:20]

> "Against the rubric: the problem is a specific, measured Nigerian gap; feasibility is a tested prototype — the full verification battery, **130 automated checks** — 109 Rust unit and integration tests, 21 Python sidecar tests, strict TypeScript and frontend suites — passes green in one command; impact is **over 99% capital reduction per station** plus a sovereign, locally maintainable capability. Next, what you're actually seeing it do."

### Live demo [3:20–4:30] — browser feed, cue card in 10_SemiFinals_Virtual_Runbook.md

> "This is the live tactical console. Six aircraft are airborne in the Kano sector. *(~T+45 s)* Watch flight VL604 — it has just squawked **7700, general emergency** — the track, the flight strip and the alert state flip together. *(~T+70 s)* NAF911's path converges with VL604 — predicted miss **under one kilometre** — that flashing red connector is STCA firing against Doc 4444 minima. *(T+112 s)* VL604's transponder drops out — the track **coasts on dead reckoning** through the dropout, never blinking. *(rolling)* And the amber square is a **dark target** — an emitter transmitting no identity — flagged automatically. Weather chips fill from simulated AWOS, ACARS D-ATIS and Mode S downlinks."

*Do not narrate every pixel. Speak only at the four beat points above. Silence on a demo is confidence.*

### Slide 7 — Safety scope [4:30–4:45]

> "To be direct about stage: this is **decision-support, not certified surveillance**. The engine core is verified by automated test suites; the hardware front end — the real SDR sampling chain — is our declared remaining gap, followed by a measured field trial at Kano."

### Slide 8 — Roadmap [4:45–5:00]

> "Next: hardware field trial at DNKN to convert simulated coverage into measured coverage, multi-station work, and the production SBC build in our specification. We'll see you at the finals in Lagos on 27 November."

### Slide 9 — Close [5:00]

> "AeroPulse-NG: sovereign airspace surveillance at one percent of the capital. Questions, please."

---

## Cut / expand paths

- **3-minute cut** (if host says "be brief"): Slides 1→2 (40 s), 3 (55 s), skip 4→5 in one sentence ("bit-reproducible, zero-native-dependency core, one decode path"), go **straight to demo** (80 s), Slide 8 close. Drop Slides 5 and 7 visually.
- **7-minute expansion** (if host says "you have room"): add to Slide 4 the queue-then-drain design (why double-propagation was a real bug), add to Slide 7 the standards list (ICAO Annex 5/10, Doc 4444, DO-260B, MIL-STD-2525D, HF-STD-010A), and let the demo run to the weather-fusion beat (AWOS + D-ATIS + Mode S registers → 3-D matrix, dust-layer estimate).
- **If demo dies mid-call**: switch to Slide 6 and read it as a storyboard — "what you would have seen at the marked timestamps" — then the fallback video if it was recorded (runbook §4).

## Defensive one-liners (memorise)

- "The synthetic feed runs through the production decoder — nothing on screen is hand-drawn."
- "Simulated where it says simulated; tested where it says tested; honest about the gap."
- "The separation thresholds are evaluated as the legal constants, 9.26 km and 305 m — not rounded."
