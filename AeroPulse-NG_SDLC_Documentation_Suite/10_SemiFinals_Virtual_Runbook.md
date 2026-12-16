# Semi-Finals Virtual Presentation — Runbook & Demo Cue Card

**Event:** NDAIE 2026 Semi-Finals · Virtual presentation · Live Finals: 27 Nov 2026, Lagos
**Companion files:** 08_Speaker_Script · 09_Semifinals_QA_Bank · Semifinals deck (PPTX) · SDLC docs 01–07

---

## Scope and status update (15 December 2026, v2.5.0)

**Problem.** Nigerian air traffic control depends on one national radar network, TRACON. It is ageing: NAMA's own management has said the equipment is past its typical ten-year life, components are obsolete, spare parts are hard to obtain and much of it runs without back-up. An overhaul has been approved, but a single imported system remains a single point of failure, and the many airfields outside its main coverage have far fewer eyes: small, inland, military, forward and maritime airfields.

**Positioning.** AeroPulse-NG supplements TRACON and local radar today, and is designed to grow into a state-of-the-art, Nigerian-built surveillance backbone: first for Nigeria, then for Africa. The team is also researching how to reduce Nigerian air traffic control's dependence on imported technology. It is a supplement, not a replacement, and it does not claim certification or approval.

**Status.** Software version of the sky layer built and verified on simulated signals; hardware is being sourced for field testing, approval and feedback. The drone layers are researched and await implementation; the AI and intelligence layers are being implemented. All AI cards, analytics and traffic shown in demonstrations are illustrative.

*Historical semi-finals material; this update prevails where it differs.*

## 1. Tech check — done once, today, before anything else

| Status | Item | How |
|---|---|---|
| ☐ | Full verification battery green | `./scripts/verify.sh` (one command; Rust + Python + strict TS + frontend build) |
| ☐ | Both displays render clean | `npm run dev` → `http://localhost:1420` (radar) and `/hud.html` (operations HUD); console should be error-free |
| ☐ | Deck opens / projector-safe fonts | PPTX in this folder; also export **PDF copy** for slide-share smoothness |
| ☐ | Fallback video recorded | Screen-record one full scripted demo run (~2:30) of both displays → `semifinals_demo_fallback.mp4` (see §4) |
| ☐ | Fallback screenshots exported | Radar + HUD, one per demo beat below → keep in this folder |
| ☐ | Second browser profile / incognito logged out of everything | Presentation browser must show no personal tabs |
| ☐ | Wired internet (or hotspot parked ready), phone charged as hotspot 2 | Prefer Ethernet; Wi-Fi 5 GHz minimum |
| ☐ | Headset mic tested in the actual platform (Zoom/Meet/Teams the host confirms) | Side-tone check, then a 10 s recording playback |
| ☐ | Notifications OFF (OS + phone), all sync clients quit (Dropbox/Drive/Nextcloud) | Mid-pitch update popups are unpardonable |
| ☐ | Laptop on power, fans will be audible → mic gain sensible | Close heavy apps; keep the terminal that runs the demo visible *only if useful* |

## 2. Call layout (what the judges see)

1. **Slides window** — the PPTX (or better, exported PDF) in presenter mode.
2. **Demo tabs**, pre-opened but hidden: `localhost:1420` (Display 1 – radar) and `localhost:1420/hud.html` (Display 2 – HUD).
3. Start the call **sharing slides only**, and switch shared source to the demo tab at the demo beat (practise this alt-tab once before joining). Single-screen share, one monitor, F11 fullscreen for the demo tab.
- Keep the dev terminal (`npm run dev`) in a virtual desktop behind the demo browser.

**Engine default source = Sim (denoted "engine warming…" until first frames).** For the semifinal, stay on **Sim feed** — it is deterministic, needs no internet, and is the exact script rehearsed. OSINT/replay rows exist in the HUD for the finals story; do not fiddle with them live.

## 3. Demo cue card (the rehearsed timeline)

Reload the radar tab (`Ctrl+R`) **exactly 2 minutes before your demo segment**, so the scripted events land on your beats. One clock, ≈2:30 of material:

| T+ | On screen | You say / do (from 08 script, demo section) |
|---|---|---|
| boot | 6 aircraft in the DNKN sector, STCA geometry already inside lookahead; health chips green; hud flight strips populate | "Six contacts in the Kano sector…" |
| ~45 s | **VL604 squawks 7700** — flashing red, EMRG annotation, TC-28 status frame | Beat 1: point at the flashing symbol + flight strip flip |
| ~70 s | **NAF911 intercept of VL604** — predicted miss < 1 km → **STCA flashing connector** | Beat 2: "Doc 4444 minima, 120-second lookahead" |
| 112–140 s | **VL604 transponder dropout** — track coasts on dead reckoning (dashed halo), no blink | Beat 3: "never loses the picture" |
| rolling | Dark target **UNK·0BADC0** flagged amber after arming window; AWOS/ACARS/upper-air chips fill | Beat 4: point once, don't narrate everything |
| end | Leave radar tab, return to slides at Slide 7 | "…and that is the same engine, the same decode path." |

*Radar tab shows beats 1–4; the HUD tab is for Display-2 storytelling (strips/weather/threat matrix) — switch tabs only at the boot beat or the weather beat, never mid-incident.*

## 4. Fallback decision tree (decide *before* the call, not during it)

1. **Demo tab freezes / feed stops** → reload (`Ctrl+R`) the radar tab. The feed restarts at boot; narrate "restarting the scenario from T-zero".
2. **Reload doesn't fix it in 20 seconds** → switch shared screen to the **fallback video** (`semifinals_demo_fallback.mp4`) and keep talking.
3. **Video won't play** → Slide 6 storyboard, read the timestamps as the timeline (script has these words ready).
4. **Whole connection degrades** → stop screen share, go audio-only, offer to send the deck; ask for the open questions. Polite, short, unpanicked.

> Sanity: the demo *is* the product's own simulator through its production decoder — nothing in it can be "a different window than judges expected".

## 5. Rehearsal plan (two passes, ~30 minutes)

- **Pass 1 — script timing.** Read 08 script aloud with the slide deck; target each segment's clock in the timing map; mark the two lines you'll not memorise exactly but feel.
- **Pass 2 — full tech dress.** Platform + share + demo beats + one *deliberately broken* demo (pull the plug on the demo tab) → practise the fallback tree once. Transitions of screen-sharing are where virtual presentations are won; rehearse exactly those two keystrokes.
- Optional Pass 3 with a colleague playing hostile judge — pick Q5, Q13, Q17, Q18 from the QA bank (the four that end conversations).

## 6. Pre-call 10 minutes

| Clock | Action |
|---|---|
| T-10 | `npm run dev` up; both tabs loaded; reload radar tab; deck open at Slide 1; QA bank + printed cue card on desk |
| T-5 | Join, camera 720p, mic check, share slides only |
| T-2 | Mute phone, close email; **reload radar tab** (cue timeline) |
| T-1 | Presenter mode on; second monitor (if any) disabled to avoid mirror confusion |

## 7. After the pitch (5 minutes, before walking away)

- Write down every judge question verbatim → feed new ones into 09 QA bank for finals prep in Lagos (27 Nov).
- Note the exact wording of judges' stated priorities → these become Slide 5 revisions for the finals deck.
- Record demo *video* if not done today — it doubles as the finals exhibition loop.
