#!/usr/bin/env python3
"""Benchmark OCR-enabled pdfukei release binaries on fixed PDFs.

Measures end-to-end wall time and peak RSS for split-only and split+OCR runs,
then collects OCR summary fields (engine, model, lines, mean confidence, and
optional CER against ground-truth text) from `--dry-run --format json`.

Only the Python standard library is used. Results are printed as Markdown and
can additionally be written as JSON for later release-to-release comparisons.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import platform
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

OCR_ENV_VARS = (
    "PDFUKEI_OCR_ENGINE",
    "PDFUKEI_OCR_MODEL_DIR",
    "PDFUKEI_OCR_MODEL_BASE_URL",
)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def clean_text(text: str) -> str:
    """Drop whitespace before CER so line wrapping does not count as errors."""
    return "".join(ch for ch in text if not ch.isspace())


def levenshtein_distance(left: str, right: str) -> int:
    if len(left) < len(right):
        left, right = right, left
    previous = list(range(len(right) + 1))
    for i, left_char in enumerate(left, start=1):
        current = [i]
        for j, right_char in enumerate(right, start=1):
            current.append(
                min(
                    previous[j] + 1,
                    current[j - 1] + 1,
                    previous[j - 1] + (left_char != right_char),
                )
            )
        previous = current
    return previous[-1]


def compute_cer(reference: str, hypothesis: str) -> float | None:
    """Character error rate in [0, ...) or None when the reference is empty."""
    ref = clean_text(reference)
    hyp = clean_text(hypothesis)
    if not ref:
        return None
    return levenshtein_distance(ref, hyp) / len(ref)


def load_ground_truth(gt_dir: Path | None, pdf: Path) -> str | None:
    if gt_dir is None:
        return None
    single = gt_dir / f"{pdf.stem}.txt"
    if single.is_file():
        return single.read_text(encoding="utf-8")
    page_dir = gt_dir / pdf.stem
    if page_dir.is_dir():
        return "".join(
            path.read_text(encoding="utf-8") for path in sorted(page_dir.glob("*.txt"))
        )
    return None


def ocr_text_from_pages(pages: list[dict]) -> str:
    chunks = []
    for page in pages:
        chunks.append("".join(line.get("text", "") for line in page.get("lines", [])))
    return "\n".join(chunks)


def mean_confidence_from_pages(pages: list[dict]) -> float | None:
    scores = [
        float(line["confidence"])
        for page in pages
        for line in page.get("lines", [])
        if "confidence" in line
    ]
    return sum(scores) / len(scores) if scores else None


def child_env() -> dict[str, str]:
    env = os.environ.copy()
    for name in OCR_ENV_VARS:
        env.pop(name, None)
    return env


def version_of(binary: Path) -> str:
    out = subprocess.run(
        [str(binary), "--version"],
        capture_output=True,
        text=True,
        check=True,
        env=child_env(),
    )
    return out.stdout.strip() or out.stderr.strip()


def run_timed(cmd: list[str], env: dict[str, str]) -> tuple[float, int | None, str]:
    with tempfile.TemporaryFile() as err_file:
        start = time.perf_counter()
        proc = subprocess.Popen(
            cmd, stdout=subprocess.DEVNULL, stderr=err_file, env=env
        )
        if hasattr(os, "wait4"):
            _, status, usage = os.wait4(proc.pid, 0)
            elapsed = time.perf_counter() - start
            proc.returncode = os.waitstatus_to_exitcode(status)
            # macOS reports bytes, Linux reports KiB.
            rss = usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
        else:
            proc.wait()
            elapsed = time.perf_counter() - start
            rss = None
        err_file.seek(0)
        stderr = err_file.read().decode("utf-8", errors="replace")
    if proc.returncode != 0:
        raise RuntimeError(
            f"command failed ({proc.returncode}): {' '.join(cmd)}\n{stderr}"
        )
    return elapsed, rss, stderr


def measure(
    binary: Path, pdf: Path, *, ocr: bool, ocr_args: list[str], repeat: int, tmpdir: Path
) -> tuple[list[float], list[int | None]]:
    times: list[float] = []
    rss_values: list[int | None] = []
    env = child_env()
    for index in range(repeat + 1):
        output = tmpdir / f"out-{index}.pdf"
        cmd = [str(binary), "-q"]
        if ocr:
            cmd.append("--ocr")
            cmd.extend(ocr_args)
        cmd.extend(["-o", str(output), "--", str(pdf)])
        elapsed, rss, _ = run_timed(cmd, env)
        output.unlink(missing_ok=True)
        if index == 0:
            continue  # discard warm-up
        times.append(elapsed)
        rss_values.append(rss)
    return times, rss_values


def analyze_ocr(
    binary: Path, pdf: Path, *, ocr_args: list[str], ground_truth: str | None
) -> dict:
    cmd = [str(binary), "-q", "--ocr", *ocr_args, "--dry-run", "--format", "json", "--", str(pdf)]
    out = subprocess.run(cmd, capture_output=True, text=True, check=True, env=child_env())
    doc = json.loads(out.stdout)
    ocr = doc.get("ocr", {})
    pages = ocr.get("pages", [])
    text = ocr_text_from_pages(pages)
    confidence = mean_confidence_from_pages(pages)
    cer = compute_cer(ground_truth, text) if ground_truth is not None else None
    return {
        "engine": ocr.get("engine", ""),
        "model": ocr.get("model", ""),
        "model_source": ocr.get("model_source", ""),
        "input_pages": doc.get("input_pages"),
        "output_pages": doc.get("output_pages"),
        "lines": ocr.get("total_lines", len(text.splitlines())),
        "recognized_chars": len(clean_text(text)),
        "mean_confidence": confidence,
        "cer": cer,
    }


def rss_mib_median(values: list[int | None]) -> float | None:
    present = [value for value in values if value is not None]
    return statistics.median(present) / (1024 * 1024) if present else None


def git_info() -> tuple[str, bool]:
    try:
        commit = subprocess.run(
            ["git", "rev-parse", "HEAD"], capture_output=True, text=True, check=True
        ).stdout.strip()
        dirty = bool(
            subprocess.run(
                ["git", "status", "--porcelain"],
                capture_output=True,
                text=True,
                check=True,
            ).stdout.strip()
        )
        return commit, dirty
    except (OSError, subprocess.CalledProcessError):
        return "unknown", False


def cpu_name() -> str:
    if sys.platform == "darwin":
        try:
            return subprocess.run(
                ["sysctl", "-n", "machdep.cpu.brand_string"],
                capture_output=True,
                text=True,
                check=True,
            ).stdout.strip()
        except (OSError, subprocess.CalledProcessError):
            pass
    return platform.processor() or platform.machine()


def memory_gib() -> float | None:
    try:
        if sys.platform == "darwin":
            raw = subprocess.run(
                ["sysctl", "-n", "hw.memsize"],
                capture_output=True,
                text=True,
                check=True,
            ).stdout.strip()
            return int(raw) / (1024**3)
        return os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / (1024**3)
    except (OSError, ValueError, subprocess.CalledProcessError):
        return None


def fmt_seconds(value: float) -> str:
    return f"{value:.3f}"


def fmt_rss(value: float | None) -> str:
    return "-" if value is None else f"{value:.1f}"


def verdict_speedup(baseline: float, candidate: float) -> str:
    if candidate <= 0:
        return "-"
    return f"{baseline / candidate:.2f}x"


def render_markdown(report: dict) -> str:
    env = report["environment"]
    lines = [
        "# OCR release benchmark",
        "",
        f"- generated_at: {env['generated_at']}",
        f"- git_commit: {env['git_commit']}" + (" (dirty)" if env["git_dirty"] else ""),
        f"- platform: {env['platform']} / {env['machine']}",
        f"- cpu: {env['cpu']}",
        f"- memory_gib: {env['memory_gib']:.0f}" if env["memory_gib"] else "- memory_gib: unknown",
        f"- repeats: {report['repeat']} (1 warm-up per configuration discarded)",
        "- mode: full CLI output to a temporary file (`-q`); split-only adds no OCR flags",
        "- ocr: `--ocr` with each binary's default engine unless `--ocr-arg` is given",
    ]
    if report["ocr_args"]:
        lines.append(f"- ocr_args: `{' '.join(report['ocr_args'])}`")
    else:
        lines.append("- ocr_args: (none; engine default)")

    lines.extend(
        [
            "",
            "## Binaries",
            "",
            "| label | version | sha256 |",
            "|---|---|---|",
        ]
    )
    for label, info in report["binaries"].items():
        lines.append(f"| {label} | {info['version']} | `{info['sha256'][:16]}…` |")

    lines.extend(
        [
            "",
            "## Dataset",
            "",
            "| sample | sha256 |",
            "|---|---|",
        ]
    )
    for sample, info in report["samples"].items():
        lines.append(f"| {sample} | `{info['sha256']}` |")

    lines.extend(
        [
            "",
            "## Wall time and peak RSS",
            "",
            "| binary | sample | mode | median (s) | min (s) | max (s) | peak RSS median (MiB) |",
            "|---|---|---|---:|---:|---:|---:|",
        ]
    )
    for label, samples in report["results"].items():
        for sample, modes in samples.items():
            for mode in ("split", "ocr"):
                row = modes[mode]
                lines.append(
                    f"| {label} | {sample} | {mode} | "
                    f"{fmt_seconds(row['median_seconds'])} | "
                    f"{fmt_seconds(row['min_seconds'])} | "
                    f"{fmt_seconds(row['max_seconds'])} | "
                    f"{fmt_rss(row['peak_rss_mib_median'])} |"
                )

    lines.extend(
        [
            "",
            "## OCR output summary",
            "",
            "| binary | sample | engine / model | model source | in→out pages | lines | mean confidence | CER (%) |",
            "|---|---|---|---|---|---:|---:|---:|",
        ]
    )
    for label, samples in report["results"].items():
        for sample, modes in samples.items():
            ocr = modes["ocr"].get("ocr")
            if not ocr:
                continue
            cer = "-" if ocr["cer"] is None else f"{ocr['cer'] * 100:.2f}"
            confidence = (
                "-" if ocr["mean_confidence"] is None else f"{ocr['mean_confidence']:.3f}"
            )
            lines.append(
                f"| {label} | {sample} | {ocr['engine']} / {ocr['model']} | "
                f"{ocr['model_source']} | {ocr['input_pages']}→{ocr['output_pages']} | "
                f"{ocr['lines']} | {confidence} | {cer} |"
            )

    lines.extend(
        [
            "",
            "## OCR overhead (ocr − split)",
            "",
            "| binary | sample | split (s) | ocr (s) | added (s) | ocr / split |",
            "|---|---|---:|---:|---:|---:|",
        ]
    )
    for label, samples in report["results"].items():
        for sample, modes in samples.items():
            split_median = modes["split"]["median_seconds"]
            ocr_median = modes["ocr"]["median_seconds"]
            added = ocr_median - split_median
            ratio = ocr_median / split_median if split_median > 0 else 0.0
            lines.append(
                f"| {label} | {sample} | {fmt_seconds(split_median)} | "
                f"{fmt_seconds(ocr_median)} | {fmt_seconds(added)} | {ratio:.2f}x |"
            )

    labels = list(report["results"].keys())
    if len(labels) > 1:
        base = labels[0]
        lines.extend(
            [
                "",
                f"## Version comparison (speedup = {base} median / other median; >1 means other is faster)",
                "",
                "| sample | mode | "
                + " | ".join(f"{label} (s)" for label in labels)
                + " | "
                + " | ".join(f"{label} vs {base}" for label in labels[1:])
                + " |",
                "|---|---|"
                + "---:|" * len(labels)
                + "---:|" * (len(labels) - 1),
            ]
        )
        samples = list(report["samples"].keys())
        for sample in samples:
            for mode in ("split", "ocr"):
                medians = [
                    report["results"][label][sample][mode]["median_seconds"]
                    for label in labels
                ]
                comparisons = [
                    verdict_speedup(medians[0], median) for median in medians[1:]
                ]
                lines.append(
                    f"| {sample} | {mode} | "
                    + " | ".join(fmt_seconds(value) for value in medians)
                    + " | "
                    + " | ".join(comparisons)
                    + " |"
                )

    lines.append("")
    return "\n".join(lines)


def parse_binary_arg(value: str) -> tuple[str, Path]:
    if "=" not in value:
        path = Path(value)
        return path.name, path
    label, raw_path = value.split("=", 1)
    if not label or not raw_path:
        raise argparse.ArgumentTypeError("--binary must be LABEL=PATH")
    return label, Path(raw_path)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--binary",
        action="append",
        type=parse_binary_arg,
        required=True,
        metavar="LABEL=PATH",
        help="release binary to benchmark (repeatable; first is the comparison baseline)",
    )
    parser.add_argument(
        "--repeat",
        type=int,
        default=3,
        help="measured runs per configuration after one discarded warm-up (default: 3)",
    )
    parser.add_argument(
        "--ground-truth",
        type=Path,
        metavar="DIR",
        help="directory with <pdf-stem>.txt or <pdf-stem>/*.txt ground-truth text",
    )
    parser.add_argument(
        "--ocr-arg",
        action="append",
        default=[],
        metavar="ARG",
        help="extra argument passed to every --ocr run (repeatable, e.g. --ocr-arg=--ocr-engine)",
    )
    parser.add_argument("--out", type=Path, help="write Markdown to this file")
    parser.add_argument("--json-out", type=Path, help="write raw JSON to this file")
    parser.add_argument("pdf", type=Path, nargs="+", help="fixed benchmark input PDFs")
    args = parser.parse_args()

    if args.repeat < 1:
        parser.error("--repeat must be >= 1")
    for _, binary in args.binary:
        if not binary.is_file():
            parser.error(f"binary not found: {binary}")
    for pdf in args.pdf:
        if not pdf.is_file():
            parser.error(f"PDF not found: {pdf}")

    commit, dirty = git_info()
    generated_at = dt.datetime.now(dt.timezone.utc).isoformat(timespec="seconds")
    report: dict = {
        "environment": {
            "generated_at": generated_at,
            "git_commit": commit,
            "git_dirty": dirty,
            "platform": platform.system(),
            "machine": platform.machine(),
            "platform_release": platform.release(),
            "cpu": cpu_name(),
            "memory_gib": memory_gib(),
        },
        "repeat": args.repeat,
        "ocr_args": args.ocr_arg,
        "binaries": {},
        "samples": {pdf.name: {"sha256": sha256_file(pdf)} for pdf in args.pdf},
        "results": {},
    }

    for label, binary in args.binary:
        if label in report["binaries"]:
            parser.error(f"duplicate binary label: {label}")
        report["binaries"][label] = {
            "version": version_of(binary),
            "sha256": sha256_file(binary),
        }

    with tempfile.TemporaryDirectory(prefix="pdfukei-bench-") as tmp:
        tmpdir = Path(tmp)
        for label, binary in args.binary:
            per_sample: dict = {}
            for pdf in args.pdf:
                print(f"[{label}] {pdf.name} ...", file=sys.stderr, flush=True)
                modes: dict = {}
                for mode, ocr in (("split", False), ("ocr", True)):
                    times, rss_values = measure(
                        binary,
                        pdf.resolve(),
                        ocr=ocr,
                        ocr_args=args.ocr_arg,
                        repeat=args.repeat,
                        tmpdir=tmpdir,
                    )
                    modes[mode] = {
                        "runs_seconds": times,
                        "median_seconds": statistics.median(times),
                        "min_seconds": min(times),
                        "max_seconds": max(times),
                        "runs_peak_rss_bytes": rss_values,
                        "peak_rss_mib_median": rss_mib_median(rss_values),
                    }
                gt = load_ground_truth(args.ground_truth, pdf)
                modes["ocr"]["ocr"] = analyze_ocr(
                    binary, pdf.resolve(), ocr_args=args.ocr_arg, ground_truth=gt
                )
                per_sample[pdf.name] = modes
            report["results"][label] = per_sample

    markdown = render_markdown(report)
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(markdown, encoding="utf-8")
        print(f"Wrote {args.out}", file=sys.stderr)
    else:
        print(markdown)
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(
            json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        print(f"Wrote {args.json_out}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
