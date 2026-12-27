//! Non-destructive PDF page inspection and PNG preview rendering for GUI/library consumers.

mod dto;
mod inspect;
mod render;
#[cfg(test)]
mod tests;

use std::path::Path;

use crate::{PdfukeiError, Result};

pub use dto::{
    InspectResponseDto, InspectionDto, PageInspectionDto, TextLayerPageDto, TextLayerSummaryDto,
    inspection_to_json, text_layer_summary_to_json,
};
pub use inspect::{
    PageInspection, PdfInspection, PdfInspectionWithTextLayer, inspect_pdf_bytes,
    inspect_pdf_bytes_with_text_layer, inspect_pdf_file, inspect_pdf_file_with_text_layer,
};
#[cfg(test)]
pub(crate) use render::render_cleaned_pages_preview_png_bytes_with_backend;
pub(crate) use render::render_pdf_bytes_to_preview;
pub use render::{
    PageDewarpInfo, RenderedComparisonPreview, RenderedPreview, estimate_cleaned_page_dewarp,
    estimate_cleaned_page_dewarp_bytes, render_cleaned_comparison_page_preview_png,
    render_cleaned_comparison_page_preview_png_bytes,
    render_cleaned_comparison_page_preview_png_bytes_with_progress,
    render_cleaned_comparison_page_preview_png_with_progress, render_cleaned_page_preview_png,
    render_cleaned_page_preview_png_bytes, render_cleaned_page_preview_png_bytes_with_progress,
    render_cleaned_page_preview_png_with_progress, render_cleaned_pages_preview_png,
    render_cleaned_pages_preview_png_bytes, render_cleaned_pages_preview_png_bytes_with_progress,
    render_cleaned_pages_preview_png_with_progress, render_page_preview_png,
    render_page_preview_png_bytes,
};
#[allow(unused_imports)]
pub(crate) use render::{
    pre_layer2_comparison_options,
    render_cleaned_pages_preview_png_bytes_with_backend_and_progress, render_pdf_bytes_to_previews,
};

pub(super) fn read_input_bytes(input: &Path) -> Result<Vec<u8>> {
    std::fs::read(input).map_err(|source| PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })
}

pub(super) fn ensure_nonzero_page(page: usize, flag: &'static str) -> Result<()> {
    if page == 0 {
        return Err(PdfukeiError::ZeroPageNumber { flag });
    }
    Ok(())
}

pub(super) fn ensure_nonzero_pages(pages: &[usize], flag: &'static str) -> Result<()> {
    if pages.contains(&0) {
        return Err(PdfukeiError::ZeroPageNumber { flag });
    }
    Ok(())
}
