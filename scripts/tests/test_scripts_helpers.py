#!/usr/bin/env python3
"""Unit tests for shared script helpers and preserved CLI contracts."""

import hashlib
import importlib.util
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
HASH_HELPER = SCRIPTS_DIR / "_hash.py"
CARGO_VERSION_HELPER = SCRIPTS_DIR / "_cargo-version.sh"
STAGE_SCRIPT = SCRIPTS_DIR / "stage-ocr-models.py"
BENCHMARK_SCRIPT = SCRIPTS_DIR / "benchmark-ocr-release.py"
SCREENSHOT_SCRIPT = SCRIPTS_DIR / "capture-doc-screenshots.mjs"

EXPECTED_USAGE = "usage: stage-ocr-models.py <dest-dir> [--manifest PATH] [--retries N]\n"


def load_module(path: Path, name: str):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class SharedSha256Test(unittest.TestCase):
    def setUp(self):
        self.helper = load_module(HASH_HELPER, "scripts_hash_helper")
        self.stage = load_module(STAGE_SCRIPT, "stage_ocr_models_for_hash_test")
        self.benchmark = load_module(BENCHMARK_SCRIPT, "benchmark_ocr_release_for_hash_test")

    def test_known_vectors(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            empty = root / "empty.bin"
            empty.write_bytes(b"")
            self.assertEqual(
                self.helper.sha256_file(empty),
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            )
            abc = root / "abc.bin"
            abc.write_bytes(b"abc")
            self.assertEqual(
                self.helper.sha256_file(abc),
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            )

    def test_multi_chunk_file_over_one_mib(self):
        data = bytes(range(256)) * (4096 + 49)  # 1 MiB + 12,544 bytes
        self.assertGreater(len(data), 1024 * 1024)
        expected = hashlib.sha256(data).hexdigest()
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "large.bin"
            path.write_bytes(data)
            self.assertEqual(self.helper.sha256_file(path), expected)
            self.assertEqual(self.helper.sha256_file(str(path)), expected)
            self.assertEqual(self.stage.sha256_file(path), expected)
            self.assertEqual(self.stage.sha256_file(str(path)), expected)
            self.assertEqual(self.benchmark.sha256_file(path), expected)

    def test_both_scripts_use_shared_helper(self):
        self.assertEqual(self.stage.sha256_file.__module__, "_hash")
        self.assertEqual(self.benchmark.sha256_file.__module__, "_hash")


class StageOcrModelsCliTest(unittest.TestCase):
    def setUp(self):
        self.mod = load_module(STAGE_SCRIPT, "stage_ocr_models_cli_test")

    def test_parser_defaults(self):
        args = self.mod.build_parser().parse_args(["dest-dir"])
        self.assertEqual(args.dest, "dest-dir")
        self.assertIsNone(args.manifest)
        self.assertEqual(args.retries, 3)

    def test_parser_accepts_manifest_and_retries(self):
        args = self.mod.build_parser().parse_args(
            ["dest-dir", "--manifest", "custom.json", "--retries", "7"]
        )
        self.assertEqual(args.dest, "dest-dir")
        self.assertEqual(args.manifest, "custom.json")
        self.assertEqual(args.retries, 7)

    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, "-I", str(STAGE_SCRIPT), *args],
            capture_output=True,
            text=True,
        )

    def test_no_arguments_prints_usage_and_exits_2(self):
        result = self.run_cli()
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, EXPECTED_USAGE)

    def test_help_prints_usage_and_exits_0(self):
        for flag in ("-h", "--help"):
            with self.subTest(flag=flag):
                result = self.run_cli(flag)
                self.assertEqual(result.returncode, 0)
                self.assertEqual(result.stdout, EXPECTED_USAGE)

    def test_unknown_argument_exits_2_with_message(self):
        result = self.run_cli("dest-dir", "--bogus")
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stderr, "unknown argument: --bogus\n")

    def test_unknown_argument_after_known_options_exits_2(self):
        result = self.run_cli("dest-dir", "--retries", "1", "extra")
        self.assertEqual(result.returncode, 2)
        self.assertIn("unknown argument: extra", result.stderr)


class CargoVersionHelperTest(unittest.TestCase):
    def run_helper(self, manifest_text: str) -> str:
        with tempfile.TemporaryDirectory() as tmp:
            manifest = Path(tmp) / "Cargo.toml"
            manifest.write_text(manifest_text, encoding="utf-8")
            result = subprocess.run(
                [
                    "bash",
                    "-euo",
                    "pipefail",
                    "-c",
                    'source "$1"; cargo_package_version "$2"',
                    "bash",
                    str(CARGO_VERSION_HELPER),
                    str(manifest),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            return result.stdout.strip()

    def test_ignores_version_outside_package_section(self):
        manifest = """\
[workspace]
version = "9.9.9"

[package]
name = "pdfukei"
version = "1.2.3"

[dependencies]
version = "4.5.6"
"""
        self.assertEqual(self.run_helper(manifest), "1.2.3")

    def test_returns_empty_when_package_version_missing(self):
        manifest = """\
[package]
name = "pdfukei"
"""
        self.assertEqual(self.run_helper(manifest), "")

    def test_repository_cargo_toml_version_is_extracted(self):
        actual = self.run_helper((REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertRegex(actual, r"^\d+\.\d+\.\d+")

    def test_both_shell_scripts_source_shared_helper(self):
        for name in ("build-macos-app.sh", "e2e-gui.sh"):
            source = (SCRIPTS_DIR / name).read_text(encoding="utf-8")
            self.assertIn("source \"$ROOT_DIR/scripts/_cargo-version.sh\"", source)
            self.assertIn("cargo_package_version \"$ROOT_DIR/Cargo.toml\"", source)
            self.assertNotIn("in_pkg", source)


@unittest.skipUnless(shutil.which("node"), "node is required for screenshot helper tests")
class ScreenshotCanvasHelpersTest(unittest.TestCase):
    def run_node(self, script: str):
        return subprocess.run(
            ["node", "--input-type=module", "-e", script],
            capture_output=True,
            text=True,
        )

    def test_script_passes_node_syntax_check(self):
        result = subprocess.run(
            ["node", "--check", str(SCREENSHOT_SCRIPT)],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_synthetic_canvas_dimensions_gradients_and_page_numbers(self):
        script = """
import vm from "node:vm";

const { buildTauriStubScript } = await import(__SCREENSHOT_URL__);
const draws = [];
function serializeFill(value) {
  if (value && typeof value === "object" && value.type) return value;
  return value;
}
function makeCanvas() {
  const canvas = {
    width: 0,
    height: 0,
    ops: [],
    getContext() {
      if (!this.ctx) this.ctx = makeCtx(this);
      return this.ctx;
    },
    toDataURL() {
      draws.push({ width: this.width, height: this.height, ops: this.ops });
      return "data:image/png;base64,dGVzdA==";
    },
  };
  return canvas;
}
function makeGradient(type, args) {
  return {
    type,
    args,
    stops: [],
    addColorStop(offset, color) {
      this.stops.push([offset, color]);
    },
  };
}
function makeCtx(canvas) {
  const ctx = {
    createLinearGradient(...args) { return makeGradient("linear", args); },
    createRadialGradient(...args) { return makeGradient("radial", args); },
    fillRect(x, y, w, h) {
      canvas.ops.push({ op: "fillRect", x, y, w, h, fillStyle: serializeFill(ctx.fillStyle) });
    },
    fillText(text, x, y) {
      canvas.ops.push({
        op: "fillText", text, x, y,
        font: ctx.font,
        fillStyle: serializeFill(ctx.fillStyle),
        textAlign: ctx.textAlign,
        textBaseline: ctx.textBaseline,
      });
    },
    strokeRect(x, y, w, h) { canvas.ops.push({ op: "strokeRect", x, y, w, h }); },
    save() {}, restore() {}, translate() {}, scale() {}, rotate() {},
    beginPath() {}, moveTo() {}, lineTo() {}, stroke() {}, drawImage() {},
  };
  return ctx;
}
const sandbox = {
  window: {},
  document: {
    createElement(tag) {
      if (tag !== "canvas") throw new Error("unexpected element: " + tag);
      return makeCanvas();
    },
  },
};
vm.runInNewContext(
  buildTauriStubScript({ version: "0.0.0", measurementMarkdown: "## OCR measurement\\n" }),
  sandbox
);
await sandbox.window.__TAURI__.core.invoke("render_page_preview", { path: "/synthetic/kokugo-2026.pdf" });
await sandbox.window.__TAURI__.core.invoke("render_page_preview", { path: "/synthetic/bunshu-hyoshi.pdf" });
await sandbox.window.__TAURI__.core.invoke("render_page_preview", { path: "/synthetic/kaito-yoshi.pdf" });
process.stdout.write(JSON.stringify(draws));
"""
        script = script.replace("__SCREENSHOT_URL__", json.dumps(SCREENSHOT_SCRIPT.as_uri()))
        result = self.run_node(script)
        self.assertEqual(result.returncode, 0, result.stderr)
        draws = json.loads(result.stdout)
        self.assertEqual(len(draws), 3)
        for draw in draws:
            self.assertEqual(draw["width"], 1600)
            self.assertEqual(draw["height"], 1128)
            white = draw["ops"][0]
            self.assertEqual(
                white,
                {"op": "fillRect", "x": 0, "y": 0, "w": 1600, "h": 1128, "fillStyle": "#ffffff"},
            )

        spread, cover, answer = draws
        spread_crease = next(
            op for op in spread["ops"]
            if op["op"] == "fillRect" and isinstance(op["fillStyle"], dict)
        )
        self.assertEqual(spread_crease["x"], 772)
        self.assertEqual(spread_crease["w"], 56)
        self.assertEqual(spread_crease["fillStyle"]["args"], [772, 0, 828, 0])
        self.assertEqual(
            spread_crease["fillStyle"]["stops"],
            [[0, "rgba(0,0,0,0)"], [0.5, "rgba(0,0,0,0.04)"], [1, "rgba(0,0,0,0)"]],
        )
        spread_pages = {
            op["text"]: op for op in spread["ops"]
            if op["op"] == "fillText" and op["text"].startswith("— ")
        }
        self.assertIn("— 1 —", spread_pages)
        self.assertIn("— 2 —", spread_pages)
        for label in ("— 1 —", "— 2 —"):
            page = spread_pages[label]
            self.assertEqual((page["x"], page["y"]), (400, 1068))
            self.assertTrue(page["font"].startswith("18px "))
            self.assertEqual(page["fillStyle"], "#52525b")
            self.assertEqual(page["textAlign"], "center")
            self.assertEqual(page["textBaseline"], "alphabetic")

        cover_crease = next(
            op for op in cover["ops"]
            if op["op"] == "fillRect" and isinstance(op["fillStyle"], dict)
        )
        self.assertEqual(cover_crease["x"], 775)
        self.assertEqual(cover_crease["w"], 50)
        self.assertEqual(cover_crease["fillStyle"]["args"], [775, 0, 825, 0])
        self.assertEqual(
            cover_crease["fillStyle"]["stops"],
            [[0, "rgba(0,0,0,0)"], [0.5, "rgba(0,0,0,0.035)"], [1, "rgba(0,0,0,0)"]],
        )
        self.assertIn(
            "— 1 —",
            [
                op["text"] for op in cover["ops"]
                if op["op"] == "fillText" and op["text"].startswith("— ")
            ],
        )

        self.assertFalse(
            any(
                op["op"] == "fillRect" and isinstance(op["fillStyle"], dict)
                for op in answer["ops"]
            )
        )
        self.assertIn(
            "国語 解答用紙",
            [op["text"] for op in answer["ops"] if op["op"] == "fillText"],
        )


class BuildMacosAppAndMakefileTest(unittest.TestCase):
    BUILD_APP_SCRIPT = SCRIPTS_DIR / "build-macos-app.sh"
    MAKEFILE = REPO_ROOT / "Makefile"

    def run_build_app(self, *args, env_extra=None):
        import os

        env = os.environ.copy()
        env["RUSTC_WRAPPER"] = ""
        if env_extra:
            env.update(env_extra)
        return subprocess.run(
            ["bash", str(self.BUILD_APP_SCRIPT), *args],
            capture_output=True,
            text=True,
            env=env,
        )

    def test_help_prints_usage_and_exits_0(self):
        for flag in ("-h", "--help"):
            with self.subTest(flag=flag):
                result = self.run_build_app(flag)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout, "usage: build-macos-app.sh [--skip-build]\n")

    def test_unknown_argument_exits_2_with_message(self):
        result = self.run_build_app("--bogus")
        self.assertEqual(result.returncode, 2)
        self.assertIn("unknown argument: --bogus", result.stderr)
        self.assertIn("usage: build-macos-app.sh [--skip-build]", result.stderr)

    def test_skip_build_fails_fast_when_release_binary_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            result = self.run_build_app(
                "--skip-build",
                env_extra={"CARGO_TARGET_DIR": tmp},
            )
            self.assertEqual(result.returncode, 1)
            self.assertIn("Error: release binary not found at", result.stderr)

    def test_makefile_uses_unified_workspace_builds_and_skip_build(self):
        makefile = self.MAKEFILE.read_text(encoding="utf-8")
        self.assertRegex(makefile, r"(?m)^build:[^\n]*\n\t\$\(CARGO\) build --workspace$")
        self.assertRegex(makefile, r"(?m)^release:[^\n]*\n\t\$\(CARGO\) build --release --workspace$")
        self.assertIn("install: release", makefile)
        self.assertIn("./scripts/build-macos-app.sh --skip-build", makefile)


if __name__ == "__main__":
    unittest.main()
