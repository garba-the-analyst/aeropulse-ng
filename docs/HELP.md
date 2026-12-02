# AeroPulse-NG Help

**Version 2.4.0.** Full walkthrough: [USER_MANUAL.md](USER_MANUAL.md). Hardware setup: [HARDWARE_INTEGRATION.md](HARDWARE_INTEGRATION.md). Install and build: [../INSTALL.md](../INSTALL.md).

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
