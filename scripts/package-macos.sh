#!/usr/bin/env bash
# Build a minimal macOS .app bundle so Finder and the Dock show the app icon
# (winit ignores the per-window icon on macOS; the bundle's .icns is used).
#
# Usage:
#   scripts/package-macos.sh            # release build -> dist/SavvyCAN-RS.app
#   PROFILE=debug scripts/package-macos.sh
#   open dist/SavvyCAN-RS.app
set -euo pipefail
cd "$(dirname "$0")/.."

PROFILE="${PROFILE:-release}"
case "$PROFILE" in
  release)
    cargo build --release -p savvy-rs
    BIN="target/release/savvy-rs"
    ;;
  debug)
    cargo build -p savvy-rs
    BIN="target/debug/savvy-rs"
    ;;
  *)
    echo "PROFILE must be 'release' or 'debug' (got '$PROFILE')" >&2
    exit 1
    ;;
esac

if [ ! -f assets/icons/icon.icns ]; then
  echo "assets/icons/icon.icns missing; run scripts/make-icons.sh first" >&2
  exit 1
fi

APP="dist/SavvyCAN-RS.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/savvy-rs"
cp assets/icons/icon.icns "$APP/Contents/Resources/icon.icns"
cp packaging/macos/Info.plist "$APP/Contents/Info.plist"

# Ad-hoc signature; also nudges Finder/LaunchServices to refresh the icon.
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
touch "$APP"
echo "Created $APP"
echo "Launch with: open \"$APP\""
