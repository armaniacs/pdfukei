//! GUI preview rendering services (Tauri-runtime independent).
//!
//! Tauri command wrappers in `main.rs` only adapt arguments and call these
//! functions so preview rendering, speculative-cache reuse, and error mapping
//! can be tested without an `AppHandle`.

use std::collections::BTreeMap;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use pdfukei::speculative::{SpeculativeKey, SpeculativeManager};
use serde::Serialize;

use super::{GuiCleanFileOverrides, GuiSplitOptions, format_gui_error, resolve_gui_split_options};

/// Serialized preview page returned to the frontend (`camelCase`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PreviewResponse {
    pub(crate) page_number: usize,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) page_width_pt: f64,
    pub(crate) page_height_pt: f64,
    pub(crate) data_url: String,
}

/// Rendered comparison pair returned to the frontend (`camelCase`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ComparisonPreviewResponse {
    pub(crate) page_number: usize,
    pub(crate) before: PreviewResponse,
    pub(crate) after: PreviewResponse,
}

pub(crate) fn preview_response_from_rendered(
    output_page_number: usize,
    rendered: pdfukei::preview::RenderedPreview,
) -> PreviewResponse {
    let b64 = BASE64.encode(&rendered.png_bytes);
    PreviewResponse {
        page_number: output_page_number,
        width: rendered.width,
        height: rendered.height,
        page_width_pt: rendered.width_pt,
        page_height_pt: rendered.height_pt,
        data_url: format!("data:image/png;base64,{b64}"),
    }
}

/// Render one original (Before) page preview. Mirrors the legacy GUI error
/// formatting (`{e:#}`) so error display is unchanged.
pub(crate) fn render_page_preview_impl(
    path: &Path,
    page_number: usize,
    max_width: f32,
) -> Result<PreviewResponse, String> {
    let rendered = pdfukei::preview::render_page_preview_png(path, page_number, max_width)
        .map_err(|e| format!("{e:#}"))?;
    Ok(preview_response_from_rendered(page_number, rendered))
}

/// Render selected output pages (After) with speculative-cache reuse and
/// batched misses while preserving the caller's requested order.
pub(crate) fn render_cleaned_pages_preview_impl(
    manager: &SpeculativeManager,
    path: &Path,
    output_page_numbers: &[usize],
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: f32,
) -> Result<Vec<PreviewResponse>, String> {
    if output_page_numbers.is_empty() {
        return Ok(Vec::new());
    }
    let core_opts =
        resolve_gui_split_options(&options, page_overrides, clean_overrides.as_ref(), None)?;
    let key = SpeculativeKey::new(path, &core_opts, None).ok();
    let mut slots: Vec<Option<PreviewResponse>> = vec![None; output_page_numbers.len()];
    let mut missing: Vec<(usize, usize)> = Vec::new();
    for (pos, &output_page_number) in output_page_numbers.iter().enumerate() {
        if let Some(ref k) = key
            && let Some(cached) = manager.render_cached_preview(k, output_page_number, max_width)
        {
            let rendered = cached.map_err(|e| format!("{:#}", format_gui_error(e)))?;
            slots[pos] = Some(preview_response_from_rendered(output_page_number, rendered));
        } else {
            missing.push((pos, output_page_number));
        }
    }
    if !missing.is_empty() {
        let missing_nums: Vec<usize> = missing.iter().map(|&(_, num)| num).collect();
        let rendered_list = pdfukei::preview::render_cleaned_pages_preview_png(
            path,
            &missing_nums,
            &core_opts,
            max_width,
        )
        .map_err(|e| format!("{:#}", format_gui_error(e)))?;
        for ((pos, output_page_number), rendered) in missing.into_iter().zip(rendered_list) {
            slots[pos] = Some(preview_response_from_rendered(output_page_number, rendered));
        }
    }
    Ok(slots.into_iter().flatten().collect())
}

/// Single-page cleaned preview service (wrapper over the batch path preserving
/// the existing empty-result error).
pub(crate) fn render_cleaned_page_preview_impl(
    manager: &SpeculativeManager,
    path: &Path,
    output_page_number: usize,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: f32,
) -> Result<PreviewResponse, String> {
    let mut responses = render_cleaned_pages_preview_impl(
        manager,
        path,
        &[output_page_number],
        options,
        page_overrides,
        clean_overrides,
        max_width,
    )?;
    responses
        .pop()
        .ok_or_else(|| "Preview rendering returned no page".to_string())
}

/// Before/After comparison preview for one output page. Bypasses the
/// speculative cache; the frontend caches comparison pairs itself.
pub(crate) fn render_cleaned_comparison_preview_impl(
    path: &Path,
    output_page_number: usize,
    options: GuiSplitOptions,
    page_overrides: Option<BTreeMap<usize, String>>,
    clean_overrides: Option<GuiCleanFileOverrides>,
    max_width: f32,
) -> Result<ComparisonPreviewResponse, String> {
    let core_opts =
        resolve_gui_split_options(&options, page_overrides, clean_overrides.as_ref(), None)?;
    let rendered = pdfukei::preview::render_cleaned_comparison_page_preview_png(
        path,
        output_page_number,
        &core_opts,
        max_width,
    )
    .map_err(|e| format!("{:#}", format_gui_error(e)))?;
    Ok(ComparisonPreviewResponse {
        page_number: output_page_number,
        before: preview_response_from_rendered(output_page_number, rendered.before),
        after: preview_response_from_rendered(output_page_number, rendered.after),
    })
}
