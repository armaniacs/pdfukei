//! Non-destructive PDF page inspection and PNG preview rendering for GUI/library consumers.

use std::path::Path;
use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use serde::Serialize;

use crate::clean::{CleanMode, CleanOptions, PageCleanOverride};
use crate::detector::{DetectedDirection, PageOverride, SplitDecision};
use crate::json_contract::snake_case_keys;
use crate::ocr::model_store::ModelProgressFn;
use crate::pdf_text::{TextLayerPage, has_existing_text_operations};
use crate::splitter::{LoadedAnalysis, SplitOptions, load_and_analyze};
use crate::{PdfukeiError, Result};

/// Per-page inspection result suitable for GUI previews and tables.
#[derive(Debug, Clone)]
pub struct PageInspection {
    pub page_number: usize,
    pub display_width: f64,
    pub display_height: f64,
    pub aspect_ratio: f64,
    pub rotation_degrees: i64,
    pub should_split: bool,
    pub auto_should_split: bool,
    /// Action code: `"split"`, `"keep"`, `"left"`, `"right"`, or `"drop"`.
    pub action: &'static str,
    /// Automatic action code before manual override.
    pub auto_action: &'static str,
    pub whole_page_blank: bool,
    pub left_half_blank: bool,
    pub right_half_blank: bool,
    pub top_half_blank: bool,
    pub bottom_half_blank: bool,
    /// Axis the page is cut along: `"lr"` or `"tb"`.
    pub split_axis: &'static str,
    /// Visual split position (from the left edge for `lr`, from the top edge for `tb`).
    pub split_frac: Option<f64>,
    pub manual_override: Option<PageOverride>,
    pub reason_code: &'static str,
    pub reason_text: String,
    pub log_line: String,
}

/// Full document inspection result without writing an output PDF.
#[derive(Debug, Clone)]
pub struct PdfInspection {
    pub input_pages: usize,
    pub split_count: usize,
    pub dropped_count: usize,
    pub output_pages: usize,
    pub detected_direction: DetectedDirection,
    pub effective_rtl: bool,
    pub direction_reason: String,
    pub pages: Vec<PageInspection>,
}

/// Rasterized PNG preview of a single PDF page.
#[derive(Debug, Clone)]
pub struct RenderedPreview {
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub width_pt: f64,
    pub height_pt: f64,
}

/// Before (Layer 2 tone disabled, shared geometry) and After (full clean)
/// previews of the same 1-based output page.
#[derive(Debug, Clone)]
pub struct RenderedComparisonPreview {
    pub before: RenderedPreview,
    pub after: RenderedPreview,
}

/// Inspection result paired with the GUI text-layer summary, generated from a
/// single file read and a single `load_and_analyze` pass.
#[derive(Debug, Clone)]
pub struct PdfInspectionWithTextLayer {
    pub inspection: PdfInspection,
    pub text_layer: Option<TextLayerSummaryDto>,
}

/// Inspect a PDF file and classify every page without modifying or saving any file.
pub fn inspect_pdf_file(input: &Path, options: &SplitOptions) -> Result<PdfInspection> {
    options.validate()?;
    let raw_bytes = std::fs::read(input).map_err(|source| PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    inspect_pdf_bytes(raw_bytes, options)
}

/// In-memory PDF inspection.
pub fn inspect_pdf_bytes(raw_bytes: Vec<u8>, options: &SplitOptions) -> Result<PdfInspection> {
    let loaded = load_and_analyze(raw_bytes, options, None)?;
    Ok(inspection_from_loaded(&loaded))
}

/// Inspect a PDF file and return both the inspection result and the
/// best-effort text-layer summary for the post-split output pages.
///
/// Reads and analyzes the file exactly once; the text-layer summary is mapped
/// through the same decisions as `splitter::split_pdf_bytes` without running a
/// second parse. Keeps the previous best-effort contract: split-level failures
/// (all pages dropped, redaction error) yield `text_layer: None`, while a
/// per-page text-presence error yields `Some(empty summary)`.
pub fn inspect_pdf_file_with_text_layer(
    input: &Path,
    options: &SplitOptions,
) -> Result<PdfInspectionWithTextLayer> {
    options.validate()?;
    let raw_bytes = std::fs::read(input).map_err(|source| PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    inspect_pdf_bytes_with_text_layer(raw_bytes, options)
}

/// In-memory variant of [`inspect_pdf_file_with_text_layer`].
pub fn inspect_pdf_bytes_with_text_layer(
    raw_bytes: Vec<u8>,
    options: &SplitOptions,
) -> Result<PdfInspectionWithTextLayer> {
    let loaded = load_and_analyze(raw_bytes, options, None)?;
    let inspection = inspection_from_loaded(&loaded);
    let text_layer = text_layer_summary_from_loaded(loaded, options);
    Ok(PdfInspectionWithTextLayer {
        inspection,
        text_layer,
    })
}

fn inspection_from_loaded(loaded: &LoadedAnalysis) -> PdfInspection {
    let analysis = &loaded.analysis;
    let mut split_count = 0usize;
    let mut dropped_count = 0usize;
    let mut output_pages = 0usize;
    let mut pages = Vec::with_capacity(analysis.detections.len());

    for ((metric, info), det) in loaded
        .metrics
        .iter()
        .zip(loaded.page_infos.iter())
        .zip(analysis.detections.iter())
    {
        let should_split = det.decision.should_split();
        if should_split {
            split_count += 1;
        }
        if matches!(
            det.decision,
            SplitDecision::DropPage(_)
                | SplitDecision::KeepLeftOnly(_)
                | SplitDecision::KeepRightOnly(_)
                | SplitDecision::KeepTopOnly(_)
                | SplitDecision::KeepBottomOnly(_)
        ) {
            dropped_count += 1;
        }
        output_pages += det.decision.output_page_count();

        let (reason_code, reason_text) = describe_decision(&det.decision);
        pages.push(PageInspection {
            page_number: metric.page_number,
            display_width: metric.display_width,
            display_height: metric.display_height,
            aspect_ratio: det.aspect_ratio,
            rotation_degrees: info.rotation.degrees(),
            should_split,
            auto_should_split: det.auto_decision.should_split(),
            action: det.decision.action_code(),
            auto_action: det.auto_decision.action_code(),
            whole_page_blank: det.whole_page_blank,
            left_half_blank: det.left_half_blank,
            right_half_blank: det.right_half_blank,
            top_half_blank: det.top_half_blank,
            bottom_half_blank: det.bottom_half_blank,
            split_axis: match det.decision.axis() {
                crate::geometry::SplitAxis::LeftRight => "lr",
                crate::geometry::SplitAxis::TopBottom => "tb",
            },
            split_frac: det.split_frac,
            manual_override: det.manual_override,
            reason_code,
            reason_text,
            log_line: det.format_log(),
        });
    }

    let input_pages = pages.len();

    PdfInspection {
        input_pages,
        split_count,
        dropped_count,
        output_pages,
        detected_direction: analysis.detected_direction,
        effective_rtl: analysis.effective_rtl,
        direction_reason: analysis.direction_reason.clone(),
        pages,
    }
}

/// Map the already-loaded analysis onto the post-split output page layout and
/// report embedded-text presence, mirroring `splitter::split_pdf_bytes` +
/// `pdf_text::page_text_presence` without reading or parsing the PDF again.
fn text_layer_summary_from_loaded(
    mut loaded: LoadedAnalysis,
    options: &SplitOptions,
) -> Option<TextLayerSummaryDto> {
    let planned = crate::splitter::plan_output_pages(
        &loaded.doc,
        &loaded.page_infos,
        &loaded.analysis.detections,
        options,
        loaded.analysis.effective_rtl,
    )
    .ok()?;
    let redact_targets: Vec<crate::redact::RedactPageTarget> =
        planned.iter().filter_map(|page| page.redaction).collect();
    let output_sources: Vec<usize> = planned.iter().map(|page| page.source_index).collect();

    if output_sources.is_empty() {
        return None;
    }

    if !redact_targets.is_empty()
        && crate::redact::redact_pages(&mut loaded.doc, &redact_targets).is_err()
    {
        return None;
    }

    let mut pages = Vec::with_capacity(output_sources.len());
    for (offset, source_index) in output_sources.into_iter().enumerate() {
        let info = &loaded.page_infos[source_index];
        let has_text_layer = match has_existing_text_operations(&loaded.doc, info.page_id) {
            Ok(has_text_layer) => has_text_layer,
            Err(_) => return Some(TextLayerSummaryDto::from_pages(&[])),
        };
        pages.push(TextLayerPage {
            output_page_number: offset + 1,
            source_input_page: info.page_number,
            has_text_layer,
        });
    }
    Some(TextLayerSummaryDto::from_pages(&pages))
}

/// Render a 1-based page from a PDF file into a PNG image scaled to fit `max_width`.
pub fn render_page_preview_png(
    input: &Path,
    page_number: usize,
    max_width: f32,
) -> Result<RenderedPreview> {
    if page_number == 0 {
        return Err(PdfukeiError::ZeroPageNumber {
            flag: "page_number",
        });
    }
    let raw_bytes = std::fs::read(input).map_err(|source| PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    render_page_preview_png_bytes(raw_bytes, page_number, max_width)
}

/// In-memory PNG preview renderer for a 1-based page number.
pub fn render_page_preview_png_bytes(
    raw_bytes: Vec<u8>,
    page_number: usize,
    max_width: f32,
) -> Result<RenderedPreview> {
    if page_number == 0 {
        return Err(PdfukeiError::ZeroPageNumber {
            flag: "page_number",
        });
    }
    render_pdf_bytes_to_preview(raw_bytes, page_number, max_width)
}

/// Render the cleaned (Layer 1 + Layer 2) form of one 1-based output page to
/// PNG. Only the requested page is analyzed/encoded; other pages are not
/// rewritten or re-encoded.
pub fn render_cleaned_page_preview_png(
    input: &Path,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
) -> Result<RenderedPreview> {
    render_cleaned_page_preview_png_with_progress(
        input,
        output_page_number,
        options,
        max_width,
        None,
    )
}

/// [`render_cleaned_page_preview_png`] forwarding optional super-resolution
/// model download progress.
pub fn render_cleaned_page_preview_png_with_progress(
    input: &Path,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<RenderedPreview> {
    let mut rendered = render_cleaned_pages_preview_png_with_progress(
        input,
        &[output_page_number],
        options,
        max_width,
        model_progress,
    )?;
    Ok(rendered.remove(0))
}

/// Render the cleaned (Layer 1 + Layer 2) form of multiple 1-based output pages
/// in a single load/split/analysis pass, returning previews in the exact caller
/// order (supporting RTL reverse order and duplicate indices).
pub fn render_cleaned_pages_preview_png(
    input: &Path,
    output_page_numbers: &[usize],
    options: &SplitOptions,
    max_width: f32,
) -> Result<Vec<RenderedPreview>> {
    render_cleaned_pages_preview_png_with_progress(
        input,
        output_page_numbers,
        options,
        max_width,
        None,
    )
}

/// [`render_cleaned_pages_preview_png`] forwarding optional super-resolution
/// model download progress (cache hits stay silent).
pub fn render_cleaned_pages_preview_png_with_progress(
    input: &Path,
    output_page_numbers: &[usize],
    options: &SplitOptions,
    max_width: f32,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<Vec<RenderedPreview>> {
    if output_page_numbers.is_empty() {
        return Ok(Vec::new());
    }
    if output_page_numbers.contains(&0) {
        return Err(PdfukeiError::ZeroPageNumber {
            flag: "output_page_number",
        });
    }
    options.validate()?;
    let raw_bytes = std::fs::read(input).map_err(|source| PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    render_cleaned_pages_preview_png_bytes_with_progress(
        raw_bytes,
        output_page_numbers,
        options,
        max_width,
        model_progress,
    )
}

/// Derive the Before options for the comparison slider: disable only the
/// Layer 2 tone/output settings while preserving split geometry, Layer 1,
/// dewarp and per-page disabling overrides. Exhaustive destructuring makes a
/// newly added `CleanOptions` field a compile error until projected here.
pub(crate) fn pre_layer2_comparison_options(options: &SplitOptions) -> SplitOptions {
    let CleanOptions {
        auto_rotate,
        adaptive_gutter,
        deskew,
        crop_border,
        unify_margins,
        margin_mode,
        whiten: _,
        whiten_strength,
        darken_ink: _,
        ink_strength,
        enhance_text: _,
        enhance_strength,
        protect_figures,
        despeckle: _,
        mode: _,
        dpi,
        dewarp,
        dewarp_depth,
        super_res,
        super_res_model_dir,
        rotate_pages,
        page_overrides,
    } = &options.clean;
    let mut before = options.clone();
    before.clean = CleanOptions {
        auto_rotate: *auto_rotate,
        adaptive_gutter: *adaptive_gutter,
        deskew: *deskew,
        crop_border: *crop_border,
        unify_margins: *unify_margins,
        margin_mode: *margin_mode,
        whiten: false,
        whiten_strength: *whiten_strength,
        darken_ink: false,
        ink_strength: *ink_strength,
        enhance_text: false,
        enhance_strength: *enhance_strength,
        protect_figures: *protect_figures,
        despeckle: false,
        mode: CleanMode::Auto,
        dpi: *dpi,
        dewarp: *dewarp,
        dewarp_depth: *dewarp_depth,
        super_res: *super_res,
        super_res_model_dir: super_res_model_dir.clone(),
        rotate_pages: rotate_pages.clone(),
        page_overrides: page_overrides
            .iter()
            .map(|(&page, ov)| {
                let PageCleanOverride {
                    content_box,
                    no_clean,
                    mode,
                    dewarp_mesh,
                    dewarp_mode,
                } = ov;
                let projected_mode = match *mode {
                    Some(mode) if mode.enables_layer2() => None,
                    other => other,
                };
                (
                    page,
                    PageCleanOverride {
                        content_box: *content_box,
                        no_clean: *no_clean,
                        mode: projected_mode,
                        dewarp_mesh: dewarp_mesh.clone(),
                        dewarp_mode: *dewarp_mode,
                    },
                )
            })
            .collect(),
    };
    before
}

fn ensure_comparison_dimensions_match(
    before: &RenderedPreview,
    after: &RenderedPreview,
) -> Result<()> {
    let raster_match = before.width == after.width && before.height == after.height;
    let pt_match = (before.width_pt - after.width_pt).abs() < 1e-6
        && (before.height_pt - after.height_pt).abs() < 1e-6;
    if !raster_match || !pt_match {
        return Err(PdfukeiError::VisualRender(format!(
            "Comparison preview dimensions mismatch: before {}x{} ({}x{}pt) vs after {}x{} ({}x{}pt)",
            before.width,
            before.height,
            before.width_pt,
            before.height_pt,
            after.width,
            after.height,
            after.width_pt,
            after.height_pt
        )));
    }
    Ok(())
}

/// Render the Before/After comparison pair for one 1-based output page.
pub fn render_cleaned_comparison_page_preview_png(
    input: &Path,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
) -> Result<RenderedComparisonPreview> {
    render_cleaned_comparison_page_preview_png_with_progress(
        input,
        output_page_number,
        options,
        max_width,
        None,
    )
}

/// [`render_cleaned_comparison_page_preview_png`] forwarding optional
/// super-resolution model download progress.
pub fn render_cleaned_comparison_page_preview_png_with_progress(
    input: &Path,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<RenderedComparisonPreview> {
    if output_page_number == 0 {
        return Err(PdfukeiError::ZeroPageNumber {
            flag: "output_page_number",
        });
    }
    options.validate()?;
    let raw_bytes = std::fs::read(input).map_err(|source| PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    render_cleaned_comparison_page_preview_png_bytes_with_progress(
        raw_bytes,
        output_page_number,
        options,
        max_width,
        model_progress,
    )
}

/// In-memory variant of [`render_cleaned_comparison_page_preview_png`].
pub fn render_cleaned_comparison_page_preview_png_bytes(
    raw_bytes: Vec<u8>,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
) -> Result<RenderedComparisonPreview> {
    render_cleaned_comparison_page_preview_png_bytes_with_progress(
        raw_bytes,
        output_page_number,
        options,
        max_width,
        None,
    )
}

/// In-memory variant of [`render_cleaned_comparison_page_preview_png_with_progress`].
pub fn render_cleaned_comparison_page_preview_png_bytes_with_progress(
    raw_bytes: Vec<u8>,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<RenderedComparisonPreview> {
    if output_page_number == 0 {
        return Err(PdfukeiError::ZeroPageNumber {
            flag: "output_page_number",
        });
    }
    options.validate()?;
    let before_options = pre_layer2_comparison_options(options);
    let before = render_cleaned_page_preview_png_bytes_with_progress(
        raw_bytes.clone(),
        output_page_number,
        &before_options,
        max_width,
        model_progress,
    )?;
    let after = render_cleaned_page_preview_png_bytes_with_progress(
        raw_bytes,
        output_page_number,
        options,
        max_width,
        model_progress,
    )?;
    ensure_comparison_dimensions_match(&before, &after)?;
    Ok(RenderedComparisonPreview { before, after })
}

/// In-memory variant of [`render_cleaned_page_preview_png`].
pub fn render_cleaned_page_preview_png_bytes(
    raw_bytes: Vec<u8>,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
) -> Result<RenderedPreview> {
    render_cleaned_page_preview_png_bytes_with_progress(
        raw_bytes,
        output_page_number,
        options,
        max_width,
        None,
    )
}

/// [`render_cleaned_page_preview_png_bytes`] forwarding optional
/// super-resolution model download progress.
pub fn render_cleaned_page_preview_png_bytes_with_progress(
    raw_bytes: Vec<u8>,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<RenderedPreview> {
    let mut rendered = render_cleaned_pages_preview_png_bytes_with_progress(
        raw_bytes,
        &[output_page_number],
        options,
        max_width,
        model_progress,
    )?;
    Ok(rendered.remove(0))
}

/// Split-stage options carrying only pre-layer flags (orientation/gutter and splitter overrides).
/// Exhaustive destructuring makes a newly added `CleanOptions` field a compile
/// error until its pre-layer projection is decided here.
fn pre_layer_split_options(options: &SplitOptions) -> SplitOptions {
    let CleanOptions {
        auto_rotate,
        adaptive_gutter,
        deskew: _,
        crop_border: _,
        unify_margins: _,
        margin_mode: _,
        whiten: _,
        whiten_strength: _,
        darken_ink: _,
        ink_strength: _,
        enhance_text: _,
        enhance_strength: _,
        protect_figures: _,
        despeckle: _,
        mode: _,
        dpi: _,
        dewarp: _,
        dewarp_depth: _,
        super_res: _,
        super_res_model_dir: _,
        rotate_pages,
        page_overrides: _,
    } = &options.clean;
    let mut base_opts = options.clone();
    base_opts.clean = CleanOptions {
        auto_rotate: *auto_rotate,
        adaptive_gutter: *adaptive_gutter,
        rotate_pages: rotate_pages.clone(),
        ..Default::default()
    };
    base_opts.redact_hidden = false;
    base_opts
}

/// In-memory variant of [`render_cleaned_pages_preview_png`].
pub fn render_cleaned_pages_preview_png_bytes(
    raw_bytes: Vec<u8>,
    output_page_numbers: &[usize],
    options: &SplitOptions,
    max_width: f32,
) -> Result<Vec<RenderedPreview>> {
    render_cleaned_pages_preview_png_bytes_with_progress(
        raw_bytes,
        output_page_numbers,
        options,
        max_width,
        None,
    )
}

/// [`render_cleaned_pages_preview_png_bytes`] forwarding optional
/// super-resolution model download progress.
pub fn render_cleaned_pages_preview_png_bytes_with_progress(
    raw_bytes: Vec<u8>,
    output_page_numbers: &[usize],
    options: &SplitOptions,
    max_width: f32,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<Vec<RenderedPreview>> {
    render_cleaned_pages_preview_png_bytes_with_backend_and_progress(
        raw_bytes,
        output_page_numbers,
        options,
        max_width,
        None,
        model_progress,
    )
}

/// Backend-injectable variant of [`render_cleaned_pages_preview_png_bytes`].
///
/// Accepts an already-resolved super-resolution backend so preview rendering can be
/// driven offline/deterministically without model resolution or downloads.
#[cfg(test)]
pub(crate) fn render_cleaned_pages_preview_png_bytes_with_backend(
    raw_bytes: Vec<u8>,
    output_page_numbers: &[usize],
    options: &SplitOptions,
    max_width: f32,
    super_res_backend: Option<&dyn crate::clean::super_res::SuperResBackend>,
) -> Result<Vec<RenderedPreview>> {
    render_cleaned_pages_preview_png_bytes_with_backend_and_progress(
        raw_bytes,
        output_page_numbers,
        options,
        max_width,
        super_res_backend,
        None,
    )
}

/// Backend-injectable variant with optional super-resolution model progress.
pub(crate) fn render_cleaned_pages_preview_png_bytes_with_backend_and_progress(
    raw_bytes: Vec<u8>,
    output_page_numbers: &[usize],
    options: &SplitOptions,
    max_width: f32,
    super_res_backend: Option<&dyn crate::clean::super_res::SuperResBackend>,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<Vec<RenderedPreview>> {
    if output_page_numbers.is_empty() {
        return Ok(Vec::new());
    }
    if output_page_numbers.contains(&0) {
        return Err(PdfukeiError::ZeroPageNumber {
            flag: "output_page_number",
        });
    }
    options.validate()?;
    // Run the split stage with only pre-layer options (orientation/gutter and
    // splitter overrides). Layer 1/2 are applied solely to the requested pages.
    let base_opts = pre_layer_split_options(options);
    let (mut doc, report) = crate::splitter::split_pdf_bytes(raw_bytes, &base_opts)?;
    let single_kept =
        crate::splitter::single_kept_flags_for_layout(&report.output_layout, &report.detections);
    let mut layout = report.output_layout;
    let mut unique_indices = std::collections::BTreeSet::new();
    for &page_num in output_page_numbers {
        let idx = page_num - 1;
        if idx >= layout.len() {
            return Err(PdfukeiError::PageOutOfRange {
                page: page_num,
                total: layout.len(),
            });
        }
        unique_indices.insert(idx);
    }
    let target_indices: Vec<usize> = unique_indices.into_iter().collect();
    let resolved_dewarp = crate::clean::dewarp::resolve_dewarp_for_pages(
        &mut doc,
        &layout,
        &target_indices,
        &options.clean,
        None,
    )?;
    if options.clean.is_layer1_enabled() {
        // Layer 1 skip reasons affect the in-memory document (skipped pages keep
        // original content) and are intentionally not surfaced in the preview
        // DTO/PNG contract; visible preview output stays as before.
        let _ = crate::clean::compose::apply_layer1_preview_pages(
            &mut doc,
            &mut layout,
            &target_indices,
            &single_kept,
            &options.clean,
            &resolved_dewarp,
        )?;
    }
    if options.clean.is_layer2_enabled() {
        crate::clean::enhance::apply_layer2_preview_pages_with_progress(
            &mut doc,
            &mut layout,
            &target_indices,
            &single_kept,
            &options.clean,
            &resolved_dewarp,
            super_res_backend,
            model_progress,
        )?;
    }
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).map_err(|e| {
        PdfukeiError::VisualRender(format!("Failed to serialize cleaned preview PDF: {e}"))
    })?;
    render_pdf_bytes_to_previews(bytes, output_page_numbers, max_width)
}

/// One-page dewarping decision (auto-estimated or manual mesh) for GUI editors.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageDewarpInfo {
    /// `"applied"`, `"flat_skipped"`, or `"skipped"`.
    pub status: crate::clean::DewarpStatus,
    /// Estimated maximum curvature in normalized page units (`applied` only).
    pub curvature: Option<f64>,
    /// Manual override mesh or the auto-estimated surface mesh.
    pub mesh: Option<crate::clean::DewarpMesh>,
}

/// Estimate (or read back the manual override for) the dewarp mesh of one
/// 1-based output page without encoding a PNG. Only that page is analyzed.
pub fn estimate_cleaned_page_dewarp(
    input: &Path,
    output_page_number: usize,
    options: &SplitOptions,
) -> Result<PageDewarpInfo> {
    if output_page_number == 0 {
        return Err(PdfukeiError::ZeroPageNumber {
            flag: "output_page_number",
        });
    }
    options.validate()?;
    let raw_bytes = std::fs::read(input).map_err(|source| PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    estimate_cleaned_page_dewarp_bytes(raw_bytes, output_page_number, options)
}

/// In-memory variant of [`estimate_cleaned_page_dewarp`].
pub fn estimate_cleaned_page_dewarp_bytes(
    raw_bytes: Vec<u8>,
    output_page_number: usize,
    options: &SplitOptions,
) -> Result<PageDewarpInfo> {
    if output_page_number == 0 {
        return Err(PdfukeiError::ZeroPageNumber {
            flag: "output_page_number",
        });
    }
    options.validate()?;
    let base_opts = pre_layer_split_options(options);
    let (mut doc, report) = crate::splitter::split_pdf_bytes(raw_bytes, &base_opts)?;
    let layout = report.output_layout;
    let idx = output_page_number - 1;
    if idx >= layout.len() {
        return Err(PdfukeiError::PageOutOfRange {
            page: output_page_number,
            total: layout.len(),
        });
    }
    let resolved = crate::clean::dewarp::resolve_dewarp_for_pages(
        &mut doc,
        &layout,
        &[idx],
        &options.clean,
        None,
    )?;
    Ok(match resolved.get(&output_page_number) {
        Some(page) => PageDewarpInfo {
            status: page.status,
            curvature: page.curvature,
            mesh: page.mesh.clone(),
        },
        None => PageDewarpInfo {
            status: crate::clean::DewarpStatus::Skipped,
            curvature: None,
            mesh: None,
        },
    })
}

pub(crate) fn render_pdf_bytes_to_preview(
    raw_bytes: Vec<u8>,
    page_number: usize,
    max_width: f32,
) -> Result<RenderedPreview> {
    let mut rendered = render_pdf_bytes_to_previews(raw_bytes, &[page_number], max_width)?;
    Ok(rendered.remove(0))
}

pub(crate) fn render_pdf_bytes_to_previews(
    raw_bytes: Vec<u8>,
    page_numbers: &[usize],
    max_width: f32,
) -> Result<Vec<RenderedPreview>> {
    if page_numbers.is_empty() {
        return Ok(Vec::new());
    }
    if page_numbers.contains(&0) {
        return Err(PdfukeiError::ZeroPageNumber {
            flag: "page_number",
        });
    }
    let pdf = Pdf::new(Arc::new(raw_bytes)).map_err(|e| {
        PdfukeiError::VisualRender(format!("Failed to parse PDF for preview rendering: {e:?}"))
    })?;
    let pages = pdf.pages();
    let target_w = max_width.clamp(200.0, 2400.0);
    let cache = RenderCache::new();
    let interpreter = InterpreterSettings::default();
    let render_settings = RenderSettings::default();

    let mut out = Vec::with_capacity(page_numbers.len());
    for &page_number in page_numbers {
        let page = pages
            .get(page_number - 1)
            .ok_or(PdfukeiError::PageOutOfRange {
                page: page_number,
                total: pages.len(),
            })?;
        let (base_w, base_h) = page.render_dimensions();
        let scale = if base_w > 0.0 {
            (target_w / base_w).clamp(0.4, 2.0)
        } else {
            1.0
        };
        let pixmap = render(
            page,
            &cache,
            &interpreter,
            &render_settings,
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                ..Default::default()
            },
        );
        let width = pixmap.width() as u32;
        let height = pixmap.height() as u32;
        let png_bytes = pixmap.into_png().map_err(|e| {
            PdfukeiError::VisualRender(format!("Failed to encode preview PNG: {e:?}"))
        })?;
        out.push(RenderedPreview {
            png_bytes,
            width,
            height,
            width_pt: f64::from(base_w),
            height_pt: f64::from(base_h),
        });
    }
    Ok(out)
}

/// One inspected page serialized for the GUI (`camelCase`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInspectionDto {
    pub page_number: usize,
    pub display_width: f64,
    pub display_height: f64,
    pub aspect_ratio: f64,
    pub rotation_degrees: i64,
    pub should_split: bool,
    pub auto_should_split: bool,
    pub action: &'static str,
    pub auto_action: &'static str,
    pub whole_page_blank: bool,
    pub left_half_blank: bool,
    pub right_half_blank: bool,
    pub top_half_blank: bool,
    pub bottom_half_blank: bool,
    pub split_axis: &'static str,
    pub split_frac: Option<f64>,
    pub manual_override: Option<&'static str>,
    pub reason_code: &'static str,
    pub reason_text: String,
    pub log_line: String,
}

impl From<&PageInspection> for PageInspectionDto {
    fn from(pg: &PageInspection) -> Self {
        // Destructure without `..` so adding a PageInspection field forces
        // updating this single mapping (CLI/GUI contract cannot drift).
        let PageInspection {
            page_number,
            display_width,
            display_height,
            aspect_ratio,
            rotation_degrees,
            should_split,
            auto_should_split,
            action,
            auto_action,
            whole_page_blank,
            left_half_blank,
            right_half_blank,
            top_half_blank,
            bottom_half_blank,
            split_axis,
            split_frac,
            manual_override,
            reason_code,
            reason_text,
            log_line,
        } = pg;
        Self {
            page_number: *page_number,
            display_width: *display_width,
            display_height: *display_height,
            aspect_ratio: *aspect_ratio,
            rotation_degrees: *rotation_degrees,
            should_split: *should_split,
            auto_should_split: *auto_should_split,
            action,
            auto_action,
            whole_page_blank: *whole_page_blank,
            left_half_blank: *left_half_blank,
            right_half_blank: *right_half_blank,
            top_half_blank: *top_half_blank,
            bottom_half_blank: *bottom_half_blank,
            split_axis,
            split_frac: *split_frac,
            manual_override: manual_override.map(PageOverride::as_code),
            reason_code,
            reason_text: reason_text.clone(),
            log_line: log_line.clone(),
        }
    }
}

/// Document-level inspection DTO serialized for the GUI (`camelCase`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectionDto {
    pub input_pages: usize,
    pub split_count: usize,
    pub dropped_count: usize,
    pub output_pages: usize,
    pub detected_direction: &'static str,
    pub effective_rtl: bool,
    pub direction_reason: String,
    pub pages: Vec<PageInspectionDto>,
}

impl From<&PdfInspection> for InspectionDto {
    fn from(inspection: &PdfInspection) -> Self {
        let PdfInspection {
            input_pages,
            split_count,
            dropped_count,
            output_pages,
            detected_direction,
            effective_rtl,
            direction_reason,
            pages,
        } = inspection;
        Self {
            input_pages: *input_pages,
            split_count: *split_count,
            dropped_count: *dropped_count,
            output_pages: *output_pages,
            detected_direction: detected_direction.code(),
            effective_rtl: *effective_rtl,
            direction_reason: direction_reason.clone(),
            pages: pages.iter().map(PageInspectionDto::from).collect(),
        }
    }
}

/// One text-layer page entry for the GUI (`camelCase`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLayerPageDto {
    pub output_page_number: usize,
    pub source_input_page: usize,
    pub has_text_layer: bool,
}

/// Text-layer presence summary for the GUI (`camelCase`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLayerSummaryDto {
    pub pages_with_text: usize,
    pub total_output_pages: usize,
    pub pages: Vec<TextLayerPageDto>,
}

impl TextLayerSummaryDto {
    /// Summarize output pages that already carry a text layer.
    pub fn from_pages(pages: &[TextLayerPage]) -> Self {
        let present: Vec<TextLayerPageDto> = pages
            .iter()
            .filter(|pg| pg.has_text_layer)
            .map(|pg| TextLayerPageDto {
                output_page_number: pg.output_page_number,
                source_input_page: pg.source_input_page,
                has_text_layer: true,
            })
            .collect();
        Self {
            pages_with_text: present.len(),
            total_output_pages: pages.len(),
            pages: present,
        }
    }
}

/// Full inspection response for the GUI (`camelCase`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectResponseDto {
    pub path: String,
    pub file_name: String,
    #[serde(flatten)]
    pub inspection: InspectionDto,
    pub text_layer: Option<TextLayerSummaryDto>,
}

impl InspectResponseDto {
    pub fn new(
        path: String,
        file_name: String,
        inspection: &PdfInspection,
        text_layer: Option<TextLayerSummaryDto>,
    ) -> Self {
        Self {
            path,
            file_name,
            inspection: InspectionDto::from(inspection),
            text_layer,
        }
    }
}

/// Render a [`PdfInspection`] as a machine-readable JSON value.
///
/// The key set is the stable contract for agents and scripts: document-level
/// counts plus one entry per page with `action`, `auto_action`, `reason_code`,
/// and `manual_override` (`null` when the decision is fully automatic).
pub fn inspection_to_json(inspection: &PdfInspection) -> serde_json::Value {
    let mut value = snake_case_keys(
        serde_json::to_value(InspectionDto::from(inspection))
            .expect("InspectionDto is serializable"),
    );
    if let Some(pages) = value
        .get_mut("pages")
        .and_then(|pages| pages.as_array_mut())
    {
        for page in pages {
            if let Some(object) = page.as_object_mut() {
                // The CLI contract predates `log_line` and stays stable.
                object.remove("log_line");
            }
        }
    }
    value
}

/// Machine-readable embedded-text presence object for CLI dry-run JSON output.
pub fn text_layer_summary_to_json(pages: &[TextLayerPage]) -> serde_json::Value {
    snake_case_keys(
        serde_json::to_value(TextLayerSummaryDto::from_pages(pages))
            .expect("TextLayerSummaryDto is serializable"),
    )
}

fn describe_decision(decision: &SplitDecision) -> (&'static str, String) {
    // Single display table lives on `SplitDecision` (`reason_code` /
    // `reason_text` in `detector`); this wrapper only adapts its shape.
    (decision.reason_code(), decision.reason_text())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_inspection() -> PdfInspection {
        PdfInspection {
            input_pages: 2,
            split_count: 1,
            dropped_count: 0,
            output_pages: 3,
            detected_direction: DetectedDirection::HorizontalLtr,
            effective_rtl: false,
            direction_reason: "test".to_string(),
            pages: vec![
                PageInspection {
                    page_number: 1,
                    display_width: 400.0,
                    display_height: 600.0,
                    aspect_ratio: 400.0 / 600.0,
                    rotation_degrees: 0,
                    should_split: false,
                    auto_should_split: false,
                    action: "keep",
                    auto_action: "keep",
                    whole_page_blank: false,
                    left_half_blank: false,
                    right_half_blank: false,
                    top_half_blank: false,
                    bottom_half_blank: false,
                    split_axis: "lr",
                    split_frac: None,
                    manual_override: None,
                    reason_code: "keep_ratio",
                    reason_text: "単ページ維持".to_string(),
                    log_line: "Page    1: KEEP".to_string(),
                },
                PageInspection {
                    page_number: 2,
                    display_width: 1000.0,
                    display_height: 600.0,
                    aspect_ratio: 1000.0 / 600.0,
                    rotation_degrees: 0,
                    should_split: true,
                    auto_should_split: true,
                    action: "split",
                    auto_action: "split",
                    whole_page_blank: false,
                    left_half_blank: false,
                    right_half_blank: false,
                    top_half_blank: false,
                    bottom_half_blank: false,
                    split_axis: "lr",
                    split_frac: None,
                    manual_override: Some(PageOverride::ForceSplit),
                    reason_code: "split_manual",
                    reason_text: "手動指定により2分割".to_string(),
                    log_line: "Page    2: SPLIT".to_string(),
                },
            ],
        }
    }

    #[test]
    fn inspection_to_json_exposes_stable_agent_contract() {
        let v = inspection_to_json(&sample_inspection());
        assert_eq!(v["input_pages"], 2);
        assert_eq!(v["split_count"], 1);
        assert_eq!(v["dropped_count"], 0);
        assert_eq!(v["output_pages"], 3);
        assert_eq!(v["detected_direction"], "horizontal_ltr");
        assert_eq!(v["effective_rtl"], false);

        let pages = v["pages"].as_array().expect("pages must be an array");
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0]["action"], "keep");
        assert_eq!(pages[0]["reason_code"], "keep_ratio");
        assert!(pages[0]["manual_override"].is_null());
        assert_eq!(pages[1]["action"], "split");
        assert_eq!(pages[1]["manual_override"], "split");
        assert!(pages[0].get("log_line").is_none());
    }

    #[test]
    fn gui_inspection_dto_is_camel_case_single_mapping() {
        let dto = InspectionDto::from(&sample_inspection());
        let json = serde_json::to_value(&dto).unwrap();
        assert_eq!(json["inputPages"], 2);
        assert_eq!(json["detectedDirection"], "horizontal_ltr");
        assert_eq!(json["pages"][0]["shouldSplit"], false);
        assert_eq!(json["pages"][1]["manualOverride"], "split");
        assert_eq!(json["pages"][0]["logLine"], "Page    1: KEEP");
        let response = InspectResponseDto::new(
            "/tmp/a.pdf".to_string(),
            "a.pdf".to_string(),
            &sample_inspection(),
            None,
        );
        let response = serde_json::to_value(&response).unwrap();
        assert_eq!(response["path"], "/tmp/a.pdf");
        assert_eq!(response["fileName"], "a.pdf");
        assert_eq!(response["inputPages"], 2);
    }

    #[test]
    fn text_layer_summary_uses_one_mapping_for_cli_and_gui() {
        let pages = vec![
            TextLayerPage {
                output_page_number: 1,
                source_input_page: 1,
                has_text_layer: true,
            },
            TextLayerPage {
                output_page_number: 2,
                source_input_page: 2,
                has_text_layer: false,
            },
        ];
        let gui = serde_json::to_value(TextLayerSummaryDto::from_pages(&pages)).unwrap();
        assert_eq!(gui["pagesWithText"], 1);
        assert_eq!(gui["totalOutputPages"], 2);
        assert_eq!(gui["pages"][0]["outputPageNumber"], 1);
        assert_eq!(gui["pages"][0]["hasTextLayer"], true);

        let cli = text_layer_summary_to_json(&pages);
        assert_eq!(cli["pages_with_text"], 1);
        assert_eq!(cli["total_output_pages"], 2);
        assert_eq!(cli["pages"][0]["output_page_number"], 1);
        assert_eq!(cli["pages"][0]["has_text_layer"], true);
        assert_eq!(cli["pages"].as_array().unwrap().len(), 1);
    }

    fn build_inspect_pdf(with_text: bool) -> Vec<u8> {
        use lopdf::content::{Content, Operation};
        use lopdf::{Document, Object, Stream, dictionary};

        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut ops = Vec::new();
        if with_text {
            ops.push(Operation::new("BT", vec![]));
            ops.push(Operation::new(
                "Tj",
                vec![Object::String(
                    b"hello".to_vec(),
                    lopdf::StringFormat::Literal,
                )],
            ));
            ops.push(Operation::new("ET", vec![]));
        } else {
            ops.push(Operation::new("g", vec![Object::Real(0.1)]));
            ops.push(Operation::new(
                "re",
                vec![
                    Object::Real(40.0),
                    Object::Real(100.0),
                    Object::Real(320.0),
                    Object::Real(400.0),
                ],
            ));
            ops.push(Operation::new("f", vec![]));
        }
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 400.into(), 600.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    #[test]
    fn combined_inspect_matches_inspect_plus_split_for_text_and_scanned_pdfs() {
        let options = SplitOptions {
            no_visual: true,
            ..SplitOptions::default()
        };
        for with_text in [true, false] {
            let pdf = build_inspect_pdf(with_text);

            let inspection = inspect_pdf_bytes(pdf.clone(), &options).unwrap();
            let (doc, report) = crate::splitter::split_pdf_bytes(pdf.clone(), &options).unwrap();
            let pages = crate::pdf_text::page_text_presence(&doc, &report.output_layout).unwrap();
            let expected_text_layer = TextLayerSummaryDto::from_pages(&pages);

            let combined = inspect_pdf_bytes_with_text_layer(pdf, &options).unwrap();
            assert_eq!(
                serde_json::to_value(InspectionDto::from(&combined.inspection)).unwrap(),
                serde_json::to_value(InspectionDto::from(&inspection)).unwrap(),
                "inspection DTO changed (with_text={with_text})"
            );
            assert_eq!(
                serde_json::to_value(&combined.text_layer).unwrap(),
                serde_json::to_value(&expected_text_layer).unwrap(),
                "text-layer summary changed (with_text={with_text})"
            );
            let summary = combined.text_layer.expect("summary is present");
            assert_eq!(summary.pages_with_text, usize::from(with_text));
            assert_eq!(summary.total_output_pages, 1);
        }
    }

    #[test]
    fn render_preview_reports_physical_page_dimensions_in_points() {
        let preview = render_pdf_bytes_to_preview(build_inspect_pdf(false), 1, 480.0).unwrap();
        assert!(
            (preview.width_pt - 400.0).abs() < 0.01,
            "{}",
            preview.width_pt
        );
        assert!(
            (preview.height_pt - 600.0).abs() < 0.01,
            "{}",
            preview.height_pt
        );
        assert!(preview.width > 0 && preview.height > 0);
    }

    #[test]
    fn render_pdf_bytes_to_preview_rejects_zero_page_without_panicking() {
        let err = render_pdf_bytes_to_preview(Vec::new(), 0, 480.0).unwrap_err();
        assert!(matches!(
            err,
            PdfukeiError::ZeroPageNumber {
                flag: "page_number"
            }
        ));
    }

    #[test]
    fn estimate_cleaned_page_dewarp_returns_manual_mesh_and_rejects_bad_pages() {
        let pdf = build_inspect_pdf(false);
        let mesh = crate::clean::DewarpMesh::identity();
        let options = SplitOptions {
            no_visual: true,
            clean: crate::clean::CleanOptions {
                page_overrides: std::collections::BTreeMap::from([(
                    1,
                    crate::clean::PageCleanOverride {
                        dewarp_mesh: Some(mesh.clone()),
                        ..Default::default()
                    },
                )]),
                ..Default::default()
            },
            ..SplitOptions::default()
        };
        let info = estimate_cleaned_page_dewarp_bytes(pdf.clone(), 1, &options).unwrap();
        assert_eq!(info.status, crate::clean::DewarpStatus::Applied);
        assert_eq!(info.mesh, Some(mesh));
        assert!(info.curvature.is_some());

        // No dewarp intent at all -> skipped without a mesh.
        let plain = SplitOptions {
            no_visual: true,
            ..SplitOptions::default()
        };
        let skipped = estimate_cleaned_page_dewarp_bytes(pdf.clone(), 1, &plain).unwrap();
        assert_eq!(skipped.status, crate::clean::DewarpStatus::Skipped);
        assert!(skipped.mesh.is_none());

        assert!(matches!(
            estimate_cleaned_page_dewarp_bytes(pdf.clone(), 0, &plain),
            Err(PdfukeiError::ZeroPageNumber { .. })
        ));
        assert!(matches!(
            estimate_cleaned_page_dewarp_bytes(pdf, 99, &plain),
            Err(PdfukeiError::PageOutOfRange { .. })
        ));
    }

    #[test]
    fn render_cleaned_pages_preview_matches_single_and_preserves_caller_order() {
        use lopdf::content::{Content, Operation};
        use lopdf::{Document, Object, Stream, dictionary};

        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let ops = vec![
            Operation::new("g", vec![Object::Real(0.1)]),
            Operation::new(
                "re",
                vec![
                    Object::Real(40.0),
                    Object::Real(40.0),
                    Object::Real(220.0),
                    Object::Real(420.0),
                ],
            ),
            Operation::new("f", vec![]),
            Operation::new("g", vec![Object::Real(0.4)]),
            Operation::new(
                "re",
                vec![
                    Object::Real(440.0),
                    Object::Real(60.0),
                    Object::Real(320.0),
                    Object::Real(380.0),
                ],
            ),
            Operation::new("f", vec![]),
        ];
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 800.into(), 500.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        let mut spread_pdf = Vec::new();
        doc.save_to(&mut spread_pdf).unwrap();

        let mut opts = SplitOptions {
            no_visual: true,
            ..SplitOptions::default()
        };
        opts.page_overrides
            .insert(1, crate::detector::PageOverride::ForceSplit);
        opts.clean.deskew = true;
        opts.clean.crop_border = true;
        opts.clean.whiten = true;
        opts.clean.dpi = 72.0;

        assert!(
            render_cleaned_pages_preview_png_bytes(spread_pdf.clone(), &[], &opts, 320.0)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            render_cleaned_pages_preview_png_bytes(spread_pdf.clone(), &[1, 0], &opts, 320.0),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "output_page_number"
            })
        ));
        assert!(matches!(
            render_cleaned_pages_preview_png_bytes(spread_pdf.clone(), &[1, 99], &opts, 320.0),
            Err(PdfukeiError::PageOutOfRange { .. })
        ));

        let single_1 =
            render_cleaned_page_preview_png_bytes(spread_pdf.clone(), 1, &opts, 320.0).unwrap();
        let single_2 =
            render_cleaned_page_preview_png_bytes(spread_pdf.clone(), 2, &opts, 320.0).unwrap();

        let pair =
            render_cleaned_pages_preview_png_bytes(spread_pdf.clone(), &[1, 2], &opts, 320.0)
                .unwrap();
        assert_eq!(pair.len(), 2);
        assert_eq!(pair[0].png_bytes, single_1.png_bytes);
        assert_eq!(pair[1].png_bytes, single_2.png_bytes);

        let rev = render_cleaned_pages_preview_png_bytes(spread_pdf.clone(), &[2, 1], &opts, 320.0)
            .unwrap();
        assert_eq!(rev[0].png_bytes, single_2.png_bytes);
        assert_eq!(rev[1].png_bytes, single_1.png_bytes);

        let dup =
            render_cleaned_pages_preview_png_bytes(spread_pdf, &[1, 1], &opts, 320.0).unwrap();
        assert_eq!(dup.len(), 2);
        assert_eq!(dup[0].png_bytes, single_1.png_bytes);
        assert_eq!(dup[1].png_bytes, single_1.png_bytes);

        assert!(
            render_pdf_bytes_to_previews(Vec::new(), &[], 320.0)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            render_pdf_bytes_to_previews(Vec::new(), &[1, 0], 320.0),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "page_number"
            })
        ));
    }

    struct MockSuperRes {
        calls: std::sync::atomic::AtomicUsize,
    }

    impl crate::clean::super_res::SuperResBackend for MockSuperRes {
        fn upscale_2x_rgb(
            &self,
            rgb: &[u8],
            width: usize,
            height: usize,
            _protect_figures: bool,
        ) -> Result<(Vec<u8>, usize, usize)> {
            self.calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let mut out = Vec::with_capacity(rgb.len() * 4);
            for _ in 0..4 {
                out.extend_from_slice(rgb);
            }
            Ok((out, width * 2, height * 2))
        }
    }

    #[test]
    fn cleaned_preview_with_injected_super_res_backend_does_not_resolve_model() {
        let pdf = build_inspect_pdf(false);
        let mut opts = SplitOptions {
            no_visual: true,
            ..SplitOptions::default()
        };
        opts.clean.super_res = true;
        opts.clean.super_res_model_dir = Some(std::path::PathBuf::from(
            "/nonexistent/pdfukei-super-res-preview-test",
        ));
        let mock = MockSuperRes {
            calls: std::sync::atomic::AtomicUsize::new(0),
        };

        let rendered = render_cleaned_pages_preview_png_bytes_with_backend(
            pdf,
            &[1],
            &opts,
            320.0,
            Some(&mock),
        )
        .expect("injected backend must avoid model resolution");
        assert_eq!(mock.calls.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(rendered.len(), 1);
        assert!(rendered[0].width > 0 && rendered[0].height > 0);
    }

    #[test]
    fn pre_layer_split_options_keep_only_pre_layer_flags() {
        let mut opts = SplitOptions {
            ratio: 1.3,
            overlap: 0.01,
            no_visual: true,
            drop_blank_pages: true,
            redact_hidden: true,
            ..SplitOptions::default()
        };
        opts.clean.auto_rotate = true;
        opts.clean.adaptive_gutter = true;
        opts.clean
            .rotate_pages
            .insert(2, crate::geometry::Rotation::from_degrees(90));
        opts.clean.deskew = true;
        opts.clean.whiten = true;
        opts.clean.super_res = true;
        opts.clean.page_overrides.insert(
            1,
            crate::clean::PageCleanOverride {
                no_clean: true,
                ..Default::default()
            },
        );

        let base = pre_layer_split_options(&opts);
        assert_eq!(base.ratio, opts.ratio);
        assert_eq!(base.overlap, opts.overlap);
        assert_eq!(base.no_visual, opts.no_visual);
        assert_eq!(base.drop_blank_pages, opts.drop_blank_pages);
        assert!(!base.redact_hidden);
        assert!(base.clean.auto_rotate);
        assert!(base.clean.adaptive_gutter);
        assert_eq!(base.clean.rotate_pages, opts.clean.rotate_pages);
        assert!(!base.clean.deskew);
        assert!(!base.clean.whiten);
        assert!(!base.clean.super_res);
        assert!(base.clean.page_overrides.is_empty());
    }

    fn build_tone_spread_pdf() -> Vec<u8> {
        use lopdf::content::{Content, Operation};
        use lopdf::{Document, Object, Stream, dictionary};

        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let ops = vec![
            // Light gray paper background with two darker halves for tone/geometry tests.
            Operation::new("g", vec![Object::Real(0.85)]),
            Operation::new(
                "re",
                vec![
                    Object::Real(0.0),
                    Object::Real(0.0),
                    Object::Real(800.0),
                    Object::Real(500.0),
                ],
            ),
            Operation::new("f", vec![]),
            Operation::new("g", vec![Object::Real(0.15)]),
            Operation::new(
                "re",
                vec![
                    Object::Real(40.0),
                    Object::Real(40.0),
                    Object::Real(240.0),
                    Object::Real(420.0),
                ],
            ),
            Operation::new("f", vec![]),
            Operation::new("g", vec![Object::Real(0.4)]),
            Operation::new(
                "re",
                vec![
                    Object::Real(460.0),
                    Object::Real(60.0),
                    Object::Real(300.0),
                    Object::Real(380.0),
                ],
            ),
            Operation::new("f", vec![]),
        ];
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 800.into(), 500.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    fn tone_comparison_options() -> SplitOptions {
        use crate::clean::{CleanMode, NormalizedRect, PageCleanOverride};
        use crate::detector::{PageOverride, SplitAxisMode, VerticalOrder};

        let mut opts = SplitOptions {
            no_visual: true,
            split_axis: SplitAxisMode::LeftRight,
            vertical_order: VerticalOrder::TopToBottom,
            ..SplitOptions::default()
        };
        opts.page_overrides.insert(1, PageOverride::ForceSplit);
        opts.clean.deskew = true;
        opts.clean.crop_border = true;
        opts.clean.whiten = true;
        opts.clean.darken_ink = true;
        opts.clean.despeckle = true;
        opts.clean.enhance_text = true;
        opts.clean.mode = CleanMode::Gray;
        opts.clean.dpi = 150.0;
        opts.clean.page_overrides.insert(
            1,
            PageCleanOverride {
                content_box: Some(NormalizedRect {
                    x0: 0.05,
                    y0: 0.05,
                    x1: 0.95,
                    y1: 0.95,
                }),
                ..Default::default()
            },
        );
        opts
    }

    #[test]
    fn pre_layer2_comparison_options_disable_only_layer2_tone_and_mode_overrides() {
        use crate::clean::{
            CleanMode, DewarpMesh, MarginMode, NormalizedRect, PageCleanModeOverride,
            PageCleanOverride, PageDewarpOverride,
        };
        use crate::detector::{DirectionMode, PageOverride, SplitAxisMode, VerticalOrder};
        use crate::geometry::Rotation;

        let mut opts = SplitOptions {
            rtl: true,
            direction_mode: DirectionMode::Rtl,
            ratio: 1.3,
            overlap: 0.02,
            no_visual: true,
            no_split: true,
            gutter_threshold: 21.0,
            drop_blank_pages: true,
            prune_dropped_pages: true,
            redact_hidden: true,
            page_overrides: std::collections::BTreeMap::from([(2, PageOverride::ForceSplit)]),
            split_axis: SplitAxisMode::TopBottom,
            vertical_order: VerticalOrder::BottomToTop,
            ..SplitOptions::default()
        };
        opts.clean.auto_rotate = true;
        opts.clean.adaptive_gutter = true;
        opts.clean.deskew = true;
        opts.clean.crop_border = true;
        opts.clean.unify_margins = true;
        opts.clean.margin_mode = MarginMode::A4;
        opts.clean.whiten = true;
        opts.clean.whiten_strength = 0.8;
        opts.clean.darken_ink = true;
        opts.clean.ink_strength = 0.7;
        opts.clean.enhance_text = true;
        opts.clean.enhance_strength = 0.6;
        opts.clean.protect_figures = false;
        opts.clean.despeckle = true;
        opts.clean.mode = CleanMode::Mono;
        opts.clean.dpi = 400.0;
        opts.clean.dewarp = true;
        opts.clean.dewarp_depth = 3.0;
        opts.clean.super_res = true;
        opts.clean.super_res_model_dir = Some(std::path::PathBuf::from("/tmp/models"));
        opts.clean
            .rotate_pages
            .insert(2, Rotation::from_degrees(90));
        let rect = NormalizedRect {
            x0: 0.1,
            y0: 0.2,
            x1: 0.9,
            y1: 0.8,
        };
        let mesh = DewarpMesh::identity();
        opts.clean.page_overrides.insert(
            1,
            PageCleanOverride {
                mode: Some(PageCleanModeOverride::Auto),
                ..Default::default()
            },
        );
        opts.clean.page_overrides.insert(
            2,
            PageCleanOverride {
                mode: Some(PageCleanModeOverride::Gray),
                ..Default::default()
            },
        );
        opts.clean.page_overrides.insert(
            3,
            PageCleanOverride {
                mode: Some(PageCleanModeOverride::Mono),
                ..Default::default()
            },
        );
        opts.clean.page_overrides.insert(
            4,
            PageCleanOverride {
                mode: Some(PageCleanModeOverride::Off),
                no_clean: true,
                content_box: Some(rect),
                dewarp_mesh: Some(mesh.clone()),
                dewarp_mode: Some(PageDewarpOverride::Auto),
            },
        );
        opts.clean.page_overrides.insert(
            5,
            PageCleanOverride {
                mode: None,
                no_clean: true,
                content_box: Some(rect),
                dewarp_mesh: Some(mesh.clone()),
                dewarp_mode: Some(PageDewarpOverride::Off),
            },
        );

        let original = opts.clone();
        let before = pre_layer2_comparison_options(&opts);

        // Disabled Layer 2 tone/output switches and page mode overrides.
        assert!(!before.clean.whiten);
        assert!(!before.clean.darken_ink);
        assert!(!before.clean.despeckle);
        assert!(!before.clean.enhance_text);
        assert_eq!(before.clean.mode, CleanMode::Auto);
        assert_eq!(before.clean.page_overrides[&1].mode, None);
        assert_eq!(before.clean.page_overrides[&2].mode, None);
        assert_eq!(before.clean.page_overrides[&3].mode, None);

        // Non-tone strengths are retained (not applied for enhance_text=false).
        assert_eq!(before.clean.whiten_strength, 0.8);
        assert_eq!(before.clean.ink_strength, 0.7);
        assert_eq!(before.clean.enhance_strength, 0.6);
        assert!(!before.clean.protect_figures);

        // Split options and shared geometry/disable overrides are preserved.
        assert!(before.rtl);
        assert_eq!(before.direction_mode, DirectionMode::Rtl);
        assert_eq!(before.ratio, 1.3);
        assert_eq!(before.overlap, 0.02);
        assert!(before.no_visual && before.no_split);
        assert_eq!(before.gutter_threshold, 21.0);
        assert!(before.drop_blank_pages && before.prune_dropped_pages && before.redact_hidden);
        assert_eq!(before.page_overrides[&2], PageOverride::ForceSplit);
        assert_eq!(before.split_axis, SplitAxisMode::TopBottom);
        assert_eq!(before.vertical_order, VerticalOrder::BottomToTop);
        assert!(before.clean.auto_rotate && before.clean.adaptive_gutter);
        assert!(before.clean.deskew && before.clean.crop_border && before.clean.unify_margins);
        assert_eq!(before.clean.margin_mode, MarginMode::A4);
        assert_eq!(before.clean.dpi, 400.0);
        assert!(before.clean.dewarp);
        assert_eq!(before.clean.dewarp_depth, 3.0);
        assert!(before.clean.super_res);
        assert_eq!(
            before.clean.super_res_model_dir,
            Some(std::path::PathBuf::from("/tmp/models"))
        );
        assert_eq!(before.clean.rotate_pages[&2], Rotation::from_degrees(90));
        assert_eq!(
            before.clean.page_overrides[&4].mode,
            Some(PageCleanModeOverride::Off)
        );
        assert!(before.clean.page_overrides[&4].no_clean);
        assert_eq!(before.clean.page_overrides[&4].content_box, Some(rect));
        assert_eq!(
            before.clean.page_overrides[&4].dewarp_mesh,
            Some(mesh.clone())
        );
        assert_eq!(
            before.clean.page_overrides[&4].dewarp_mode,
            Some(PageDewarpOverride::Auto)
        );
        assert!(before.clean.page_overrides[&5].no_clean);
        assert_eq!(before.clean.page_overrides[&5].content_box, Some(rect));
        assert_eq!(before.clean.page_overrides[&5].dewarp_mesh, Some(mesh));
        assert_eq!(
            before.clean.page_overrides[&5].dewarp_mode,
            Some(PageDewarpOverride::Off)
        );

        // The source options are never modified.
        assert!(opts.clean.whiten);
        assert!(opts.clean.darken_ink);
        assert!(opts.clean.despeckle);
        assert!(opts.clean.enhance_text);
        assert_eq!(opts.clean.mode, CleanMode::Mono);
        assert_eq!(
            opts.clean.page_overrides[&1].mode,
            Some(PageCleanModeOverride::Auto)
        );
        assert_eq!(
            opts.clean.page_overrides[&2].mode,
            Some(PageCleanModeOverride::Gray)
        );
        assert_eq!(
            opts.clean.page_overrides[&3].mode,
            Some(PageCleanModeOverride::Mono)
        );
        assert_eq!(
            original.clean.page_overrides[&4],
            opts.clean.page_overrides[&4]
        );
    }

    #[test]
    fn comparison_preview_pair_matches_dimensions_and_differs_on_tone_pages() {
        let pdf = build_tone_spread_pdf();
        let opts = tone_comparison_options();

        let pair = render_cleaned_comparison_page_preview_png_bytes(pdf.clone(), 1, &opts, 320.0)
            .expect("comparison preview");
        assert_eq!(pair.before.width, pair.after.width);
        assert_eq!(pair.before.height, pair.after.height);
        assert_eq!(pair.before.width_pt, pair.after.width_pt);
        assert_eq!(pair.before.height_pt, pair.after.height_pt);
        assert_ne!(
            pair.before.png_bytes, pair.after.png_bytes,
            "Before (Layer2 tone off) must differ from After on a tone page"
        );

        // Output page 1 and 2 are both geometrically valid and target distinct halves.
        let pair2 = render_cleaned_comparison_page_preview_png_bytes(pdf, 2, &opts, 320.0)
            .expect("comparison preview page 2");
        assert_eq!(pair2.before.width, pair2.after.width);
        assert_eq!(pair2.before.height, pair2.after.height);
        assert_ne!(pair2.before.png_bytes, pair2.after.png_bytes);
        assert_ne!(pair.before.png_bytes, pair2.before.png_bytes);
    }

    #[test]
    fn comparison_preview_matches_individual_before_and_after_renders() {
        let pdf = build_tone_spread_pdf();
        let opts = tone_comparison_options();
        let before_opts = pre_layer2_comparison_options(&opts);
        for output_page in [1usize, 2] {
            let pair = render_cleaned_comparison_page_preview_png_bytes(
                pdf.clone(),
                output_page,
                &opts,
                320.0,
            )
            .unwrap();
            let expected_before = render_cleaned_page_preview_png_bytes(
                pdf.clone(),
                output_page,
                &before_opts,
                320.0,
            )
            .unwrap();
            let expected_after =
                render_cleaned_page_preview_png_bytes(pdf.clone(), output_page, &opts, 320.0)
                    .unwrap();
            assert_eq!(pair.before.png_bytes, expected_before.png_bytes);
            assert_eq!(pair.after.png_bytes, expected_after.png_bytes);
        }
    }

    #[test]
    fn comparison_preview_is_identical_when_layer2_tone_is_disabled() {
        let pdf = build_tone_spread_pdf();
        let mut opts = SplitOptions {
            no_visual: true,
            ..SplitOptions::default()
        };
        opts.page_overrides
            .insert(1, crate::detector::PageOverride::ForceSplit);
        opts.clean.deskew = true;

        let pair = render_cleaned_comparison_page_preview_png_bytes(pdf, 1, &opts, 320.0).unwrap();
        assert_eq!(pair.before.png_bytes, pair.after.png_bytes);
        assert_eq!(pair.before.width, pair.after.width);
        assert_eq!(pair.before.height, pair.after.height);
    }

    #[test]
    fn comparison_preview_rejects_zero_out_of_range_and_invalid_options() {
        let pdf = build_tone_spread_pdf();
        let opts = tone_comparison_options();
        assert!(matches!(
            render_cleaned_comparison_page_preview_png_bytes(pdf.clone(), 0, &opts, 320.0),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "output_page_number"
            })
        ));
        assert!(matches!(
            render_cleaned_comparison_page_preview_png_bytes(pdf.clone(), 99, &opts, 320.0),
            Err(PdfukeiError::PageOutOfRange { page: 99, total: 2 })
        ));
        let mut bad = opts;
        bad.clean.whiten_strength = 2.0;
        assert!(matches!(
            render_cleaned_comparison_page_preview_png_bytes(pdf, 1, &bad, 320.0),
            Err(PdfukeiError::InvalidWhitenStrength(_))
        ));
    }

    #[test]
    fn comparison_dimension_mismatch_is_rejected() {
        let base = RenderedPreview {
            png_bytes: vec![1],
            width: 100,
            height: 200,
            width_pt: 400.0,
            height_pt: 600.0,
        };
        assert!(ensure_comparison_dimensions_match(&base, &base).is_ok());
        let mut bad_raster = base.clone();
        bad_raster.width = 101;
        assert!(matches!(
            ensure_comparison_dimensions_match(&base, &bad_raster),
            Err(PdfukeiError::VisualRender(_))
        ));
        let mut bad_pt = base.clone();
        bad_pt.height_pt = 601.0;
        assert!(matches!(
            ensure_comparison_dimensions_match(&base, &bad_pt),
            Err(PdfukeiError::VisualRender(_))
        ));
    }

    #[test]
    fn pre_layer_split_options_full_clean_projection_is_pinned() {
        use crate::clean::CleanOptions;
        use crate::geometry::Rotation;
        use std::collections::BTreeMap;

        let options = SplitOptions {
            rtl: true,
            ratio: 1.4,
            no_visual: true,
            redact_hidden: true,
            page_overrides: BTreeMap::from([(1, PageOverride::ForceSplit)]),
            clean: CleanOptions {
                auto_rotate: true,
                adaptive_gutter: true,
                deskew: true,
                crop_border: true,
                unify_margins: true,
                whiten: true,
                mode: crate::clean::CleanMode::Gray,
                dpi: 150.0,
                dewarp: true,
                super_res: true,
                rotate_pages: BTreeMap::from([(2, Rotation::from_degrees(270))]),
                page_overrides: BTreeMap::from([(
                    1,
                    crate::clean::PageCleanOverride {
                        no_clean: true,
                        ..Default::default()
                    },
                )]),
                ..Default::default()
            },
            ..Default::default()
        };
        let source_before = options.clone();
        let base = pre_layer_split_options(&options);
        assert_eq!(
            base.clean,
            CleanOptions {
                auto_rotate: true,
                adaptive_gutter: true,
                rotate_pages: BTreeMap::from([(2, Rotation::from_degrees(270))]),
                ..Default::default()
            }
        );
        assert!(base.rtl);
        assert_eq!(base.ratio, 1.4);
        assert!(base.no_visual);
        assert_eq!(base.page_overrides, options.page_overrides);
        assert!(!base.redact_hidden);
        assert_eq!(options.clean, source_before.clean);
    }

    #[test]
    fn pre_layer2_comparison_options_full_clean_projection_is_pinned() {
        use crate::clean::{
            CleanMode, CleanOptions, DewarpMesh, MarginMode, NormalizedRect, PageCleanModeOverride,
            PageCleanOverride, PageDewarpOverride,
        };
        use crate::geometry::Rotation;
        use std::collections::BTreeMap;
        use std::path::PathBuf;

        let rect = NormalizedRect {
            x0: 0.1,
            y0: 0.2,
            x1: 0.9,
            y1: 0.8,
        };
        let mesh = DewarpMesh::identity();
        let options = SplitOptions {
            redact_hidden: true,
            clean: CleanOptions {
                auto_rotate: true,
                adaptive_gutter: true,
                deskew: true,
                crop_border: true,
                unify_margins: true,
                margin_mode: MarginMode::B5,
                whiten: true,
                whiten_strength: 0.75,
                darken_ink: true,
                ink_strength: 0.35,
                enhance_text: true,
                enhance_strength: 0.65,
                protect_figures: false,
                despeckle: true,
                mode: CleanMode::Mono,
                dpi: 240.0,
                dewarp: true,
                dewarp_depth: 2.75,
                super_res: true,
                super_res_model_dir: Some(PathBuf::from("/models/x")),
                rotate_pages: BTreeMap::from([(2, Rotation::from_degrees(90))]),
                page_overrides: BTreeMap::from([
                    (
                        1,
                        PageCleanOverride {
                            mode: Some(PageCleanModeOverride::Auto),
                            ..Default::default()
                        },
                    ),
                    (
                        2,
                        PageCleanOverride {
                            mode: Some(PageCleanModeOverride::Gray),
                            ..Default::default()
                        },
                    ),
                    (
                        3,
                        PageCleanOverride {
                            mode: Some(PageCleanModeOverride::Mono),
                            ..Default::default()
                        },
                    ),
                    (
                        4,
                        PageCleanOverride {
                            content_box: Some(rect),
                            no_clean: false,
                            mode: Some(PageCleanModeOverride::Off),
                            dewarp_mesh: Some(mesh.clone()),
                            dewarp_mode: Some(PageDewarpOverride::Off),
                        },
                    ),
                    (
                        5,
                        PageCleanOverride {
                            content_box: None,
                            no_clean: true,
                            mode: None,
                            dewarp_mesh: None,
                            dewarp_mode: Some(PageDewarpOverride::Auto),
                        },
                    ),
                ]),
            },
            ..SplitOptions::default()
        };
        let source_before = options.clone();
        let before = pre_layer2_comparison_options(&options);
        let expected_clean = CleanOptions {
            auto_rotate: true,
            adaptive_gutter: true,
            deskew: true,
            crop_border: true,
            unify_margins: true,
            margin_mode: MarginMode::B5,
            whiten: false,
            whiten_strength: 0.75,
            darken_ink: false,
            ink_strength: 0.35,
            enhance_text: false,
            enhance_strength: 0.65,
            protect_figures: false,
            despeckle: false,
            mode: CleanMode::Auto,
            dpi: 240.0,
            dewarp: true,
            dewarp_depth: 2.75,
            super_res: true,
            super_res_model_dir: Some(PathBuf::from("/models/x")),
            rotate_pages: BTreeMap::from([(2, Rotation::from_degrees(90))]),
            page_overrides: BTreeMap::from([
                (
                    1,
                    PageCleanOverride {
                        mode: None,
                        ..Default::default()
                    },
                ),
                (
                    2,
                    PageCleanOverride {
                        mode: None,
                        ..Default::default()
                    },
                ),
                (
                    3,
                    PageCleanOverride {
                        mode: None,
                        ..Default::default()
                    },
                ),
                (
                    4,
                    PageCleanOverride {
                        content_box: Some(rect),
                        no_clean: false,
                        mode: Some(PageCleanModeOverride::Off),
                        dewarp_mesh: Some(mesh.clone()),
                        dewarp_mode: Some(PageDewarpOverride::Off),
                    },
                ),
                (
                    5,
                    PageCleanOverride {
                        content_box: None,
                        no_clean: true,
                        mode: None,
                        dewarp_mesh: None,
                        dewarp_mode: Some(PageDewarpOverride::Auto),
                    },
                ),
            ]),
        };
        assert_eq!(before.clean, expected_clean);
        assert!(before.redact_hidden);
        assert_eq!(options.clean, source_before.clean);
    }

    fn fnv1a64(bytes: &[u8]) -> u64 {
        const OFFSET: u64 = 0xcbf29ce484222325;
        const PRIME: u64 = 0x100000001b3;
        let mut hash = OFFSET;
        for b in bytes {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(PRIME);
        }
        hash
    }

    #[test]
    fn cleaned_preview_representative_png_bytes_are_pinned() {
        let pdf = build_tone_spread_pdf();
        let mut opts = SplitOptions {
            no_visual: true,
            ..SplitOptions::default()
        };
        opts.page_overrides
            .insert(1, crate::detector::PageOverride::ForceSplit);
        opts.clean.deskew = true;
        opts.clean.crop_border = true;
        opts.clean.unify_margins = true;
        opts.clean.dpi = 72.0;

        let rendered = render_cleaned_pages_preview_png_bytes(pdf, &[1, 2], &opts, 320.0).unwrap();
        assert_eq!(rendered.len(), 2);
        assert_eq!(
            fnv1a64(&rendered[0].png_bytes),
            16409966798903327829,
            "cleaned preview page 1 PNG bytes changed"
        );
        assert_eq!(
            fnv1a64(&rendered[1].png_bytes),
            6624074972784347566,
            "cleaned preview page 2 PNG bytes changed"
        );
    }

    #[test]
    fn preview_layer1_planner_receives_single_kept_flags_matching_layout() {
        let pdf = build_tone_spread_pdf();
        let mut opts = SplitOptions {
            no_visual: true,
            ..SplitOptions::default()
        };
        opts.page_overrides
            .insert(1, crate::detector::PageOverride::ForceSplit);
        opts.clean.deskew = true;
        let base = pre_layer_split_options(&opts);
        let (mut doc, report) = crate::splitter::split_pdf_bytes(pdf, &base).unwrap();
        let flags = crate::splitter::single_kept_flags_for_layout(
            &report.output_layout,
            &report.detections,
        );
        assert_eq!(flags.len(), report.output_layout.len());
        assert_eq!(report.output_layout.len(), 2);
        let mut layout = report.output_layout;
        let reasons = crate::clean::compose::apply_layer1_preview_pages(
            &mut doc,
            &mut layout,
            &[0, 1],
            &flags,
            &opts.clean,
            &std::collections::BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(reasons, vec![None, None]);
    }
}
