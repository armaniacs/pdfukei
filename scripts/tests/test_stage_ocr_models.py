#!/usr/bin/env python3
"""Tests for scripts/stage-ocr-models.py (bundled orono-tiny staging).

Serves fixture files from a local HTTP server so the real download and
SHA-256 verification path runs without network access.
"""

import hashlib
import http.server
import json
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT = REPO_ROOT / "scripts" / "stage-ocr-models.py"
REAL_MANIFEST = REPO_ROOT / "scripts" / "ocr-models-orono-tiny.json"

FILES = {
    "koume_int8_light.onnx": b"detector",
    "kibinago_v_int8.onnx": b"vertical",
    "kibinago_h_int8.onnx": b"horizontal",
    "vocab.json": b"{}",
}


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


class StageOcrModelsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = Path(self.tmp.name)
        self.serve_dir = root / "serve"
        self.serve_dir.mkdir()
        for name, data in FILES.items():
            (self.serve_dir / name).write_bytes(data)
        handler = lambda *a, **k: QuietHandler(*a, directory=str(self.serve_dir), **k)  # noqa: E731
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.dest = root / "dest"
        self.manifest = root / "manifest.json"

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.tmp.cleanup()

    def write_manifest(self, digests=None):
        digests = digests or {n: hashlib.sha256(d).hexdigest() for n, d in FILES.items()}
        spec = {
            "base_url": f"http://127.0.0.1:{self.server.server_address[1]}",
            "target_subdir": "orono-tiny",
            "assets": [{"file_name": n, "sha256_hex": digests[n]} for n in FILES],
        }
        self.manifest.write_text(json.dumps(spec), encoding="utf-8")

    def run_script(self):
        return subprocess.run(
            [sys.executable, "-I", str(SCRIPT), str(self.dest), "--manifest", str(self.manifest),
             "--retries", "1"],
            capture_output=True,
            text=True,
        )

    def test_stages_all_files_under_target_subdir(self):
        self.write_manifest()
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        for name, data in FILES.items():
            staged = self.dest / "ocr-models" / "orono-tiny" / name
            self.assertEqual(staged.read_bytes(), data)

    def test_rerun_skips_files_that_already_verify(self):
        self.write_manifest()
        self.assertEqual(self.run_script().returncode, 0)
        second = self.run_script()
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertIn("skip (verified)", second.stdout)
        self.assertIn("0 downloaded", second.stdout)

    def test_digest_mismatch_fails_and_leaves_no_file(self):
        digests = {n: hashlib.sha256(d).hexdigest() for n, d in FILES.items()}
        digests["vocab.json"] = "0" * 64
        self.write_manifest(digests)
        result = self.run_script()
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.dest / "ocr-models" / "orono-tiny" / "vocab.json").exists())

    def test_default_manifest_is_the_orono_tiny_manifest(self):
        spec = json.loads(REAL_MANIFEST.read_text(encoding="utf-8"))
        self.assertEqual(spec["target_subdir"], "orono-tiny")
        self.assertEqual(len(spec["assets"]), 4)
        source = SCRIPT.read_text(encoding="utf-8")
        self.assertIn("ocr-models-orono-tiny.json", source)

    def test_custom_root_subdir_stages_restoration_model(self):
        payload = b"restoration-onnx"
        name = "doc-restoration-2x-textfirst-t128-v0.1.0.onnx"
        (self.serve_dir / name).write_bytes(payload)
        spec = {
            "base_url": f"http://127.0.0.1:{self.server.server_address[1]}",
            "root_subdir": "restoration-models",
            "target_subdir": "doc-restoration",
            "assets": [
                {"file_name": name, "sha256_hex": hashlib.sha256(payload).hexdigest()}
            ],
        }
        self.manifest.write_text(json.dumps(spec), encoding="utf-8")
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        staged = self.dest / "restoration-models" / "doc-restoration" / name
        self.assertEqual(staged.read_bytes(), payload)

    def test_restoration_manifest_schema(self):
        path = REPO_ROOT / "scripts" / "restoration-models-doc-restoration.json"
        spec = json.loads(path.read_text(encoding="utf-8"))
        self.assertEqual(spec["root_subdir"], "restoration-models")
        self.assertEqual(spec["target_subdir"], "doc-restoration")
        self.assertEqual(len(spec["assets"]), 1)
        self.assertEqual(
            spec["assets"][0]["file_name"],
            "doc-restoration-2x-textfirst-t128-v0.1.0.onnx",
        )
        self.assertEqual(len(spec["assets"][0]["sha256_hex"]), 64)


if __name__ == "__main__":
    unittest.main()
