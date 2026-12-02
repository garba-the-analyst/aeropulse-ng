# Changelog

Format follows [Keep a Changelog](https://keepachangelog.com/). The version is kept
identical in `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`
and `python-sidecar/pyproject.toml`; run `bash scripts/check-versions.sh` before a release.

## [Unreleased]

### Planned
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
