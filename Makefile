.DEFAULT_GOAL := help

CARGO ?= cargo
BIN_DIR ?= $(HOME)/.local/bin
APP_DIR ?= /Applications
APP_NAME := pdfukei.app

# Honor CARGO_TARGET_DIR / build.target-dir (e.g. shared ~/.cache/cargo-target); fall back to ./target
TARGET_DIR := $(shell $(CARGO) metadata --format-version 1 --no-deps 2>/dev/null | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null)
TARGET_DIR := $(if $(TARGET_DIR),$(TARGET_DIR),target)

.PHONY: help build build-cli build-gui release release-cli release-gui \
	app run-gui icon fmt check test e2e e2e-cli e2e-gui e2e-real-apple ci \
	install install-cli install-app uninstall clean

help: ## Show available make targets
	@printf "Usage: make <target> [BIN_DIR=~/.local/bin] [APP_DIR=/Applications]\n\n"
	@awk 'BEGIN {FS = ":.*## "} /^[a-zA-Z0-9_-]+:.*## / {printf "  \033[36m%-14s\033[0m %s\n", $$1, $$2}' $(MAKEFILE_LIST)

build: build-cli build-gui ## Debug build for CLI and GUI

build-cli: ## Debug build for CLI (pdfukei)
	$(CARGO) build -p pdfukei

build-gui: ## Debug build for macOS GUI (pdfukei-gui)
	$(CARGO) build -p pdfukei-gui

release: release-cli release-gui ## Release build for CLI and GUI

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

check: ## Run fmt check, clippy, JS, shell, Python and JSON syntax checks
	$(CARGO) fmt --all -- --check
	$(CARGO) clippy --workspace --all-targets -- -D warnings
	node --check gui/dist/app.js
	node --check gui/dist/report.js
	node --check gui/dist/settings.js
	node --check gui/dist/clean_controls.js
	node --check gui/dist/ai_metadata.js
	node --check gui/dist/queue.js
	node --test gui/tests/report.test.mjs
	node --test gui/tests/settings.test.mjs
	node --test gui/tests/clean_controls.test.mjs
	node --test gui/tests/speculative.test.mjs
	node --test gui/tests/ai_metadata.test.mjs
	node --test gui/tests/queue.test.mjs
	node --test gui/tests/overwrite.test.mjs
	node --test gui/tests/beta.test.mjs
	node --test gui/tests/prune.test.mjs
	node --test gui/tests/redact_hidden.test.mjs
	node --test gui/tests/sidebar_ux.test.mjs
	bash -n scripts/build-macos-app.sh
	bash -n scripts/e2e-gui.sh
	python3 -m py_compile scripts/render-package-manifests.py
	python3 -m py_compile scripts/benchmark-ocr-release.py
	python3 scripts/tests/test_render_package_manifests.py
	python3 scripts/tests/test_stage_ocr_models.py
	python3 scripts/tests/test_benchmark_ocr_release.py
	python3 -m json.tool bucket/pdfukei.json >/dev/null
	python3 -m json.tool bucket/pdfukei-gui.json >/dev/null

test: ## Run unit and integration tests across the workspace
	$(CARGO) test --workspace

e2e: e2e-cli e2e-gui ## Run all E2E tests (CLI binary + GUI bundle)

e2e-cli: ## Run CLI binary E2E tests
	$(CARGO) test -p pdfukei --test e2e_cli

e2e-gui: ## Run GUI backend tests and verify macOS .app bundle
	./scripts/e2e-gui.sh

e2e-real-apple: ## Run opt-in Apple Intelligence E2E tests (macOS 26+ with Apple Intelligence)
	PDFUKEI_TEST_REAL_APPLE=1 $(CARGO) test -p pdfukei --test e2e_ai_metadata e2e_explicit_apple_never_silently_falls_back
	PDFUKEI_TEST_REAL_APPLE=1 $(CARGO) test -p pdfukei --test e2e_ai_provider e2e_auto_never_touches_the_network

ci: check test e2e ## Run full local CI pipeline

install: install-cli install-app ## Install CLI to BIN_DIR and .app to APP_DIR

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

clean: ## Clean Cargo target/ and dist/ artifacts
	$(CARGO) clean
	rm -rf dist
