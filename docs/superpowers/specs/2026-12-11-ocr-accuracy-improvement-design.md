# On-Device OCR Accuracy & Transparent Text Layer Improvement Design

## Background & Root Causes

Empirical benchmarking on real Japanese exam scans (`shakai.pdf`: horizontal with `/Rotate 90`; `kokugo.pdf`: vertical RTL with `/Rotate 0`) revealed three independent defects causing severe OCR quality degradation:

1. **Transparent Text Embedding Double-Scaling & `/Rotate` Defect (`src/pdf_text/`)**:
   - `build_overlay_stream` emitted both `size Tf` and `size 0 0 size x y Tm`, causing an effective font size of `size * size` (e.g., 15pt → 225pt, up to 20,736pt). Text overflowed the `CropBox` in `pdftotext`, and overlapping bounding boxes caused macOS Preview (`PDFKit`) to merge lines and re-sort by `min_x`.
   - `build_overlay_stream` ignored `/Rotate` (`90`/`180`/`270`), drawing text unrotated in user space while computing `size` from the wrong axis.
   - `coords::px_to_pdf_user_space` had a Y-axis inversion bug for `Rotation::Deg180` (`crop_box.y1 - dy` instead of `crop_box.y0 + dy`).
2. **Suboptimal PP-OCRv6 Inference Configuration (`src/ocr/`)**:
   - `PureOnnxOcrBackend::from_resolved` left `det_postprocess_from_model_config` disabled (`false`) and `det_limit_side_len` at `960`, ignoring PP-OCRv6's calibrated detection thresholds (`thresh: 0.2, box_thresh: 0.45, unclip_ratio: 1.4, max_candidates: 3000`).
   - `DEFAULT_OCR_DPI` (`150.0`) and `MAX_OCR_RENDER_DIM_PX` (`3200.0`) starved small kana (`っ`, `ー`), punctuation, and wide unsplit spreads of resolution.
   - Default model `small` dropped small kana and punctuation frequently on dense vertical Japanese scans compared to `medium`.
3. **Reading Order, Furigana Noise & Simplified Chinese Glyphs (`src/ocr/`)**:
   - `sort_horizontal_rows` used page-wide `avg_height` tolerance, risking false merges on mixed heading+body layouts (e.g., exam covers).
   - `try_sort_horizontal_multicolumn` placed isolated single-line margin elements (e.g., bottom-left page numbers) ahead of main content as a leading column cluster.
   - High-resolution PP-OCRv6 detection picks up tiny ruby (furigana) runs as separate lines interleaved with body text, and occasionally emits Simplified Chinese variants (e.g., `满` instead of `満`).

## Design

### 1. Coordinate Mapping & Transparent Text Overlay (`src/pdf_text/`)

- Fix `px_to_pdf_user_space` for `Rotation::Deg180` to `(crop_box.x1 - dx, crop_box.y0 + dy)` matching `src/ocr/render.rs`.
- Compute each line's display-space bounding box `[dx0, dy0, dx1, dy1]` (pt, top-left origin) from its OCR quad, then derive the PDF user-space text matrix `Tm = [a, b, c, d, tx, ty]` directly from the display-to-user basis vectors `(e_right, e_down)` for all four `/Rotate` values (`0`, `90`, `180`, `270`):
  - Always emit `1 Tf` (eliminating double-scaling structurally).
  - Horizontal lines advance along `+e_right` with glyph up along `-e_down`, baseline at `(dx0, dy1 - 0.2 * disp_h)`, `font_size = disp_h.clamp(1.0, 144.0)`, `char_adv = (disp_w / char_count).clamp(0.5, 144.0)`.
  - Vertical lines advance along `+e_down` with glyph up along `+e_right`, baseline at `(dx0 + 0.2 * disp_w, dy0)`, `font_size = disp_w.clamp(1.0, 144.0)`, `char_adv = (disp_h / char_count).clamp(0.5, 144.0)`.
  - Both `pdftotext` and Apple `PDFKit` extract rotated horizontal pages and vertical RTL columns in exact whole-line reading order with this matrix form.

### 2. PP-OCRv6 Defaults & Inference Tuning (`src/ocr/`, `src/cli.rs`, `gui/`)

- Enable `.det_postprocess_from_model_config(true)` and `.det_limit_side_len(1536)` in `PureOnnxOcrBackend::from_resolved`.
- Raise `DEFAULT_OCR_DPI` from `150.0` to `250.0` and `MAX_OCR_RENDER_DIM_PX` from `3200.0` to `4096.0`.
- Switch default OCR model variant to `medium` across core (`OcrModelVariant`, `OcrOptions`), CLI (`CliOcrModel`), and GUI (`DEFAULT_OCR_SETTINGS`, `gui/src-tauri/src/main.rs`, `gui/dist/index.html`).
- Keep the GUI bundle manifest (`scripts/ocr-models-small.json`) lightweight with `small`; `medium` resolves automatically via the existing SHA-256-verified OS cache on first run.
- Sync CLI help strings, `README.md`, `docs/cli.html`, `docs/en/cli.html`, and `CHANGELOG.md`.

### 3. Text Normalization, Furigana Filtering & Reading Order (`src/ocr/`)

- **New `src/ocr/text_normalize.rs`**:
  - Normalize unambiguous Simplified Chinese characters (strictly non-JIS X 0208 characters with 1:1 Japanese Shinjitai equivalents, e.g., `满` → `満`, `语` → `語`, `说` → `説`, `题` → `題`, `时` → `時`) to Japanese Shinjitai. Never convert valid Japanese JIS X 0208 kanji (`叶`, `只`, `后`, etc.).
- **Furigana (Ruby) Line Filtering in `src/ocr/reading_order.rs`**:
  - Filter a line as furigana only when ALL three strict conditions hold:
    1. Script is strictly kana-only (hiragana, katakana, `ー`, `・`; no kanji, punctuation, digits, or ASCII).
    2. Font-size axis (height for horizontal, width for vertical) is `<= 0.68 * median_body_size`.
    3. Adjacent to a larger body-sized line (`>= 0.75 * median_body_size`) overlapping along the reading axis, situated immediately above (horizontal) or immediately right of (vertical) the parent line within `1.2 * body_size`.
- **Reading-Order Improvements in `src/ocr/reading_order.rs`**:
  - Replace `avg_height` row merging in `sort_horizontal_rows` with vertical overlap ratio (`overlap_y / min(h1, h2) >= 0.45`) so mixed heading+body layouts never mis-merge.
  - Exclude isolated single-row margin clusters (e.g., bottom-left page numbers) from leading column clusters in `try_sort_horizontal_multicolumn`, routing them to header/footer order instead.

## Verification

- Unit tests for `px_to_pdf_user_space`, `Tm` matrix reconstruction across all 4 `/Rotate` values × horizontal/vertical, Simplified Chinese normalization safety invariants, furigana filtering (positive & false-positive prevention), and reading order.
- Integration tests in `tests/pdf_text_embed.rs` asserting exact effective `Trm`, display-space bounding boxes, and spatial reading order.
- Real-PDF verification on local `shakai.pdf` and `kokugo.pdf` via both `pdftotext` and Apple `PDFKit`.
- Full `make ci` pass (`fmt`, `clippy -D warnings`, workspace tests, GUI JS tests, CLI & GUI E2E).
