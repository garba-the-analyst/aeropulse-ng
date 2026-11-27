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
