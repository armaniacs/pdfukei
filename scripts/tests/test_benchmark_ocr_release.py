#!/usr/bin/env python3
"""Tests for scripts/benchmark-ocr-release.py."""

import importlib.util
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT = REPO_ROOT / "scripts" / "benchmark-ocr-release.py"


def load_module():
    spec = importlib.util.spec_from_file_location("benchmark_ocr_release", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class BenchmarkOcrReleaseTest(unittest.TestCase):
    def setUp(self):
        self.mod = load_module()

    def test_compute_cer_ignores_whitespace_and_counts_unicode_characters(self):
        self.assertEqual(self.mod.compute_cer("日本語\nテスト", "日本語 テスト"), 0.0)
        self.assertAlmostEqual(self.mod.compute_cer("日本語", "日本誤"), 1 / 3)
        self.assertIsNone(self.mod.compute_cer("  \n", "何か"))

    def test_ground_truth_supports_single_file_and_page_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            pdf = root / "sample.pdf"
            pdf.write_bytes(b"%PDF-1.4\n")
            (root / "sample.txt").write_text("一行目", encoding="utf-8")
            self.assertEqual(self.mod.load_ground_truth(root, pdf), "一行目")

            (root / "sample.txt").unlink()
            pages = root / "sample"
            pages.mkdir()
            (pages / "page_02.txt").write_text("二", encoding="utf-8")
            (pages / "page_01.txt").write_text("一", encoding="utf-8")
            self.assertEqual(self.mod.load_ground_truth(root, pdf), "一二")

    def test_render_markdown_includes_overhead_and_comparison(self):
        base = {
            "environment": {
                "generated_at": "2026-12-16T00:00:00+00:00",
                "git_commit": "abc123",
                "git_dirty": False,
                "platform": "Darwin",
                "machine": "arm64",
                "cpu": "Apple M1",
                "memory_gib": 16.0,
            },
            "repeat": 3,
            "ocr_args": [],
            "binaries": {
                "old": {"version": "pdfukei 0.9.5", "sha256": "a" * 64},
                "new": {"version": "pdfukei 0.9.6", "sha256": "b" * 64},
            },
            "samples": {"sample.pdf": {"sha256": "c" * 64}},
            "results": {
                "old": {
                    "sample.pdf": {
                        "split": {
                            "median_seconds": 0.2,
                            "min_seconds": 0.19,
                            "max_seconds": 0.21,
                            "peak_rss_mib_median": 100.0,
                        },
                        "ocr": {
                            "median_seconds": 4.2,
                            "min_seconds": 4.1,
                            "max_seconds": 4.3,
                            "peak_rss_mib_median": 800.0,
                            "ocr": {
                                "engine": "pp-ocrv6",
                                "model": "medium",
                                "model_source": "cache",
                                "input_pages": 1,
                                "output_pages": 1,
                                "lines": 40,
                                "mean_confidence": 0.95,
                                "cer": 0.05,
                            },
                        },
                    }
                },
                "new": {
                    "sample.pdf": {
                        "split": {
                            "median_seconds": 0.2,
                            "min_seconds": 0.19,
                            "max_seconds": 0.21,
                            "peak_rss_mib_median": 100.0,
                        },
                        "ocr": {
                            "median_seconds": 1.2,
                            "min_seconds": 1.1,
                            "max_seconds": 1.3,
                            "peak_rss_mib_median": 500.0,
                            "ocr": {
                                "engine": "orono-tiny",
                                "model": "tiny",
                                "model_source": "cache",
                                "input_pages": 1,
                                "output_pages": 1,
                                "lines": 38,
                                "mean_confidence": 0.99,
                                "cer": None,
                            },
                        },
                    }
                },
            },
        }
        markdown = self.mod.render_markdown(base)
        self.assertIn("| new | sample.pdf | ocr | 1.200 |", markdown)
        self.assertIn("| old | sample.pdf | ocr |", markdown)
        self.assertIn("| new | sample.pdf | orono-tiny / tiny |", markdown)
        self.assertIn("| 0.950 | 5.00 |", markdown)
        self.assertIn("| sample.pdf | ocr |", markdown)
        self.assertIn("3.50x", markdown)
        self.assertIn("old median / other median", markdown)


if __name__ == "__main__":
    unittest.main()
