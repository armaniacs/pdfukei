#!/usr/bin/env python3
"""Output parity check: v0.11.0 baseline vs perf-round-2 candidate.

The output contract is byte-identical PDFs. For every (workload, sample)
case both binaries run once into fresh temp outputs and the SHA-256 of the
resulting PDFs is compared. OCR cases additionally compare the
`--dry-run --format json` OCR payload (text, confidence, lines, page count)
because the JSON contract must stay identical too.

Stdlib only. Exits non-zero on any mismatch.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import subprocess
import sys
import tempfile
from pathlib import Path

DATASET_DIR = Path(__file__).resolve().parent.parent.parent / "perf-dataset"

DENSE = "synth_single_dense.pdf"
SPREAD16 = "synth_spread_16p.pdf"
LARGE32 = "synth_large_32p.pdf"
FADED16 = "synth_faded_16p.pdf"
OVERSIZED6 = "synth_oversized_6p.pdf"
COLOR1 = "synth_color_1p.pdf"

PDF_CASES = [
    ("split-dense", DENSE, []),
    ("split-16p", SPREAD16, []),
    ("split-32p", LARGE32, []),
    ("split-faded16", FADED16, []),
    ("split-oversized6", OVERSIZED6, []),
    ("split-color1", COLOR1, []),
    ("clean-16p", SPREAD16, ["--clean"]),
    ("clean-faded16", FADED16, ["--clean"]),
    ("clean-whiten-16p", SPREAD16, ["--clean", "--whiten"]),
    ("whiten-16p", SPREAD16, ["--whiten"]),
    ("whiten-faded16", FADED16, ["--whiten"]),
    ("whiten-color1", COLOR1, ["--whiten"]),
    ("whiten-mono-16p", SPREAD16, ["--whiten", "--clean-mode", "mono"]),
    ("darken-16p", SPREAD16, ["--darken-ink"]),
    ("darken-faded16", FADED16, ["--darken-ink"]),
    ("darken-color1", COLOR1, ["--darken-ink"]),
    ("enhance-16p", SPREAD16, ["--enhance-text"]),
    ("enhance-faded16", FADED16, ["--enhance-text"]),
    ("clean-enhance-16p", SPREAD16, ["--clean", "--enhance-text"]),
    ("enhance-color1", COLOR1, ["--enhance-text"]),
    ("despeckle-16p", SPREAD16, ["--despeckle"]),
    ("despeckle-faded16", FADED16, ["--despeckle"]),
    ("despeckle-color1", COLOR1, ["--despeckle"]),
    ("sr-dense", DENSE, ["--super-res"]),
    ("sr-enhance-darken-dense", DENSE,
     ["--super-res", "--enhance-text", "--darken-ink"]),
    ("ocr-1p", DENSE, ["--ocr", "--direction", "ltr"]),
    ("ocr-16p", SPREAD16, ["--ocr", "--direction", "ltr"]),
    ("ocr-32p", LARGE32, ["--ocr", "--direction", "ltr"]),
]

# JSON contract cases: same PDF cases that support --dry-run (all except none;
# --dry-run works for every mode, but it is only meaningful with --ocr here)
JSON_CASES = [
    ("json-ocr-1p", DENSE, ["--ocr", "--direction", "ltr"]),
    ("json-ocr-16p", SPREAD16, ["--ocr", "--direction", "ltr"]),
    ("json-ocr-32p", LARGE32, ["--ocr", "--direction", "ltr"]),
]

VOLATILE_JSON_KEYS = {"generated_at", "elapsed", "seconds", "duration",
                      "timings", "took_ms"}


def scrub(value):
    if isinstance(value, dict):
        return {k: scrub(v) for k, v in sorted(value.items())
                if k not in VOLATILE_JSON_KEYS}
    if isinstance(value, list):
        return [scrub(v) for v in value]
    return value


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run_pdf(binary: Path, sample: str, extra: list[str], dataset: Path,
            out_pdf: Path) -> None:
    cmd = [str(binary), "-q", *extra, "-o", str(out_pdf), "--",
           str(dataset / sample)]
    proc = subprocess.run(cmd, capture_output=True, text=True)
    if proc.returncode != 0:
        raise RuntimeError(f"{binary.name} failed ({proc.returncode}) on "
                           f"{sample} {extra}:\n{proc.stderr}")


def run_json(binary: Path, sample: str, extra: list[str],
             dataset: Path) -> dict:
    cmd = [str(binary), "-q", "--dry-run", "--format", "json", *extra, "--",
           str(dataset / sample)]
    proc = subprocess.run(cmd, capture_output=True, text=True)
    if proc.returncode != 0:
        raise RuntimeError(f"{binary.name} --dry-run failed "
                           f"({proc.returncode}) on {sample}:\n{proc.stderr}")
    return json.loads(proc.stdout)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--baseline", type=Path, required=True)
    ap.add_argument("--candidate", type=Path, required=True)
    ap.add_argument("--dataset", type=Path, default=DATASET_DIR)
    ap.add_argument("--out", type=Path, default=None)
    args = ap.parse_args()

    rows = []
    failures = 0
    with tempfile.TemporaryDirectory() as tmp:
        tmpdir = Path(tmp)
        for name, sample, extra in PDF_CASES:
            out_b = tmpdir / f"{name}-base.pdf"
            out_c = tmpdir / f"{name}-cand.pdf"
            run_pdf(args.baseline, sample, extra, args.dataset, out_b)
            run_pdf(args.candidate, sample, extra, args.dataset, out_c)
            sha_b, sha_c = sha256_file(out_b), sha256_file(out_c)
            ok = sha_b == sha_c
            rows.append({"case": name, "sample": sample,
                         "sha256_baseline": sha_b, "sha256_candidate": sha_c,
                         "match": ok})
            print(f"{'OK ' if ok else 'FAIL'} {name} ({sample})")
            if not ok:
                failures += 1
            out_b.unlink()
            out_c.unlink()

        for name, sample, extra in JSON_CASES:
            doc_b = scrub(run_json(args.baseline, sample, extra, args.dataset))
            doc_c = scrub(run_json(args.candidate, sample, extra, args.dataset))
            ok = doc_b == doc_c
            rows.append({"case": name, "sample": sample,
                         "json_contract_match": ok})
            print(f"{'OK ' if ok else 'FAIL'} {name} (json contract)")
            if not ok:
                failures += 1
                diff_hint = {
                    "baseline_pages": doc_b.get("output_pages"),
                    "candidate_pages": doc_c.get("output_pages"),
                }
                print(f"     hint: {json.dumps(diff_hint)}")

    report = {
        "baseline": str(args.baseline),
        "candidate": str(args.candidate),
        "dataset": str(args.dataset),
        "all_match": failures == 0,
        "failures": failures,
        "rows": rows,
    }
    text = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(text + "\n", encoding="utf-8")
    verdict = "ALL OK" if failures == 0 else f"{failures} MISMATCH(ES)"
    print(f"\nparity: {verdict} ({len(rows)} cases)")
    return 0 if failures == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
