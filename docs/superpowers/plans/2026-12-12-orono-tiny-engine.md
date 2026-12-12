# orono-tiny OCR エンジン追加 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `--ocr-engine orono-tiny` で orono-tiny（縦書き・横書き混在向け日本語 OCR）を選べるようにする。既定エンジンは `pp-ocrv6` のまま変えない（既定化は PBI 02）。

**Architecture:** 既存のエンジンレジストリ（`src/ocr/engine.rs`）に `orono-tiny`（variant `tiny`）を登録する。`OcrBackend` 実装は `orono_tiny::OronoOcr` の薄いアダプタ。モデル解決は PP-OCRv6 用の `model_store` を壊さないよう、新モジュール `orono_model_store` に分け、HTTP 取得・SHA-256 検証・原子的リネームの共通部品だけを `model_store` から再利用する。

**Tech Stack:** Rust 2024、`orono-tiny = "0.1.1"`（既定 feature の `tract` のみ）、`ureq` 3 + `rustls`（既存）、`sha2`（既存）。

PBI: `pbi/2026-12-12-01-feat-orono-tiny-ocr-engine.md` / 設計: `docs/superpowers/specs/2026-12-12-orono-tiny-engine-design.md`

## 前提と決定事項

- orono-tiny の SHA-256 定数は上流で `pub(crate)` のため参照できない。pdfukei 側にも固定値を持つ（上流 v0.1.1・固定リビジョン `c099dc2d03286baaf9605e90c12b2843df8b488c` と同じ値）。ずれた場合は、読み込み時の上流検証（`OronoConfig::verify_sha256` は既定 `true` のまま）で失敗する。
- `--ocr-model-dir` / `PDFUKEI_OCR_MODEL_DIR` / 同梱ディレクトリは、4 ファイルを直接置いたディレクトリ、またはその下の `orono-tiny/` サブディレクトリを受け付ける。
- キャッシュは `<OS キャッシュ>/pdfukei/ocr-models/orono-tiny/`。
- 取得 URL は `{base}/{file_name}`。既定の base は `https://huggingface.co/Mori-kamiyama/orono-tiny/resolve/<固定リビジョン>`。ミラー・テスト用に環境変数 `PDFUKEI_ORONO_MODEL_BASE_URL` で上書きできる。
- GUI のエラー文言は、variant 不正を `UnsupportedOcrModel`（エンジンが返す対応 variant 一覧つき）で報告するため、`InvalidOcrModel` の文言（small / medium）には orono-tiny から到達しない。変更せず、テストで固定する。
- 本計画のコマンドは `cd` を使わず、絶対パスで書く。

## ファイル構成

| ファイル | 役割 |
|---|---|
| `Cargo.toml` | `orono-tiny` 依存を追加 |
| `src/ocr/model_store.rs` | 共通部品 2 関数の可視性を `pub(crate)` に変更 |
| `src/ocr/orono_model_store.rs`（新規） | orono-tiny のモデル解決（明示・環境変数・同梱・キャッシュ取得） |
| `src/ocr/engines/orono_tiny.rs`（新規） | `OronoBackend`（`OcrBackend` 実装）と `DESCRIPTOR` |
| `src/ocr/engines/mod.rs` | `orono_tiny` を公開 |
| `src/ocr/mod.rs` | `orono_model_store` を公開 |
| `src/ocr/engine.rs` | `registry()` に登録、テスト更新 |
| `tests/e2e_ocr_engine.rs` | 一覧出力のアサーション更新 |
| `tests/e2e_orono_tiny.rs`（新規） | 実モデルを使う e2e（環境変数が無ければスキップ） |
| `gui/src-tauri/src/main.rs` | variant 不正のエラー文言のテストを追加 |
| `src/cli.rs`、`README.md`、`docs/cli.html`、`docs/en/cli.html`、`CHANGELOG.md` | 文言の同期 |

---

### Task 1: 失敗するテストを先に書く（レジストリと一覧）

**Files:**
- Modify: `src/ocr/engine.rs`（テスト `default_build_registers_only_pp_ocrv6`）
- Modify: `tests/e2e_ocr_engine.rs:21`

- [ ] **Step 1: レジストリのテストを 2 エンジン前提に書き換える**

`src/ocr/engine.rs` の `default_build_registers_only_pp_ocrv6` を次に置き換える。

```rust
    #[test]
    fn default_build_registers_pp_ocrv6_and_orono_tiny() {
        let reg = registry();
        assert_eq!(reg.len(), 2);
        assert_eq!(reg[0].id, DEFAULT_ENGINE_ID);
        assert_eq!(reg[0].variants, &["small", "medium"]);
        assert_eq!(reg[0].default_variant, "medium");
        assert_eq!(reg[1].id, "orono-tiny");
        assert_eq!(reg[1].variants, &["tiny"]);
        assert_eq!(reg[1].default_variant, "tiny");
    }
```

- [ ] **Step 2: 一覧出力の e2e アサーションを書き換える**

`tests/e2e_ocr_engine.rs` の `list_ocr_engines_prints_builtin_engine_without_input` 内の `assert_eq!` を次に置き換える。

```rust
    assert_eq!(
        stdout,
        "pp-ocrv6: variants small, medium (default: medium)\norono-tiny: variants tiny (default: tiny)\n"
    );
```

- [ ] **Step 3: 失敗を確認する**

Run: `cargo test --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml --lib default_build_registers`
Expected: FAIL（`left: 1, right: 2`）

コミットはしない（Task 4 でまとめて緑にする）。

---

### Task 2: 依存を追加し、ネイティブ依存が増えていないことを確認する

**Files:**
- Modify: `Cargo.toml`（`[dependencies]`、`lopdf` と `pure-onnx-ocr` の間）
- Modify: `Cargo.lock`（自動更新）

- [ ] **Step 1: 依存を追加する**

`Cargo.toml` の `[dependencies]` に、`lopdf = "0.47"` の次の行として追加する。

```toml
orono-tiny = "0.1.1"
```

- [ ] **Step 2: ビルドが通ることを確認する**

Run: `cargo build --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml`
Expected: `Finished` で終了する。

- [ ] **Step 3: ネイティブ推論ランタイムが入っていないことを確認する**

Run: `cargo tree --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml -i ort`
Expected: `package ID specification 'ort' did not match any packages` のエラー（= `ort` が依存グラフに無い）。

- [ ] **Step 4: 重複バージョンが無いことを確認する**

Run: `cargo tree --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml -d`
Expected: `tract-onnx`・`image`・`sha2` が重複リストに出ない（出た場合は `Cargo.toml` の要求バージョンを揃えてから進む）。

- [ ] **Step 5: ガードテストを実行する**

Run: `cargo test --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml --test architecture_guard`
Expected: 全件 PASS。

- [ ] **Step 6: Commit**

```bash
git -C /Users/yaar/Playground/pdfukei add Cargo.toml Cargo.lock
git -C /Users/yaar/Playground/pdfukei commit -m "chore: orono-tiny クレートを依存に追加" -- Cargo.toml Cargo.lock
```

---

### Task 3: orono-tiny のモデル解決（`orono_model_store`）

**Files:**
- Modify: `src/ocr/model_store.rs`（`verify_optional_sha256_manifest`、`download_and_verify_atomic` の可視性）
- Create: `src/ocr/orono_model_store.rs`
- Modify: `src/ocr/mod.rs`（`pub mod orono_model_store;`）

- [ ] **Step 1: 共通部品の可視性を上げる**

`src/ocr/model_store.rs` で、次の 2 関数の `fn` を `pub(crate) fn` に変える（`build_http_agent` は既に `pub(crate)`、`compute_file_sha256_hex` は `pub`）。

```rust
pub(crate) fn verify_optional_sha256_manifest(root: &Path) -> Result<()> {
```

```rust
pub(crate) fn download_and_verify_atomic(
    agent: &ureq::Agent,
    url: &str,
    target_path: &Path,
    expected_sha256: &str,
) -> Result<()> {
```

`src/ocr/mod.rs` の `pub mod model_store;` の次の行に追加する。

```rust
pub mod orono_model_store;
```

- [ ] **Step 2: テスト付きでモジュールを作る（実装は未完成のまま、テストから書く）**

`src/ocr/orono_model_store.rs` を次の内容で作る。`resolve_orono_model_dir` は先に `todo!()` ではなく、Step 4 の実装まで含めて書かない。**この Step ではテストモジュールだけを書いて、本体は次の最小スタブにする。**

```rust
//! Orono Tiny model resolution.
//!
//! Search priority mirrors [`super::model_store`]:
//! 1. Explicit `--ocr-model-dir` (strict: never falls back when specified and invalid).
//! 2. `PDFUKEI_OCR_MODEL_DIR` (strict).
//! 3. Bundled `ocr-models/orono-tiny` beside the executable.
//! 4. OS cache `ocr-models/orono-tiny`, downloading the four pinned assets on demand.
//!
//! A directory is accepted when it holds the four files directly or under an `orono-tiny/`
//! subdirectory. Explicit, env and bundled directories are not hashed here: `orono_tiny::OronoOcr`
//! verifies the pinned SHA-256 digests itself when it loads them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::ocr::model_store::{
    ENV_OCR_MODEL_DIR, ModelStoreContext, OcrModelSource, build_http_agent,
    compute_file_sha256_hex, download_and_verify_atomic, verify_optional_sha256_manifest,
};
use crate::{PdfukeiError, Result};

/// Environment variable overriding the Orono Tiny download base URL (mirrors and tests).
pub const ENV_ORONO_MODEL_BASE_URL: &str = "PDFUKEI_ORONO_MODEL_BASE_URL";

/// Immutable Hugging Face commit the pinned digests below were taken from.
pub const ORONO_HF_REVISION: &str = "c099dc2d03286baaf9605e90c12b2843df8b488c";

/// Default download base URL: `{base}/{file_name}` resolves to a pinned asset.
pub const DEFAULT_ORONO_DOWNLOAD_BASE_URL: &str = "https://huggingface.co/Mori-kamiyama/orono-tiny/resolve/c099dc2d03286baaf9605e90c12b2843df8b488c";

/// Subdirectory name used inside bundled, cache and explicit roots.
pub const ORONO_SUBDIR: &str = "orono-tiny";

/// Pinned Orono Tiny model file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OronoAsset {
    pub file_name: &'static str,
    pub sha256_hex: &'static str,
}

/// The four files `OronoOcr::from_dir` requires, with the digests of [`ORONO_HF_REVISION`].
pub const ORONO_ASSETS: [OronoAsset; 4] = [
    OronoAsset {
        file_name: "koume_int8_light.onnx",
        sha256_hex: "a4ff316e1589d714961e9cab3c95c884ecc2a5765f5fad72c517ceaf92b6750e",
    },
    OronoAsset {
        file_name: "kibinago_v_int8.onnx",
        sha256_hex: "fbfe4b4e2830350772d9c169083cddb530f8343672651c5fde6d7fea45d0ef94",
    },
    OronoAsset {
        file_name: "kibinago_h_int8.onnx",
        sha256_hex: "f64c19aed6794bbdde06f903adea7f34d7ea82177d957d68275e6237f7ae7cb6",
    },
    OronoAsset {
        file_name: "vocab.json",
        sha256_hex: "14e1a00790f8665b46f05ed118340a22baa266490b63f48f75a1d9f311c4815e",
    },
];

/// Environment and filesystem inputs for Orono Tiny model resolution.
#[derive(Debug, Clone)]
pub struct OronoStoreContext {
    pub explicit_dir: Option<PathBuf>,
    pub env_dir: Option<PathBuf>,
    pub bundled_dirs: Vec<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    pub download_base_url: String,
    pub allow_download: bool,
    /// Optional `file_name -> sha256_hex` override used only in hermetic tests.
    pub expected_hashes_override: Option<BTreeMap<String, String>>,
}

impl OronoStoreContext {
    /// Construct from the OS environment, sharing directory and offline handling with PP-OCRv6.
    pub fn from_process_env(explicit_dir: Option<PathBuf>) -> Self {
        let common = ModelStoreContext::from_process_env(explicit_dir);
        let download_base_url = std::env::var(ENV_ORONO_MODEL_BASE_URL)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_ORONO_DOWNLOAD_BASE_URL.to_string());
        Self {
            explicit_dir: common.explicit_dir,
            env_dir: common.env_dir,
            bundled_dirs: common.bundled_dirs,
            cache_dir: common.cache_dir,
            download_base_url,
            allow_download: common.allow_download,
            expected_hashes_override: None,
        }
    }
}

/// Directory holding the four model files and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedOronoModel {
    pub dir: PathBuf,
    pub source: OcrModelSource,
}

/// Resolve the directory to pass to `OronoOcr::from_dir`.
pub fn resolve_orono_model_dir(_ctx: &OronoStoreContext) -> Result<ResolvedOronoModel> {
    Err(PdfukeiError::OcrModel("not implemented".to_string()))
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;

    /// Write the four files with distinct payloads; return `file_name -> sha256`.
    fn populate(dir: &Path, tag: &[u8]) -> BTreeMap<String, String> {
        std::fs::create_dir_all(dir).unwrap();
        let mut hashes = BTreeMap::new();
        for asset in &ORONO_ASSETS {
            let mut payload = Vec::from(tag);
            payload.extend_from_slice(asset.file_name.as_bytes());
            let path = dir.join(asset.file_name);
            std::fs::write(&path, &payload).unwrap();
            hashes.insert(
                asset.file_name.to_string(),
                compute_file_sha256_hex(&path).unwrap(),
            );
        }
        hashes
    }

    fn ctx(tmp: &Path) -> OronoStoreContext {
        OronoStoreContext {
            explicit_dir: None,
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: Some(tmp.join("cache")),
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: None,
        }
    }

    #[test]
    fn pinned_assets_are_the_four_files_orono_tiny_loads() {
        let names: Vec<_> = ORONO_ASSETS.iter().map(|a| a.file_name).collect();
        assert_eq!(
            names,
            [
                "koume_int8_light.onnx",
                "kibinago_v_int8.onnx",
                "kibinago_h_int8.onnx",
                "vocab.json"
            ]
        );
        for asset in &ORONO_ASSETS {
            assert_eq!(asset.sha256_hex.len(), 64, "{}", asset.file_name);
            assert!(asset.sha256_hex.chars().all(|c| c.is_ascii_hexdigit()));
        }
        assert!(DEFAULT_ORONO_DOWNLOAD_BASE_URL.ends_with(ORONO_HF_REVISION));
    }

    #[test]
    fn explicit_dir_accepts_flat_and_orono_tiny_subdir_layouts() {
        let tmp = tempfile::tempdir().unwrap();
        let flat = tmp.path().join("flat");
        populate(&flat, b"flat");
        let nested = tmp.path().join("nested");
        populate(&nested.join(ORONO_SUBDIR), b"nested");

        for (root, expected) in [(&flat, flat.clone()), (&nested, nested.join(ORONO_SUBDIR))] {
            let mut c = ctx(tmp.path());
            c.explicit_dir = Some(root.clone());
            let r = resolve_orono_model_dir(&c).unwrap();
            assert_eq!(r.source, OcrModelSource::ExplicitDir);
            assert_eq!(r.dir, expected);
        }
    }

    #[test]
    fn explicit_dir_failure_never_falls_back_to_bundled_or_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let broken = tmp.path().join("broken");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("vocab.json"), b"{}").unwrap();
        let bundled = tmp.path().join("bundled");
        populate(&bundled.join(ORONO_SUBDIR), b"bundled");

        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(broken);
        c.bundled_dirs = vec![bundled];
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(matches!(err, PdfukeiError::OcrModel(_)));
        let msg = err.to_string();
        assert!(msg.contains("--ocr-model-dir"), "{msg}");
        assert!(msg.contains("koume_int8_light.onnx"), "{msg}");
    }

    #[test]
    fn explicit_dir_sha256sums_mismatch_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("bad");
        populate(&dir, b"payload");
        std::fs::write(
            dir.join("SHA256SUMS"),
            "0000000000000000000000000000000000000000000000000000000000000000  vocab.json\n",
        )
        .unwrap();
        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(dir);
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");
    }

    #[test]
    fn missing_explicit_dir_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = ctx(tmp.path());
        c.explicit_dir = Some(tmp.path().join("nope"));
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(err.to_string().contains("does not exist"), "{err}");
    }

    #[test]
    fn priority_explicit_over_env_over_bundled_over_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let explicit = tmp.path().join("explicit");
        let env = tmp.path().join("env");
        let bundled = tmp.path().join("bundled");
        populate(&explicit, b"explicit");
        populate(&env, b"env");
        populate(&bundled.join(ORONO_SUBDIR), b"bundled");
        let cache_hashes = populate(&tmp.path().join("cache").join(ORONO_SUBDIR), b"cache");

        let mut c = ctx(tmp.path());
        c.expected_hashes_override = Some(cache_hashes);
        c.explicit_dir = Some(explicit.clone());
        c.env_dir = Some(env.clone());
        c.bundled_dirs = vec![bundled.clone()];
        let r = resolve_orono_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::ExplicitDir);

        c.explicit_dir = None;
        let r = resolve_orono_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::EnvDir);
        assert_eq!(r.dir, env);

        c.env_dir = None;
        let r = resolve_orono_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::Bundled);
        assert_eq!(r.dir, bundled.join(ORONO_SUBDIR));

        c.bundled_dirs = vec![tmp.path().join("no_bundled")];
        let r = resolve_orono_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::Cache);
        assert_eq!(r.dir, tmp.path().join("cache").join(ORONO_SUBDIR));
    }

    #[test]
    fn offline_mode_rejects_unverified_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let c = ctx(tmp.path());
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(err.to_string().contains("offline mode is active"), "{err}");
    }

    /// Serve `<root>/<file>` for `GET /<file>`, handling at most `max_requests` connections.
    fn serve(root: PathBuf, max_requests: usize) -> (std::net::SocketAddr, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming().take(max_requests) {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    break;
                }
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                        break;
                    }
                }
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let name = path.trim_start_matches('/');
                match std::fs::read(root.join(name)) {
                    Ok(body) => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&body);
                    }
                    Err(_) => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
            }
        });
        (addr, handle)
    }

    #[test]
    fn download_verifies_sha256_purges_on_mismatch_then_succeeds() {
        let tmp = tempfile::tempdir().unwrap();
        let server_root = tmp.path().join("server");
        let valid = populate(&server_root, b"srv");
        // Case A fails on the first asset (1 request); case B downloads all four (4 requests).
        let (addr, handle) = serve(server_root, 5);

        // Case A: a wrong expected digest fails and leaves nothing behind.
        let bad_cache = tmp.path().join("bad_cache");
        let mut wrong = valid.clone();
        wrong.insert("koume_int8_light.onnx".to_string(), "f".repeat(64));
        let mut c = ctx(tmp.path());
        c.cache_dir = Some(bad_cache.clone());
        c.download_base_url = format!("http://{addr}");
        c.allow_download = true;
        c.expected_hashes_override = Some(wrong);
        let err = resolve_orono_model_dir(&c).unwrap_err();
        assert!(err.to_string().contains("SHA-256 verification failed"), "{err}");
        let leftovers: Vec<_> = std::fs::read_dir(bad_cache.join(ORONO_SUBDIR))
            .map(|rd| rd.filter_map(|e| e.ok()).collect())
            .unwrap_or_default();
        assert!(leftovers.is_empty(), "no .part or final file may remain: {leftovers:?}");

        // Case B: valid digests download and verify all four files.
        let good_cache = tmp.path().join("good_cache");
        let mut c = ctx(tmp.path());
        c.cache_dir = Some(good_cache.clone());
        c.download_base_url = format!("http://{addr}");
        c.allow_download = true;
        c.expected_hashes_override = Some(valid);
        let r = resolve_orono_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::Cache);
        for asset in &ORONO_ASSETS {
            assert!(r.dir.join(asset.file_name).is_file(), "{}", asset.file_name);
        }
        let _ = handle.join();
    }

    #[test]
    fn verified_cache_is_reused_without_network() {
        let tmp = tempfile::tempdir().unwrap();
        let hashes = populate(&tmp.path().join("cache").join(ORONO_SUBDIR), b"cached");
        let mut c = ctx(tmp.path());
        c.expected_hashes_override = Some(hashes);
        let r = resolve_orono_model_dir(&c).unwrap();
        assert_eq!(r.source, OcrModelSource::Cache);
    }

    #[test]
    fn unused_imports_stay_referenced() {
        // Keeps `Duration`/`build_http_agent`/`download_and_verify_atomic`/`verify_optional_sha256_manifest`
        // wired to the implementation step; replaced when the resolver is implemented.
        let _ = (Duration::from_secs(1), ENV_OCR_MODEL_DIR);
        let _ = (
            build_http_agent as fn(Duration) -> ureq::Agent,
            verify_optional_sha256_manifest as fn(&Path) -> Result<()>,
        );
    }
}
```

- [ ] **Step 3: テストが失敗することを確認する**

Run: `cargo test --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml --lib orono_model_store`
Expected: ビルドは通り、`pinned_assets_are_the_four_files_orono_tiny_loads` 以外が FAIL（`not implemented`）。

- [ ] **Step 4: 解決ロジックを実装する**

`src/ocr/orono_model_store.rs` の `resolve_orono_model_dir` のスタブを次で置き換え、直前に補助関数を追加する。あわせて、末尾のテスト `unused_imports_stay_referenced` を削除する（実装が各 import を使うようになるため）。

```rust
fn has_all_assets(dir: &Path) -> bool {
    ORONO_ASSETS.iter().all(|a| dir.join(a.file_name).is_file())
}

/// `root` itself, or `root/orono-tiny`, whichever holds the four files.
fn find_layout(root: &Path) -> Option<PathBuf> {
    if has_all_assets(root) {
        return Some(root.to_path_buf());
    }
    let sub = root.join(ORONO_SUBDIR);
    has_all_assets(&sub).then_some(sub)
}

fn validate_files(dir: &Path) -> Result<()> {
    for asset in &ORONO_ASSETS {
        let path = dir.join(asset.file_name);
        let meta = std::fs::metadata(&path).map_err(|e| {
            PdfukeiError::OcrModel(format!(
                "Missing required orono-tiny model file '{}': {e}",
                path.display()
            ))
        })?;
        if !meta.is_file() || meta.len() == 0 {
            return Err(PdfukeiError::OcrModel(format!(
                "Model file '{}' is empty or not a regular file",
                path.display()
            )));
        }
    }
    Ok(())
}

fn validate_explicit_or_env_dir(root: &Path, label: &str) -> Result<PathBuf> {
    if !root.exists() {
        return Err(PdfukeiError::OcrModel(format!(
            "{label} directory '{}' does not exist",
            root.display()
        )));
    }
    if !root.is_dir() {
        return Err(PdfukeiError::OcrModel(format!(
            "{label} path '{}' is not a directory",
            root.display()
        )));
    }
    verify_optional_sha256_manifest(root)?;
    let dir = find_layout(root).ok_or_else(|| {
        PdfukeiError::OcrModel(format!(
            "{label} '{}' does not contain the orono-tiny model files ({}), directly or under '{ORONO_SUBDIR}/'",
            root.display(),
            ORONO_ASSETS.map(|a| a.file_name).join(", "),
        ))
    })?;
    validate_files(&dir)?;
    Ok(dir)
}

fn ensure_cached(cache_root: &Path, ctx: &OronoStoreContext) -> Result<ResolvedOronoModel> {
    let dir = cache_root.join(ORONO_SUBDIR);
    let base_url = ctx.download_base_url.trim_end_matches('/');
    let mut agent: Option<ureq::Agent> = None;

    for asset in &ORONO_ASSETS {
        let expected_sha = ctx
            .expected_hashes_override
            .as_ref()
            .and_then(|m| m.get(asset.file_name).map(String::as_str))
            .unwrap_or(asset.sha256_hex);
        let target = dir.join(asset.file_name);

        if target.is_file()
            && let Ok(actual) = compute_file_sha256_hex(&target)
            && actual.eq_ignore_ascii_case(expected_sha)
        {
            continue;
        }

        if !ctx.allow_download {
            return Err(PdfukeiError::OcrModel(format!(
                "Cached OCR model file '{}' is missing or unverified and offline mode is active",
                target.display()
            )));
        }

        std::fs::create_dir_all(&dir).map_err(|e| {
            PdfukeiError::OcrModel(format!(
                "Failed to create model cache directory '{}': {e}",
                dir.display()
            ))
        })?;
        let http = agent.get_or_insert_with(|| build_http_agent(Duration::from_secs(120)));
        let url = format!("{base_url}/{}", asset.file_name);
        download_and_verify_atomic(http, &url, &target, expected_sha)?;
    }

    validate_files(&dir)?;
    Ok(ResolvedOronoModel {
        dir,
        source: OcrModelSource::Cache,
    })
}

/// Resolve the directory to pass to `OronoOcr::from_dir`.
pub fn resolve_orono_model_dir(ctx: &OronoStoreContext) -> Result<ResolvedOronoModel> {
    if let Some(dir) = &ctx.explicit_dir {
        return Ok(ResolvedOronoModel {
            dir: validate_explicit_or_env_dir(dir, "--ocr-model-dir")?,
            source: OcrModelSource::ExplicitDir,
        });
    }
    if let Some(dir) = &ctx.env_dir {
        return Ok(ResolvedOronoModel {
            dir: validate_explicit_or_env_dir(dir, ENV_OCR_MODEL_DIR)?,
            source: OcrModelSource::EnvDir,
        });
    }
    for root in &ctx.bundled_dirs {
        if let Some(dir) = find_layout(root)
            && validate_files(&dir).is_ok()
            && verify_optional_sha256_manifest(&dir).is_ok()
        {
            return Ok(ResolvedOronoModel {
                dir,
                source: OcrModelSource::Bundled,
            });
        }
    }
    let cache_root = ctx.cache_dir.as_ref().ok_or_else(|| {
        PdfukeiError::OcrModel(
            "Could not determine OS cache directory; specify --ocr-model-dir explicitly"
                .to_string(),
        )
    })?;
    ensure_cached(cache_root, ctx)
}
```

- [ ] **Step 5: テストが通ることを確認する**

Run: `cargo test --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml --lib orono_model_store`
Expected: 9 件すべて PASS。

- [ ] **Step 6: 既存の PP-OCRv6 のモデルストアが壊れていないことを確認する**

Run: `cargo test --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml --lib model_store`
Expected: 全件 PASS。

- [ ] **Step 7: Commit**

```bash
git -C /Users/yaar/Playground/pdfukei add src/ocr/model_store.rs src/ocr/orono_model_store.rs src/ocr/mod.rs
git -C /Users/yaar/Playground/pdfukei commit -m "feat: orono-tiny のモデル解決と SHA-256 検証付き取得を追加" -- src/ocr/model_store.rs src/ocr/orono_model_store.rs src/ocr/mod.rs
```

---

### Task 4: アダプタとレジストリ登録

**Files:**
- Create: `src/ocr/engines/orono_tiny.rs`
- Modify: `src/ocr/engines/mod.rs`
- Modify: `src/ocr/engine.rs`（`registry()`）

- [ ] **Step 1: 変換の単体テストを書く（スタブ付き）**

`src/ocr/engines/orono_tiny.rs` を次の内容で作る。`to_raw_line` はまだスタブ。

```rust
//! Orono Tiny engine backed by the `orono-tiny` crate (`tract` runtime, pure Rust).

use image::DynamicImage;
use orono_tiny::{OronoConfig, OronoOcr, TextLine};

use crate::ocr::engine::EngineDescriptor;
use crate::ocr::model_store::OcrModelSource;
use crate::ocr::orono_model_store::{OronoStoreContext, resolve_orono_model_dir};
use crate::ocr::{OcrBackend, OcrOptions, OcrRawLine};
use crate::{PdfukeiError, Result};

/// Registry id of this engine.
pub const ENGINE_ID: &str = "orono-tiny";

/// The only model variant upstream publishes.
pub const VARIANT: &str = "tiny";

/// Registry entry for Orono Tiny.
pub const DESCRIPTOR: EngineDescriptor = EngineDescriptor {
    id: ENGINE_ID,
    variants: &[VARIANT],
    default_variant: VARIANT,
    build: build_backend,
};

fn build_backend(options: &OcrOptions, _variant: &str) -> Result<Box<dyn OcrBackend>> {
    let ctx = OronoStoreContext::from_process_env(options.model_dir.clone());
    let resolved = resolve_orono_model_dir(&ctx)?;
    Ok(Box::new(OronoBackend::from_dir(
        &resolved.dir,
        resolved.source,
    )?))
}

/// `OcrBackend` over one [`OronoOcr`] instance reused across pages.
pub struct OronoBackend {
    ocr: OronoOcr,
    source: OcrModelSource,
    warmed_up: bool,
}

impl OronoBackend {
    /// Load the four model files from `dir` (digests are verified by `orono-tiny`).
    pub fn from_dir(dir: &std::path::Path, source: OcrModelSource) -> Result<Self> {
        let ocr = OronoOcr::from_dir(dir, OronoConfig::default()).map_err(|e| {
            PdfukeiError::OcrModel(format!("Failed to initialize orono-tiny: {e}"))
        })?;
        Ok(Self {
            ocr,
            source,
            warmed_up: false,
        })
    }
}

/// Convert one upstream line into the engine-neutral raw line.
pub fn to_raw_line(_line: TextLine) -> OcrRawLine {
    OcrRawLine {
        text: String::new(),
        confidence: 0.0,
        quad: [[0.0; 2]; 4],
        polygon: Vec::new(),
    }
}

impl OcrBackend for OronoBackend {
    fn model_source(&self) -> OcrModelSource {
        self.source
    }

    fn engine_id(&self) -> &str {
        ENGINE_ID
    }

    fn model_variant(&self) -> &str {
        VARIANT
    }

    fn warmup_once(&mut self, _width: u32, _height: u32) -> Result<()> {
        // The detector always letterboxes onto a fixed 1024x1024 canvas, so the page size is irrelevant.
        if !self.warmed_up {
            self.ocr
                .warmup()
                .map_err(|e| PdfukeiError::OcrInference(format!("OCR engine warmup failed: {e}")))?;
            self.warmed_up = true;
        }
        Ok(())
    }

    fn recognize_image(&mut self, image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
        let lines = self
            .ocr
            .recognize(image)
            .map_err(|e| PdfukeiError::OcrInference(e.to_string()))?;
        Ok(lines.into_iter().map(to_raw_line).collect())
    }
}

#[cfg(test)]
mod tests {
    use orono_tiny::Orientation;

    use super::*;

    fn sample_line(polygon: Vec<[f32; 2]>) -> TextLine {
        TextLine {
            text: "縦書き".to_string(),
            orientation: Orientation::Vertical,
            quad: [[10.0, 20.0], [30.0, 20.0], [30.0, 120.0], [10.0, 120.0]],
            polygon,
            detection_score: 0.9,
            recognition_confidence: 0.75,
        }
    }

    #[test]
    fn descriptor_offers_only_the_tiny_variant() {
        assert_eq!(DESCRIPTOR.id, "orono-tiny");
        assert_eq!(DESCRIPTOR.variants, &["tiny"]);
        assert_eq!(DESCRIPTOR.default_variant, "tiny");
    }

    #[test]
    fn to_raw_line_maps_text_confidence_quad_and_polygon() {
        let polygon = vec![
            [9.0, 19.0],
            [31.0, 19.0],
            [31.0, 121.0],
            [9.0, 121.0],
            [9.0, 70.0],
        ];
        let raw = to_raw_line(sample_line(polygon.clone()));
        assert_eq!(raw.text, "縦書き");
        assert_eq!(raw.confidence, f64::from(0.75_f32));
        assert_eq!(
            raw.quad,
            [[10.0, 20.0], [30.0, 20.0], [30.0, 120.0], [10.0, 120.0]]
        );
        let expected: Vec<[f64; 2]> = polygon
            .iter()
            .map(|&[x, y]| [f64::from(x), f64::from(y)])
            .collect();
        assert_eq!(raw.polygon, expected);
    }

    #[test]
    fn to_raw_line_falls_back_to_quad_when_polygon_is_degenerate() {
        let raw = to_raw_line(sample_line(vec![[1.0, 2.0], [3.0, 4.0]]));
        assert_eq!(raw.polygon.len(), 4);
        assert_eq!(raw.polygon, raw.quad.to_vec());
    }
}
```

`src/ocr/engines/mod.rs` を次にする。

```rust
//! Concrete OCR engine implementations registered in [`super::engine::registry`].

pub mod orono_tiny;
pub mod pp_ocrv6;
```

- [ ] **Step 2: テストが失敗することを確認する**

Run: `cargo test --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml --lib orono_tiny`
Expected: `to_raw_line_maps_text_confidence_quad_and_polygon` と `to_raw_line_falls_back_to_quad_when_polygon_is_degenerate` が FAIL、`descriptor_offers_only_the_tiny_variant` は PASS。

- [ ] **Step 3: 変換を実装する**

`to_raw_line` を次で置き換える。

```rust
pub fn to_raw_line(line: TextLine) -> OcrRawLine {
    let quad = line.quad.map(|[x, y]| [f64::from(x), f64::from(y)]);
    let mut polygon: Vec<[f64; 2]> = line
        .polygon
        .iter()
        .map(|&[x, y]| [f64::from(x), f64::from(y)])
        .collect();
    // A contour below 4 points cannot outline a line; the rotated quad always can.
    if polygon.len() < 4 {
        polygon = quad.to_vec();
    }
    OcrRawLine {
        text: line.text,
        confidence: f64::from(line.recognition_confidence),
        quad,
        polygon,
    }
}
```

- [ ] **Step 4: レジストリに登録する**

`src/ocr/engine.rs` の `registry()` を次にする。

```rust
pub fn registry() -> Vec<EngineDescriptor> {
    vec![
        super::engines::pp_ocrv6::DESCRIPTOR,
        super::engines::orono_tiny::DESCRIPTOR,
    ]
}
```

- [ ] **Step 5: テストが通ることを確認する**

Run: `cargo test --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml --lib`
Expected: 全件 PASS（Task 1 のレジストリのテストを含む）。

Run: `cargo test --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml --test e2e_ocr_engine`
Expected: 全件 PASS（一覧出力が 2 行になる）。

- [ ] **Step 6: Commit**

```bash
git -C /Users/yaar/Playground/pdfukei add src/ocr/engines/orono_tiny.rs src/ocr/engines/mod.rs src/ocr/engine.rs tests/e2e_ocr_engine.rs
git -C /Users/yaar/Playground/pdfukei commit -m "feat: orono-tiny OCR エンジンをレジストリに追加" -- src/ocr/engines/orono_tiny.rs src/ocr/engines/mod.rs src/ocr/engine.rs tests/e2e_ocr_engine.rs
```

---

### Task 5: 実モデルの e2e（環境変数が無ければスキップ）

**Files:**
- Create: `tests/e2e_orono_tiny.rs`

`PDFUKEI_TEST_ORONO_MODEL_DIR` に、4 ファイルを置いたディレクトリ（`hf download Mori-kamiyama/orono-tiny koume_int8_light.onnx kibinago_v_int8.onnx kibinago_h_int8.onnx vocab.json --local-dir <DIR>` で取得）を指定すると実行する。

- [ ] **Step 1: e2e を書く**

```rust
//! Real-model e2e for the `orono-tiny` engine.
//!
//! Needs the ~22 MB model files, so it runs only when `PDFUKEI_TEST_ORONO_MODEL_DIR` points at a
//! directory holding them; otherwise each test returns early. The synthetic PP-OCRv6 ONNX
//! fixtures cannot stand in because `orono-tiny` verifies the pinned SHA-256 digests on load.

use std::path::PathBuf;
use std::process::Command;

#[path = "common_ocr_model.rs"]
mod common_ocr_model;

use common_ocr_model::build_spread_scan_pdf;
use image::{DynamicImage, RgbImage};
use pdfukei::ocr::OcrBackend;
use pdfukei::ocr::model_store::OcrModelSource;

fn model_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("PDFUKEI_TEST_ORONO_MODEL_DIR").map(PathBuf::from);
    if dir.is_none() {
        eprintln!("skipped: set PDFUKEI_TEST_ORONO_MODEL_DIR to run the orono-tiny e2e");
    }
    dir
}

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

#[test]
fn cli_runs_orono_tiny_with_explicit_model_dir() {
    let Some(model_dir) = model_dir() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let pdf = tmp.path().join("spread.pdf");
    std::fs::write(&pdf, build_spread_scan_pdf()).unwrap();

    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-engine",
            "orono-tiny",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--direction",
            "ltr",
            "--dry-run",
            "--format",
            "json",
            pdf.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON on stdout");
    assert_eq!(json["output_pages"], 2);
    assert_eq!(json["ocr"]["engine"], "orono-tiny");
    assert_eq!(json["ocr"]["model"], "tiny");
    assert_eq!(json["ocr"]["model_source"], "explicit_dir");
}

#[test]
fn backend_warmup_is_idempotent_and_ignores_page_size() {
    let Some(model_dir) = model_dir() else { return };
    let mut backend = pdfukei::ocr::engines::orono_tiny::OronoBackend::from_dir(
        &model_dir,
        OcrModelSource::ExplicitDir,
    )
    .expect("load real models");
    backend.warmup_once(100, 100).unwrap();
    backend.warmup_once(4000, 3000).unwrap();
    let blank = DynamicImage::ImageRgb8(RgbImage::from_pixel(640, 480, image::Rgb([255, 255, 255])));
    let lines = backend.recognize_image(&blank).unwrap();
    assert!(lines.is_empty(), "blank page must yield no lines: {lines:?}");
}

#[test]
fn unsupported_variant_lists_tiny() {
    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_OCR_ENGINE")
        .args([
            "--ocr",
            "--ocr-engine",
            "orono-tiny",
            "--ocr-model",
            "large",
            "missing.pdf",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("does not support model variant 'large'"),
        "{stderr}"
    );
    assert!(stderr.contains("supported: tiny"), "{stderr}");
}
```

注: `image` は `png` feature のみで `RgbImage` / `Rgb` は使える。`unsupported_variant_lists_tiny` はモデル不要のため、環境変数が無くても実行される。

- [ ] **Step 2: モデルなしで実行し、スキップとモデル不要のテストが通ることを確認する**

Run: `cargo test --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml --test e2e_orono_tiny`
Expected: 3 件 PASS（うち 2 件はスキップ表示）。

- [ ] **Step 3: 実モデルで実行する（手元のみ）**

```bash
hf download Mori-kamiyama/orono-tiny koume_int8_light.onnx kibinago_v_int8.onnx kibinago_h_int8.onnx vocab.json --local-dir /tmp/orono-tiny-models
```

Run: `env PDFUKEI_TEST_ORONO_MODEL_DIR=/tmp/orono-tiny-models cargo test --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml --test e2e_orono_tiny -- --nocapture`
Expected: 3 件 PASS。上流の公式ダイジェストと pdfukei 側の固定値が一致していれば、実モデルの読み込みが成功する。

さらに、取得経路（キャッシュダウンロード）を実ネットワークで確認する。

Run: `env PDFUKEI_OCR_MODEL_DIR= HOME=/tmp/orono-home XDG_CACHE_HOME=/tmp/orono-cache cargo run --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml -- --ocr --ocr-engine orono-tiny --dry-run --format json /tmp/orono-spread.pdf`
Expected: `/tmp/orono-cache/pdfukei/ocr-models/orono-tiny/` に 4 ファイルが保存され、`ocr.model_source` が `cache`。（`/tmp/orono-spread.pdf` は任意のスキャン PDF で良い。）

- [ ] **Step 4: Commit**

```bash
git -C /Users/yaar/Playground/pdfukei add tests/e2e_orono_tiny.rs
git -C /Users/yaar/Playground/pdfukei commit -m "test: orono-tiny の実モデル e2e を追加" -- tests/e2e_orono_tiny.rs
```

---

### Task 6: GUI のエラー文言をテストで固定する

**Files:**
- Modify: `gui/src-tauri/src/main.rs`（`mod tests`、1395 行付近以降）

- [ ] **Step 1: テストを書く**

`gui/src-tauri/src/main.rs` の `mod tests` 内に追加する。

```rust
    #[test]
    fn unsupported_variant_message_lists_the_engines_own_variants() {
        let msg = format_gui_error(PdfukeiError::UnsupportedOcrModel {
            engine: "orono-tiny".to_string(),
            variant: "large".to_string(),
            supported: "tiny".to_string(),
        });
        assert!(msg.contains("orono-tiny"), "{msg}");
        assert!(msg.contains("supported: tiny"), "{msg}");
        assert!(!msg.contains("small / medium"), "{msg}");
    }

    #[test]
    fn gui_lists_orono_tiny_alongside_pp_ocrv6() {
        let ids: Vec<String> = list_ocr_engines().into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["pp-ocrv6", "orono-tiny"]);
    }
```

`OcrEngineInfo` のフィールド名が `id` でない場合は、`list_ocr_engines` の戻り値の定義（`main.rs:136-150` 付近）に合わせる。

- [ ] **Step 2: テストを実行する**

Run: `cargo test --manifest-path /Users/yaar/Playground/pdfukei/gui/src-tauri/Cargo.toml unsupported_variant_message gui_lists_orono_tiny`
Expected: 2 件 PASS（`other.to_string()` が `UnsupportedOcrModel` の文言をそのまま返し、レジストリは Task 4 で 2 エンジンになっている）。

- [ ] **Step 3: Commit**

```bash
git -C /Users/yaar/Playground/pdfukei add gui/src-tauri/src/main.rs
git -C /Users/yaar/Playground/pdfukei commit -m "test(gui): orono-tiny のエンジン一覧と variant エラー文言を固定" -- gui/src-tauri/src/main.rs
```

---

### Task 7: ヘルプ・README・docs・CHANGELOG の同期

**Files:**
- Modify: `src/cli.rs:118`、`src/cli.rs:134`
- Modify: `README.md`（オプション表の `--ocr`、`--ocr-model`、`--ocr-model-dir` の行）
- Modify: `docs/cli.html`、`docs/en/cli.html`
- Modify: `CHANGELOG.md`（`## [Unreleased]`）

- [ ] **Step 1: CLI ヘルプの文言を更新する**

`src/cli.rs` の 118 行付近。

```rust
    /// Run on-device Japanese OCR on each output page (engine: --ocr-engine)
```

134 行付近。

```rust
    /// Explicit directory containing the selected engine's ONNX models (PP-OCRv6: `det/` and `rec/`; orono-tiny: the four model files)
```

- [ ] **Step 2: README のオプション表を更新する**

`README.md` の次の 3 行を置き換える。

`--ocr` の行:

```
| `--ocr` | `false` | オンデバイス日本語 OCR を各出力ページに実行（エンジンは `--ocr-engine`。`--dry-run --format json` で抽出結果を確認可） |
```

`--ocr-model` の行:

```
| `--ocr-model <VARIANT>` | エンジン既定 | 選択したエンジン内のモデルバリアント（`pp-ocrv6` は `medium`: 約139MB・既定の高精度 / `small`: 約31MB・軽量。`orono-tiny` は `tiny` のみ: 約22MB・縦書き横書き混在向け） |
```

`--ocr-model-dir` の行:

```
| `--ocr-model-dir <DIR>` | (なし) | 選択中エンジンの ONNX モデル入りディレクトリを明示指定（`pp-ocrv6` は `det/` と `rec/`、`orono-tiny` は 4 ファイル（`koume_int8_light.onnx` `kibinago_v_int8.onnx` `kibinago_h_int8.onnx` `vocab.json`）を直接、または `orono-tiny/` 配下に配置。未指定時は同梱→OS標準キャッシュの順に探索し、初回はダウンロードして SHA-256 を検証） |
```

- [ ] **Step 3: docs の HTML を更新する**

`docs/cli.html` の `--ocr` 行の説明（168 行付近）を次にする。

```html
<td>オンデバイス日本語 OCR を各出力ページに実行（エンジンは --ocr-engine。--dry-run --format json で抽出結果を確認可）</td>
```

`--ocr-model` の説明（183 行付近）。

```html
<td>選択したエンジン内のモデルバリアント（pp-ocrv6: medium 約139MB・既定の高精度 / small 約31MB・軽量。orono-tiny: tiny のみ 約22MB・縦書き横書き混在向け）</td>
```

`--ocr-model-dir` の説明（188 行付近）。

```html
<td>選択中エンジンの ONNX モデル入りディレクトリを明示指定（pp-ocrv6 は det/ と rec/、orono-tiny は 4 ファイルを直接、または orono-tiny/ 配下に配置。未指定時は同梱→OS標準キャッシュの順に探索し、初回はダウンロードして SHA-256 を検証）</td>
```

`docs/en/cli.html` の `--ocr` 説明（168 行付近）。

```html
<td>Run on-device Japanese OCR on each output page (engine: --ocr-engine; inspect with --dry-run --format json)</td>
```

`--ocr-model` の説明（183 行付近）。

```html
<td>Model variant within the selected engine (pp-ocrv6: medium ~139MB, default higher accuracy / small ~31MB, lightweight; orono-tiny: tiny only, ~22MB, for mixed vertical and horizontal text)</td>
```

`--ocr-model-dir` の説明（188 行付近）。

```html
<td>Explicit directory with the selected engine's ONNX models (pp-ocrv6: det/ and rec/; orono-tiny: the four model files, directly or under orono-tiny/; otherwise bundled then OS cache, downloading and verifying SHA-256 on first use)</td>
```

- [ ] **Step 4: CHANGELOG を更新する**

`CHANGELOG.md` の `## [Unreleased]` の直下に追加する。

```markdown

### Added
- OCR エンジン `orono-tiny`（縦書き・横書き混在向けの日本語 OCR、純 Rust・`tract` 推論）。`--ocr-engine orono-tiny` で選択でき、`--list-ocr-engines` と GUI のエンジン選択にも表示される。モデル 4 ファイル（約22MB）は初回に固定リビジョンから取得して SHA-256 を検証し、OS 標準キャッシュに保存する。`--ocr-model-dir` での明示指定、`PDFUKEI_ORONO_MODEL_BASE_URL` でのミラー指定にも対応する。既定エンジンは引き続き `pp-ocrv6`
```

- [ ] **Step 5: パリティテストとドキュメントテストを実行する**

Run: `cargo test --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml --test cli_help_parity --test docs_site`
Expected: 全件 PASS。

- [ ] **Step 6: Commit**

```bash
git -C /Users/yaar/Playground/pdfukei add src/cli.rs README.md docs/cli.html docs/en/cli.html CHANGELOG.md
git -C /Users/yaar/Playground/pdfukei commit -m "docs: orono-tiny エンジンをヘルプ・README・CHANGELOG に反映" -- src/cli.rs README.md docs/cli.html docs/en/cli.html CHANGELOG.md
```

---

### Task 8: 全体検証と PBI の整合

**Files:**
- Modify: `pbi/2026-12-12-01-feat-orono-tiny-ocr-engine.md`

- [ ] **Step 1: CI 相当を通す**

Run: `make -C /Users/yaar/Playground/pdfukei ci`
Expected: fmt / clippy `-D warnings` / test / e2e がすべて PASS。fmt で差分が出た場合は `cargo fmt --manifest-path /Users/yaar/Playground/pdfukei/Cargo.toml` を実行して、変更を該当ファイルのコミットに含める。clippy の警告（`orono_model_store.rs` の長い引数、未使用 import など）は、その場で直す。

- [ ] **Step 2: PBI の手順 5 を実態に合わせる**

`pbi/2026-12-12-01-feat-orono-tiny-ocr-engine.md` の「実装手順」5（GUI のエラー文言を組み立て直す）を次に置き換える。

```markdown
5. GUI の variant エラーが `UnsupportedOcrModel`（エンジンが返す対応 variant 一覧つき）で報告され、`InvalidOcrModel` の文言（small / medium）に到達しないことを、`gui/src-tauri/src/main.rs` のテストで固定する。
```

- [ ] **Step 3: PBI の受け入れ基準にチェックを入れて確認する**

PBI 01 の受け入れ基準を 1 行ずつ見直し、実装済みのものに `[x]` を付ける。

- [ ] **Step 4: Commit**

```bash
git -C /Users/yaar/Playground/pdfukei add pbi/2026-12-12-01-feat-orono-tiny-ocr-engine.md
git -C /Users/yaar/Playground/pdfukei commit -m "docs: PBI 01 の手順と受け入れ基準を実装に合わせて更新" -- pbi/2026-12-12-01-feat-orono-tiny-ocr-engine.md
```

---

## セルフレビュー

**設計との対応**

| 設計の項目 | タスク |
|---|---|
| エンジン `orono-tiny` / variant `tiny` / レジストリ登録 | Task 4 |
| `TextLine` から `OcrRawLine` への変換 | Task 4 |
| `warmup_once` が引数を無視して 1 回だけ実行 | Task 4、Task 5（実モデル） |
| 依存は `tract` のみ・`ort` / `download` を使わない | Task 2 |
| モデル 4 ファイルの取得・SHA-256 検証・キャッシュ・`--ocr-model-dir` | Task 3 |
| 単体・統合・e2e・ガードのテスト | Task 1、3、4、5、6 |
| README・CHANGELOG・docs の同期 | Task 7 |
| 既定エンジンの変更・GUI の初回選択・同梱 | 対象外（PBI 02） |

**既知の制約**
- pdfukei 側の固定ダイジェストは上流と二重管理になる。上流のダイジェストは `pub(crate)` で参照できないため、実モデルの e2e（Task 5）が読み込み時の上流検証でずれを検出する。
- Task 5 の実モデル e2e は CI では実行されない（環境変数なしでスキップ）。リリース前に手元で実行する。
