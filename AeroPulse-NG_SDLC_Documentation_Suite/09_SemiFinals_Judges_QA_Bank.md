# NDAIE 2026 Semi-Finals — Judges' Q&A Bank

**Method:** answer in 2–3 sentences, then stop. First sentence = the direct answer; second = the evidence; third (optional) = the boundary you *don't* claim. Escalate to the "if pressed" line only when challenged again. Facts trace to the status ledger in README §7 and the SDLC suite — never invent beyond them.

---

## Scope and status update (15 December 2026, v2.5.0)

**Problem.** Nigerian air traffic control depends on one national radar network, TRACON. It is ageing: NAMA's own management has said the equipment is past its typical ten-year life, components are obsolete, spare parts are hard to obtain and much of it runs without back-up. An overhaul has been approved, but a single imported system remains a single point of failure, and the many airfields outside its main coverage have far fewer eyes: small, inland, military, forward and maritime airfields.

**Positioning.** AeroPulse-NG supplements TRACON and local radar today, and is designed to grow into a state-of-the-art, Nigerian-built surveillance backbone: first for Nigeria, then for Africa. The team is also researching how to reduce Nigerian air traffic control's dependence on imported technology. It is a supplement, not a replacement, and it does not claim certification or approval.

**Status.** Software version of the sky layer built and verified on simulated signals; hardware is being sourced for field testing, approval and feedback. The drone layers are researched and await implementation; the AI and intelligence layers are being implemented. All AI cards, analytics and traffic shown in demonstrations are illustrative.

*Historical semi-finals material; this update prevails where it differs.*

## A. Technical depth

**Q1. How is this different from Flightradar24 / ADS-B Exchange / OpenSky? (they already show this for free)**
Those are internet/cloud products: ingest servers, map tiles, and a browser — exactly what dies when connectivity or sovereignty matters. AeroPulse is the single-station, air-gapped workstation: it ingests straight from the radios, fuses three weather sources, runs STCA against Doc 4444 minima, and adds defence overlays (dark targets, geofencing, intercept geometry) that consumer trackers never do.

**Q2. Is the radio reception real? (Follow-up always comes: "so have you actually received aircraft?")**
The decoders, Kalman filter, STCA and fusion engines are real, implemented and unit-tested — the simulator feeds *genuine DF17 frames through the production decode path*, so there is no second "demo code". The declared remaining gap is the RTL-SDR I/Q sampling front end (libusb tap → bit synchroniser feeding our `decode_frame`), which is plumbing we've designed for, plus a measured field trial. *(If pressed)* We are months, not research-years, from that: the frame decoding at the bit level is already proven.

**Q3. Why a 6-state constant-velocity Kalman filter and not something fancier (IMM, particle filters)?**
It is a deliberate, defensible engineering choice: deterministic and bit-reproducible, hand-rolled 6×6 Cholesky with Joseph-form covariance update — no native dependency, so the air-gap contract survives — and it is demonstrably adequate over the short horizons a single tactical station cares about, with Mahalanobis gating for outliers after a 12-fix warm-up. IMM/particle filters are on the roadmap as measured-need upgrades, not as resume items.

**Q4. How do you avoid false conflict alerts (STCA)?**
Two stages: an R\*-tree spatial index finds candidate pairs cheaply, then a time-stepped refinement checks predicted separation against the legal Doc 4444 constants — 9.26 km / 305 m — across the full 120-second lookahead, and discriminates conflict from divergence. Alert state is held between 15 Hz scans so it doesn't flicker.

**Q5. What's the coverage geometry from one station, honestly?**
Line-of-sight limited: useful to roughly the radar-horizon of the antenna, degraded at low altitude by terrain — that's the same physics as any single-head system, which is why our own executive summary calls us *complementary* to primary radar, not a replacement, and why multi-station coordination is on the roadmap. CPR position solving and the fusion architecture are already built to accept additional stations.

**Q6. How do you know your weather fusion is trustworthy if it has no ground truth in the demo?**
It prioritises by source quality — AWOS surface mast > ACARS D-ATIS > Mode-S-derived data — fuses by inverse-distance weighting with an explicit confidence metric, and falls back to the ICAO standard atmosphere at unfused nodes; the Harmattan dust-layer is a heuristic and labelled as one on screen. Every regression path (register codecs, ISA model, interpolation) has round-trip unit tests.

**Q7. Performance claims — 60 fps on what hardware?**
The engine publishes 60 snapshots/second on a broadcast bus and Display 1 keeps 60 fps on a *standard Linux laptop* (Display 2 adds the operations workload). The production specification targets 30+ fps on a single-board computer, which is the honest hardware-loosened number for field kits.

**Q8. What about GPS/time sources if it's air-gapped?**
Tracks are timed off the RF stream itself and the engine is driven by explicit timestamps, not wall-clock services — no NTP dependency. Range/bearing presentation uses the local WGS-84↔ENU transform centred on the site.

**Q9. Can it be attacked / is air-gapped actually more secure?**
No internet dependency removes the largest remote-attack surface by construction: no map tiles, no cloud ingest, no OTA update channel. Updates go in via controlled offline media; the production spec adds RBAC and encrypted-at-rest session archives, and any transmit capability is gated behind dual control with full audit logging.

## B. Feasibility & regulatory

**Q10. What is the NCAA path? Does this need certification before anyone can use it?**
We position it squarely as **supplemental/decision-support**, not certified surveillance: nothing operational depends on it, so it doesn't start in the certified-equipment path. Standards alignment (ICAO Annex 5 units, Annex 10 Mode S, Doc 4444 minima, DO-260B MOPS) is already engineered in, and NCAA engagement is an early post-prototype step, not an afterthought.

**Q11. Is this a weapon-adjacent dual-use product?**
It is a *situational-awareness picture* — detection, alerting and geometry — for civil ATC and military command. There is no weapons integration and, today, no transmitter driven at all; the HackRF in the production spec is receive-first with any transmit capability gated and logged under dual control.

**Q12. The audio panel: can you talk to aircraft with it?**
No — it is a simulated training aid (simulated static, hold-to-talk is UI-only with an emergency inhibit and a 30-second timeout), and we say so on the record. The VHF *guard receiver* channel plan is real in the registry design; transmit is out of scope of the prototype.

## C. Impact & commercial

**Q13. Where does the >99% capital-reduction number come from?**
Installed imported surveillance radar runs in the multi-million USD per station; our field kit is roughly USD 150 of SDR hardware plus a standard PC, so the per-station capital ratio exceeds 99% reduction. We quote it as capital only — not claiming to match primary-radar performance — and the comparison is supplemental secondary surveillance at sites that today would otherwise justify nothing at all.

**Q14. Who actually pays, and how do you deploy?**
Primary buyers: NAMA (civil), NAF (tactical), secondary aerodrome operators, training organisations. Deployment model per our production specification: a workstation kit (SBC + SDRs + antennas + displays) sold with an annual support contract, or a managed service — the revenue is in local maintainability, which imported radar structurally cannot offer.

**Q15. What would you do with the money / in the next 6 months?**
In priority order: (1) complete the RTL-SDR I/Q front end so the chain is end-to-end real; (2) a *measured* coverage field trial at the Kano (DNKN) sector — antennas, feedline, logged reception quality — turning simulated coverage into published measurements; (3) session-recording/replay hardening and export tooling; (4) MLAT feasibility study for non-cooperative tracks. *(Match order to actual funding amount on the day.)*

**Q16. What's the team's capacity to execute this?**
*(Fill with your real names/roles; keep it to evidence:)* the five engine subsystems, dual displays, and a verification battery of Rust, Python and TypeScript test suites were all delivered by this team; the next milestones are hardware-in-the-loop, not research. *(If asked about staffing)* We've scoped the remaining work to specific subsystem owners; gaps we hire/contract for are DSP front-end and field engineering.

## D. Honesty probes (they *will* ask at least one)

**Q17. What in this demo does NOT work yet? Say it plainly.**
Four declared gaps: the real RTL-SDR I/Q tap (bench-runnable synthetic feed only), the FFT spectrum is synthesised from message-rate telemetry, the AWOS mast needs field wiring and port characterisation, and the audio panel is simulated. Everything else on screen — decoders, tracking, STCA, fusion, defence logic, persistence transit — is implemented and tested.

**Q18. How much of this was AI-generated?**
That's declared in our application: the codebase was produced with significant generative-AI assistance, under human engineering direction, and every subsystem is verified by automated tests we can run in front of you in one command. All third-party dependencies are MIT/Apache licensed; no proprietary code was incorporated.

**Q19. Is the "<1 km intercept miss" real life-or-death maths, or theatre?**
It is a deterministic scripted scenario — VL604/NAF911 — computed by the intercept solver against the same kinematic state the display uses, and labelled synthetic on screen. The maths (damped fixed-point intercept with minimum-speed bisection) is the deliverable; the drama is just how we rehearse it.

**Q20. What if the live demo breaks during this call? (Judge asks this to test composure.)**
Three independent fallbacks, in order: reload the deterministic feed (it boots the same scripted timeline every time); the recorded-replay path — pre-recorded traffic re-injected into the engine; and a pre-recorded video of the same scenario. The deck's Slide 6 carries the same timeline as a storyboard, so worst case the presentation never goes dark.

## E. Curveballs to be ready for

| Question | One-breath answer |
|---|---|
| "Why not MLAT or passive radar now?" | Roadmap, not prototype: multilateration needs multiple synchronised sites; passive radar is a research jump. Scope discipline is why the prototype shipped. |
| "Why Rust/Tauri instead of Python/MATLAB?" | Memory-safe single binary, no runtime dependency, deterministic performance for a 60 Hz loop, and it compiles air-gapped. |
| "What happens on power loss?" | The sidecar's DuckDB recorder is transactional and batched; the engine is stateless-by-replay, so a session re-materialises from the recorded stream. |
| "Is the dark-target detection just 'no callsign'?" | It's an arming window + identity-absence logic (configurable), with squawk 7500/7600/7700 anomaly mapping and transponder-silence detection on top — all unit-tested entry/re-arm cycles. |
| "Show me the data isn't fake-looking." | Pull any track's FDB: altitude/velocity decode from the actual DF17/BDS fields across the production decoder path; the flight recorder writes every track/alert/observation to DuckDB and we replay it bit-exactly. |
| "Who owns the IP?" | Proprietary dual-use platform, all rights reserved; third-party components MIT/Apache only — the audit trail is the dependency manifest. |
