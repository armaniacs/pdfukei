//! Shared execution steps for the CLI and GUI.
//!
//! Frontends keep their own input/output formatting, progress events, and
//! output-name decisions, but the OCR extraction + measurement, transparent
//! text embedding, and metadata page collection live here once.

use std::time::Instant;

use lopdf::Document;

use crate::Result;
use crate::ai::MetadataSuggestion;
use crate::metadata::embed_ai_metadata;
use crate::ocr::measurement::OcrMeasurement;
use crate::ocr::{
    OcrBackend, OcrDocumentResult, OcrOptions, extract_ocr_on_split_document_with_progress,
};
use crate::pdf_text::{TextEmbedMode, embed_transparent_text_layer, extract_document_text};
use crate::splitter::{OutputPageLayout, save_split_document};

/// Run OCR on an already-split document, accumulating elapsed time into the
/// caller-owned measurement slot. Returns the extraction result.
pub fn extract_ocr_after_split(
    doc: &mut Document,
    output_layout: &[OutputPageLayout],
    ocr_options: &OcrOptions,
    backend: &mut dyn OcrBackend,
    progress: Option<&dyn Fn(usize, usize)>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<OcrDocumentResult> {
    let started = Instant::now();
    let result = extract_ocr_on_split_document_with_progress(
        doc,
        output_layout,
        ocr_options,
        backend,
        progress,
    )?;
    OcrMeasurement::accumulate(ocr_measurement, &result, started.elapsed());
    Ok(result)
}

/// Embed the transparent OCR text layer using the shared embed mode.
pub fn embed_ocr_text_layer(
    doc: &mut Document,
    output_layout: &[OutputPageLayout],
    ocr_pages: &[crate::ocr::OcrPageResult],
    mode: TextEmbedMode,
) -> Result<()> {
    embed_transparent_text_layer(doc, output_layout, ocr_pages, mode).map(|_| ())
}

/// Write AI metadata into the document when present.
pub fn apply_ai_metadata(doc: &mut Document, metadata: Option<&MetadataSuggestion>) {
    if let Some(meta) = metadata {
        embed_ai_metadata(doc, meta);
    }
}

/// Atomically save the document and preserve extended file metadata.
pub fn save_document(
    input: &std::path::Path,
    output: &std::path::Path,
    doc: &mut Document,
) -> Result<()> {
    save_split_document(input, output, doc)
}

/// Collect per-page texts for metadata suggestion: OCR output wins, else the
/// PDF's embedded text layer.
pub fn metadata_pages(ocr_result: Option<&OcrDocumentResult>, doc: &Document) -> Vec<String> {
    match ocr_result {
        Some(ocr) => ocr.pages.iter().map(|p| p.full_text()).collect(),
        None => extract_document_text(doc),
    }
}
