#!/usr/bin/env python3
"""Guard tests for least-privilege GITHUB_TOKEN permissions in ci.yml.

Stdlib only (no PyYAML dependency): parses the small subset of YAML needed
to inspect workflow-root and job-level `permissions:` blocks.
"""

import re
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
CI_YML = REPO_ROOT / ".github" / "workflows" / "ci.yml"
EXPECTED_JOBS = {
    "check-core-linux",
    "check-workspace-macos",
    "check-workspace-windows",
}


def strip_comment(line: str) -> str:
    return re.sub(r"(^|\s)#.*$", "", line).rstrip()


def read_permissions_block(lines: list[str], start: int, base_indent: int):
    """Parse a `permissions:` line at `start` and its indented children.

    Returns (value, next_index). value is a str for scalar forms
    (`write-all`, `read-all`, `{}`) or a dict for mapping forms.
    """
    first = strip_comment(lines[start]).strip()
    remainder = first[len("permissions:") :].strip()
    if remainder:
        return remainder, start + 1

    perms: dict[str, str] = {}
    i = start + 1
    while i < len(lines):
        line = strip_comment(lines[i])
        if not line.strip():
            i += 1
            continue
        indent = len(line) - len(line.lstrip(" "))
        if indent <= base_indent:
            break
        key, sep, value = line.strip().partition(":")
        if sep:
            perms[key.strip()] = value.strip()
        i += 1
    return perms, i


def parse_workflow_permissions(text: str):
    lines = text.splitlines()
    root = None
    jobs: dict[str, object] = {}
    in_jobs = False
    current_job = None
    i = 0
    while i < len(lines):
        line = strip_comment(lines[i])
        if not line.strip():
            i += 1
            continue
        indent = len(line) - len(line.lstrip(" "))
        stripped = line.strip()
        if indent == 0:
            current_job = None
            if stripped.startswith("permissions:"):
                root, i = read_permissions_block(lines, i, 0)
                continue
            in_jobs = stripped == "jobs:"
            i += 1
            continue
        if in_jobs and indent == 2 and stripped.endswith(":"):
            current_job = stripped[:-1].strip()
            jobs[current_job] = None
            i += 1
            continue
        if (
            in_jobs
            and current_job is not None
            and indent == 4
            and stripped.startswith("permissions:")
        ):
            perms, i = read_permissions_block(lines, i, 4)
            jobs[current_job] = perms
            continue
        i += 1
    return root, jobs


class WorkflowPermissionsTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.text = CI_YML.read_text(encoding="utf-8")
        cls.root, cls.jobs = parse_workflow_permissions(cls.text)

    def test_expected_jobs_parsed(self):
        self.assertEqual(set(self.jobs), EXPECTED_JOBS)

    def test_permissions_declared_at_root_or_every_job(self):
        if self.root is not None:
            return
        missing = [name for name, perms in self.jobs.items() if perms is None]
        self.assertEqual(
            missing,
            [],
            "ci.yml must declare permissions at workflow root or on every job",
        )

    def test_effective_permissions_are_least_privilege(self):
        for name, job_perms in self.jobs.items():
            effective = job_perms if job_perms is not None else self.root
            with self.subTest(job=name):
                self.assertIsInstance(
                    effective,
                    dict,
                    f"job {name} has no mapping permissions block",
                )
                self.assertEqual(
                    effective.get("contents"),
                    "read",
                    f"job {name} must grant contents: read",
                )
                for scope, value in effective.items():
                    self.assertNotEqual(
                        value,
                        "write",
                        f"job {name} grants write on {scope}",
                    )

    def test_no_blanket_write_permissions(self):
        blocks = [("root", self.root)] + list(self.jobs.items())
        for name, perms in blocks:
            with self.subTest(block=name):
                self.assertNotEqual(
                    perms,
                    "write-all",
                    f"{name} must not use blanket write-all permissions",
                )
                if isinstance(perms, dict):
                    for scope, value in perms.items():
                        self.assertNotEqual(
                            value,
                            "write",
                            f"{name} grants write on {scope}",
                        )
                        self.assertNotEqual(
                            value,
                            "write-all",
                            f"{name} grants write-all on {scope}",
                        )


if __name__ == "__main__":
    unittest.main()
