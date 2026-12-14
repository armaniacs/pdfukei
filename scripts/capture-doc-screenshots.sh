#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"

echo "==> Capturing documentation screenshots into docs/assets/..."
node "$ROOT_DIR/scripts/capture-doc-screenshots.mjs"
echo "==> Done."
