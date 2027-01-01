#!/bin/bash
# Candidate F: sample an --ocr run to break down OCR fixed costs.
# Usage: sample_f.sh <binary> <pdf> <outdir>
# Runs the binary 3 times back-to-back and attaches macOS `sample` to each
# process for 5s, writing call-tree reports into <outdir>.
set -euo pipefail

BIN="$1"
PDF="$2"
OUT="$3"
mkdir -p "$OUT"

for i in 1 2 3; do
  TMP_OUT="$(mktemp -t pdfukei-f).pdf"
  "$BIN" -q --ocr --direction ltr -o "$TMP_OUT" -- "$PDF" 2>/dev/null &
  PID=$!
  # the whole run is ~1.3s on 1p; attach immediately and sample 5s
  sample "$PID" 5 -file "$OUT/sample-run$i.txt" >/dev/null 2>&1 || \
    echo "sample run$i: process exited before attach" >&2
  wait "$PID" || true
  rm -f "$TMP_OUT"
done
echo "samples written to $OUT"
