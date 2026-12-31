#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
SKIP_BUILD=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    -h|--help)
      echo "usage: build-macos-app.sh [--skip-build]"
      exit 0
      ;;
    *)
      echo "unknown argument: $1" >&2
      echo "usage: build-macos-app.sh [--skip-build]" >&2
      exit 2
      ;;
  esac
done

# shellcheck source=scripts/_cargo-version.sh
source "$ROOT_DIR/scripts/_cargo-version.sh"
APP_NAME="pdfukei"
BUNDLE_ID="dev.pdfukei.app"
VERSION="$(cargo_package_version "$ROOT_DIR/Cargo.toml")"

if [[ -z "$VERSION" ]]; then
  echo "FAIL: could not extract [package].version from $ROOT_DIR/Cargo.toml" >&2
  exit 1
fi

ICON_PNG="$ROOT_DIR/gui/src-tauri/icons/icon.png"
ICON_ICNS="$ROOT_DIR/gui/src-tauri/icons/icon.icns"
DIST_DIR="$ROOT_DIR/dist"
APP_BUNDLE="$DIST_DIR/$APP_NAME.app"

echo "==> Checking app icons..."
if [[ ! -f "$ICON_PNG" || ! -f "$ICON_ICNS" ]]; then
  python3 "$ROOT_DIR/scripts/generate-icon.py"
fi

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  echo "==> Building pdfukei-gui (release)..."
  cargo build --release -p pdfukei-gui --manifest-path "$ROOT_DIR/Cargo.toml"
else
  echo "==> Skipping cargo build (--skip-build); reusing existing release binary..."
fi

# Resolve the target dir via cargo so CARGO_TARGET_DIR / build.target-dir is honored.
TARGET_DIR="$(cargo metadata --format-version 1 --no-deps --manifest-path "$ROOT_DIR/Cargo.toml" \
  | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')"
BIN_PATH="$TARGET_DIR/release/pdfukei-gui"
if [[ ! -f "$BIN_PATH" ]]; then
  echo "Error: release binary not found at $BIN_PATH" >&2
  exit 1
fi

echo "==> Assembling $APP_BUNDLE..."
rm -rf "$APP_BUNDLE"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"

cp "$BIN_PATH" "$APP_BUNDLE/Contents/MacOS/$APP_NAME"
chmod +x "$APP_BUNDLE/Contents/MacOS/$APP_NAME"
cp "$ICON_ICNS" "$APP_BUNDLE/Contents/Resources/icon.icns"

cat > "$APP_BUNDLE/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>ja</string>
  <key>CFBundleDisplayName</key>
  <string>$APP_NAME</string>
  <key>CFBundleExecutable</key>
  <string>$APP_NAME</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>$BUNDLE_ID</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>$APP_NAME</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$VERSION</string>
  <key>CFBundleVersion</key>
  <string>$VERSION</string>
  <key>LSMinimumSystemVersion</key>
  <string>11.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeExtensions</key>
      <array>
        <string>pdf</string>
      </array>
      <key>CFBundleTypeName</key>
      <string>PDF Document</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
    </dict>
  </array>
</dict>
</plist>
PLIST

echo "==> Done! Created: $APP_BUNDLE"
echo "    Run with: open \"$APP_BUNDLE\""

echo "==> Staging bundled orono-tiny model (SHA-256 verified)..."
python3 "$ROOT_DIR/scripts/stage-ocr-models.py" "$APP_BUNDLE/Contents/Resources"
echo "==> Model staging complete: $APP_BUNDLE/Contents/Resources/ocr-models"

echo "==> Staging bundled doc-restoration 2x model (SHA-256 verified)..."
python3 "$ROOT_DIR/scripts/stage-ocr-models.py" "$APP_BUNDLE/Contents/Resources" \
  --manifest "$ROOT_DIR/scripts/restoration-models-doc-restoration.json"
echo "==> Restoration model staging complete: $APP_BUNDLE/Contents/Resources/restoration-models"
