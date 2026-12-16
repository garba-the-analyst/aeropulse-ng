# AeroPulse-NG Help

**Version 2.5.0.** Full walkthrough: [USER_MANUAL.md](USER_MANUAL.md). Hardware setup: [HARDWARE_INTEGRATION.md](HARDWARE_INTEGRATION.md). Install and build: [../INSTALL.md](../INSTALL.md).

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

## Quick start
1. Start AeroPulse-NG. Wait for the boot screen to finish its system checks.
2. Pick a data source: built-in simulator, a recorded file, or a receiver feed. Only one is active at a time.
3. Take the guided tour from the command palette if you are new.

## Keyboard shortcuts
| Keys | Action |
| --- | --- |
| Ctrl/⌘ + K | Open the command palette |
| M, F, ? | Other single-key shortcuts; the command palette lists what each does |

## Devices & connections

Open **Devices** (button, `D`, or Ctrl/Cmd+K → Devices) to see a schematic of the workstation and everything
attached to it: each USB device with its link (speed, bus/port), receivers with their channel role
(SDR-1 ADS-B, SDR-2 ACARS, SDR-3 VHF guard), the antennas feeding each receiver, and microphones/headphones.
Every connect/disconnect raises a notification ("<device> was connected / disconnected") and a log entry.

- Antennas are passive and cannot be detected; **declare** them on the page. Their link shows
  *Receiving N msg/s* when the receiver is producing data, *No signal* when it is up but silent.
- Audio device names appear after you press **Identify audio devices** and allow access.
- **Demo devices** shows a clearly labelled simulated inventory for presentations.

## Alerts
- Critical conflicts show a toast that stays until you acknowledge it. All alerts are kept in the alert log (status bar).
- Alerts predict loss of 5 NM horizontal / 1,000 ft vertical separation within 120 seconds. They are an aid, not a certified safety system.

## Troubleshooting
| Problem | What to try |
| --- | --- |
| No aircraft appear | Check the selected source. With a receiver, confirm its own software shows aircraft and that the TCP port (30002 AVR / 30005 BEAST) matches. |
| Feed shows "stale" | The connection is up but silent: check antenna and receiver; the app reconnects automatically. |
| Analytics or database errors | Install the sidecar packages: `pip install duckdb pyserial`, and make sure Python 3.10+ is on the PATH. |
| Windows SmartScreen warning | Installers are not code-signed yet; choose "More info" → "Run anyway" if you trust the source. |
| Blank window on Linux | Ensure `libwebkit2gtk-4.1` is installed. |

## Support
[support email to be inserted]. Please include the app version (the installer file name shows it), your operating system and what you were doing.

## Legal
[EULA](../legal/EULA.txt) · [Privacy Policy](../legal/PRIVACY_POLICY.md)
