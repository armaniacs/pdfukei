#!/usr/bin/env python3
"""Unit/integration tests for scripts/render-package-manifests.py.

Outside-in contract for multi-arch CLI distribution (Linux x86_64/aarch64,
Intel Mac x86_64):
- every required release asset must have a SHA-256 entry (fail closed),
- the Homebrew Formula must expose on_macos/on_linux blocks whose
  URL<->sha256 pairs match SHA256SUMS.txt exactly (no swaps),
- Scoop manifests and the GUI Cask stay Windows/macOS-arm64-only.
"""

import importlib.util
import json
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT = REPO_ROOT / "scripts" / "render-package-manifests.py"
RELEASE_YML = REPO_ROOT / ".github" / "workflows" / "release.yml"

DIGESTS = {
    "macos-arm64": "a" * 64,
    "macos-x86_64": "b" * 64,
    "linux-x86_64": "c" * 64,
    "linux-aarch64": "d" * 64,
    "macos-gui": "e" * 64,
    "windows-cli": "f" * 64,
    "windows-gui": "0" * 64,
}

FULL_FILENAMES = {
    "macos-arm64": "pdfukei-cli-macos-arm64.tar.gz",
    "macos-x86_64": "pdfukei-cli-macos-x86_64.tar.gz",
    "linux-x86_64": "pdfukei-cli-linux-x86_64.tar.gz",
    "linux-aarch64": "pdfukei-cli-linux-aarch64.tar.gz",
    "macos-gui": "pdfukei-gui-macos-arm64.app.zip",
    "windows-cli": "pdfukei-cli-windows-x86_64.zip",
    "windows-gui": "pdfukei-gui-windows-x86_64.zip",
}


def load_module():
    spec = importlib.util.spec_from_file_location("render_package_manifests", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def write_checksums(tmpdir: Path, omit: set[str] | None = None) -> Path:
    omit = omit or set()
    lines = [
        f"{digest}  {FULL_FILENAMES[key]}"
        for key, digest in DIGESTS.items()
        if key not in omit
    ]
    path = tmpdir / "SHA256SUMS.txt"
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return path


def run_script(tmpdir: Path, *extra: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT), *extra],
        capture_output=True,
        text=True,
        cwd=tmpdir,
    )


class TestRequiredAssets(unittest.TestCase):
    def test_missing_new_asset_fails_with_asset_name(self):
        for key in ("macos-x86_64", "linux-x86_64", "linux-aarch64"):
            with self.subTest(asset=key), tempfile.TemporaryDirectory() as td:
                tmpdir = Path(td)
                sums = write_checksums(tmpdir, omit={key})
                out = tmpdir / "tap"
                proc = run_script(
                    tmpdir,
                    "--version", "v0.9.3",
                    "--checksums", str(sums),
                    "--homebrew-dir", str(out),
                )
                self.assertNotEqual(proc.returncode, 0, f"{key} must fail closed")
                self.assertIn(FULL_FILENAMES[key], proc.stderr)
                self.assertFalse(
                    (out / "Formula" / "pdfukei.rb").exists(),
                    "no partial Formula may be written",
                )

    def test_missing_legacy_asset_still_fails(self):
        with tempfile.TemporaryDirectory() as td:
            tmpdir = Path(td)
            sums = write_checksums(tmpdir, omit={"macos-arm64"})
            out = tmpdir / "tap"
            proc = run_script(
                tmpdir,
                "--version", "0.9.3",
                "--checksums", str(sums),
                "--scoop-dir", str(tmpdir / "bucket"),
                "--homebrew-dir", str(out),
            )
            self.assertNotEqual(proc.returncode, 0)
            self.assertIn("pdfukei-cli-macos-arm64.tar.gz", proc.stderr)

    def test_neither_output_dir_is_usage_error(self):
        with tempfile.TemporaryDirectory() as td:
            tmpdir = Path(td)
            sums = write_checksums(tmpdir)
            proc = run_script(
                tmpdir, "--version", "0.9.3", "--checksums", str(sums),
            )
            self.assertEqual(proc.returncode, 2)


class TestMultiArchFormula(unittest.TestCase):
    @staticmethod
    def extract_pairs(formula: str) -> dict[str, str]:
        pairs = {}
        for url_m, sha_m in zip(
            re.finditer(r'url "([^"]+)"', formula),
            re.finditer(r'sha256 "([0-9a-f]{64})"', formula),
        ):
            pairs[url_m.group(1).rsplit("/", 1)[-1]] = sha_m.group(1)
        return pairs

    def test_full_matrix_renders_unswapped_pairs(self):
        with tempfile.TemporaryDirectory() as td:
            tmpdir = Path(td)
            sums = write_checksums(tmpdir)
            out = tmpdir / "tap"
            proc = run_script(
                tmpdir,
                "--version", "v0.9.3",
                "--checksums", str(sums),
                "--homebrew-dir", str(out),
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            formula = (out / "Formula" / "pdfukei.rb").read_text(encoding="utf-8")

            for block in ("on_macos do", "on_linux do"):
                self.assertIn(block, formula)
            for arch in ("on_arm do", "on_intel do"):
                self.assertGreaterEqual(formula.count(arch), 2)

            pairs = self.extract_pairs(formula)
            for key in ("macos-arm64", "macos-x86_64", "linux-x86_64", "linux-aarch64"):
                self.assertEqual(
                    pairs.get(FULL_FILENAMES[key]), DIGESTS[key],
                    f"URL/sha256 pair swapped or missing for {key}",
                )
            self.assertNotIn("depends_on arch", formula)
            self.assertNotIn("depends_on :macos", formula)
            self.assertIn('version "0.9.3"', formula)

    def test_cask_stays_macos_arm64_only(self):
        with tempfile.TemporaryDirectory() as td:
            tmpdir = Path(td)
            sums = write_checksums(tmpdir)
            out = tmpdir / "tap"
            proc = run_script(
                tmpdir,
                "--version", "0.9.3",
                "--checksums", str(sums),
                "--homebrew-dir", str(out),
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            cask = (out / "Casks" / "pdfukei.rb").read_text(encoding="utf-8")
            self.assertIn(FULL_FILENAMES["macos-gui"], cask)
            self.assertNotIn("linux", cask)
            self.assertNotIn("on_intel", cask)

    def test_scoop_manifests_unchanged(self):
        mod = load_module()
        with tempfile.TemporaryDirectory() as td:
            tmpdir = Path(td)
            sums = write_checksums(tmpdir)
            bucket = tmpdir / "bucket"
            mod.write_scoop_manifests(bucket, "0.9.3", mod.parse_checksums(sums))
            cli = json.loads((bucket / "pdfukei.json").read_text(encoding="utf-8"))
            self.assertEqual(
                cli["architecture"]["64bit"]["url"],
                "https://github.com/armaniacs/pdfukei/releases/download/v0.9.3/pdfukei-cli-windows-x86_64.zip",
            )
            self.assertEqual(cli["architecture"]["64bit"]["hash"], DIGESTS["windows-cli"])


class TestReleaseWorkflowWiring(unittest.TestCase):
    def test_linux_and_intel_jobs_wired(self):
        import yaml

        workflow = yaml.safe_load(RELEASE_YML.read_text(encoding="utf-8"))
        jobs = workflow["jobs"]
        self.assertIn("build-linux", jobs)

        linux = jobs["build-linux"]
        matrix = linux["strategy"]["matrix"]["include"]
        targets = {entry["target"] for entry in matrix}
        self.assertIn("x86_64-unknown-linux-gnu", targets)
        self.assertIn("aarch64-unknown-linux-gnu", targets)
        archives = {entry["archive"] for entry in matrix}
        self.assertIn("pdfukei-cli-linux-x86_64.tar.gz", archives)
        self.assertIn("pdfukei-cli-linux-aarch64.tar.gz", archives)

        macos_steps = " ".join(
            str(step.get("run", "")) for step in jobs["build-macos"]["steps"]
        )
        self.assertIn("x86_64-apple-darwin", macos_steps)
        self.assertIn("pdfukei-cli-macos-x86_64.tar.gz", macos_steps)

        publish_needs = jobs["publish-release"]["needs"]
        self.assertIn("build-linux", publish_needs)
        self.assertIn("build-macos", publish_needs)
        self.assertIn("build-windows", publish_needs)


if __name__ == "__main__":
    unittest.main(verbosity=2)
