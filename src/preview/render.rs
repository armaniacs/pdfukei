//! PNG preview rendering, cleaned preview request pipeline, comparison pairs,
//! and single-page dewarp estimation.

use std::path::Path;
use std::sync::Arc;

use hayro::RenderCache;

use crate::clean::{CleanMode, CleanOptions, PageCleanOverride};
use crate::ocr::model_store::ModelProgressFn;
use crate::render_session::{page_at, parse_pdf_for_render, render_page_scaled, render_scale_for};
use crate::splitter::SplitOptions;
use crate::{PdfukeiError, Result};

use super::{ensure_nonzero_page, ensure_nonzero_pages, read_input_bytes};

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

enum PreviewSource<'a> {
    Path(&'a Path),
    Bytes(Vec<u8>),
}

/// Internal request context unifying validation, source loading, pre-layer
/// splitting, Layer 1/2 application, backend injection, and progress forwarding.
pub(super) struct CleanPreviewRequest<'a> {
    source: PreviewSource<'a>,
    output_page_numbers: &'a [usize],
    options: &'a SplitOptions,
    max_width: f32,
    super_res_backend: Option<&'a dyn crate::clean::super_res::SuperResBackend>,
    use_super_res_render_budget: bool,
    model_progress: Option<ModelProgressFn<'a>>,
}

impl<'a> CleanPreviewRequest<'a> {
    fn new(
        source: PreviewSource<'a>,
        output_page_numbers: &'a [usize],
        options: &'a SplitOptions,
        max_width: f32,
    ) -> Self {
        Self {
            source,
            output_page_numbers,
            options,
            max_width,
            super_res_backend: None,
            use_super_res_render_budget: options.clean.super_res,
            model_progress: None,
        }
    }

    pub(super) fn from_path(
        input: &'a Path,
        output_page_numbers: &'a [usize],
        options: &'a SplitOptions,
        max_width: f32,
    ) -> Self {
        Self::new(
            PreviewSource::Path(input),
            output_page_numbers,
            options,
            max_width,
        )
    }

    pub(super) fn from_bytes(
        raw_bytes: Vec<u8>,
        output_page_numbers: &'a [usize],
        options: &'a SplitOptions,
        max_width: f32,
    ) -> Self {
        Self::new(
            PreviewSource::Bytes(raw_bytes),
            output_page_numbers,
            options,
            max_width,
        )
    }

    pub(super) fn with_backend(
        mut self,
        super_res_backend: Option<&'a dyn crate::clean::super_res::SuperResBackend>,
    ) -> Self {
        self.super_res_backend = super_res_backend;
        self
    }

    pub(super) fn with_super_res_render_budget(mut self, enabled: bool) -> Self {
        self.use_super_res_render_budget = enabled;
        self
    }

    pub(super) fn with_progress(mut self, model_progress: Option<ModelProgressFn<'a>>) -> Self {
        self.model_progress = model_progress;
        self
    }
}

fn resolve_preview_source(source: PreviewSource<'_>) -> Result<Vec<u8>> {
    match source {
        PreviewSource::Path(path) => read_input_bytes(path),
        PreviewSource::Bytes(bytes) => Ok(bytes),
    }
}

/// Resolve 1-based requested output page numbers to sorted, deduplicated
/// 0-based layout indices, rejecting any page beyond `layout_len`.
pub(super) fn resolve_target_page_indices(
    layout_len: usize,
    output_page_numbers: &[usize],
) -> Result<Vec<usize>> {
    let mut unique_indices = std::collections::BTreeSet::new();
    for &page_num in output_page_numbers {
        let idx = page_num - 1;
        if idx >= layout_len {
            return Err(PdfukeiError::PageOutOfRange {
                page: page_num,
                total: layout_len,
            });
        }
        unique_indices.insert(idx);
    }
    Ok(unique_indices.into_iter().collect())
}

pub(super) fn render_cleaned_pages_with_request(
    request: CleanPreviewRequest<'_>,
) -> Result<Vec<RenderedPreview>> {
    if request.output_page_numbers.is_empty() {
        return Ok(Vec::new());
    }
    ensure_nonzero_pages(request.output_page_numbers, "output_page_number")?;
    request.options.validate()?;
    let raw_bytes = resolve_preview_source(request.source)?;
    // Run the split stage with only pre-layer options (orientation/gutter and
    // splitter overrides). Layer 1/2 are applied solely to the requested pages.
    let base_opts = pre_layer_split_options(request.options);
    let (mut doc, report) = crate::splitter::split_pdf_bytes(raw_bytes, &base_opts)?;
    let single_kept =
        crate::splitter::single_kept_flags_for_layout(&report.output_layout, &report.detections);
    let mut layout = report.output_layout;
    let target_indices = resolve_target_page_indices(layout.len(), request.output_page_numbers)?;
    let resolved_dewarp = crate::clean::dewarp::resolve_dewarp_for_pages(
        &mut doc,
        &layout,
        &target_indices,
        &request.options.clean,
        None,
    )?;
    if request.options.clean.is_layer1_enabled() {
        // Layer 1 skip reasons affect the in-memory document (skipped pages keep
        // original content) and are intentionally not surfaced in the preview
        // DTO/PNG contract; visible preview output stays as before.
        let _ = crate::clean::compose::apply_layer1_preview_pages(
            &mut doc,
            &mut layout,
            &target_indices,
            &single_kept,
            &request.options.clean,
            &resolved_dewarp,
        )?;
    }
    if request.options.clean.is_layer2_enabled() {
        crate::clean::enhance::apply_layer2_preview_pages_with_budget_and_progress(
            &mut doc,
            &mut layout,
            &target_indices,
            &single_kept,
            &request.options.clean,
            &resolved_dewarp,
            request.super_res_backend,
            request.use_super_res_render_budget,
            request.model_progress,
        )?;
    }
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).map_err(|e| {
        PdfukeiError::VisualRender(format!("Failed to serialize cleaned preview PDF: {e}"))
    })?;
    render_pdf_bytes_to_previews(bytes, request.output_page_numbers, request.max_width)
}

fn render_cleaned_page_with_request(request: CleanPreviewRequest<'_>) -> Result<RenderedPreview> {
    let mut rendered = render_cleaned_pages_with_request(request)?;
    Ok(rendered.remove(0))
}

fn render_cleaned_comparison_with_request(
    request: CleanPreviewRequest<'_>,
) -> Result<RenderedComparisonPreview> {
    let &[output_page_number] = request.output_page_numbers else {
        return Err(PdfukeiError::VisualRender(
            "Comparison preview expects exactly one output page".to_string(),
        ));
    };
    ensure_nonzero_page(output_page_number, "output_page_number")?;
    request.options.validate()?;
    let raw_bytes = resolve_preview_source(request.source)?;
    let before_options = pre_layer2_comparison_options(request.options);
    let page_numbers = [output_page_number];
    let before = render_cleaned_page_with_request(
        CleanPreviewRequest::from_bytes(
            raw_bytes.clone(),
            &page_numbers,
            &before_options,
            request.max_width,
        )
        .with_super_res_render_budget(request.options.clean.super_res),
    )?;
    let after = render_cleaned_page_with_request(
        CleanPreviewRequest::from_bytes(
            raw_bytes,
            &page_numbers,
            request.options,
            request.max_width,
        )
        .with_backend(request.super_res_backend)
        .with_progress(request.model_progress),
    )?;
    ensure_comparison_dimensions_match(&before, &after)?;
    Ok(RenderedComparisonPreview { before, after })
}

/// Render a 1-based page from a PDF file into a PNG image scaled to fit `max_width`.
pub fn render_page_preview_png(
    input: &Path,
    page_number: usize,
    max_width: f32,
) -> Result<RenderedPreview> {
    ensure_nonzero_page(page_number, "page_number")?;
    let raw_bytes = read_input_bytes(input)?;
    render_page_preview_png_bytes(raw_bytes, page_number, max_width)
}

/// In-memory PNG preview renderer for a 1-based page number.
/// 本番経路: [`render_page_preview_png`] ／ 統合テスト用。
pub fn render_page_preview_png_bytes(
    raw_bytes: Vec<u8>,
    page_number: usize,
    max_width: f32,
) -> Result<RenderedPreview> {
    ensure_nonzero_page(page_number, "page_number")?;
    render_pdf_bytes_to_preview(raw_bytes, page_number, max_width)
}

/// Render the cleaned (Layer 1 + Layer 2) form of one 1-based output page to
/// PNG. Only the requested page is analyzed/encoded; other pages are not
/// rewritten or re-encoded.
/// 本番経路: なし（本番は [`render_cleaned_pages_preview_png_with_progress`] を使用）／ 統合テスト用。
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
pub(crate) fn render_cleaned_page_preview_png_with_progress(
    input: &Path,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<RenderedPreview> {
    let page_numbers = [output_page_number];
    render_cleaned_page_with_request(
        CleanPreviewRequest::from_path(input, &page_numbers, options, max_width)
            .with_progress(model_progress),
    )
}

/// Render the cleaned (Layer 1 + Layer 2) form of multiple 1-based output pages
/// in a single load/split/analysis pass, returning previews in the exact caller
/// order (supporting RTL reverse order and duplicate indices).
/// 本番経路: [`render_cleaned_pages_preview_png_with_progress`] ／ 統合テスト用。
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
    render_cleaned_pages_with_request(
        CleanPreviewRequest::from_path(input, output_page_numbers, options, max_width)
            .with_progress(model_progress),
    )
}

/// Derive the Before options for the comparison slider: disable Layer 2
/// tone/output/super-resolution settings while preserving split geometry,
/// Layer 1, dewarp and per-page disabling overrides. Exhaustive destructuring
/// makes a newly added `CleanOptions` field a compile error until projected here.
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
        super_res: _,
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
        super_res: false,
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

pub(super) fn ensure_comparison_dimensions_match(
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
/// 本番経路: [`render_cleaned_comparison_page_preview_png_with_progress`] ／ 統合テスト用。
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
    let page_numbers = [output_page_number];
    render_cleaned_comparison_with_request(
        CleanPreviewRequest::from_path(input, &page_numbers, options, max_width)
            .with_progress(model_progress),
    )
}

/// In-memory variant of [`render_cleaned_comparison_page_preview_png`].
/// 本番経路: なし（本番は [`render_cleaned_comparison_page_preview_png_with_progress`] を使用）／ 統合テスト用。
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
pub(crate) fn render_cleaned_comparison_page_preview_png_bytes_with_progress(
    raw_bytes: Vec<u8>,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<RenderedComparisonPreview> {
    let page_numbers = [output_page_number];
    render_cleaned_comparison_with_request(
        CleanPreviewRequest::from_bytes(raw_bytes, &page_numbers, options, max_width)
            .with_progress(model_progress),
    )
}

/// Backend-injectable test variant of [`render_cleaned_comparison_page_preview_png_bytes`].
#[cfg(test)]
pub(crate) fn render_cleaned_comparison_page_preview_png_bytes_with_backend(
    raw_bytes: Vec<u8>,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
    super_res_backend: Option<&dyn crate::clean::super_res::SuperResBackend>,
) -> Result<RenderedComparisonPreview> {
    let page_numbers = [output_page_number];
    render_cleaned_comparison_with_request(
        CleanPreviewRequest::from_bytes(raw_bytes, &page_numbers, options, max_width)
            .with_backend(super_res_backend),
    )
}

/// In-memory variant of [`render_cleaned_page_preview_png`].
/// 本番経路: なし（本番は [`render_cleaned_pages_preview_png_with_progress`] を使用）／ 統合テスト用。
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
pub(crate) fn render_cleaned_page_preview_png_bytes_with_progress(
    raw_bytes: Vec<u8>,
    output_page_number: usize,
    options: &SplitOptions,
    max_width: f32,
    model_progress: Option<ModelProgressFn<'_>>,
) -> Result<RenderedPreview> {
    let page_numbers = [output_page_number];
    render_cleaned_page_with_request(
        CleanPreviewRequest::from_bytes(raw_bytes, &page_numbers, options, max_width)
            .with_progress(model_progress),
    )
}

/// Split-stage options carrying only pre-layer flags (orientation/gutter and splitter overrides).
/// Exhaustive destructuring makes a newly added `CleanOptions` field a compile
/// error until its pre-layer projection is decided here.
pub(super) fn pre_layer_split_options(options: &SplitOptions) -> SplitOptions {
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
/// 本番経路: なし（本番は [`render_cleaned_pages_preview_png_with_progress`] を使用）／ 統合テスト用。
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
pub(crate) fn render_cleaned_pages_preview_png_bytes_with_progress(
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
    render_cleaned_pages_with_request(
        CleanPreviewRequest::from_bytes(raw_bytes, output_page_numbers, options, max_width)
            .with_backend(super_res_backend)
            .with_progress(model_progress),
    )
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
    ensure_nonzero_page(output_page_number, "output_page_number")?;
    options.validate()?;
    let raw_bytes = read_input_bytes(input)?;
    estimate_cleaned_page_dewarp_bytes(raw_bytes, output_page_number, options)
}

/// In-memory variant of [`estimate_cleaned_page_dewarp`].
pub fn estimate_cleaned_page_dewarp_bytes(
    raw_bytes: Vec<u8>,
    output_page_number: usize,
    options: &SplitOptions,
) -> Result<PageDewarpInfo> {
    ensure_nonzero_page(output_page_number, "output_page_number")?;
    options.validate()?;
    let base_opts = pre_layer_split_options(options);
    let (mut doc, report) = crate::splitter::split_pdf_bytes(raw_bytes, &base_opts)?;
    let layout = report.output_layout;
    let target_indices = resolve_target_page_indices(layout.len(), &[output_page_number])?;
    let resolved = crate::clean::dewarp::resolve_dewarp_for_pages(
        &mut doc,
        &layout,
        &target_indices,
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

/// Long-side pixel cap for preview pixmaps (2400 px).
///
/// A page whose previous rendered long side (base-scaled `long_side_pt ×
/// base_scale`) was at or below 2400 px keeps its exact base scale and
/// therefore byte-identical PNG output; only pages whose old rendered long
/// side exceeded 2400 px shrink to the cap (e.g. an A3 1684 pt long side at
/// `max_width` 2400 previously rendered at 2.0 → 3368 px; tall/narrow pages
/// whose height scaled without bound likewise). This avoids the multi-GB
/// `Pixmap` allocation — a `vec!` failure aborts, past the panic guard —
/// that a huge MediaBox used to trigger.
const MAX_PREVIEW_RENDER_DIM_PX: f32 = 2400.0;

pub(crate) fn render_pdf_bytes_to_previews(
    raw_bytes: Vec<u8>,
    page_numbers: &[usize],
    max_width: f32,
) -> Result<Vec<RenderedPreview>> {
    if page_numbers.is_empty() {
        return Ok(Vec::new());
    }
    ensure_nonzero_pages(page_numbers, "page_number")?;
    let pdf = parse_pdf_for_render(Arc::new(raw_bytes), "PDF for preview rendering")?;
    let pages = pdf.pages();
    let target_w = max_width.clamp(200.0, 2400.0);
    let cache = RenderCache::new();

    let mut out = Vec::with_capacity(page_numbers.len());
    for &page_number in page_numbers {
        let page = page_at(pages, page_number - 1)?;
        let (base_w, base_h) = page.render_dimensions();
        let base_scale = if base_w > 0.0 {
            (target_w / base_w).clamp(0.4, 2.0)
        } else {
            1.0
        };
        let scale = render_scale_for(base_w.max(base_h), base_scale, MAX_PREVIEW_RENDER_DIM_PX);
        let pixmap = render_page_scaled(page, &cache, scale)?;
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
