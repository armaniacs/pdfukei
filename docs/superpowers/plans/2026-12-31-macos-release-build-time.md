# macOS Release Build Time Optimization Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Cut macOS release CI wall time (`40m50s` -> ~16-18 min), Windows release CI wall time (`19m30s` -> ~11-12 min), and local `make release` / `make install` clean build time (`683.2s` -> `433.2s`) without changing `[profile.release]`, inference performance, binary size, or release asset contracts.

**Architecture:** Eliminate 138 (macOS) / 147 (Windows) duplicated crate compilations via single-invocation unified workspace builds (`-p pdfukei -p pdfukei-gui` / `--workspace`), split `build-macos` in `.github/workflows/release.yml` into parallel `build-macos-arm64` and `build-macos-x86_64` jobs, add `--skip-build` to `scripts/build-macos-app.sh` so callers reuse the unified build output, and remove ineffective tag-scoped `Swatinem/rust-cache@v2` steps from `release.yml`.

**Tech Stack:** GitHub Actions YAML, Bash (`set -euo pipefail`), GNU Make, Python 3 `unittest`, Cargo workspace (`pdfukei` + `pdfukei-gui`).

---

## File Structure

- Modify: `scripts/tests/test_render_package_manifests.py` - verify macOS 2-job parallel split, unified CLI+GUI builds, `--skip-build` wiring, `publish-release` dependencies, and removal of `Swatinem/rust-cache` from `release.yml`.
- Modify: `scripts/tests/test_scripts_helpers.py` - verify `build-macos-app.sh` CLI flags (`--skip-build`, `-h`/`--help`, unknown arg exit 2, missing binary exit 1 without running `cargo build`) and `Makefile` unified build / `--skip-build` wiring.
- Modify: `scripts/build-macos-app.sh` - parse `--skip-build` / `-h` / `--help` and reject unknown flags before running any heavy steps.
- Modify: `.github/workflows/release.yml` - split `build-macos` into `build-macos-arm64` and `build-macos-x86_64`, unify CLI+GUI builds on macOS arm64 and Windows, update `publish-release.needs`, and remove `Swatinem/rust-cache@v2` from all jobs.
- Modify: `Makefile` - unify `build` and `release` with `--workspace`, and make `install` depend on `release` then call `./scripts/build-macos-app.sh --skip-build`.

### Task 1: Add Failing Tests for Release Workflow, `build-macos-app.sh`, and `Makefile` (RED)

**Files:**
- Modify: `scripts/tests/test_render_package_manifests.py:210-234`
- Modify: `scripts/tests/test_scripts_helpers.py:325-340`

- [ ] **Step 1: Update `TestReleaseWorkflowWiring` in `scripts/tests/test_render_package_manifests.py`**

Replace `TestReleaseWorkflowWiring` with:

```python
class TestReleaseWorkflowWiring(unittest.TestCase):
    def test_linux_and_intel_jobs_wired(self):
        workflow_text = RELEASE_YML.read_text(encoding="utf-8")

        linux_block = _extract_job_block(workflow_text, "build-linux")
        targets = set(re.findall(r"^\s+target:\s*(\S+)\s*$", linux_block, re.MULTILINE))
        self.assertIn("x86_64-unknown-linux-gnu", targets)
        self.assertIn("aarch64-unknown-linux-gnu", targets)
        archives = set(re.findall(r"^\s+archive:\s*(\S+)\s*$", linux_block, re.MULTILINE))
        self.assertIn("pdfukei-cli-linux-x86_64.tar.gz", archives)
        self.assertIn("pdfukei-cli-linux-aarch64.tar.gz", archives)

        self.assertIsNone(
            re.search(r"^  build-macos:\n", workflow_text, re.MULTILINE),
            "legacy single build-macos job should be replaced by parallel arm64/x86_64 jobs",
        )

        macos_arm64_block = _extract_job_block(workflow_text, "build-macos-arm64")
        self.assertIn("cargo build --release -p pdfukei -p pdfukei-gui", macos_arm64_block)
        self.assertIn("./scripts/build-macos-app.sh --skip-build", macos_arm64_block)
        self.assertIn("pdfukei-cli-macos-arm64.tar.gz", macos_arm64_block)
        self.assertIn("pdfukei-gui-macos-arm64.app.zip", macos_arm64_block)

        macos_x86_64_block = _extract_job_block(workflow_text, "build-macos-x86_64")
        self.assertIn("x86_64-apple-darwin", macos_x86_64_block)
        self.assertIn("pdfukei-cli-macos-x86_64.tar.gz", macos_x86_64_block)

        windows_block = _extract_job_block(workflow_text, "build-windows")
        self.assertIn("cargo build --release -p pdfukei -p pdfukei-gui", windows_block)
        self.assertNotRegex(windows_block, r"cargo build --release -p pdfukei\s*\n")
        self.assertNotRegex(windows_block, r"cargo build --release -p pdfukei-gui\s*\n")

        publish_block = _extract_job_block(workflow_text, "publish-release")
        publish_needs = _parse_needs(publish_block)
        for job in ("build-linux", "build-macos-arm64", "build-macos-x86_64", "build-windows"):
            self.assertIn(job, publish_needs)

        self.assertNotIn("Swatinem/rust-cache", workflow_text)
```

- [ ] **Step 2: Add `BuildMacosAppAndMakefileTest` to `scripts/tests/test_scripts_helpers.py`**

Add right before `if __name__ == "__main__":`:

```python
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
```

- [ ] **Step 3: Run tests to verify RED**

Run: `python3 -m unittest scripts/tests/test_render_package_manifests.py scripts/tests/test_scripts_helpers.py`
Expected: FAIL (legacy `build-macos` present, `Swatinem/rust-cache` present, `build-macos-app.sh` lacks `--skip-build`, `Makefile` lacks `--workspace`).

### Task 2: Add `--skip-build` and Argument Validation to `scripts/build-macos-app.sh`

**Files:**
- Modify: `scripts/build-macos-app.sh:1-35`

- [ ] **Step 1: Parse `--skip-build`, `-h`/`--help`, and reject unknown arguments**

Add right after `ROOT_DIR` resolution:

```bash
SKIP_BUILD=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    -h|--help)
      echo "usage: build-macos-app.sh [--skip-build]"
      exit 0
      ;;
    *)
      echo "unknown argument: $1" >&2
      echo "usage: build-macos-app.sh [--skip-build]" >&2
      exit 2
      ;;
  esac
done
```

Guard the `cargo build` invocation:

```bash
if [[ "$SKIP_BUILD" -eq 0 ]]; then
  echo "==> Building pdfukei-gui (release)..."
  cargo build --release -p pdfukei-gui --manifest-path "$ROOT_DIR/Cargo.toml"
else
  echo "==> Skipping cargo build (--skip-build); reusing existing release binary..."
fi
```

Keep `source "$ROOT_DIR/scripts/_cargo-version.sh"` and `cargo_package_version "$ROOT_DIR/Cargo.toml"` unchanged.

### Task 3: Update `.github/workflows/release.yml` and `Makefile`

**Files:**
- Modify: `.github/workflows/release.yml`
- Modify: `Makefile`

- [ ] **Step 1: Update `.github/workflows/release.yml`**

- Add header comments explaining why `Swatinem/rust-cache` is omitted on tag pushes and why CLI+GUI use unified `-p pdfukei -p pdfukei-gui` builds.
- Replace `build-macos` with `build-macos-arm64` and `build-macos-x86_64` (2-space indentation under `jobs:`).
- Unify `build-windows` into a single `cargo build --release -p pdfukei -p pdfukei-gui` step.
- Remove `Swatinem/rust-cache@v2` from `build-windows`, `build-linux`, and `publish-crates-io` (and omit from both macOS jobs).
- Update `publish-release.needs` to `[build-macos-arm64, build-macos-x86_64, build-windows, build-linux]`.

- [ ] **Step 2: Update `Makefile`**

```makefile
build: ## Debug build for CLI and GUI (unified workspace build)
	$(CARGO) build --workspace

release: ## Release build for CLI and GUI (unified workspace build)
	$(CARGO) build --release --workspace

install: release ## Install CLI to BIN_DIR and .app to APP_DIR (unified build)
	mkdir -p "$(BIN_DIR)"
	install -m 755 $(TARGET_DIR)/release/pdfukei "$(BIN_DIR)/pdfukei"
	@echo "Installed CLI -> $(BIN_DIR)/pdfukei"
	./scripts/build-macos-app.sh --skip-build
	mkdir -p "$(APP_DIR)"
	rm -rf "$(APP_DIR)/$(APP_NAME)"
	ditto "dist/$(APP_NAME)" "$(APP_DIR)/$(APP_NAME)"
	@echo "Installed App -> $(APP_DIR)/$(APP_NAME)"
```

Keep `build-cli`, `build-gui`, `release-cli`, `release-gui`, `install-cli`, `install-app` intact.

### Task 4: Verify GREEN, CI Gate, and Real Bundle Builds

- [ ] **Step 1: Run targeted Python tests, shell syntax, and YAML parse**

Run:
- `python3 -m unittest scripts/tests/test_render_package_manifests.py scripts/tests/test_scripts_helpers.py`
- `bash -n scripts/build-macos-app.sh scripts/e2e-gui.sh`
- `ruby -ryaml -e 'YAML.load_file(".github/workflows/release.yml"); puts "YAML OK"'`
Expected: all PASS / exit 0.

- [ ] **Step 2: Run full `make ci` checks (splitting loopback HTTP tests if sandbox blocks `127.0.0.1`)**

Expected: fmt, clippy `-D warnings`, JS syntax & tests, shell syntax, Python compile & tests, JSON check, and all Rust tests pass.

- [ ] **Step 3: Run real unified release build + `--skip-build` bundle + `make e2e-app`**

Run (`BypassSandbox: true`):
- `RUSTC_WRAPPER="" make release && ./scripts/build-macos-app.sh --skip-build`
- `RUSTC_WRAPPER="" make e2e-app`
Expected: unified build succeeds, `--skip-build` packages `dist/pdfukei.app` without rebuilding, and `make e2e-app` succeeds.

- [ ] **Step 4: Commit locally on `perf/macos-release-build-time` (do not push)**

Commit docs/PBI and CI/script/Makefile changes with Conventional Commits.
