# Changelog

Format follows [Keep a Changelog](https://keepachangelog.com/). The version is kept
identical in `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`
and `python-sidecar/pyproject.toml`; run `bash scripts/check-versions.sh` before a release.

## [Unreleased]

### Planned
- Correct supersonic (Mode S velocity subtype 2) speed scaling (4 kt step).
- Wire the live receiver feed into the desktop runtime.
- Validate on real 1090 MHz traffic.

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
