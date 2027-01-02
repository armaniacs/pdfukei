"""Regression tests for the perf scripts' default dataset location."""

from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
TOOLS_PERF = REPO_ROOT / "tools" / "perf"


def load_script(name: str):
    spec = importlib.util.spec_from_file_location(f"pdfukei_perf_{name}", TOOLS_PERF / f"{name}.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class DatasetPathTest(unittest.TestCase):
    def test_default_dataset_dir_is_repo_root_perf_dataset(self):
        expected = REPO_ROOT / "perf-dataset"
        for name in ("bench", "parity"):
            with self.subTest(script=name):
                module = load_script(name)
                self.assertEqual(module.DATASET_DIR, expected)


if __name__ == "__main__":
    unittest.main()
