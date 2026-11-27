# One-command Windows installer build for AeroPulse-NG.
# Produces .msi and .exe (NSIS) under src-tauri\target\release\bundle\.
#
# Prerequisites (install once):
#   - Node.js 20+      https://nodejs.org
#   - Rust (MSVC)      https://rustup.rs
#   - Visual Studio Build Tools with "Desktop development with C++"
#   - Python 3.10+     https://python.org  (the sidecar runs on system Python)
# Usage (PowerShell, from anywhere):  .\build-scripts\build-windows.ps1
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

function Need($name, $hint) {
  if (-not (Get-Command $name -ErrorAction SilentlyContinue)) {
    Write-Error "Missing: $name - $hint"
  }
}
Need node  "install Node.js 20+"
Need npm   "comes with Node.js"
Need cargo "install Rust from https://rustup.rs"
Need python "install Python 3.10+"

Write-Host "==> Installing front-end dependencies"
npm ci

Write-Host "==> Bundling Python sidecar"
python build-scripts\bundle-sidecar.py

Write-Host "==> Building installers (first build takes a while)"
npx tauri build

Write-Host ""
Write-Host "Done. Installers:"
Get-ChildItem src-tauri\target\release\bundle -Recurse -Include *.msi,*.exe |
  ForEach-Object { $_.FullName }
Write-Host "Note: teammates also need:  pip install duckdb pyserial"
