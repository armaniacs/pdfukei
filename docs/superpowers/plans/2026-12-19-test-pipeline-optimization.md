# Test Pipeline Optimization Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Eliminate infinite mock-HTTP test hangs, consolidate 26 integration test binaries into 3 multi-module harnesses, optimize compute-heavy test dependencies without slowing workspace incremental rebuilds, remove PyYAML and duplicate checks from `make ci`, and speed up 3-OS GitHub Actions CI while preserving 100% test coverage.

**Architecture:** Four independent, composable improvements on branch `chore/optimize-test-pipeline` (branched from `main` `cb93a25`): (1) `.config/nextest.toml` + targeted `opt-level = 2` for 42 compute-heavy crates in `Cargo.toml`; (2) non-blocking, deadline- and timeout-bounded RAII `TestTcpServer` helpers (`src/net.rs` for unit tests, `tests/common/test_server.rs` for E2E) enforced by a recursive repo-wide `TcpListener::bind` guard; (3) consolidation of `tests/*.rs` into `tests/guards/`, `tests/integration/`, and `tests/e2e/` plus shared `tests/common/` with `OnceLock<Vec<u8>>` immutable fixture caching; (4) pure-stdlib `release.yml` wiring test, deduplicated `Makefile` (`make ci: check test`, `make e2e-app` separated), slimmed `scripts/e2e-gui.sh`, synced `AGENTS.md`, and `cargo-nextest` + JS/Python parity in `.github/workflows/ci.yml`.

**Tech Stack:** Rust (Cargo workspace, edition 2024, `cargo-nextest`), Node.js (`node --check`, `node --test`), Python 3 stdlib (`unittest`, `py_compile`, `json`), GNU Make, Bash, GitHub Actions.

**Reference Spec:** `docs/superpowers/specs/2026-12-19-test-pipeline-optimization-design.md`

---

## File Structure Map

- **Create:** `.config/nextest.toml` — `default` (20s warn / 60s kill) and `ci` (30s warn / 90s kill, `fail-fast = false`) profiles.
- **Create:** `tests/common/mod.rs` — declares shared `ocr_model` and `test_server` test modules (non-binary).
- **Create:** `tests/common/test_server.rs` — RAII non-blocking loopback `TestTcpServer` for `tests/e2e/`.
- **Create:** `tests/guards/main.rs` — single harness binary for 7 invariant/parity guard modules.
- **Create:** `tests/integration/main.rs` — single harness binary for 11 core integration test modules.
- **Create:** `tests/e2e/main.rs` — single harness binary for 7 CLI binary E2E test modules.
- **Move (`git mv`):**
  - `tests/common_ocr_model.rs` -> `tests/common/ocr_model.rs`
  - `tests/{architecture_guard,cli_help_parity,docs_site,model_manifest_parity,decision_display_parity,load_analyze_parity,output_policy_unification}.rs` -> `tests/guards/`
  - `tests/{integration_test,clean_layer1_attributes,clean_layer2,clean_mono_despeckle,clean_single_page_size,redact_hidden,redact_hidden_slice2,redact_hidden_slice3,pdf_text_embed,speculative,batch_input_validation}.rs` -> `tests/integration/`
  - `tests/{e2e_cli,e2e_ocr,e2e_ocr_engine,e2e_orono_tiny,e2e_transparent_text,e2e_ai_metadata,e2e_ai_provider}.rs` -> `tests/e2e/`
- **Modify:** `Cargo.toml` — package `exclude` (`.config/`, swap `tests/docs_site.rs` -> `tests/guards/`) and 42 targeted `[profile.dev.package.<name>] opt-level = 2` entries.
- **Modify:** `src/net.rs` — add `#[cfg(test)] pub(crate) mod test_server` (`TestTcpServer`) + drop-without-client test; migrate `https_request_without_valid_server_returns_error_without_panicking`.
- **Modify:** `src/ai/openai_compat.rs` — migrate `serve_canned` and `https_endpoint_connects_with_ring_provider_and_returns_error_instead_of_panicking` to `crate::net::test_server::TestTcpServer`; remove `TcpListener`.
- **Modify:** `src/ocr/model_store.rs` — migrate `serve_with_handler` to `crate::net::test_server::TestTcpServer`; remove `TcpListener` import and superseded 2-file `single_test_http_server_implementation_is_shared` test.
- **Modify:** `tests/guards/architecture_guard.rs` — add recursive `test_tcp_servers_use_only_shared_nonblocking_helpers` guard over `src/` and `tests/`.
- **Modify:** `tests/integration/redact_hidden.rs` — update 5 `include_bytes!("fixtures/...")` paths to `../fixtures/...`.
- **Modify:** `tests/integration/clean_layer2.rs` — switch to `crate::common::ocr_model`, change `huge_mediabox_page_render_is_capped_at_4200px` input to `100_000.0 x 10_000.0` asserting `width == 4200`.
- **Modify:** `tests/e2e/{e2e_ocr,e2e_orono_tiny,e2e_transparent_text,e2e_ai_metadata}.rs` — switch to `crate::common::ocr_model`.
- **Modify:** `tests/e2e/e2e_ai_provider.rs` — migrate `serve_canned` to `crate::common::test_server::TestTcpServer`; remove `TcpListener`.
- **Modify:** `scripts/tests/test_render_package_manifests.py` — replace `import yaml` with stdlib YAML block checks.
- **Modify:** `Makefile` — lazy `TARGET_DIR`, auto-detected `cargo-nextest` with `cargo test` fallback, batched JS/Python/JSON checks, `e2e-app` separation (+ `e2e-gui` alias), `ci: check test`, updated `e2e-real-apple` filter.
- **Modify:** `scripts/e2e-gui.sh` — remove duplicate JS and `pdfukei-gui` unit tests; focus strictly on `.app` bundle build and integrity verification.
- **Modify:** `AGENTS.md` — document `make ci` vs `make e2e-app` and new `tests/guards/` paths.
- **Modify:** `.github/workflows/ci.yml` — install & run `cargo nextest run --profile ci` on all 3 OSes, update `cargo package --list` exclusion regex, add JS & Python unit tests on macOS job.

---

### Task 1: Add `.config/nextest.toml` and targeted `Cargo.toml` dev optimization

**Files:**
- Create: `.config/nextest.toml`
- Modify: `Cargo.toml:16-61`

- [ ] **Step 1: Create `.config/nextest.toml`**

```toml
[profile.default]
slow-timeout = { period = "20s", terminate-after = 3 }
final-status-level = "slow"

[profile.ci]
fail-fast = false
retries = 0
slow-timeout = { period = "30s", terminate-after = 3 }
final-status-level = "slow"
```

- [ ] **Step 2: Update `Cargo.toml` excludes (add `.config/`) and add 42 compute-heavy `opt-level = 2` package overrides**

Keep `"tests/docs_site.rs"` until Task 3 moves it into `tests/guards/`, so this commit passes `cargo publish --dry-run` on its own.

```toml
exclude = [
  "docs/",
  "gui/",
  "dist/",
  "pbi/",
  "scripts/",
  "skills/",
  "bucket/",
  ".github/",
  ".config/",
  "Makefile",
  "CONTRIBUTING.md",
  "AGENTS.md",
  ".DS_Store",
  "tests/docs_site.rs",
]
```

Append below `[profile.dev]` in `Cargo.toml`:

```toml
# Optimize only compute-heavy PDF rendering, image codecs, OCR inference, and
# crypto crates in dev/test builds. Workspace crates stay at -O0 for fast
# incremental rebuilds, and GUI/build-macro crates stay at -O0 to avoid
# inflating cold builds and CI caches.
[profile.dev.package.dct-io]
opt-level = 2
[profile.dev.package.fax]
opt-level = 2
[profile.dev.package.fdeflate]
opt-level = 2
[profile.dev.package.flate2]
opt-level = 2
[profile.dev.package.hayro]
opt-level = 2
[profile.dev.package.hayro-ccitt]
opt-level = 2
[profile.dev.package.hayro-cmap]
opt-level = 2
[profile.dev.package.hayro-font]
opt-level = 2
[profile.dev.package.hayro-interpret]
opt-level = 2
[profile.dev.package.hayro-jbig2]
opt-level = 2
[profile.dev.package.hayro-jpeg2000]
opt-level = 2
[profile.dev.package.hayro-postscript]
opt-level = 2
[profile.dev.package.hayro-syntax]
opt-level = 2
[profile.dev.package.image]
opt-level = 2
[profile.dev.package.image-webp]
opt-level = 2
[profile.dev.package.imageproc]
opt-level = 2
[profile.dev.package.kurbo]
opt-level = 2
[profile.dev.package.lopdf]
opt-level = 2
[profile.dev.package.matrixmultiply]
opt-level = 2
[profile.dev.package.miniz_oxide]
opt-level = 2
[profile.dev.package.ndarray]
opt-level = 2
[profile.dev.package.orono-tiny]
opt-level = 2
[profile.dev.package.png]
opt-level = 2
[profile.dev.package.pure-onnx-ocr]
opt-level = 2
[profile.dev.package.ring]
opt-level = 2
[profile.dev.package.sha2]
opt-level = 2
[profile.dev.package.skrifa]
opt-level = 2
[profile.dev.package.tract-core]
opt-level = 2
[profile.dev.package.tract-data]
opt-level = 2
[profile.dev.package.tract-extra]
opt-level = 2
[profile.dev.package.tract-hir]
opt-level = 2
[profile.dev.package.tract-linalg]
opt-level = 2
[profile.dev.package.tract-nnef]
opt-level = 2
[profile.dev.package.tract-onnx]
opt-level = 2
[profile.dev.package.tract-onnx-opl]
opt-level = 2
[profile.dev.package.tract-transformers]
opt-level = 2
[profile.dev.package.vello_common]
opt-level = 2
[profile.dev.package.vello_cpu]
opt-level = 2
[profile.dev.package.weezl]
opt-level = 2
[profile.dev.package.zune-core]
opt-level = 2
[profile.dev.package.zune-inflate]
opt-level = 2
[profile.dev.package.zune-jpeg]
opt-level = 2
```

- [ ] **Step 3: Verify compilation, nextest config parsing, and crate packaging**

Run:
```bash
cargo check --workspace --all-targets
cargo nextest list -p pdfukei --lib >/dev/null
cargo package --list -p pdfukei --locked | grep -E '^\.config/' && exit 1 || echo "OK: .config/ excluded"
cargo publish -p pdfukei --dry-run --locked
```
Expected: `cargo check` finishes with 0 errors, `.config/` is excluded, and `cargo publish --dry-run` succeeds.

- [ ] **Step 4: Commit**

```bash
git add .config/nextest.toml Cargo.toml
git commit -m "chore(build): 計算系依存クレートのデバッグ最適化と nextest 設定を追加"
```

---

### Task 2: Unify unit-test mock HTTP servers into RAII `crate::net::test_server::TestTcpServer` (TDD)

**Files:**
- Modify: `src/net.rs:29-95`
- Modify: `src/ai/openai_compat.rs:10-16,977-1009,1569-1609`
- Modify: `src/ocr/model_store.rs:1007-1124,1994-2010`

- [ ] **Step 1: Write the failing test in `src/net.rs`**

Add inside `mod tests` in `src/net.rs`:

```rust
    #[test]
    fn test_tcp_server_drops_cleanly_without_client_within_100ms() {
        let start = std::time::Instant::now();
        let server = test_server::TestTcpServer::spawn(1, |_stream| {});
        let _addr = server.addr();
        drop(server);
        assert!(
            start.elapsed() < Duration::from_millis(100),
            "TestTcpServer must exit promptly when dropped with no connecting client (elapsed={:?})",
            start.elapsed()
        );
    }
```

- [ ] **Step 2: Run test to verify it fails (RED)**

Run: `cargo test -p pdfukei --lib net::tests::test_tcp_server_drops_cleanly_without_client_within_100ms`
Expected: FAIL with `failed to resolve: use of unresolved module or unlinked crate test_server`.

- [ ] **Step 3: Implement `#[cfg(test)] pub(crate) mod test_server` and migrate `src/net.rs`**

Add directly above `#[cfg(test)] mod tests` in `src/net.rs`, remove `use std::net::TcpListener;` from `mod tests`, and update `https_request_without_valid_server_returns_error_without_panicking`:

```rust
/// Non-blocking, timeout-bounded loopback TCP server for unit tests.
///
/// Prevents deadlocks when a client errors or panics before connecting by
/// polling `accept()` with a stop flag and absolute deadline, and setting both
/// read and write timeouts on accepted streams.
#[cfg(test)]
pub(crate) mod test_server {
    use std::io::ErrorKind;
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    const DEFAULT_DEADLINE: Duration = Duration::from_secs(5);
    const POLL_INTERVAL: Duration = Duration::from_millis(2);
    const STREAM_IO_TIMEOUT: Duration = Duration::from_secs(5);

    pub(crate) struct TestTcpServer {
        addr: SocketAddr,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl TestTcpServer {
        pub(crate) fn spawn(
            max_requests: usize,
            on_connection: impl FnMut(TcpStream) + Send + 'static,
        ) -> Self {
            Self::spawn_with_deadline(max_requests, DEFAULT_DEADLINE, on_connection)
        }

        pub(crate) fn spawn_with_deadline(
            max_requests: usize,
            deadline: Duration,
            mut on_connection: impl FnMut(TcpStream) + Send + 'static,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback test server");
            listener
                .set_nonblocking(true)
                .expect("set test listener non-blocking");
            let addr = listener.local_addr().expect("read test listener addr");
            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = Arc::clone(&stop);
            let expires_at = Instant::now() + deadline;

            let handle = std::thread::spawn(move || {
                let mut handled = 0usize;
                while handled < max_requests
                    && !stop_flag.load(Ordering::Acquire)
                    && Instant::now() < expires_at
                {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(STREAM_IO_TIMEOUT));
                            let _ = stream.set_write_timeout(Some(STREAM_IO_TIMEOUT));
                            on_connection(stream);
                            handled += 1;
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            std::thread::sleep(POLL_INTERVAL);
                        }
                        Err(_) => break,
                    }
                }
            });

            Self {
                addr,
                stop,
                handle: Some(handle),
            }
        }

        pub(crate) fn addr(&self) -> SocketAddr {
            self.addr
        }

        pub(crate) fn join(mut self) -> std::thread::Result<()> {
            self.stop.store(true, Ordering::Release);
            match self.handle.take() {
                Some(handle) => handle.join(),
                None => Ok(()),
            }
        }
    }

    impl Drop for TestTcpServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }
}
```

Update `https_request_without_valid_server_returns_error_without_panicking` in `src/net.rs`:

```rust
    #[test]
    fn https_request_without_valid_server_returns_error_without_panicking() {
        use std::io::Write;

        let server = test_server::TestTcpServer::spawn(1, |mut stream| {
            // Answer the TLS ClientHello with garbage so the handshake fails.
            let _ = stream.write_all(b"not tls");
        });
        let addr = server.addr();
        let agent = build_http_agent(Duration::from_secs(2), false);
        let result = agent
            .get(&format!("https://{addr}/v1/chat/completions"))
            .call();
        assert!(result.is_err());
        server.join().unwrap();
    }
```

- [ ] **Step 4: Migrate `src/ai/openai_compat.rs` and `src/ocr/model_store.rs` to `crate::net::test_server::TestTcpServer`**

In `src/ai/openai_compat.rs`:
- Delete lines 12-13 (`#[cfg(test)] use std::net::TcpListener;`).
- Replace `serve_canned` (lines 977-1008):

```rust
#[cfg(test)]
fn serve_canned(
    count: usize,
    responder: fn(&str, &std::collections::BTreeMap<String, String>) -> (u16, String),
) -> (String, SeenRequests, crate::net::test_server::TestTcpServer) {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_thread = Arc::clone(&seen);
    let server = crate::net::test_server::TestTcpServer::spawn(count, move |mut stream| {
        let (request_line, headers, body) = read_http_request(&mut stream);
        seen_thread
            .lock()
            .unwrap()
            .push((request_line, headers, body));
        let seen_now = seen_thread.lock().unwrap();
        let (status, payload) =
            responder(&seen_now.last().unwrap().2, &seen_now.last().unwrap().1);
        drop(seen_now);
        let reason = if status == 200 { "OK" } else { "Error" };
        let response = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
    });
    let base_url = format!("http://{}", server.addr());
    (base_url, seen, server)
}
```

- Replace lines 1570-1577 in `https_endpoint_connects_with_ring_provider_and_returns_error_instead_of_panicking`:

```rust
        let handle = crate::net::test_server::TestTcpServer::spawn(1, |mut stream| {
            // Close immediately after the TLS ClientHello so the handshake fails.
            let _ = stream.write_all(b"not tls");
        });
        let addr = handle.addr();
```

In `src/ocr/model_store.rs`:
- Replace imports at lines 1011-1013 (`use std::net::{SocketAddr, TcpListener};` -> `use std::net::SocketAddr;`, remove `use std::thread::JoinHandle;`, import `crate::net::test_server::TestTcpServer`).
- Replace `serve_with_handler`, `serve_bodies`, `serve_files`, and `serve_without_content_length` return types from `(SocketAddr, JoinHandle<()>)` to `(SocketAddr, TestTcpServer)`:

```rust
    /// The single localhost HTTP/1.1 test server used by all model store tests.
    fn serve_with_handler(
        max_requests: usize,
        handler: impl Fn(&str) -> TestHttpResponse + Send + 'static,
    ) -> (SocketAddr, TestTcpServer) {
        let server = TestTcpServer::spawn(max_requests, move |mut stream| {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut req_line = String::new();
            if reader.read_line(&mut req_line).is_err() {
                return;
            }
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                    break;
                }
            }
            let path = req_line.split_whitespace().nth(1).unwrap_or("/");
            match handler(path) {
                TestHttpResponse::Ok {
                    body,
                    content_length: true,
                } => {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&body);
                }
                TestHttpResponse::Ok {
                    body,
                    content_length: false,
                } => {
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
                    for chunk in body.chunks(4 * 1024) {
                        if stream.write_all(chunk).is_err() {
                            break;
                        }
                    }
                    let _ = stream.flush();
                }
                TestHttpResponse::NotFound => {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
            }
        });
        let addr = server.addr();
        (addr, server)
    }
```

- Change the 3 helper signatures (`serve_bodies`, `serve_files`, `serve_without_content_length`) to return `(SocketAddr, TestTcpServer)`. (`src/ocr/orono_model_store.rs` needs no edits because `TestTcpServer::join(self)` matches `JoinHandle::join(self)`.)
- Remove `single_test_http_server_implementation_is_shared` (lines 1994-2009) from `src/ocr/model_store.rs` — Task 3 replaces it with a recursive repo-wide guard across all of `src/` and `tests/`.

- [ ] **Step 5: Run unit tests to verify GREEN**

Run: `cargo nextest run -p pdfukei --lib -E 'test(net::) | test(openai_compat::) | test(model_store::) | test(orono_model_store::)'`
Expected: PASS including `test_tcp_server_drops_cleanly_without_client_within_100ms` (all completing well under 1s).

- [ ] **Step 6: Commit**

```bash
git add src/net.rs src/ai/openai_compat.rs src/ocr/model_store.rs
git commit -m "refactor(test): ユニットテスト用モックHTTPサーバをタイムアウト付きRAII実装へ統一"
```

---

### Task 3: Consolidate 26 integration test files into 3 harnesses + `tests/common/` + recursive guard + `huge_mediabox` speedup

**Files:**
- Create: `tests/common/mod.rs`, `tests/common/test_server.rs`, `tests/guards/main.rs`, `tests/integration/main.rs`, `tests/e2e/main.rs`
- Move (`git mv`):
  - `tests/common_ocr_model.rs` -> `tests/common/ocr_model.rs`
  - 7 guard files -> `tests/guards/`
  - 11 integration files -> `tests/integration/`
  - 7 E2E files -> `tests/e2e/`
- Modify: `Cargo.toml` (`"tests/docs_site.rs"` -> `"tests/guards/"`)
- Modify: `tests/common/ocr_model.rs` (`OnceLock<Vec<u8>>` cache for `build_spread_scan_pdf`, `det_onnx`, `rec_onnx`)
- Modify: `tests/guards/architecture_guard.rs` (add `test_tcp_servers_use_only_shared_nonblocking_helpers`)
- Modify: `tests/integration/redact_hidden.rs` (5 `include_bytes!("../fixtures/...")` paths)
- Modify: `tests/integration/clean_layer2.rs` (`crate::common::ocr_model` + `100_000.0 x 10_000.0` `huge_mediabox` test)
- Modify: `tests/e2e/{e2e_ocr,e2e_orono_tiny,e2e_transparent_text,e2e_ai_metadata}.rs` (`crate::common::ocr_model`)
- Modify: `tests/e2e/e2e_ai_provider.rs` (`crate::common::test_server::TestTcpServer`)

- [ ] **Step 1: Move files into the 3 harness directories and `tests/common/`**

```bash
mkdir -p tests/common tests/guards tests/integration tests/e2e
git mv tests/common_ocr_model.rs tests/common/ocr_model.rs

git mv tests/architecture_guard.rs tests/cli_help_parity.rs tests/docs_site.rs \
  tests/model_manifest_parity.rs tests/decision_display_parity.rs \
  tests/load_analyze_parity.rs tests/output_policy_unification.rs tests/guards/

git mv tests/integration_test.rs tests/clean_layer1_attributes.rs tests/clean_layer2.rs \
  tests/clean_mono_despeckle.rs tests/clean_single_page_size.rs \
  tests/redact_hidden.rs tests/redact_hidden_slice2.rs tests/redact_hidden_slice3.rs \
  tests/pdf_text_embed.rs tests/speculative.rs tests/batch_input_validation.rs \
  tests/integration/

git mv tests/e2e_cli.rs tests/e2e_ocr.rs tests/e2e_ocr_engine.rs tests/e2e_orono_tiny.rs \
  tests/e2e_transparent_text.rs tests/e2e_ai_metadata.rs tests/e2e_ai_provider.rs \
  tests/e2e/
```

- [ ] **Step 2: Create `tests/common/mod.rs`, `tests/common/test_server.rs`, and the 3 `main.rs` entrypoints**

`tests/common/mod.rs`:
```rust
//! Shared helpers for integration and E2E test harnesses (not compiled as a test binary).

pub mod ocr_model;
pub mod test_server;
```

`tests/common/test_server.rs`:
```rust
//! Non-blocking, timeout-bounded loopback TCP server for E2E tests.

use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const DEFAULT_DEADLINE: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(2);
const STREAM_IO_TIMEOUT: Duration = Duration::from_secs(5);

pub struct TestTcpServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl TestTcpServer {
    pub fn spawn(
        max_requests: usize,
        mut on_connection: impl FnMut(TcpStream) + Send + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind E2E loopback test server");
        listener
            .set_nonblocking(true)
            .expect("set E2E test listener non-blocking");
        let addr = listener.local_addr().expect("read E2E test listener addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let expires_at = Instant::now() + DEFAULT_DEADLINE;

        let handle = std::thread::spawn(move || {
            let mut handled = 0usize;
            while handled < max_requests
                && !stop_flag.load(Ordering::Acquire)
                && Instant::now() < expires_at
            {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(STREAM_IO_TIMEOUT));
                        let _ = stream.set_write_timeout(Some(STREAM_IO_TIMEOUT));
                        on_connection(stream);
                        handled += 1;
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        std::thread::sleep(POLL_INTERVAL);
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn join(mut self) -> std::thread::Result<()> {
        self.stop.store(true, Ordering::Release);
        match self.handle.take() {
            Some(handle) => handle.join(),
            None => Ok(()),
        }
    }
}

impl Drop for TestTcpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
```

`tests/guards/main.rs`:
```rust
//! Invariant, parity, and documentation guard suite (single compiled harness).

mod architecture_guard;
mod cli_help_parity;
mod decision_display_parity;
mod docs_site;
mod load_analyze_parity;
mod model_manifest_parity;
mod output_policy_unification;
```

`tests/integration/main.rs`:
```rust
//! Core library integration tests (single compiled harness).

#[allow(dead_code)]
#[path = "../common/mod.rs"]
mod common;

mod batch_input_validation;
mod clean_layer1_attributes;
mod clean_layer2;
mod clean_mono_despeckle;
mod clean_single_page_size;
mod integration_test;
mod pdf_text_embed;
mod redact_hidden;
mod redact_hidden_slice2;
mod redact_hidden_slice3;
mod speculative;
```

`tests/e2e/main.rs`:
```rust
//! CLI binary end-to-end tests (single compiled harness).

#[allow(dead_code)]
#[path = "../common/mod.rs"]
mod common;

mod e2e_ai_metadata;
mod e2e_ai_provider;
mod e2e_cli;
mod e2e_ocr;
mod e2e_ocr_engine;
mod e2e_orono_tiny;
mod e2e_transparent_text;
```

- [ ] **Step 3: Cache immutable synthetic bytes in `tests/common/ocr_model.rs` with `OnceLock<Vec<u8>>`**

Wrap the ONNX byte builders in `write_synthetic_ppocrv6_dir` and the PDF output of `build_spread_scan_pdf` using `std::sync::OnceLock` (each test still writes into its own `TempDir` so zero temp files leak):

```rust
    static DET_ONNX: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    static REC_ONNX: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    std::fs::write(
        det_dir.join("inference.onnx"),
        DET_ONNX.get_or_init(build_synthetic_det_onnx),
    )
    .unwrap();
    std::fs::write(det_dir.join("inference.yml"), det_yml).unwrap();
    std::fs::write(
        rec_dir.join("inference.onnx"),
        REC_ONNX.get_or_init(build_synthetic_rec_onnx),
    )
    .unwrap();
    std::fs::write(rec_dir.join("inference.yml"), rec_yml).unwrap();
```

In `build_spread_scan_pdf()`:
```rust
pub fn build_spread_scan_pdf() -> Vec<u8> {
    static PDF_BYTES: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    PDF_BYTES.get_or_init(build_spread_scan_pdf_uncached).clone()
}

fn build_spread_scan_pdf_uncached() -> Vec<u8> {
    // existing body unchanged
}
```

- [ ] **Step 4: Update imports, fixture paths, `e2e_ai_provider::serve_canned`, `huge_mediabox`, `Cargo.toml`, and add recursive `TcpListener::bind` guard**

1. In `tests/integration/clean_layer2.rs`, `tests/e2e/e2e_ocr.rs`, `tests/e2e/e2e_orono_tiny.rs`, `tests/e2e/e2e_transparent_text.rs`, and `tests/e2e/e2e_ai_metadata.rs`: remove `#[path = "common_ocr_model.rs"] mod common_ocr_model;` (and any preceding `#[allow(dead_code)]`) and replace `use common_ocr_model::` with `use crate::common::ocr_model::`.
2. In `tests/integration/redact_hidden.rs`: replace all 5 occurrences of `include_bytes!("fixtures/` with `include_bytes!("../fixtures/`.
3. In `tests/integration/clean_layer2.rs` (`huge_mediabox_page_render_is_capped_at_4200px`):
```rust
#[test]
fn huge_mediabox_page_render_is_capped_at_4200px() {
    let input = blank_page_pdf(100_000.0, 10_000.0);
    let mut opts = SplitOptions::default();
    opts.clean.whiten = true;
    opts.clean.dpi = 300.0;
    let (doc, _report) = split_pdf_bytes(input, &opts).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let img = page_first_image(&doc, page_id);
    let width = img.dict.get(b"Width").unwrap().as_i64().unwrap();
    let height = img.dict.get(b"Height").unwrap().as_i64().unwrap();
    assert_eq!(width, 4200, "huge page long side must be capped at 4200px");
    assert!(
        height > 0 && height <= 4200,
        "huge page short side must be valid: {height}"
    );
}
```
4. In `tests/e2e/e2e_ai_provider.rs`: delete `use std::net::TcpListener;` and replace `serve_canned`:
```rust
fn serve_canned(
    count: usize,
    status: u16,
    payload: String,
) -> (String, SeenRequests, crate::common::test_server::TestTcpServer) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_thread = Arc::clone(&seen);
    let server = crate::common::test_server::TestTcpServer::spawn(count, move |mut stream| {
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let Ok(n) = stream.read(&mut buf) else {
                return;
            };
            if n == 0 {
                return;
            }
            raw.extend_from_slice(&buf[..n]);
            if raw.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let header_end = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|i| i + 4)
            .unwrap();
        let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
        let mut lines = head.lines();
        let request_line = lines.next().unwrap_or("").to_string();
        let mut headers = Vec::new();
        let mut content_length = 0usize;
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
                headers.push((name.trim().to_string(), value.trim().to_string()));
            }
        }
        let mut body = raw[header_end..].to_vec();
        while body.len() < content_length {
            let Ok(n) = stream.read(&mut buf) else {
                return;
            };
            if n == 0 {
                break;
            }
            body.extend_from_slice(&buf[..n]);
        }
        seen_thread.lock().unwrap().push((
            request_line,
            headers,
            String::from_utf8_lossy(&body).into_owned(),
        ));
        let reason = if status == 200 { "OK" } else { "Error" };
        let response = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
    });
    let base_url = format!("http://{}", server.addr());
    (base_url, seen, server)
}
```
5. In `Cargo.toml`: replace `"tests/docs_site.rs",` with `"tests/guards/",`.
6. In `tests/guards/architecture_guard.rs`: add recursive self-guard:
```rust
/// Guard: all loopback mock TCP servers must use the non-blocking, timeout-bounded
/// RAII helpers (`src/net.rs` for unit tests, `tests/common/test_server.rs` for E2E).
#[test]
fn test_tcp_servers_use_only_shared_nonblocking_helpers() {
    fn collect_rs_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    let root = manifest_dir();
    let needle = format!("{}{}", "TcpListener", "::bind");
    let mut files = Vec::new();
    collect_rs_files(&root.join("src"), &mut files);
    collect_rs_files(&root.join("tests"), &mut files);

    for file in files {
        let rel = file
            .strip_prefix(&root)
            .expect("file under repo root")
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(&file).expect("read rs file");
        let count = text.matches(&needle).count();
        let expected = match rel.as_str() {
            "src/net.rs" | "tests/common/test_server.rs" => 1,
            _ => 0,
        };
        assert_eq!(
            count, expected,
            "{rel} must contain {expected} occurrence(s) of {needle} (found {count})"
        );
    }
}
```

- [ ] **Step 5: Verify only 3 integration binaries exist, all tests pass, and crate packaging stays clean**

Run:
```bash
cargo nextest list --workspace | grep '^pdfukei::' | cut -d'$' -f1 | sort -u
cargo nextest run --workspace
cargo package --list -p pdfukei --locked | grep -E '^(docs/|gui/|pbi/|dist/|scripts/|bucket/|\.github/|\.config/|tests/guards/)' && exit 1 || echo "OK: package clean"
cargo publish -p pdfukei --dry-run --locked
```
Expected: `pdfukei::` binaries are strictly `pdfukei::bin/pdfukei`, `pdfukei::e2e`, `pdfukei::guards`, `pdfukei::integration`, `pdfukei::pdfukei` (no `common_ocr_model` or 25 standalone binaries); all tests pass; `cargo publish --dry-run` succeeds.

- [ ] **Step 6: Commit**

```bash
git add -A Cargo.toml tests/
git commit -m "refactor(test): 26統合テストバイナリを3ハーネス＋共有モジュールへ統合"
```

---

### Task 4: Remove PyYAML dependency from `scripts/tests/test_render_package_manifests.py`

**Files:**
- Modify: `scripts/tests/test_render_package_manifests.py:191-221`

- [ ] **Step 1: Replace `import yaml` with stdlib YAML block helpers**

```python
def _extract_job_block(text: str, job_name: str) -> str:
    """Extract a top-level job YAML block indented by 2 spaces under `jobs:`."""
    match = re.search(
        rf"^  {re.escape(job_name)}:\n((?:(?:    .*|\s*)\n)*)",
        text,
        re.MULTILINE,
    )
    if not match:
        raise AssertionError(f"job '{job_name}' not found in release workflow")
    return match.group(1)


def _parse_needs(job_block: str) -> list[str]:
    match = re.search(r"^\s+needs:\s*\[([^\]]+)\]", job_block, re.MULTILINE)
    if not match:
        raise AssertionError("needs list not found in job block")
    return [item.strip().strip("'\"") for item in match.group(1).split(",") if item.strip()]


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

        macos_block = _extract_job_block(workflow_text, "build-macos")
        self.assertIn("x86_64-apple-darwin", macos_block)
        self.assertIn("pdfukei-cli-macos-x86_64.tar.gz", macos_block)

        publish_block = _extract_job_block(workflow_text, "publish-release")
        publish_needs = _parse_needs(publish_block)
        self.assertIn("build-linux", publish_needs)
        self.assertIn("build-macos", publish_needs)
        self.assertIn("build-windows", publish_needs)
```

- [ ] **Step 2: Run Python test suite with plain stdlib Python**

Run: `python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v`
Expected: ALL tests PASS with exit code 0 and zero PyYAML imports.

- [ ] **Step 3: Commit**

```bash
git add scripts/tests/test_render_package_manifests.py
git commit -m "test(scripts): release.yml 検証テストの PyYAML 依存を除去し標準ライブラリ化"
```

---

### Task 5: Deduplicate `Makefile`, slim `scripts/e2e-gui.sh`, and sync `AGENTS.md`

**Files:**
- Modify: `Makefile`
- Modify: `scripts/e2e-gui.sh`
- Modify: `AGENTS.md`

- [ ] **Step 1: Update `Makefile`**

Replace the target-dir resolution, `check`, `test`, `e2e`, `e2e-cli`, `e2e-gui`/`e2e-app`, `e2e-real-apple`, and `ci` sections in `Makefile`:

```makefile
# Honor CARGO_TARGET_DIR / build.target-dir (lazily evaluated so check/test skip cargo metadata)
TARGET_DIR = $(if $(_TARGET_DIR),$(_TARGET_DIR),target)
_TARGET_DIR = $(shell $(CARGO) metadata --format-version 1 --no-deps 2>/dev/null | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null)

TEST_RUNNER ?= auto
HAS_NEXTEST := $(shell $(CARGO) nextest --version >/dev/null 2>&1 && echo yes || echo no)
ifeq ($(TEST_RUNNER),nextest)
  RUN_WORKSPACE_TESTS = $(CARGO) nextest run --workspace
  RUN_E2E_CLI = $(CARGO) nextest run -p pdfukei --test e2e
else ifeq ($(TEST_RUNNER),cargo-test)
  RUN_WORKSPACE_TESTS = $(CARGO) test --workspace
  RUN_E2E_CLI = $(CARGO) test -p pdfukei --test e2e
else ifeq ($(HAS_NEXTEST),yes)
  RUN_WORKSPACE_TESTS = $(CARGO) nextest run --workspace
  RUN_E2E_CLI = $(CARGO) nextest run -p pdfukei --test e2e
else
  RUN_WORKSPACE_TESTS = $(CARGO) test --workspace
  RUN_E2E_CLI = $(CARGO) test -p pdfukei --test e2e
endif

.PHONY: help build build-cli build-gui release release-cli release-gui \
	app run-gui icon fmt check test e2e e2e-cli e2e-app e2e-gui e2e-real-apple ci \
	install install-cli install-app uninstall clean
```

And update the targets:

```makefile
check: ## Run fmt check, clippy, JS, shell, Python and JSON checks (no duplicates)
	$(CARGO) fmt --all -- --check
	$(CARGO) clippy --workspace --all-targets -- -D warnings
	@for f in gui/dist/*.js; do node --check "$$f" || exit 1; done
	node --test gui/tests/*.test.mjs
	bash -n scripts/build-macos-app.sh scripts/e2e-gui.sh
	python3 -m py_compile scripts/render-package-manifests.py scripts/benchmark-ocr-release.py
	python3 -m unittest discover -s scripts/tests -p 'test_*.py'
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
	PDFUKEI_TEST_REAL_APPLE=1 $(CARGO) test -p pdfukei --test e2e e2e_ai_provider::e2e_auto_never_touches_the_network

ci: check test ## Run fast, zero-duplication local CI gate (use `make e2e-app` for release .app bundling)
```

- [ ] **Step 2: Slim `scripts/e2e-gui.sh` to `.app` bundle build and integrity verification**

Replace lines 7-28 of `scripts/e2e-gui.sh` (keeping lines 29-77 unchanged):

```bash
echo "==> [GUI Bundle 1/3] Checking frontend assets exist..."
for f in index.html styles.css app.js settings.js clean_controls.js ai_metadata.js; do
  if [[ ! -s "$ROOT_DIR/gui/dist/$f" ]]; then
    echo "FAIL: missing or empty gui/dist/$f" >&2
    exit 1
  fi
done

echo "==> [GUI Bundle 2/3] Building macOS .app bundle (release)..."
"$ROOT_DIR/scripts/build-macos-app.sh"

echo "==> [GUI Bundle 3/3] Verifying .app bundle integrity..."
```

- [ ] **Step 3: Sync `AGENTS.md`**

Update the verification and invariant file paths in `AGENTS.md`:

```markdown
## 検証

変更後は必ず `make ci` を通すこと（fmt / clippy `-D warnings` / JS・Python・shell・JSON 検査 / 全 Rust ユニット・統合・ガード・CLI E2E・GUI バックエンドテストを重複ゼロで実行。`cargo-nextest` 導入済み環境では自動利用し、未導入時は `cargo test` にフォールバック）。リリース前や `.app` バンドル構成変更時は `make e2e-app`（互換エイリアス `make e2e-gui`）も実行する。

## 不変条件（テストコードが正本）

- 無劣化クロップ分割のみ（再圧縮禁止）→ `tests/guards/architecture_guard.rs`
- `/Rotate` 0/90/180/270 の表示分割と `--rtl` 順序 → `src/geometry.rs` のテスト＋結合テスト
- ピュア Rust（外部 PDF ライブラリ禁止）・ゼロビルド GUI・CLI/GUI ロジック共有 → `tests/guards/architecture_guard.rs`
- CLI 変更時は README オプション表を同期 → `tests/guards/cli_help_parity.rs`
```

- [ ] **Step 4: Verify `make ci` and the `cargo test` fallback**

Run:
```bash
make ci
TEST_RUNNER=cargo-test make e2e-cli
```
Expected: `make ci` exits 0 with zero PyYAML errors and zero duplicate test runs; `TEST_RUNNER=cargo-test make e2e-cli` exits 0.

- [ ] **Step 5: Commit**

```bash
git add Makefile scripts/e2e-gui.sh AGENTS.md
git commit -m "chore(make): make ci の重複実行排除・nextest 自動活用・.app 検証分離"
```

---

### Task 6: Optimize `.github/workflows/ci.yml`

**Files:**
- Modify: `.github/workflows/ci.yml`

- [ ] **Step 1: Update `.github/workflows/ci.yml`**

Keep all 3 existing job names identical and keep `Dry-run publish to crates.io` inline in `check-core-linux`.

```yaml
name: CI

on:
  push:
    branches: [main]
  pull_request:
    branches: [main]

env:
  CARGO_TERM_COLOR: always

jobs:
  check-core-linux:
    name: Core CLI (Linux)
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: dtolnay/rust-toolchain@stable
        with:
          components: rustfmt, clippy
      - uses: taiki-e/install-action@nextest
      - uses: Swatinem/rust-cache@v2
      - name: Check formatting
        run: cargo fmt --all -- --check
      - name: Clippy (CLI core)
        run: cargo clippy -p pdfukei --all-targets -- -D warnings
      - name: Test (CLI core)
        run: cargo nextest run -p pdfukei --profile ci
      - name: Verify crate package contents
        run: |
          cargo package --list -p pdfukei --locked > /tmp/package-list.txt
          if grep -E '^(docs/|gui/|pbi/|dist/|scripts/|bucket/|\.github/|\.config/|tests/guards/)' /tmp/package-list.txt; then
            echo "unexpected files in crate package" >&2
            exit 1
          fi
      - name: Dry-run publish to crates.io
        run: cargo publish -p pdfukei --dry-run --locked

  check-workspace-macos:
    name: Workspace CLI + Tauri GUI (macOS)
    runs-on: macos-latest
    steps:
      - uses: actions/checkout@v7
      - uses: dtolnay/rust-toolchain@stable
        with:
          components: clippy
      - uses: taiki-e/install-action@nextest
      - uses: Swatinem/rust-cache@v2
      - name: Clippy (workspace)
        run: cargo clippy --workspace --all-targets -- -D warnings
      - name: Test (workspace)
        run: cargo nextest run --workspace --profile ci
      - name: Check frontend JS, shell scripts, and Python tests
        run: |
          for f in gui/dist/*.js; do node --check "$f" || exit 1; done
          node --test gui/tests/*.test.mjs
          bash -n scripts/build-macos-app.sh scripts/e2e-gui.sh
          python3 -m unittest discover -s scripts/tests -p 'test_*.py'

  check-workspace-windows:
    name: Workspace CLI + Tauri GUI (Windows)
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@v7
      - uses: dtolnay/rust-toolchain@stable
        with:
          components: clippy
      - uses: taiki-e/install-action@nextest
      - uses: Swatinem/rust-cache@v2
      - name: Clippy (workspace)
        run: cargo clippy --workspace --all-targets -- -D warnings
      - name: Test (workspace)
        run: cargo nextest run --workspace --profile ci
```

- [ ] **Step 2: Validate YAML syntax with Python stdlib (or Ruby `psych` if installed)**

Run: `ruby -ryaml -e 'YAML.load_file(".github/workflows/ci.yml"); puts "OK"'`
Expected: `OK`.

- [ ] **Step 3: Commit**

```bash
git add .github/workflows/ci.yml
git commit -m "ci: 3 OS で cargo-nextest 導入と JS/Python テスト網羅を追加"
```

---

### Task 7: Measure after-optimization timings, open PR, audit 3-OS CI, and merge

**Files:**
- None (measurement, PR, Windows nextest inversion check, and merge)

- [ ] **Step 1: Measure local before/after timings**

Run:
```bash
time make check
NEXTEST_EXPERIMENTAL_LIBTEST_JSON=1 cargo nextest run --workspace --message-format libtest-json > /tmp/nextest_after.jsonl
python3 -c '
import json
tests = []
wall = None
for line in open("/tmp/nextest_after.jsonl"):
    line = line.strip()
    if not line.startswith("{"): continue
    d = json.loads(line)
    if d.get("type") == "test" and d.get("event") in ("ok", "failed"):
        tests.append((d["exec_time"], d["name"]))
    elif d.get("type") == "suite" and d.get("event") in ("ok", "failed"):
        wall = d.get("exec_time")
tests.sort(reverse=True)
print(f"count={len(tests)} wall={wall:.2f}s cpu_sum={sum(t for t,_ in tests):.2f}s")
for t, n in tests[:10]:
    print(f"  {t:6.2f}s  {n}")
'
```
Expected: wall clock `< 10s` (down from `33.89s`), CPU sum `< 40s` (down from `204.39s`), warm `make check` `< 3s`.

- [ ] **Step 2: Push branch and open PR targeting `main`**

```bash
git push -u origin chore/optimize-test-pipeline
gh pr create --base main --head chore/optimize-test-pipeline \
  --title "perf(test): テストパイプライン高速化・3ハーネス統合・ハング根絶" \
  --body "Summary of design spec docs/superpowers/specs/2026-12-19-test-pipeline-optimization-design.md + measured before/after table."
```

- [ ] **Step 3: Watch all 3 CI jobs and inspect exact step timings**

```bash
gh pr checks --watch
gh run view <run-id> --json jobs
```
Check the **Windows nextest inversion guard**: if `Workspace CLI + Tauri GUI (Windows)` `Test (workspace)` takes `> 163s` (slower than the previous `136〜163s` baseline), revert only the Windows job back to `cargo test --workspace`, remove `taiki-e/install-action@nextest` from Windows, commit, push, and re-watch CI.

- [ ] **Step 4: Merge PR and sync `main`**

```bash
gh pr merge --merge --delete-branch
git checkout main && git pull --ff-only origin main
```
After merge, rebase `feat/dewarp-core-manual-mesh-cli` onto the new `main` when resuming PBI-31.
