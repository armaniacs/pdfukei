#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
APP_BUNDLE="$ROOT_DIR/dist/pdfukei.app"

echo "==> [GUI Bundle 1/3] Checking frontend assets exist..."
for f in index.html styles.css app.js settings.js clean_controls.js ai_metadata.js; do
  if [[ ! -s "$ROOT_DIR/gui/dist/$f" ]]; then
    echo "FAIL: missing or empty gui/dist/$f" >&2
    exit 1
  fi
done

echo "==> [GUI Bundle 2/3] Building macOS .app bundle (release)..."
"$ROOT_DIR/scripts/build-macos-app.sh"

echo "==> [GUI Bundle 3/3] Verifying .app bundle integrity..."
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

echo "==> [GUI E2E 4.6/4] Verifying bundled doc-restoration 2x model..."
SR_MODEL="restoration-models/doc-restoration/doc-restoration-2x-textfirst-t128-v0.1.0.onnx"
if [[ ! -s "$APP_BUNDLE/Contents/Resources/$SR_MODEL" ]]; then
  echo "FAIL: missing bundled super-resolution model file: $SR_MODEL" >&2
  exit 1
fi
echo "    Bundled doc-restoration 2x model present."

if [[ ! -s "$ICON_FILE" ]]; then
  echo "FAIL: icon.icns missing: $ICON_FILE" >&2
  exit 1
fi
file "$ICON_FILE" | grep -q "Mac OS X icon"

echo "==> GUI E2E passed: $APP_BUNDLE"
