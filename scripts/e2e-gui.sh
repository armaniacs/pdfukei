#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
APP_BUNDLE="$ROOT_DIR/dist/pdfukei.app"

echo "==> [GUI E2E 1/4] Checking frontend assets..."
for f in index.html styles.css app.js settings.js clean_controls.js ai_metadata.js; do
  if [[ ! -s "$ROOT_DIR/gui/dist/$f" ]]; then
    echo "FAIL: missing or empty gui/dist/$f" >&2
    exit 1
  fi
done
node --check "$ROOT_DIR/gui/dist/app.js"
node --check "$ROOT_DIR/gui/dist/settings.js"
node --check "$ROOT_DIR/gui/dist/clean_controls.js"
node --check "$ROOT_DIR/gui/dist/ai_metadata.js"
node --test "$ROOT_DIR/gui/tests/settings.test.mjs"
node --test "$ROOT_DIR/gui/tests/clean_controls.test.mjs"
node --test "$ROOT_DIR/gui/tests/speculative.test.mjs"
node --test "$ROOT_DIR/gui/tests/ai_metadata.test.mjs"

echo "==> [GUI E2E 2/4] Running pdfukei-gui backend tests..."
cargo test -p pdfukei-gui --manifest-path "$ROOT_DIR/Cargo.toml"

echo "==> [GUI E2E 3/4] Building macOS .app bundle..."
"$ROOT_DIR/scripts/build-macos-app.sh"

echo "==> [GUI E2E 4/4] Verifying .app bundle integrity..."
PLIST="$APP_BUNDLE/Contents/Info.plist"
EXEC_BIN="$APP_BUNDLE/Contents/MacOS/pdfukei"
ICON_FILE="$APP_BUNDLE/Contents/Resources/icon.icns"

plutil -lint "$PLIST"

EXPECTED_VERSION="$(awk '
  /^\[package\]$/ { in_pkg = 1; next }
  /^\[/ { in_pkg = 0 }
  in_pkg && /^version[[:space:]]*=[[:space:]]*"/ {
    sub(/^[^"]*"/, "")
    sub(/".*$/, "")
    print
    exit
  }
' "$ROOT_DIR/Cargo.toml")"
ACTUAL_VERSION="$(plutil -extract CFBundleShortVersionString raw "$PLIST")"
if [[ -z "$EXPECTED_VERSION" || "$ACTUAL_VERSION" != "$EXPECTED_VERSION" ]]; then
  echo "FAIL: Info.plist CFBundleShortVersionString ($ACTUAL_VERSION) != Cargo.toml ($EXPECTED_VERSION)" >&2
  exit 1
fi

if [[ ! -x "$EXEC_BIN" ]]; then
  echo "FAIL: executable missing or not executable: $EXEC_BIN" >&2
  exit 1
fi
file "$EXEC_BIN" | grep -q "Mach-O"

echo "==> [GUI E2E 4.5/4] Verifying bundled OCR model..."
for model_file in \
  "ocr-models/orono-tiny/koume_int8_light.onnx" \
  "ocr-models/orono-tiny/kibinago_v_int8.onnx" \
  "ocr-models/orono-tiny/kibinago_h_int8.onnx" \
  "ocr-models/orono-tiny/vocab.json"; do
  if [[ ! -s "$APP_BUNDLE/Contents/Resources/$model_file" ]]; then
    echo "FAIL: missing bundled model file: $model_file" >&2
    exit 1
  fi
done
echo "    Bundled orono-tiny model present."

if [[ ! -s "$ICON_FILE" ]]; then
  echo "FAIL: icon.icns missing: $ICON_FILE" >&2
  exit 1
fi
file "$ICON_FILE" | grep -q "Mac OS X icon"

echo "==> GUI E2E passed: $APP_BUNDLE"
