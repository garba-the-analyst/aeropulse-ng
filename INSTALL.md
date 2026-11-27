# Installing and building AeroPulse-NG

**Version 2.4.0** · see [CHANGELOG.md](CHANGELOG.md) · [EULA](legal/EULA.txt) · [Privacy Policy](legal/PRIVACY_POLICY.md) · [Help](docs/HELP.md)

## A. For teammates: install a finished installer

| Platform | File | Steps |
| --- | --- | --- |
| Windows 10/11 | `AeroPulse-NG_2.4.0_x64-setup.exe` or `.msi` | Double-click, accept the licence, Next, Finish. Start from the Start menu. |
| Debian/Ubuntu | `aeropulse-ng_2.4.0_amd64.deb` | `sudo apt install ./aeropulse-ng_2.4.0_amd64.deb`, then launch "AeroPulse-NG". |
| Other Linux | `.AppImage` | `chmod +x AeroPulse-NG*.AppImage && ./AeroPulse-NG*.AppImage` |

(Exact file names come from the build; check the `bundle` folder.)

**Also install once on each machine** (the analytics sidecar runs on system Python):

```
python -m pip install duckdb pyserial      # Windows
python3 -m pip install duckdb pyserial     # Linux
```

Without a receiver, choose the built-in simulator or a recorded file in the app. To use a receiver see [docs/HARDWARE_INTEGRATION.md](docs/HARDWARE_INTEGRATION.md).

## B. Building the installers

Installers must be built on the target operating system: Windows installers on Windows, Linux on Linux.

### Windows
1. Install Node.js 20+, Rust (MSVC toolchain), Visual Studio Build Tools ("Desktop development with C++") and Python 3.10+.
2. In PowerShell from the repo: `.\build-scripts\build-windows.ps1`
3. Output: `src-tauri\target\release\bundle\nsis\*.exe` and `...\msi\*.msi`.

### Linux (Debian/Ubuntu)
1. `bash build-scripts/build-linux.sh` (installs the GTK/WebKit libraries with sudo, then builds).
2. Output: `src-tauri/target/release/bundle/deb/*.deb` and `.../appimage/*.AppImage`.

### Through CI (optional)
`.github/workflows/windows.yml` and `linux.yml` build the installers on GitHub runners and upload them as workflow artifacts. Run them from the Actions tab (Linux) or on pushes/tags (Windows). A tag such as `v2.4.0` makes the Windows workflow create a draft release.

> The scripts and workflow files have not been run end-to-end by their author; expect to fix small environment issues on the first build.

## C. Release checklist

1. Update the version in all four files, then run `bash scripts/check-versions.sh`.
2. Update [CHANGELOG.md](CHANGELOG.md).
3. Replace the placeholders in `legal/EULA.txt` and `legal/PRIVACY_POLICY.md` and have counsel review them.
4. Run the tests: `npm run typecheck && npm test`, `cargo test --manifest-path src-tauri/Cargo.toml --no-default-features`, `python -m pytest python-sidecar/tests`.
5. Build on each OS, install on a clean machine, start the app, confirm the boot screen, simulator traffic and an alert.
6. Tag `vX.Y.Z` and attach the installers to a release.
7. Code signing (Windows certificate, Linux package signing) is not set up yet; unsigned installers show a SmartScreen warning on Windows.

## D. Uninstall

Windows: Settings → Apps → AeroPulse-NG → Uninstall. Debian/Ubuntu: `sudo apt remove aeropulse-ng`. Application data is stored per user and is not removed automatically.
