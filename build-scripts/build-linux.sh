#!/usr/bin/env bash
# One-command Linux installer build for AeroPulse-NG (Debian/Ubuntu).
# Produces .deb and .AppImage under src-tauri/target/release/bundle/.
#
# Run on a Linux machine (not inside a headless container without GTK/WebKit).
# Usage: bash build-scripts/build-linux.sh
set -euo pipefail
cd "$(dirname "$0")/.."

need() { command -v "$1" >/dev/null 2>&1 || { echo "Missing: $1 — $2" >&2; exit 1; }; }
need node  "install Node.js 20+ (https://nodejs.org)"
need npm   "comes with Node.js"
need cargo "install Rust (https://rustup.rs)"
need python3 "install Python 3.10+"

echo "==> Installing system libraries (needs sudo)"
sudo apt-get update
sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev \
  libayatana-appindicator3-dev librsvg2-dev libssl-dev patchelf build-essential

echo "==> Installing front-end dependencies"
npm ci

echo "==> Bundling Python sidecar"
python3 build-scripts/bundle-sidecar.py

echo "==> Building installers (first build takes a while)"
npx tauri build

echo
echo "Done. Installers:"
ls -1 src-tauri/target/release/bundle/deb/*.deb \
      src-tauri/target/release/bundle/appimage/*.AppImage 2>/dev/null || true
echo "Install the .deb with:  sudo apt install ./<file>.deb"
echo "Note: the app starts the Python sidecar with the system python3; install with:  pip install duckdb pyserial"
