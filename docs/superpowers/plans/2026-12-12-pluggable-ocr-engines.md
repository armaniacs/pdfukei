# OCR エンジンのプラガブル化 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** OCR エンジンをレジストリ経由で選択可能にし、CLI（`--ocr-engine`）と GUI（エンジン／モデルのドロップダウン）から切り替えられるようにする。既定ビルドの挙動・出力は後方互換のまま。

**Architecture:** 既存の `OcrBackend` トレイトを推論境界として維持し、`src/ocr/engine.rs` に `EngineDescriptor` のレジストリとファクトリ（`build_backend`）を追加する。`PureOnnxOcrBackend` は `src/ocr/engines/pp_ocrv6.rs` へ移し、CLI・GUI は `Box<dyn OcrBackend>` だけを扱う。

**Tech Stack:** Rust 2024 (workspace: `pdfukei` + `gui/src-tauri`), clap 4 derive, Tauri, ゼロビルド ES module フロント（`gui/dist`）, `node --test`。

**Spec:** `docs/superpowers/specs/2026-12-12-pluggable-ocr-engines-design.md`

## 設計メモ（spec からの差分）

- `src/ocr/model_store.rs` は移動しない。`tests/model_manifest_parity.rs` などが `pdfukei::ocr::model_store` を参照しており、パス変更の利益がないため。PP-OCRv6 専用であることは doc コメントで明示済み。
- エンジン一覧は `--ocr-engine list` ではなく `--list-ocr-engines` フラグにする。`INPUT` が必須引数のため、`--ocr-engine list` だと入力ファイルなしで実行できない。`INPUT` は `required_unless_present = "list_ocr_engines"` にする。
- 「未組み込みエンジン」専用のエラー型は作らない（既定ビルドに該当エンジンが存在しないため）。`UnknownOcrEngine` のメッセージに「他のエンジンは対応する cargo feature 付きのビルドが必要」と明記する。

## File Structure

| ファイル | 役割 | 操作 |
| --- | --- | --- |
| `src/error.rs` | `UnknownOcrEngine` / `UnsupportedOcrModel` を追加 | Modify |
| `src/ocr/engine.rs` | `EngineDescriptor`、`registry()`、`resolve_engine`、`build_backend(_in)`、`format_engine_list`、テスト用ダミーエンジン | Create |
| `src/ocr/engines/mod.rs` | エンジン実装のモジュール宣言 | Create |
| `src/ocr/engines/pp_ocrv6.rs` | `PureOnnxOcrBackend` と PP-OCRv6 の `DESCRIPTOR` | Create |
| `src/ocr/mod.rs` | `OcrOptions` / `OcrDocumentResult` / `OcrBackend` の変更、旧 `PureOnnxOcrBackend` の削除 | Modify |
| `src/cli.rs` | `--ocr-engine`、`--ocr-model`（文字列化）、`--list-ocr-engines` | Modify |
| `src/main.rs` | `Box<dyn OcrBackend>` 化、エンジン一覧表示 | Modify |
| `gui/src-tauri/src/main.rs` | `GuiOcrOptions.engine`、`list_ocr_engines` コマンド | Modify |
| `gui/dist/ai_metadata.js` | `engine` 設定、`reconcileOcrSettings`、IPC ビルダー | Modify |
| `gui/dist/app.js`, `gui/dist/index.html` | エンジン／モデルのドロップダウン | Modify |
| `gui/tests/ai_metadata.test.mjs` | JS 側のテスト | Modify |
| `tests/e2e_ocr_engine.rs` | CLI のエンジン選択 E2E | Create |
| `tests/e2e_ocr.rs`, `tests/architecture_guard.rs` | `engine` 出力の回帰、ネイティブ推論ランタイムのガード | Modify |
| `README.md`, `docs/cli.html`, `docs/en/cli.html`, `CHANGELOG.md` | オプション表と変更履歴 | Modify |

---

### Task 1: コア（レジストリ・`OcrOptions`・結果型）と呼び出し側の機械的追従

挙動を変えずに構造だけ差し替える。完了時点で `cargo test --workspace` が通る。

**Files:**
- Modify: `src/error.rs`
- Create: `src/ocr/engine.rs`, `src/ocr/engines/mod.rs`, `src/ocr/engines/pp_ocrv6.rs`
- Modify: `src/ocr/mod.rs`, `src/cli.rs`, `src/main.rs`, `gui/src-tauri/src/main.rs`
- Test: `src/ocr/engine.rs`（内蔵）、`src/ocr/mod.rs`（内蔵）

- [ ] **Step 1: エラー型を追加する**

`src/error.rs` の `InvalidOcrModel` の直後に追加する。

```rust
    /// `--ocr-engine` names an engine that is not compiled into this build.
    #[error("Unknown OCR engine '{id}' (available: {available}; other engines require a build with their cargo feature enabled)")]
    UnknownOcrEngine { id: String, available: String },

    /// The model variant is not offered by the selected OCR engine.
    #[error("OCR engine '{engine}' does not support model variant '{variant}' (supported: {supported})")]
    UnsupportedOcrModel {
        engine: String,
        variant: String,
        supported: String,
    },
```

- [ ] **Step 2: レジストリの失敗するテストを書く**

`src/ocr/engine.rs` を新規作成する。実装本体は `unimplemented!()` のスタブにして、テストだけ先に置く。

```rust
//! OCR engine registry: engine id -> model variants -> backend factory.

use super::{OcrBackend, OcrOptions};
use crate::{PdfukeiError, Result};

/// Engine used when none is requested.
pub const DEFAULT_ENGINE_ID: &str = "pp-ocrv6";

/// Environment variable selecting the engine when `--ocr-engine` is omitted.
pub const ENV_OCR_ENGINE: &str = "PDFUKEI_OCR_ENGINE";

/// Builds a ready-to-run backend for an already-validated `variant`.
pub type BackendFactory = fn(&OcrOptions, &str) -> Result<Box<dyn OcrBackend>>;

/// Static description of one OCR engine compiled into this build.
#[derive(Clone, Copy)]
pub struct EngineDescriptor {
    pub id: &'static str,
    pub variants: &'static [&'static str],
    pub default_variant: &'static str,
    pub build: BackendFactory,
}

/// Engines compiled into this build. Optional engines are appended behind `#[cfg(feature = ...)]`.
pub fn registry() -> Vec<EngineDescriptor> {
    unimplemented!()
}

/// Look up `engine` in `registry` and validate `model` (engine default when `None`).
pub fn resolve_engine<'a>(
    registry: &'a [EngineDescriptor],
    engine: &str,
    model: Option<&str>,
) -> Result<(&'a EngineDescriptor, &'static str)> {
    let _ = (registry, engine, model);
    unimplemented!()
}

/// Build a backend from an explicit registry (used by tests to inject engines).
pub fn build_backend_in(
    registry: &[EngineDescriptor],
    options: &OcrOptions,
) -> Result<Box<dyn OcrBackend>> {
    let _ = (registry, options);
    unimplemented!()
}

/// Build the backend selected by `options.engine` / `options.model` from the compiled-in registry.
pub fn build_backend(options: &OcrOptions) -> Result<Box<dyn OcrBackend>> {
    build_backend_in(&registry(), options)
}

/// Human-readable engine list printed by `--list-ocr-engines`.
pub fn format_engine_list(registry: &[EngineDescriptor]) -> String {
    let _ = registry;
    unimplemented!()
}

#[cfg(test)]
pub(crate) mod test_support {
    use image::DynamicImage;

    use super::*;
    use crate::ocr::OcrRawLine;

    pub struct DummyBackend;

    impl OcrBackend for DummyBackend {
        fn engine_id(&self) -> &str {
            "dummy"
        }

        fn model_variant(&self) -> &str {
            "tiny"
        }

        fn recognize_image(&mut self, _image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
            let quad = [[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [0.0, 5.0]];
            Ok(vec![OcrRawLine {
                text: "dummy".to_string(),
                confidence: 0.9,
                quad,
                polygon: quad.to_vec(),
            }])
        }
    }

    fn build_dummy(_options: &OcrOptions, _variant: &str) -> Result<Box<dyn OcrBackend>> {
        Ok(Box::new(DummyBackend))
    }

    pub const DUMMY: EngineDescriptor = EngineDescriptor {
        id: "dummy",
        variants: &["tiny", "big"],
        default_variant: "tiny",
        build: build_dummy,
    };
}

#[cfg(test)]
mod tests {
    use super::test_support::DUMMY;
    use super::*;

    #[test]
    fn default_build_registers_only_pp_ocrv6() {
        let reg = registry();
        assert_eq!(reg.len(), 1);
        assert_eq!(reg[0].id, DEFAULT_ENGINE_ID);
        assert_eq!(reg[0].variants, &["small", "medium"]);
        assert_eq!(reg[0].default_variant, "medium");
    }

    #[test]
    fn resolve_uses_default_variant_when_model_omitted() {
        let reg = [DUMMY];
        let (desc, variant) = resolve_engine(&reg, "dummy", None).unwrap();
        assert_eq!(desc.id, "dummy");
        assert_eq!(variant, "tiny");
        let (_, variant) = resolve_engine(&reg, "dummy", Some("big")).unwrap();
        assert_eq!(variant, "big");
    }

    #[test]
    fn resolve_rejects_unknown_engine_listing_available_ids() {
        let reg = [DUMMY];
        let err = resolve_engine(&reg, "nope", None).err().unwrap();
        assert!(matches!(err, PdfukeiError::UnknownOcrEngine { .. }));
        let msg = err.to_string();
        assert!(msg.contains("'nope'"), "{msg}");
        assert!(msg.contains("available: dummy"), "{msg}");
        assert!(msg.contains("cargo feature"), "{msg}");
    }

    #[test]
    fn resolve_rejects_unsupported_variant_listing_supported() {
        let reg = [DUMMY];
        let err = resolve_engine(&reg, "dummy", Some("xl")).err().unwrap();
        assert!(matches!(err, PdfukeiError::UnsupportedOcrModel { .. }));
        assert_eq!(
            err.to_string(),
            "OCR engine 'dummy' does not support model variant 'xl' (supported: tiny, big)"
        );
    }

    #[test]
    fn build_backend_in_dispatches_to_selected_engine() {
        let opts = OcrOptions {
            engine: "dummy".to_string(),
            model: Some("big".to_string()),
            ..OcrOptions::default()
        };
        let backend = build_backend_in(&[DUMMY], &opts).unwrap();
        assert_eq!(backend.engine_id(), "dummy");
        assert_eq!(backend.model_variant(), "tiny");
    }

    #[test]
    fn format_engine_list_shows_variants_and_default() {
        let text = format_engine_list(&[DUMMY]);
        assert_eq!(text, "dummy: variants tiny, big (default: tiny)\n");
    }
}
```

- [ ] **Step 3: `src/ocr/mod.rs` のモジュール宣言と型を差し替える（テストはまだ失敗する）**

`src/ocr/mod.rs` の先頭（1〜33 行付近）を次のように変更する。

```rust
//! On-device Japanese OCR pipeline (pluggable engines + `hayro` post-split rasterization).

pub mod engine;
pub mod engines;
pub mod model_store;
pub mod reading_order;
pub mod render;
pub mod text_normalize;

use std::path::{Path, PathBuf};

use image::DynamicImage;
use lopdf::Document;

use crate::geometry::PdfRect;
use crate::splitter::{OutputPageLayout, SplitOptions, split_pdf_bytes};
use crate::{PdfukeiError, Result};

pub use engine::{DEFAULT_ENGINE_ID, EngineDescriptor, build_backend};
pub use engines::pp_ocrv6::PureOnnxOcrBackend;
pub use model_store::{
    ModelStoreContext, OcrModelSource, OcrModelVariant, OfficialModelAsset, ResolvedModelPaths,
    resolve_model_paths,
};
pub use reading_order::{OcrRawLine, OcrTextLine, filter_and_sort_lines};
pub use render::{DEFAULT_OCR_DPI, RenderedOcrPage, render_split_document_pages};
pub use text_normalize::normalize_ocr_text;
```

`DEFAULT_OCR_MIN_SCORE`、`DEFAULT_OCR_DET_LIMIT_SIDE_LEN` はそのまま残す。

`OcrOptions` 構造体・`Default`・`validate` を置き換える。

```rust
/// User-configurable options for on-device OCR extraction.
#[derive(Debug, Clone)]
pub struct OcrOptions {
    /// Engine id from [`engine::registry`] (see [`DEFAULT_ENGINE_ID`]).
    pub engine: String,
    /// Model variant within `engine`; the engine default when `None`.
    pub model: Option<String>,
    pub model_dir: Option<PathBuf>,
    pub min_score: f64,
    pub dpi: f32,
}

impl Default for OcrOptions {
    fn default() -> Self {
        Self {
            engine: DEFAULT_ENGINE_ID.to_string(),
            model: None,
            model_dir: None,
            min_score: DEFAULT_OCR_MIN_SCORE,
            dpi: DEFAULT_OCR_DPI,
        }
    }
}

impl OcrOptions {
    /// Validate engine/variant, confidence bounds (`0.0..=1.0`) and positive finite DPI.
    pub fn validate(&self) -> Result<()> {
        if !self.min_score.is_finite() || !(0.0..=1.0).contains(&self.min_score) {
            return Err(PdfukeiError::InvalidOcrMinScore(self.min_score));
        }
        if !self.dpi.is_finite() || self.dpi <= 0.0 {
            return Err(PdfukeiError::OcrInference(format!(
                "OCR render DPI must be finite and positive (got {})",
                self.dpi
            )));
        }
        engine::resolve_engine(&engine::registry(), &self.engine, self.model.as_deref())?;
        Ok(())
    }
}
```

`OcrDocumentResult` の `model` フィールドを置き換え、`to_json` に `engine` を追加する。

```rust
pub struct OcrDocumentResult {
    pub engine: String,
    pub model: String,
    pub model_source: OcrModelSource,
    pub min_score: f64,
    pub total_lines: usize,
    pub pages: Vec<OcrPageResult>,
}
```

```rust
        serde_json::json!({
            "engine": self.engine,
            "model": self.model,
            "model_source": self.model_source.as_code(),
```

（`min_score` 以降の既存フィールドは変更しない。）

`OcrBackend` トレイトに 2 メソッドを追加する（`model_source` の直後）。

```rust
    /// Registry id of the engine behind this backend (`"custom"` for injected test doubles).
    fn engine_id(&self) -> &str {
        "custom"
    }

    /// Model variant label reported in results (`"custom"` for injected test doubles).
    fn model_variant(&self) -> &str {
        "custom"
    }
```

`PureOnnxOcrBackend` の構造体・`impl` 2 つ（`pub struct PureOnnxOcrBackend` から `fallback_aabb_quad` 関数の末尾まで、旧 159〜287 行）を `src/ocr/mod.rs` から**削除**する。

`extract_ocr_from_pdf_file` の本体を次のように変更する。

```rust
    let mut backend = build_backend(ocr_options)?;
    let (mut split_doc, report) = split_pdf_bytes(raw_bytes, split_options)?;
    extract_ocr_on_split_document(
        &mut split_doc,
        &report.output_layout,
        ocr_options,
        &mut *backend,
    )
```

`extract_ocr_on_rendered_pages` の戻り値の組み立てを変更する。

```rust
    Ok(OcrDocumentResult {
        engine: backend.engine_id().to_string(),
        model: backend.model_variant().to_string(),
        model_source: backend.model_source(),
        min_score: ocr_options.min_score,
        total_lines,
        pages,
    })
```

- [ ] **Step 4: PP-OCRv6 エンジンを新規ファイルへ移す**

`src/ocr/engines/mod.rs`:

```rust
//! Concrete OCR engine implementations registered in [`super::engine::registry`].

pub mod pp_ocrv6;
```

`src/ocr/engines/pp_ocrv6.rs`（旧 `mod.rs` の実装をそのまま移し、`variant` と `DESCRIPTOR` を足す）:

```rust
//! PP-OCRv6 engine backed by `pure-onnx-ocr` (`tract-onnx`).

use image::DynamicImage;
use pure_onnx_ocr::{OcrEngine, OcrEngineBuilder, min_area_quad};

use crate::ocr::engine::{DEFAULT_ENGINE_ID, EngineDescriptor};
use crate::ocr::model_store::{
    ModelStoreContext, OcrModelSource, OcrModelVariant, ResolvedModelPaths, resolve_model_paths,
};
use crate::ocr::{DEFAULT_OCR_DET_LIMIT_SIDE_LEN, OcrBackend, OcrOptions, OcrRawLine};
use crate::{PdfukeiError, Result};

/// Registry entry for PP-OCRv6 (`small` / `medium`).
pub const DESCRIPTOR: EngineDescriptor = EngineDescriptor {
    id: DEFAULT_ENGINE_ID,
    variants: &["small", "medium"],
    default_variant: "medium",
    build: build_backend,
};

fn build_backend(options: &OcrOptions, variant: &str) -> Result<Box<dyn OcrBackend>> {
    let variant: OcrModelVariant = variant.parse()?;
    let ctx = ModelStoreContext::from_process_env(options.model_dir.clone());
    let resolved = resolve_model_paths(variant, &ctx)?;
    Ok(Box::new(PureOnnxOcrBackend::from_resolved(&resolved)?))
}

/// Production `pure-onnx-ocr` (`tract-onnx`) backend that initializes `OcrEngine` once,
/// runs `warmup` once on the first page size, and reuses compiled plans across pages.
pub struct PureOnnxOcrBackend {
    engine: OcrEngine,
    source: OcrModelSource,
    variant: OcrModelVariant,
    warmed_up: bool,
    warmup_count: usize,
    run_count: usize,
}

impl PureOnnxOcrBackend {
    /// Build [`OcrEngine`] directly from already-resolved `det` and `rec` model directories.
    pub fn from_resolved(resolved: &ResolvedModelPaths) -> Result<Self> {
        let engine = OcrEngineBuilder::new()
            .det_model_dir(&resolved.det_dir)
            .rec_model_dir(&resolved.rec_dir)
            .det_postprocess_from_model_config(true)
            .det_limit_side_len(DEFAULT_OCR_DET_LIMIT_SIDE_LEN)
            .build()
            .map_err(|e| {
                PdfukeiError::OcrModel(format!("Failed to initialize pure-onnx-ocr: {e}"))
            })?;

        Ok(Self {
            engine,
            source: resolved.source,
            variant: resolved.variant,
            warmed_up: false,
            warmup_count: 0,
            run_count: 0,
        })
    }

    /// Number of times `OcrEngine::warmup` was executed on this backend instance.
    pub fn warmup_count(&self) -> usize {
        self.warmup_count
    }

    /// Number of page images processed by this single `OcrEngine` instance.
    pub fn run_count(&self) -> usize {
        self.run_count
    }
}

impl OcrBackend for PureOnnxOcrBackend {
    fn model_source(&self) -> OcrModelSource {
        self.source
    }

    fn engine_id(&self) -> &str {
        DEFAULT_ENGINE_ID
    }

    fn model_variant(&self) -> &str {
        self.variant.as_code()
    }

    fn warmup_once(&mut self, width: u32, height: u32) -> Result<()> {
        if !self.warmed_up {
            self.engine.warmup(width, height).map_err(|e| {
                PdfukeiError::OcrInference(format!("OCR engine warmup failed: {e}"))
            })?;
            self.warmed_up = true;
            self.warmup_count += 1;
        }
        Ok(())
    }

    fn recognize_image(&mut self, image: &DynamicImage) -> Result<Vec<OcrRawLine>> {
        self.run_count += 1;
        let results = self
            .engine
            .run_from_image(image)
            .map_err(|e| PdfukeiError::OcrInference(e.to_string()))?;

        let mut lines = Vec::with_capacity(results.len());
        for r in results {
            let mut polygon: Vec<[f64; 2]> = r
                .bounding_box
                .exterior()
                .points()
                .map(|p| [p.x(), p.y()])
                .collect();
            // `geo_types::Polygon` closes its exterior ring (last == first); strip duplicate tail if >= 5 pts.
            if polygon.len() >= 5 && polygon.first() == polygon.last() {
                polygon.pop();
            }
            if polygon.len() < 4 {
                continue;
            }

            let quad = match min_area_quad(&r.bounding_box) {
                Some(q) => [
                    [q[0].0, q[0].1],
                    [q[1].0, q[1].1],
                    [q[2].0, q[2].1],
                    [q[3].0, q[3].1],
                ],
                None => fallback_aabb_quad(&polygon),
            };

            lines.push(OcrRawLine {
                text: r.text,
                confidence: f64::from(r.confidence),
                quad,
                polygon,
            });
        }
        Ok(lines)
    }
}

fn fallback_aabb_quad(polygon: &[[f64; 2]]) -> [[f64; 2]; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &[x, y] in polygon {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    [
        [min_x, min_y],
        [max_x, min_y],
        [max_x, max_y],
        [min_x, max_y],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_variants_match_model_store_enum() {
        for v in DESCRIPTOR.variants {
            assert!(v.parse::<OcrModelVariant>().is_ok(), "variant {v}");
        }
        assert_eq!(
            DESCRIPTOR.default_variant,
            OcrModelVariant::default().as_code()
        );
    }
}
```

- [ ] **Step 5: レジストリ本体を実装する**

`src/ocr/engine.rs` のスタブ 4 関数を置き換える（`build_backend` はそのまま）。

```rust
pub fn registry() -> Vec<EngineDescriptor> {
    vec![super::engines::pp_ocrv6::DESCRIPTOR]
}

pub fn resolve_engine<'a>(
    registry: &'a [EngineDescriptor],
    engine: &str,
    model: Option<&str>,
) -> Result<(&'a EngineDescriptor, &'static str)> {
    let desc = registry
        .iter()
        .find(|d| d.id == engine)
        .ok_or_else(|| PdfukeiError::UnknownOcrEngine {
            id: engine.to_string(),
            available: registry
                .iter()
                .map(|d| d.id)
                .collect::<Vec<_>>()
                .join(", "),
        })?;
    let variant = match model {
        None => desc.default_variant,
        Some(m) => desc
            .variants
            .iter()
            .copied()
            .find(|v| *v == m)
            .ok_or_else(|| PdfukeiError::UnsupportedOcrModel {
                engine: desc.id.to_string(),
                variant: m.to_string(),
                supported: desc.variants.join(", "),
            })?,
    };
    Ok((desc, variant))
}

pub fn build_backend_in(
    registry: &[EngineDescriptor],
    options: &OcrOptions,
) -> Result<Box<dyn OcrBackend>> {
    options.validate_bounds()?;
    let (desc, variant) = resolve_engine(registry, &options.engine, options.model.as_deref())?;
    (desc.build)(options, variant)
}

pub fn format_engine_list(registry: &[EngineDescriptor]) -> String {
    registry
        .iter()
        .map(|d| {
            format!(
                "{}: variants {} (default: {})\n",
                d.id,
                d.variants.join(", "),
                d.default_variant
            )
        })
        .collect()
}
```

`build_backend_in` は、ダミーエンジンが `OcrOptions::validate()`（グローバルレジストリで検証する）に弾かれないよう、数値の検証だけを行う `validate_bounds` を使う。`src/ocr/mod.rs` の `validate` を 2 つに分ける。

```rust
impl OcrOptions {
    /// Validate engine/variant against the compiled-in registry, then numeric bounds.
    pub fn validate(&self) -> Result<()> {
        self.validate_bounds()?;
        engine::resolve_engine(&engine::registry(), &self.engine, self.model.as_deref())?;
        Ok(())
    }

    /// Validate confidence bounds (`0.0..=1.0`) and positive finite DPI only.
    pub(crate) fn validate_bounds(&self) -> Result<()> {
        if !self.min_score.is_finite() || !(0.0..=1.0).contains(&self.min_score) {
            return Err(PdfukeiError::InvalidOcrMinScore(self.min_score));
        }
        if !self.dpi.is_finite() || self.dpi <= 0.0 {
            return Err(PdfukeiError::OcrInference(format!(
                "OCR render DPI must be finite and positive (got {})",
                self.dpi
            )));
        }
        Ok(())
    }
}
```

（Step 3 で書いた `validate` はこの 2 メソッドで置き換える。）

- [ ] **Step 6: パイプライン貫通テストを `src/ocr/mod.rs` の `tests` に追加する**

```rust
    #[test]
    fn dummy_engine_flows_through_pipeline_and_json() {
        use crate::ocr::engine::{build_backend_in, test_support::DUMMY};

        let dummy_img = DynamicImage::ImageRgb8(RgbImage::new(200, 300));
        let rendered = vec![RenderedOcrPage {
            layout: OutputPageLayout {
                output_page_number: 1,
                source_input_page: 1,
                crop_box: PdfRect::new(0.0, 0.0, 400.0, 600.0),
                rotation: Rotation::Deg0,
            },
            image: dummy_img,
            width_px: 200,
            height_px: 300,
        }];
        let opts = OcrOptions {
            engine: "dummy".to_string(),
            ..OcrOptions::default()
        };
        let mut backend = build_backend_in(&[DUMMY], &opts).unwrap();
        // Pipeline validation runs against the compiled-in registry, so it uses default options.
        let res = extract_ocr_on_rendered_pages(
            &rendered,
            &OcrOptions::default(),
            &mut *backend,
            None,
        )
        .unwrap();

        assert_eq!(res.engine, "dummy");
        assert_eq!(res.model, "tiny");
        assert_eq!(res.total_lines, 1);
        let json = res.to_json();
        assert_eq!(json["engine"], "dummy");
        assert_eq!(json["model"], "tiny");
        assert_eq!(json["pages"][0]["text"], "dummy");
    }

    #[test]
    fn options_validate_rejects_unknown_engine_and_variant() {
        let bad_engine = OcrOptions {
            engine: "nope".to_string(),
            ..OcrOptions::default()
        };
        assert!(matches!(
            bad_engine.validate(),
            Err(PdfukeiError::UnknownOcrEngine { .. })
        ));
        let bad_variant = OcrOptions {
            model: Some("xl".to_string()),
            ..OcrOptions::default()
        };
        assert!(matches!(
            bad_variant.validate(),
            Err(PdfukeiError::UnsupportedOcrModel { .. })
        ));
    }
```

- [ ] **Step 7: 呼び出し側を機械的に追従させる（挙動は変えない）**

`src/cli.rs` の `to_ocr_options`（`--ocr-model` はこの Task では enum のまま）:

```rust
    pub fn to_ocr_options(&self) -> Result<OcrOptions> {
        let opts = OcrOptions {
            engine: crate::ocr::DEFAULT_ENGINE_ID.to_string(),
            model: Some(OcrModelVariant::from(self.ocr_model).as_code().to_string()),
            model_dir: self.ocr_model_dir.clone(),
            min_score: self.ocr_min_score,
            dpi: DEFAULT_OCR_DPI,
        };
        opts.validate()?;
        Ok(opts)
    }
```

`src/cli.rs` のテスト `cli_parses_ocr_and_no_split_flags` の該当行:

```rust
        assert_eq!(ocr_opts.model.as_deref(), Some("medium"));
```

`src/main.rs`:

- import（19〜21 行）を `use pdfukei::ocr::{OcrBackend, OcrDocumentResult, OcrOptions, build_backend, extract_ocr_on_split_document};` に置き換える。
- `main()` 内:

```rust
    let mut ocr_backend = if cli.ocr {
        Some(build_backend(&ocr_options)?)
    } else {
        None
    };

    if cli.inputs.len() == 1 {
        return run_single(&cli, &options, &ocr_options, ocr_backend.as_deref_mut());
    }

    run_batch(&cli, &options, &ocr_options, ocr_backend.as_deref_mut())
```

- ファイルの `fn main()` の直前に型エイリアスを追加し、`run_single` / `run_batch` / `split_and_extract_ocr` の `ocr_backend: Option<&mut PureOnnxOcrBackend>`（旧 55・287・482 行）をすべて `ocr_backend: OcrBackendSlot<'_>` に置き換える。`mut ocr_backend` の `mut` は維持する。

```rust
/// Reusable OCR backend borrowed across pages and batch files.
type OcrBackendSlot<'a> = Option<&'a mut (dyn OcrBackend + 'static)>;
```

- `print_ocr_text_summary`:

```rust
    println!(
        "OCR: engine={} model={} (source={}, min_score={:.2}, total_lines={})",
        ocr.engine,
        ocr.model,
        ocr.model_source.as_code(),
        ocr.min_score,
        ocr.total_lines,
    );
```

`gui/src-tauri/src/main.rs`:

- import（26〜29 行付近）の `PureOnnxOcrBackend` を `build_backend` に置き換える（`OcrModelVariant` は Task 3 まで残す）。
- `GuiOcrOptions::to_core`:

```rust
    fn to_core(&self) -> Result<OcrOptions, String> {
        let opts = OcrOptions {
            model: Some(self.model.clone()),
            min_score: self.min_score,
            ..OcrOptions::default()
        };
        opts.validate().map_err(format_gui_error)?;
        Ok(opts)
    }
```

- 888 行付近と 1184 行付近:

```rust
        let mut backend = build_backend(&ocr_options).map_err(format_gui_error)?;
```

  直後の `&mut backend` 引数は `&mut *backend` にする（2 か所）。

- 1017 行付近: `ocr.model.as_code(),` → `ocr.model,`
- テスト `gui_ocr_options_convert_and_validate`: `assert_eq!(core.model, OcrModelVariant::Medium);` → `assert_eq!(core.model.as_deref(), Some("medium"));`

- [ ] **Step 8: テストを実行する**

Run: `cargo test --workspace`
Expected: PASS（`default_build_registers_only_pp_ocrv6` など新規 8 件を含む）。`model_manifest_parity` と `e2e_ocr` が従来どおり通ること。

先にスタブ状態（Step 2 完了時点）で `cargo test -p pdfukei --lib engine::tests` を実行すると、`not implemented` のパニックで FAIL することを確認してから Step 3 以降に進む。

- [ ] **Step 9: Commit**

```bash
git add src/error.rs src/ocr/engine.rs src/ocr/engines/mod.rs src/ocr/engines/pp_ocrv6.rs src/ocr/mod.rs src/cli.rs src/main.rs gui/src-tauri/src/main.rs
git commit -m "refactor(ocr): OCR エンジンのレジストリを導入し PP-OCRv6 を engines/ へ分離"
```

---

### Task 2: CLI の `--ocr-engine` / `--ocr-model` 文字列化 / `--list-ocr-engines`

**Files:**
- Modify: `src/cli.rs`, `src/main.rs`
- Create: `tests/e2e_ocr_engine.rs`
- Modify: `tests/e2e_ocr.rs`

- [ ] **Step 1: 失敗するテストを書く**

`tests/e2e_ocr_engine.rs`:

```rust
//! CLI OCR engine selection (`--ocr-engine`, `--list-ocr-engines`).

use std::path::PathBuf;
use std::process::Command;

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

#[test]
fn list_ocr_engines_prints_builtin_engine_without_input() {
    let out = Command::new(pdfukei_bin())
        .arg("--list-ocr-engines")
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        stdout,
        "pp-ocrv6: variants small, medium (default: medium)\n"
    );
}

#[test]
fn unknown_engine_is_rejected_with_available_list() {
    let out = Command::new(pdfukei_bin())
        .args(["--ocr", "--ocr-engine", "nope", "missing.pdf"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("Unknown OCR engine 'nope'"), "{stderr}");
    assert!(stderr.contains("available: pp-ocrv6"), "{stderr}");
}

#[test]
fn unsupported_variant_is_rejected_with_supported_list() {
    let out = Command::new(pdfukei_bin())
        .args(["--ocr", "--ocr-model", "xl", "missing.pdf"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("does not support model variant 'xl'"),
        "{stderr}"
    );
    assert!(stderr.contains("supported: small, medium"), "{stderr}");
}
```

`src/cli.rs` の `tests` に追加する（`cli_parses_ocr_and_no_split_flags` の隣）。

```rust
    #[test]
    fn effective_ocr_engine_prefers_flag_then_env_then_default() {
        assert_eq!(effective_ocr_engine(Some("a"), Some("b")), "a");
        assert_eq!(effective_ocr_engine(None, Some(" b ")), "b");
        assert_eq!(effective_ocr_engine(None, None), "pp-ocrv6");
        assert_eq!(effective_ocr_engine(Some(""), None), "pp-ocrv6");
    }

    #[test]
    fn cli_parses_ocr_engine_and_model_strings() {
        let cli = Cli::parse_from([
            "pdfukei",
            "--ocr-engine",
            "pp-ocrv6",
            "--ocr-model",
            "small",
            "scan.pdf",
        ]);
        let opts = cli.to_ocr_options().unwrap();
        assert_eq!(opts.engine, "pp-ocrv6");
        assert_eq!(opts.model.as_deref(), Some("small"));

        let default_cli = Cli::parse_from(["pdfukei", "scan.pdf"]);
        let opts = default_cli.to_ocr_options().unwrap();
        assert_eq!(opts.model, None, "engine default variant applies when omitted");
    }

    #[test]
    fn cli_allows_list_flag_without_inputs() {
        let cli = Cli::parse_from(["pdfukei", "--list-ocr-engines"]);
        assert!(cli.list_ocr_engines);
        assert!(cli.inputs.is_empty());
    }
```

Run: `cargo test -p pdfukei --lib cli::tests`
Expected: FAIL（`effective_ocr_engine` 未定義、`--ocr-engine` 未定義）

- [ ] **Step 2: `src/cli.rs` を実装する**

- `CliOcrModel` enum と `impl From<CliOcrModel> for OcrModelVariant`（35〜52 行）を削除し、import を `use crate::ocr::{DEFAULT_ENGINE_ID, DEFAULT_OCR_DPI, DEFAULT_OCR_MIN_SCORE, OcrOptions};` に変更する。`ValueEnum` は `CliDirection` などが使うので残す。
- `inputs` 引数の属性を変更する。

```rust
    #[arg(value_name = "INPUT", required_unless_present = "list_ocr_engines", num_args = 1..)]
    pub inputs: Vec<PathBuf>,
```

- OCR 引数（141〜147 行付近）を置き換える。

```rust
    /// OCR engine id (default `pp-ocrv6`; also settable via PDFUKEI_OCR_ENGINE)
    #[arg(long, value_name = "ID")]
    pub ocr_engine: Option<String>,

    /// Model variant within the selected OCR engine (engine default when omitted)
    #[arg(long, value_name = "VARIANT")]
    pub ocr_model: Option<String>,

    /// List OCR engines compiled into this build and exit
    #[arg(long)]
    pub list_ocr_engines: bool,

    /// Explicit directory containing the selected engine's ONNX models (PP-OCRv6: `det/` and `rec/`)
    #[arg(long, value_name = "DIR")]
    pub ocr_model_dir: Option<PathBuf>,
```

- ヘルパーと `to_ocr_options`:

```rust
/// Engine id from `--ocr-engine`, else `PDFUKEI_OCR_ENGINE`, else the default engine.
pub fn effective_ocr_engine(flag: Option<&str>, env: Option<&str>) -> String {
    flag.or(env)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_ENGINE_ID)
        .to_string()
}
```

```rust
    pub fn to_ocr_options(&self) -> Result<OcrOptions> {
        let env_engine = std::env::var(crate::ocr::engine::ENV_OCR_ENGINE).ok();
        let opts = OcrOptions {
            engine: effective_ocr_engine(self.ocr_engine.as_deref(), env_engine.as_deref()),
            model: self.ocr_model.clone(),
            model_dir: self.ocr_model_dir.clone(),
            min_score: self.ocr_min_score,
            dpi: DEFAULT_OCR_DPI,
        };
        opts.validate()?;
        Ok(opts)
    }
```

- 既存テスト `cli_parses_ocr_and_no_split_flags` の `assert_eq!(ocr_opts.model.as_deref(), Some("medium"));` はそのまま通る。

- [ ] **Step 3: `src/main.rs` で一覧表示を先に処理する**

`main()` の冒頭を変更する。

```rust
fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.list_ocr_engines {
        print!(
            "{}",
            pdfukei::ocr::engine::format_engine_list(&pdfukei::ocr::engine::registry())
        );
        return Ok(());
    }
    let options = cli.to_split_options()?;
```

- [ ] **Step 4: JSON 出力の回帰アサーションを足す**

`tests/e2e_ocr.rs` の `assert_eq!(ocr["model_source"], "explicit_dir");`（62 行付近）の直後に追加する。

```rust
    assert_eq!(ocr["engine"], "pp-ocrv6");
```

- [ ] **Step 5: テストを実行する**

Run: `cargo test -p pdfukei`
Expected: PASS（`e2e_ocr_engine` 3 件、`cli` 追加分 3 件、既存の `e2e_ocr` を含む）

- [ ] **Step 6: Commit**

```bash
git add src/cli.rs src/main.rs tests/e2e_ocr_engine.rs tests/e2e_ocr.rs
git commit -m "feat(cli): --ocr-engine と --list-ocr-engines を追加し --ocr-model をエンジン別バリアント指定に変更"
```

---

### Task 3: GUI バックエンド（`ocr_engine` と `list_ocr_engines`）

**Files:**
- Modify: `gui/src-tauri/src/main.rs`

- [ ] **Step 1: 失敗するテストを書く**

`gui_ocr_options_convert_and_validate` を次の内容に置き換え、隣にテストを追加する。

```rust
    #[test]
    fn gui_ocr_options_convert_and_validate() {
        let opts = GuiOcrOptions {
            engine: "pp-ocrv6".to_string(),
            model: Some("medium".to_string()),
            min_score: 0.7,
            no_split: true,
            force_ocr: true,
        };
        let core = opts.to_core().expect("valid OCR options");
        assert_eq!(core.engine, "pp-ocrv6");
        assert_eq!(core.model.as_deref(), Some("medium"));
        assert!((core.min_score - 0.7).abs() < 1e-12);
        assert!((core.dpi - DEFAULT_OCR_DPI).abs() < f32::EPSILON);
        assert!(
            core.model_dir.is_none(),
            "GUI always uses bundled/cache models"
        );

        let bad_model = GuiOcrOptions {
            model: Some("xl".to_string()),
            ..opts.clone()
        };
        assert!(bad_model.to_core().is_err());

        let bad_engine = GuiOcrOptions {
            engine: "nope".to_string(),
            ..opts.clone()
        };
        assert!(bad_engine.to_core().is_err());
    }

    #[test]
    fn gui_ocr_options_default_engine_when_ipc_omits_it() {
        let parsed: GuiOcrOptions =
            serde_json::from_str(r#"{"model":"small","minScore":0.5}"#).unwrap();
        assert_eq!(parsed.engine, "pp-ocrv6");
        assert_eq!(parsed.model.as_deref(), Some("small"));

        let minimal: GuiOcrOptions = serde_json::from_str("{}").unwrap();
        assert_eq!(minimal.model, None);
        assert!(minimal.to_core().is_ok());
    }

    #[test]
    fn list_ocr_engines_exposes_builtin_engine() {
        let engines = list_ocr_engines();
        let pp = engines.iter().find(|e| e.id == "pp-ocrv6").expect("pp-ocrv6");
        assert_eq!(pp.variants, vec!["small", "medium"]);
        assert_eq!(pp.default_variant, "medium");
    }
```

（既存テストの残り行 `bad_model` 以降の古い記述は上記で置き換える。`serde_json` が GUI クレートの依存に無い場合は `gui/src-tauri/Cargo.toml` を確認し、既にある依存を使う。）

Run: `cargo test -p pdfukei-gui`
Expected: FAIL（`engine` フィールド・`list_ocr_engines` 未定義）

- [ ] **Step 2: 実装する**

`GuiOcrOptions`（99〜136 行）と `default_ocr_model` を置き換える。

```rust
/// OCR options for the GUI batch flow (`None` = OCR disabled).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuiOcrOptions {
    #[serde(default = "default_ocr_engine")]
    engine: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default = "default_ocr_min_score")]
    min_score: f64,
    #[serde(default)]
    no_split: bool,
    #[serde(default)]
    force_ocr: bool,
}

fn default_ocr_engine() -> String {
    DEFAULT_ENGINE_ID.to_string()
}

fn default_ocr_min_score() -> f64 {
    0.5
}

impl GuiOcrOptions {
    fn to_core(&self) -> Result<OcrOptions, String> {
        let opts = OcrOptions {
            engine: self.engine.clone(),
            model: self.model.clone(),
            min_score: self.min_score,
            ..OcrOptions::default()
        };
        opts.validate().map_err(format_gui_error)?;
        Ok(opts)
    }
}

/// One OCR engine offered to the GUI dropdowns.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OcrEngineInfo {
    id: String,
    variants: Vec<String>,
    default_variant: String,
}

#[tauri::command]
fn list_ocr_engines() -> Vec<OcrEngineInfo> {
    pdfukei::ocr::engine::registry()
        .iter()
        .map(|d| OcrEngineInfo {
            id: d.id.to_string(),
            variants: d.variants.iter().map(|v| (*v).to_string()).collect(),
            default_variant: d.default_variant.to_string(),
        })
        .collect()
}
```

- import の `OcrModelVariant` を `DEFAULT_ENGINE_ID` に置き換える。
- 1179 行付近の進捗メッセージ:

```rust
            format!(
                "OCRモデル（{} / {}）を準備しています…",
                ocr_opts_gui.engine,
                ocr_opts_gui.model.as_deref().unwrap_or("既定")
            ),
```

- `generate_handler!` に `list_ocr_engines,` を追加する（`process_batch,` の次）。

- [ ] **Step 3: テストを実行する**

Run: `cargo test -p pdfukei-gui`
Expected: PASS

- [ ] **Step 4: Commit**

```bash
git add gui/src-tauri/src/main.rs
git commit -m "feat(gui): OCR エンジン指定の IPC と list_ocr_engines コマンドを追加"
```

---

### Task 4: GUI フロント（設定・IPC ビルダー・ドロップダウン）

**Files:**
- Modify: `gui/dist/ai_metadata.js`, `gui/dist/app.js`, `gui/dist/index.html`
- Test: `gui/tests/ai_metadata.test.mjs`

- [ ] **Step 1: 失敗するテストを書く**

`gui/tests/ai_metadata.test.mjs` の import に `reconcileOcrSettings,` を追加する（`loadAiSettings,` の次）。

既存テストを次のように直す。

- 96 行付近の `model: "xl"` を `model: 42` に変更する（レジストリ外の文字列はフロントでは検証せず、`reconcileOcrSettings` が補正する。型不正だけ既定値に戻す）。
- 240〜245 行付近の `buildBatchOcrParams` の期待値に `engine: "pp-ocrv6",` を `model` の前に追加する。

```js
  assert.deepEqual(buildBatchOcrParams({ enabled: true, model: "small", minScore: 0.5 }), {
    engine: "pp-ocrv6",
    model: "small",
    minScore: 0.5,
    noSplit: false,
    forceOcr: false,
  });
```

- 226 行付近に `assert.equal(params.suggest.ocr.engine, "pp-ocrv6");` を追加する。

新規テストをファイル末尾に追加する。

```js
test("reconcileOcrSettings snaps unknown engine/model to registry defaults", () => {
  const engines = [
    { id: "pp-ocrv6", variants: ["small", "medium"], defaultVariant: "medium" },
    { id: "extra", variants: ["tiny"], defaultVariant: "tiny" },
  ];
  const base = { enabled: true, engine: "pp-ocrv6", model: "small", minScore: 0.5, forceOcr: false };

  assert.deepEqual(reconcileOcrSettings(base, engines), base);
  assert.equal(reconcileOcrSettings({ ...base, model: "xl" }, engines).model, "medium");
  const switched = reconcileOcrSettings({ ...base, engine: "extra" }, engines);
  assert.equal(switched.engine, "extra");
  assert.equal(switched.model, "tiny");
  const gone = reconcileOcrSettings({ ...base, engine: "removed" }, engines);
  assert.equal(gone.engine, "pp-ocrv6");
  assert.equal(gone.model, "small");
  assert.deepEqual(reconcileOcrSettings(base, []), base);
});

test("sanitize keeps well-formed engine ids and drops malformed ones", () => {
  const ok = sanitizeAiSettings({ ocr: { engine: "extra-1", model: "tiny" } });
  assert.equal(ok.ocr.engine, "extra-1");
  assert.equal(ok.ocr.model, "tiny");
  const bad = sanitizeAiSettings({ ocr: { engine: "../x", model: "a b" } });
  assert.equal(bad.ocr.engine, "pp-ocrv6");
  assert.equal(bad.ocr.model, "medium");
});
```

Run: `node --test /Users/yaar/Playground/pdfukei/gui/tests/ai_metadata.test.mjs`
Expected: FAIL（`reconcileOcrSettings` が export されていない）

- [ ] **Step 2: `gui/dist/ai_metadata.js` を実装する**

- `DEFAULT_OCR_SETTINGS` に `engine: "pp-ocrv6",` を `enabled` の次へ追加する。
- `OCR_MODELS`（34 行）を削除し、`sanitizeOcr` の前に次を追加する。

```js
const OCR_ID_PATTERN = /^[a-z0-9][a-z0-9._-]{0,31}$/;

function sanitizeOcrId(value, fallback) {
  return typeof value === "string" && OCR_ID_PATTERN.test(value) ? value : fallback;
}
```

- `sanitizeOcr` の戻り値:

```js
  return {
    enabled: src.enabled === true,
    engine: sanitizeOcrId(src.engine, DEFAULT_OCR_SETTINGS.engine),
    model: sanitizeOcrId(src.model, DEFAULT_OCR_SETTINGS.model),
    minScore: isFiniteInRange(src.minScore, 0.0, 1.0)
      ? src.minScore
      : DEFAULT_OCR_SETTINGS.minScore,
    forceOcr: src.forceOcr === true,
  };
```

- `buildBatchOcrParams` の前に追加する。

```js
/**
 * Snap `ocr.engine` / `ocr.model` onto the engines the backend reports.
 * Unknown engines fall back to the default (or first) engine; unknown variants to its default.
 */
export function reconcileOcrSettings(ocr, engines) {
  const list = Array.isArray(engines) ? engines : [];
  const engine =
    list.find((e) => e.id === ocr.engine) ??
    list.find((e) => e.id === DEFAULT_OCR_SETTINGS.engine) ??
    list[0];
  if (!engine) return ocr;
  const model = engine.variants.includes(ocr.model) ? ocr.model : engine.defaultVariant;
  return { ...ocr, engine: engine.id, model };
}
```

- `buildSuggestParams` の `ocr` オブジェクトと `buildBatchOcrParams` の戻り値の先頭に `engine: ocr.engine ?? DEFAULT_OCR_SETTINGS.engine,` を追加する。

- [ ] **Step 3: HTML とアプリロジックを更新する**

`gui/dist/index.html` の OCR モデル行（146〜152 行）の前にエンジン行を追加する。

```html
          <div class="field-row" id="ocr-engine-row" hidden>
            <label for="opt-ocr-engine">OCRエンジン</label>
            <select id="opt-ocr-engine" class="text-input"></select>
          </div>

```

既存の `opt-ocr-model` の `<option>` はフォールバックとして残す（起動時に JS が置き換える）。

`gui/dist/app.js`:

- import に `reconcileOcrSettings,` を追加する。
- `el` に `optOcrEngine: document.getElementById("opt-ocr-engine"),` と `ocrEngineRow: document.getElementById("ocr-engine-row"),` を追加する。
- `state` の近くに `ocrEngines: []` を持たせる（既存 `state` オブジェクトにプロパティ追加）。
- `applyAiSettingsToDom` の `el.optOcrModel.value = ocr.model;` の前にエンジン反映を入れる。

```js
  renderOcrEngineOptions();
  if (el.optOcrEngine) el.optOcrEngine.value = ocr.engine;
```

- `syncAiVisibility` の `el.ocrModelRow` 行の前に追加する。

```js
  if (el.ocrEngineRow) el.ocrEngineRow.hidden = !ocrOn || state.ocrEngines.length <= 1;
```

- 新規関数（`applyAiSettingsToDom` の前）:

```js
function optionLabel(text) {
  const opt = document.createElement("option");
  opt.value = text;
  opt.textContent = text;
  return opt;
}

function renderOcrEngineOptions() {
  if (state.ocrEngines.length === 0) return;
  if (el.optOcrEngine) {
    el.optOcrEngine.replaceChildren(...state.ocrEngines.map((e) => optionLabel(e.id)));
    el.optOcrEngine.value = state.aiSettings.ocr.engine;
  }
  const current = state.ocrEngines.find((e) => e.id === state.aiSettings.ocr.engine);
  if (current && el.optOcrModel) {
    el.optOcrModel.replaceChildren(...current.variants.map(optionLabel));
    el.optOcrModel.value = state.aiSettings.ocr.model;
  }
}

async function loadOcrEngines() {
  try {
    const engines = await invoke("list_ocr_engines");
    if (!Array.isArray(engines) || engines.length === 0) return;
    state.ocrEngines = engines;
    state.aiSettings = {
      ...state.aiSettings,
      ocr: reconcileOcrSettings(state.aiSettings.ocr, engines),
    };
    persistAiSettings();
    applyAiSettingsToDom();
  } catch {
    // Keep the static fallback options when the backend command is unavailable.
  }
}
```

- `readAiSettingsFromDom` の `ocr` を次に置き換える（モデルの 2 値決め打ちを廃止）。

```js
      ocr: reconcileOcrSettings(
        {
          enabled: el.optOcr?.checked === true,
          engine: el.optOcrEngine?.value || state.aiSettings.ocr.engine,
          model: el.optOcrModel?.value || state.aiSettings.ocr.model,
          minScore: state.aiSettings.ocr.minScore,
          forceOcr: el.optForceOcr?.checked === true,
        },
        state.ocrEngines
      ),
```

- エンジン変更時はモデルを再描画する。`el.optOcrModel.addEventListener("change", ...)` の直前に追加する。

```js
  el.optOcrEngine.addEventListener("change", () => {
    state.aiSettings.ocr.engine = el.optOcrEngine.value;
    state.aiSettings.ocr.model = "";
    readAiSettingsFromDom();
    renderOcrEngineOptions();
    persistAiSettings();
  });
```

- 起動処理（`state.aiSettings = loadAiSettings();` の後の初期化ブロック。`invoke("get_app_version")` を呼ぶ箇所の近く）に `loadOcrEngines();` を追加する。

- [ ] **Step 4: テストと構文チェックを実行する**

Run: `node --test /Users/yaar/Playground/pdfukei/gui/tests/ai_metadata.test.mjs`
Expected: PASS

Run: `node --check /Users/yaar/Playground/pdfukei/gui/dist/app.js`
Run: `node --check /Users/yaar/Playground/pdfukei/gui/dist/ai_metadata.js`
Expected: 出力なし（成功）

- [ ] **Step 5: GUI の目視確認**

Run: `cargo run -p pdfukei-gui`
Expected: OCR を有効にしたとき、エンジンが 1 つなので「OCRエンジン」行は表示されず、「OCRモデル」に small / medium が出る。既存の保存設定（`engine` なし）でも既定値で起動する。

- [ ] **Step 6: Commit**

```bash
git add gui/dist/ai_metadata.js gui/dist/app.js gui/dist/index.html gui/tests/ai_metadata.test.mjs
git commit -m "feat(gui): OCR エンジン／モデルのドロップダウンと設定の整合処理を追加"
```

---

### Task 5: 不変条件ガード、ドキュメント、全体検証

**Files:**
- Modify: `tests/architecture_guard.rs`, `README.md`, `docs/cli.html`, `docs/en/cli.html`, `CHANGELOG.md`, `docs/superpowers/specs/2026-12-12-pluggable-ocr-engines-design.md`

- [ ] **Step 1: アーキテクチャガードを追加する**

`tests/architecture_guard.rs` の末尾に追加する。

```rust
/// I6: a native inference runtime (ONNX Runtime) may only enter the build behind an optional feature,
/// so the default build stays pure Rust with a zero-build GUI.
#[test]
fn default_dependencies_have_no_native_inference_runtime() {
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let text = std::fs::read_to_string(&manifest).expect("read Cargo.toml");
    let deps = text
        .split("[dependencies]")
        .nth(1)
        .and_then(|rest| rest.split("\n[").next())
        .expect("[dependencies] section");
    for line in deps.lines() {
        let name = line.split('=').next().unwrap_or("").trim();
        if ["ort", "ort-sys", "onnxruntime"].contains(&name) {
            assert!(
                line.contains("optional = true"),
                "native inference runtime `{name}` must be an optional dependency: {line}"
            );
        }
    }
}
```

Run: `cargo test -p pdfukei --test architecture_guard`
Expected: PASS（現状 `ort` は依存に無いので素通りする。`Cargo.toml` に `ort = "2"` を一時的に足すと FAIL することを手元で確認してから戻す）

- [ ] **Step 2: README と CLI ページのオプション表を更新する**

`README.md` の OCR オプション表（92〜93 行）を次の 4 行にする。

```
| `--ocr-engine <ID>` | `pp-ocrv6` | OCR エンジン（環境変数 `PDFUKEI_OCR_ENGINE` でも指定可。組み込み済みの一覧は `--list-ocr-engines`） |
| `--list-ocr-engines` | (なし) | このビルドに組み込まれた OCR エンジンとモデルバリアントを表示して終了 |
| `--ocr-model <VARIANT>` | エンジンの既定 | 選択中エンジンのモデルバリアント（`pp-ocrv6`: `medium` 約139MB・既定の高精度 / `small` 約31MB・軽量） |
| `--ocr-model-dir <DIR>` | (なし) | 選択中エンジンの ONNX モデル入りディレクトリを明示指定（`pp-ocrv6` は `det/` と `rec/`。未指定時は同梱→OS標準キャッシュの順に探索） |
```

`docs/cli.html` と `docs/en/cli.html` は `grep -n "ocr-model" docs/cli.html docs/en/cli.html` で該当する表の行を探し、周囲のマークアップに合わせて同じ内容の行を追加・更新する（英語版は説明を英訳する）。

- [ ] **Step 3: CHANGELOG を更新する**

`## [Unreleased]` の直下に追加する。

```markdown
### Added
- OCR エンジンの選択機構（`--ocr-engine <ID>`・環境変数 `PDFUKEI_OCR_ENGINE`・`--list-ocr-engines`）。`--ocr-model` は選択中エンジン内のバリアント名になり、不正な組み合わせは有効な候補つきでエラーにする。`--format json` の `ocr` に `engine` を追加（既存の `model` / `model_source` は不変）
- GUI の OCR 設定にエンジン選択（組み込みエンジンが複数あるときのみ表示）。IPC に任意の `engine` を追加し、省略時は `pp-ocrv6`

### Changed
- BREAKING（ライブラリ API）: `OcrOptions.model` を `Option<String>`（エンジン既定は `None`）に変更し `engine: String` を追加。`PureOnnxOcrBackend::from_options` を `ocr::build_backend` に置き換え、`OcrDocumentResult.model` は `String`、`engine` を追加
```

- [ ] **Step 4: spec を実装に合わせる**

`docs/superpowers/specs/2026-12-12-pluggable-ocr-engines-design.md` を更新する。

- 「ユニット」の `src/ocr/engines/pp_ocrv6.rs` の説明から `model_store.rs` を移す旨を削り、「`model_store.rs` は `src/ocr/` に残す」と書く。
- CLI の節の `--ocr-engine list` を `--list-ocr-engines`（`INPUT` 不要）に置き換える。
- 「エラー」の節の「未組み込みのエンジン」を「不明なエンジン（メッセージに、他のエンジンは cargo feature 付きビルドが必要と明記）」に統合する。

- [ ] **Step 5: 全体検証**

Run: `make ci`
Expected: fmt / clippy `-D warnings` / `cargo test --workspace` / e2e がすべて PASS。`tests/docs_site.rs` が落ちる場合は、`docs/` 側のオプション表の記述漏れを直す。

- [ ] **Step 6: Commit**

```bash
git add tests/architecture_guard.rs README.md docs/cli.html docs/en/cli.html CHANGELOG.md docs/superpowers/specs/2026-12-12-pluggable-ocr-engines-design.md
git commit -m "docs: OCR エンジン選択をオプション表と CHANGELOG に反映しネイティブ推論ランタイムのガードを追加"
```

---

## Self-Review

**Spec coverage**

| spec の要件 | 実装 Task |
| --- | --- |
| レジストリ・`EngineDescriptor`・`build_backend` | Task 1 |
| `PureOnnxOcrBackend` の `engines/pp_ocrv6.rs` 化 | Task 1 |
| `OcrOptions.model: Option<String>`・バリアント検証 | Task 1 |
| `--ocr-engine`・環境変数・一覧表示 | Task 2 |
| `--ocr-model` の文字列化と候補つきエラー | Task 1 / Task 2 |
| `"engine"` の JSON 追加（`model` / `model_source` 維持） | Task 1 / Task 2（e2e 回帰） |
| GUI の IPC 後方互換・`list_ocr_engines`・ドロップダウン | Task 3 / Task 4 |
| ダミーエンジンのパイプライン貫通テスト | Task 1 Step 6 |
| `ort` 等の既定ビルド混入ガード | Task 5 |
| README / CHANGELOG / CLI ページ | Task 5 |

spec からの差分（`model_store.rs` 据え置き、`--list-ocr-engines`、未組み込み専用エラーなし）は冒頭の「設計メモ」と Task 5 Step 4 で spec へ反映する。

**型の一貫性:** `EngineDescriptor { id, variants, default_variant, build }`、`resolve_engine(&[EngineDescriptor], &str, Option<&str>) -> Result<(&EngineDescriptor, &'static str)>`、`build_backend_in(&[EngineDescriptor], &OcrOptions)`、`OcrBackend::{engine_id, model_variant}`、`OcrDocumentResult { engine, model: String }`、GUI の `OcrEngineInfo { id, variants, defaultVariant }`（JS は `defaultVariant` を参照）で、全 Task を通して名前を揃えた。

**実装時に確認すること:** Task 1 Step 7 の `OcrBackendSlot` は `+ 'static` を明示している。コンパイルが通らない場合は、`as_deref_mut()` の呼び出し位置で型が合っているかを先に見る。
