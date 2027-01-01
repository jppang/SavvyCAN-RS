#!/usr/bin/env bash
# Install SavvyCAN-RS for the current user on Linux, following the freedesktop
# icon theme layout so launchers, docks and file managers show the app icon.
#
# Usage:
#   scripts/install-linux.sh
#   PREFIX=/usr/local BIN=target/release/savvy-rs scripts/install-linux.sh
#
# Requires GNU coreutils (`install -D`); run on Linux, not macOS.
set -euo pipefail
cd "$(dirname "$0")/.."

PREFIX="${PREFIX:-$HOME/.local}"
BIN="${BIN:-target/release/savvy-rs}"

if [ ! -x "$BIN" ]; then
  cargo build --release -p savvy-rs
fi

install -Dm755 "$BIN" "$PREFIX/bin/savvy-rs"

# hicolor theme: 16..512 px PNGs (the desktop entry's Icon=savvy-rs resolves here).
for s in 16 24 32 48 64 128 256 512; do
  install -Dm644 "assets/icons/png/icon_${s}x${s}.png" \
    "$PREFIX/share/icons/hicolor/${s}x${s}/apps/savvy-rs.png"
done

install -Dm644 packaging/linux/savvy-rs.desktop \
  "$PREFIX/share/applications/savvy-rs.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$PREFIX/share/applications" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$PREFIX/share/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Installed savvy-rs, icons and desktop entry under $PREFIX"
echo "Run 'savvy-rs' (make sure $PREFIX/bin is in PATH) or launch SavvyCAN-RS from your app menu."
