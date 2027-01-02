.DEFAULT_GOAL := help

CARGO ?= cargo
BIN_DIR ?= $(HOME)/.local/bin
APP_DIR ?= /Applications
APP_NAME := pdfukei.app

# Honor CARGO_TARGET_DIR / build.target-dir (lazily evaluated so check/test skip cargo metadata)
TARGET_DIR = $(if $(_TARGET_DIR),$(_TARGET_DIR),target)
_TARGET_DIR = $(shell $(CARGO) metadata --format-version 1 --no-deps 2>/dev/null | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null)

TEST_RUNNER ?= auto
RUN_NEXTEST_CHECK = $(CARGO) nextest --version >/dev/null 2>&1
ifeq ($(TEST_RUNNER),nextest)
  RUN_WORKSPACE_TESTS = $(CARGO) nextest run --workspace
  RUN_E2E_CLI = $(CARGO) nextest run -p pdfukei --test e2e
else ifeq ($(TEST_RUNNER),cargo-test)
  RUN_WORKSPACE_TESTS = $(CARGO) test --workspace
  RUN_E2E_CLI = $(CARGO) test -p pdfukei --test e2e
else
  RUN_WORKSPACE_TESTS = @if $(RUN_NEXTEST_CHECK); then $(CARGO) nextest run --workspace; else $(CARGO) test --workspace; fi
  RUN_E2E_CLI = @if $(RUN_NEXTEST_CHECK); then $(CARGO) nextest run -p pdfukei --test e2e; else $(CARGO) test -p pdfukei --test e2e; fi
endif

.PHONY: help build build-cli build-gui release release-cli release-gui \
	app run-gui icon fmt check test e2e e2e-cli e2e-app e2e-gui e2e-real-apple ci \
	install install-cli install-app uninstall clean

help: ## Show available make targets
	@printf "Usage: make <target> [BIN_DIR=~/.local/bin] [APP_DIR=/Applications]\n\n"
	@awk 'BEGIN {FS = ":.*## "} /^[a-zA-Z0-9_-]+:.*## / {printf "  \033[36m%-14s\033[0m %s\n", $$1, $$2}' $(MAKEFILE_LIST)

build: ## Debug build for CLI and GUI (unified workspace build)
	$(CARGO) build --workspace

build-cli: ## Debug build for CLI (pdfukei)
	$(CARGO) build -p pdfukei

build-gui: ## Debug build for macOS GUI (pdfukei-gui)
	$(CARGO) build -p pdfukei-gui

release: ## Release build for CLI and GUI (unified workspace build)
	$(CARGO) build --release --workspace

release-cli: ## Release build for CLI (pdfukei)
	$(CARGO) build --release -p pdfukei

release-gui: ## Release build for macOS GUI (pdfukei-gui)
	$(CARGO) build --release -p pdfukei-gui

app: ## Build macOS .app bundle (dist/pdfukei.app)
	./scripts/build-macos-app.sh

run-gui: ## Launch macOS GUI in dev mode
	$(CARGO) run -p pdfukei-gui

icon: ## Regenerate icon.png and icon.icns
	python3 ./scripts/generate-icon.py

fmt: ## Format all Rust source files
	$(CARGO) fmt --all

check: ## Run fmt check, clippy, JS, shell, Python and JSON checks (no duplicates)
	$(CARGO) fmt --all -- --check
	$(CARGO) clippy --workspace --all-targets -- -D warnings
	@for f in gui/dist/*.js; do node --check "$$f" || exit 1; done
	node --test gui/tests/*.test.mjs
	bash -n scripts/build-macos-app.sh scripts/e2e-gui.sh
	python3 -m py_compile scripts/render-package-manifests.py scripts/benchmark-ocr-release.py
	python3 -m unittest discover -s scripts/tests -p 'test_*.py'
	python3 -m unittest discover -s tools/perf/tests -p 'test_*.py'
	python3 -c 'import json; [json.load(open(p, encoding="utf-8")) for p in ("bucket/pdfukei.json", "bucket/pdfukei-gui.json")]'

test: ## Run all unit, integration, guard, E2E, and GUI backend tests once
	$(RUN_WORKSPACE_TESTS)

e2e: e2e-cli e2e-app ## Run CLI E2E harness and release macOS .app bundle verification

e2e-cli: ## Run CLI binary E2E harness alone
	$(RUN_E2E_CLI)

e2e-app: ## Build release macOS .app bundle and verify bundle integrity
	./scripts/e2e-gui.sh

e2e-gui: e2e-app ## Alias for e2e-app

e2e-real-apple: ## Run opt-in Apple Intelligence E2E tests (macOS 26+ with Apple Intelligence)
	PDFUKEI_TEST_REAL_APPLE=1 $(CARGO) test -p pdfukei --test e2e e2e_ai_metadata::e2e_explicit_apple_never_silently_falls_back
	PDFUKEI_TEST_REAL_APPLE=1 $(CARGO) test -p pdfukei --test e2e e2e_ai_metadata::e2e_real_apple_long_japanese_exam_succeeds_without_context_overflow
	PDFUKEI_TEST_REAL_APPLE=1 $(CARGO) test -p pdfukei --test e2e e2e_ai_provider::e2e_auto_never_touches_the_network

ci: check test ## Run fast, zero-duplication local CI gate (use `make e2e-app` for release .app bundling)

install: release ## Install CLI to BIN_DIR and .app to APP_DIR (unified build)
	mkdir -p "$(BIN_DIR)"
	install -m 755 $(TARGET_DIR)/release/pdfukei "$(BIN_DIR)/pdfukei"
	@echo "Installed CLI -> $(BIN_DIR)/pdfukei"
	./scripts/build-macos-app.sh --skip-build
	mkdir -p "$(APP_DIR)"
	rm -rf "$(APP_DIR)/$(APP_NAME)"
	ditto "dist/$(APP_NAME)" "$(APP_DIR)/$(APP_NAME)"
	@echo "Installed App -> $(APP_DIR)/$(APP_NAME)"

install-cli: release-cli ## Install release CLI binary to $(BIN_DIR)/pdfukei
	mkdir -p "$(BIN_DIR)"
	install -m 755 $(TARGET_DIR)/release/pdfukei "$(BIN_DIR)/pdfukei"
	@echo "Installed CLI -> $(BIN_DIR)/pdfukei"

install-app: app ## Install dist/pdfukei.app to $(APP_DIR)/pdfukei.app
	mkdir -p "$(APP_DIR)"
	rm -rf "$(APP_DIR)/$(APP_NAME)"
	ditto "dist/$(APP_NAME)" "$(APP_DIR)/$(APP_NAME)"
	@echo "Installed App -> $(APP_DIR)/$(APP_NAME)"

uninstall: ## Remove installed CLI binary and .app bundle
	rm -f "$(BIN_DIR)/pdfukei"
	rm -rf "$(APP_DIR)/$(APP_NAME)"
	@echo "Uninstalled pdfukei from $(BIN_DIR) and $(APP_DIR)"

clean: ## Clean Cargo target/, dist/, and local analysis caches
	$(CARGO) clean
	rm -rf dist .checking-team-tmp graphify-out
