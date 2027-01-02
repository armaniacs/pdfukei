#!/usr/bin/env python3
"""Alternating-round median benchmark: v0.11.0 baseline vs perf-round-2 candidate.

Methodology follows the round-1 ledger (pbi/2026-12-31-00-backlog-v0.10.8-perf-tuning.md):
- one warm-up run per (binary, workload) discarded, then N measured rounds
- within a round, binaries alternate; the binary that goes first alternates
  between rounds to cancel thermal ordering
- wall time via perf_counter around a wait4-reaped child; peak RSS from
  ru_maxrss (bytes on macOS)
- 1-minute load average is recorded per run; the run loop waits for a quiet
  window (load < --gate-load) before starting when --gate is on

Stdlib only. Prints a Markdown table and writes full JSON with --out.
"""

from __future__ import annotations

import argparse
import json
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

DATASET_DIR = Path(__file__).resolve().parent.parent.parent / "perf-dataset"

# (name, sample, extra CLI args)
WORKLOADS = [
    ("split16", "synth_spread_16p.pdf", []),
    ("clean16", "synth_spread_16p.pdf", ["--clean"]),
    ("whiten16", "synth_spread_16p.pdf", ["--whiten"]),
    ("darken16", "synth_spread_16p.pdf", ["--darken-ink"]),
    ("enhance16", "synth_spread_16p.pdf", ["--enhance-text"]),
    ("despeckle16", "synth_spread_16p.pdf", ["--despeckle"]),
    ("whiten-faded16", "synth_faded_16p.pdf", ["--whiten"]),
    ("darken-faded16", "synth_faded_16p.pdf", ["--darken-ink"]),
    ("enhance-faded16", "synth_faded_16p.pdf", ["--enhance-text"]),
    ("despeckle-faded16", "synth_faded_16p.pdf", ["--despeckle"]),
    ("ocr1", "synth_single_dense.pdf", ["--ocr", "--direction", "ltr"]),
    ("ocr16", "synth_spread_16p.pdf", ["--ocr", "--direction", "ltr"]),
    ("ocr32", "synth_large_32p.pdf", ["--ocr", "--direction", "ltr"]),
    ("sr1", "synth_single_dense.pdf", ["--super-res"]),
]


def loadavg_1m() -> float:
    out = subprocess.run(["sysctl", "-n", "vm.loadavg"], capture_output=True,
                         text=True, check=True).stdout
    return float(out.split()[1])


def wait_quiet(gate: float, max_wait_s: float) -> float:
    deadline = time.monotonic() + max_wait_s
    while True:
        load = loadavg_1m()
        if load < gate or time.monotonic() > deadline:
            return load
        time.sleep(20)


def run_timed(binary: Path, workload: tuple[str, str, list[str]],
              dataset: Path, tmpdir: Path, index: int) -> tuple[float, int, float]:
    name, sample, extra = workload
    cmd = [str(binary), "-q", *extra, "-o", str(tmpdir / f"out-{index}.pdf"),
           "--", str(dataset / sample)]
    start = time.perf_counter()
    with tempfile.TemporaryFile() as err_file:
        proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=err_file)
        _, status, usage = os_wait4(proc)
        elapsed = time.perf_counter() - start
        code = os_waitstatus(proc, status)
        err_file.seek(0)
        stderr = err_file.read().decode("utf-8", errors="replace")
    (tmpdir / f"out-{index}.pdf").unlink(missing_ok=True)
    if code != 0:
        raise RuntimeError(f"{name} failed ({code}) with {binary.name}:\n{stderr}")
    load = loadavg_1m()
    rss = usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
    return elapsed, rss, load


def os_wait4(proc: subprocess.Popen):
    import os

    return os.wait4(proc.pid, 0)


def os_waitstatus(proc: subprocess.Popen, status: int) -> int:
    import os

    return os.waitstatus_to_exitcode(status)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--baseline", type=Path, required=True)
    ap.add_argument("--candidate", type=Path, required=True)
    ap.add_argument("--dataset", type=Path, default=DATASET_DIR)
    ap.add_argument("--out", type=Path, default=None)
    ap.add_argument("--rounds", type=int, default=5)
    ap.add_argument("--workloads", type=str, default=None,
                    help="comma-separated subset of workload names")
    ap.add_argument("--gate", action="store_true", default=True)
    ap.add_argument("--no-gate", dest="gate", action="store_false")
    ap.add_argument("--gate-load", type=float, default=5.0)
    args = ap.parse_args()

    selected = WORKLOADS
    if args.workloads:
        names = set(args.workloads.split(","))
        selected = [w for w in WORKLOADS if w[0] in names]

    labels = ["baseline", "candidate"]
    binaries = {"baseline": args.baseline, "candidate": args.candidate}
    versions = {}
    for label, path in binaries.items():
        out = subprocess.run([str(path), "--version"], capture_output=True,
                             text=True, check=True)
        versions[label] = out.stdout.strip()

    results: dict[str, dict] = {
        w[0]: {label: {"times": [], "rss": [], "load": []} for label in labels}
        for w in selected
    }

    with tempfile.TemporaryDirectory() as tmp:
        tmpdir = Path(tmp)
        total_rounds = args.rounds + 1  # round 0 = warm-up, discarded
        for r in range(total_rounds):
            if args.gate:
                load = wait_quiet(args.gate_load, max_wait_s=600)
                if load >= args.gate_load:
                    print(f"WARNING: starting round {r} with load {load:.2f} "
                          f"(gate {args.gate_load})", file=sys.stderr)
            for workload in selected:
                order = (["baseline", "candidate"] if (r % 2 == 0)
                         else ["candidate", "baseline"])
                for label in order:
                    t, rss, load = run_timed(binaries[label], workload,
                                             args.dataset, tmpdir, r)
                    slot = results[workload[0]][label]
                    slot["load"].append(round(load, 2))
                    if r == 0:
                        continue  # warm-up
                    slot["times"].append(t)
                    slot["rss"].append(rss)
            print(f"round {r}/{total_rounds - 1} done", file=sys.stderr)

    summary = {}
    for name, per in results.items():
        summary[name] = {}
        for label in labels:
            times = per[label]["times"]
            summary[name][label] = {
                "median_s": round(statistics.median(times), 4),
                "min_s": round(min(times), 4),
                "max_s": round(max(times), 4),
                "median_rss_mib": round(statistics.median(per[label]["rss"])
                                        / (1024 * 1024), 1),
                "max_load": max(per[label]["load"]),
                "times": [round(t, 4) for t in times],
            }
        b = summary[name]["baseline"]["median_s"]
        c = summary[name]["candidate"]["median_s"]
        summary[name]["speedup"] = round(b / c, 3) if c else None
        summary[name]["delta_rss_mib"] = round(
            summary[name]["candidate"]["median_rss_mib"]
            - summary[name]["baseline"]["median_rss_mib"], 1)

    report = {
        "rounds": args.rounds,
        "warmup_discarded": True,
        "baseline": {"path": str(args.baseline), "version": versions["baseline"]},
        "candidate": {"path": str(args.candidate), "version": versions["candidate"]},
        "dataset": str(args.dataset),
        "gate_load": args.gate_load if args.gate else None,
        "results": summary,
    }
    text = json.dumps(report, ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(text + "\n", encoding="utf-8")

    print("| workload | baseline (s) | candidate (s) | speedup | RSS base→cand (MiB) | ΔRSS | max load |")
    print("|---|---:|---:|---:|---|---:|---:|")
    for name, s in summary.items():
        print(f"| {name} | {s['baseline']['median_s']:.3f} | "
              f"{s['candidate']['median_s']:.3f} | {s['speedup']}x | "
              f"{s['baseline']['median_rss_mib']} → {s['candidate']['median_rss_mib']} | "
              f"{s['delta_rss_mib']:+.1f} | "
              f"{max(s['baseline']['max_load'], s['candidate']['max_load'])} |")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
