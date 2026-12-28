//! Shared execution steps for the CLI and GUI.
//!
//! Frontends keep their own input/output formatting, progress events, and
//! output-name decisions, but the OCR extraction + measurement, transparent
//! text embedding, and metadata page collection live here once.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use lopdf::Document;

use crate::PdfukeiError;
use crate::Result;
use crate::ai::heuristic::sanitize_filename;
use crate::ai::{MetadataSuggestion, SuggestionRequest, metadata_context, suggest_for_request};
use crate::cli::{ensure_writable_output, resolve_renamed_output};
use crate::metadata::embed_ai_metadata;
use crate::ocr::measurement::OcrMeasurement;
use crate::ocr::sidecar::{
    SidecarPaths, StagedSidecar, format_ocr_sidecar, validate_sidecar_output,
};
use crate::ocr::{
    OcrBackend, OcrDocumentResult, OcrOptions, extract_ocr_on_split_document_with_progress,
};
use crate::pdf_text::{TextEmbedMode, embed_transparent_text_layer, extract_document_text};
use crate::safe_fs::OutputBackup;

// Failure paths in this module rely on `OutputBackup`'s `Drop` rollback;
// keep the explicit consume-on-rollback helper referenced for non-test builds.
const _: fn(OutputBackup) = OutputBackup::restore;
use crate::splitter::{
    OutputPageLayout, SplitOptions, SplitReport, read_input_bytes, save_split_document,
};

/// Run OCR on an already-split document, accumulating elapsed time into the
/// caller-owned measurement slot. Returns the extraction result.
pub fn extract_ocr_after_split<B: OcrBackend + ?Sized>(
    doc: &mut Document,
    output_layout: &[OutputPageLayout],
    ocr_options: &OcrOptions,
    backend: &mut B,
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

/// Split result prepared for OCR extraction and finalization.
#[derive(Debug)]
pub struct PreparedSplitDocument {
    pub doc: Document,
    pub report: SplitReport,
    pub ocr: Option<OcrDocumentResult>,
}

/// Read, split and optionally OCR-extract one input file (shared CLI/GUI core).
pub fn split_pdf_file_with_ocr<B: OcrBackend + ?Sized>(
    input: &Path,
    options: &SplitOptions,
    ocr_options: Option<&OcrOptions>,
    ocr_backend: Option<&mut B>,
    ocr_progress: Option<&dyn Fn(usize, usize)>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<PreparedSplitDocument> {
    split_pdf_file_with_ocr_and_super_res(
        input,
        options,
        ocr_options,
        ocr_backend,
        ocr_progress,
        ocr_measurement,
        None,
        None,
    )
}

/// [`split_pdf_file_with_ocr`] accepting a pre-resolved super-resolution backend and page progress callback.
#[allow(clippy::too_many_arguments)]
pub fn split_pdf_file_with_ocr_and_super_res<B: OcrBackend + ?Sized>(
    input: &Path,
    options: &SplitOptions,
    ocr_options: Option<&OcrOptions>,
    ocr_backend: Option<&mut B>,
    ocr_progress: Option<&dyn Fn(usize, usize)>,
    ocr_measurement: &mut Option<OcrMeasurement>,
    super_res_backend: Option<&dyn crate::clean::super_res::SuperResBackend>,
    super_res_progress: Option<&dyn Fn(usize, usize)>,
) -> Result<PreparedSplitDocument> {
    options.validate()?;
    let raw_bytes = read_input_bytes(input)?;
    let (mut doc, report) = crate::splitter::split_pdf_bytes_with_cancel_and_super_res(
        raw_bytes,
        options,
        None,
        super_res_backend,
        super_res_progress,
    )?;
    let ocr = match (ocr_backend, ocr_options) {
        (Some(backend), Some(ocr_options)) => Some(extract_ocr_after_split(
            &mut doc,
            &report.output_layout,
            ocr_options,
            backend,
            ocr_progress,
            ocr_measurement,
        )?),
        _ => None,
    };
    Ok(PreparedSplitDocument { doc, report, ocr })
}

/// Rename decision for one output file, shared by CLI and GUI adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameAction {
    KeepDefault,
    Rename(String),
}

/// Decide whether an explicit override or AI suggestion changes the output stem.
pub fn resolve_rename_decision(
    override_name: Option<&str>,
    suggested: Option<&str>,
    apply_rename: bool,
) -> RenameAction {
    match override_name {
        Some(custom) if custom.trim().is_empty() => RenameAction::KeepDefault,
        Some(custom) => RenameAction::Rename(sanitize_filename(custom.trim())),
        None => match (apply_rename, suggested) {
            (true, Some(name)) => RenameAction::Rename(name.to_string()),
            _ => RenameAction::KeepDefault,
        },
    }
}

/// Resolve the final output path after applying a rename decision and collision policy.
pub fn resolve_output_path(
    input: &Path,
    default_output: &Path,
    action: RenameAction,
    used_names: &mut HashSet<String>,
    force: bool,
) -> Result<(PathBuf, bool)> {
    match action {
        RenameAction::KeepDefault => Ok((default_output.to_path_buf(), false)),
        RenameAction::Rename(stem) => {
            let renamed = resolve_renamed_output(input, default_output, &stem, used_names, force)?;
            Ok((renamed, true))
        }
    }
}

/// Resolve one metadata suggestion from sampled page texts through the shared provider policy.
pub fn suggest_metadata_for_pages(
    pages: &[String],
    request: &SuggestionRequest,
) -> Result<MetadataSuggestion> {
    let context = metadata_context(pages);
    suggest_for_request(&context, request)
}

/// Validate the final output target (overwrite guard) before committing a document.
pub fn validate_output_target(input: &Path, output: &Path, force: bool) -> Result<()> {
    ensure_writable_output(input, output, force)
}

/// Embed OCR text + AI metadata and atomically save the document.
///
/// Ordering is fixed here so CLI and GUI cannot drift: OCR text embedding
/// happens before metadata application, and saving is the final atomic step.
pub fn commit_document(
    input: &Path,
    output: &Path,
    doc: &mut Document,
    report: &SplitReport,
    ocr_result: Option<&OcrDocumentResult>,
    metadata: Option<&MetadataSuggestion>,
    text_mode: TextEmbedMode,
) -> Result<()> {
    if let Some(ocr) = ocr_result {
        embed_ocr_text_layer(doc, &report.output_layout, &ocr.pages, text_mode)?;
    }
    apply_ai_metadata(doc, metadata);
    save_document(input, output, doc)?;
    Ok(())
}

/// Embed OCR text + AI metadata, save the PDF, and optionally publish
/// structured Markdown/HTML OCR sidecars beside it.
///
/// Validation and sidecar staging happen before the PDF is replaced; if the
/// PDF save or sidecar commit fails, previously existing files are restored
/// and no partial PDF/sidecar pair is left behind.
#[allow(clippy::too_many_arguments)]
pub fn commit_document_with_sidecar(
    input: &Path,
    output: &Path,
    doc: &mut Document,
    report: &SplitReport,
    ocr_result: Option<&OcrDocumentResult>,
    metadata: Option<&MetadataSuggestion>,
    text_mode: TextEmbedMode,
    sidecar_dir: Option<&Path>,
    force: bool,
) -> Result<Option<SidecarPaths>> {
    validate_output_target(input, output, force)?;
    let sidecar = match (sidecar_dir, ocr_result) {
        (Some(dir), Some(ocr)) => {
            let paths = validate_sidecar_output(input, dir, force)?;
            let rendered = format_ocr_sidecar(ocr);
            let staged = StagedSidecar::stage(Some(input), &paths, &rendered, force)?;
            Some((paths, staged))
        }
        (Some(_), None) => {
            return Err(PdfukeiError::Sidecar(
                "OCR result was not available for sidecar output".to_string(),
            ));
        }
        (None, _) => None,
    };
    // Any early return below drops an active backup, which restores the
    // previously existing output PDF; success explicitly discards it.
    let backup = if sidecar.is_some() {
        Some(
            OutputBackup::capture(output)
                .map_err(|source| PdfukeiError::Sidecar(source.to_string()))?,
        )
    } else {
        None
    };
    commit_document(input, output, doc, report, ocr_result, metadata, text_mode)?;
    let Some((paths, staged)) = sidecar else {
        return Ok(None);
    };
    staged.commit(force)?;
    if let Some(backup) = backup {
        backup.discard();
    }
    Ok(Some(paths))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    #[test]
    fn rename_decision_override_and_sanitization() {
        assert_eq!(
            resolve_rename_decision(Some("  見積_2026  "), Some("請求書"), true),
            RenameAction::Rename("見積_2026".to_string())
        );
        assert_eq!(
            resolve_rename_decision(Some("   "), Some("請求書"), true),
            RenameAction::KeepDefault
        );
        assert_eq!(
            resolve_rename_decision(None, Some("請求書"), true),
            RenameAction::Rename("請求書".to_string())
        );
        assert_eq!(
            resolve_rename_decision(None, Some("請求書"), false),
            RenameAction::KeepDefault
        );
        assert!(matches!(
            resolve_rename_decision(Some("../etc"), None, false),
            RenameAction::Rename(s) if !s.contains("..") && !s.contains('/')
        ));
    }

    #[test]
    fn commit_document_embeds_metadata_and_saves_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.pdf");
        let output = dir.path().join("out.pdf");
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        doc.objects.insert(
            pages_id,
            lopdf::Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => Vec::<lopdf::Object>::new(),
                "Count" => 0,
            }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        std::fs::write(&input, b"%PDF-1.7 placeholder").unwrap();
        let report = crate::splitter::SplitReport {
            input_pages: 0,
            output_pages: 0,
            split_count: 0,
            dropped_count: 0,
            detected_direction: crate::detector::DetectedDirection::Unknown,
            effective_rtl: false,
            direction_reason: String::new(),
            detections: Vec::new(),
            output_layout: Vec::new(),
            clean: None,
        };
        let metadata = MetadataSuggestion {
            suggested_filename: "x".to_string(),
            category: "その他・一時保管".to_string(),
            summary: "要約".to_string(),
            provider_used: "heuristic".to_string(),
            fallback_reason: None,
        };
        commit_document(
            &input,
            &output,
            &mut doc,
            &report,
            None,
            Some(&metadata),
            TextEmbedMode::KeepExisting,
        )
        .unwrap();
        assert!(output.is_file());
    }

    fn failing_sidecar_fixture() -> (
        tempfile::TempDir,
        std::path::PathBuf,
        std::path::PathBuf,
        std::path::PathBuf,
        Document,
        SplitReport,
        OcrDocumentResult,
    ) {
        use crate::geometry::{PdfRect, Rotation};
        use crate::ocr::model_store::OcrModelSource;
        use crate::ocr::{OcrPageResult, OcrTextLine};
        use crate::splitter::OutputPageLayout;

        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("scan.pdf");
        std::fs::write(&input, b"%PDF-1.7 input").unwrap();
        let output = dir.path().join("out.pdf");
        std::fs::write(&output, b"old pdf bytes").unwrap();
        let sidecar_dir = dir.path().join("sidecars");
        std::fs::create_dir_all(&sidecar_dir).unwrap();
        std::fs::write(sidecar_dir.join("scan.md"), "old md").unwrap();
        std::fs::write(sidecar_dir.join("scan.html"), "old html").unwrap();

        // Empty document: layout references output page 1, so transparent text
        // embedding fails after sidecar staging and backup capture.
        let doc = Document::with_version("1.7");
        let report = SplitReport {
            input_pages: 1,
            output_pages: 1,
            split_count: 0,
            dropped_count: 0,
            detected_direction: crate::detector::DetectedDirection::Unknown,
            effective_rtl: false,
            direction_reason: String::new(),
            detections: Vec::new(),
            output_layout: vec![OutputPageLayout {
                output_page_number: 1,
                source_input_page: 1,
                crop_box: PdfRect::new(0.0, 0.0, 100.0, 100.0),
                rotation: Rotation::Deg0,
            }],
            clean: None,
        };
        let ocr = OcrDocumentResult {
            engine: "custom".to_string(),
            model: "custom".to_string(),
            model_source: OcrModelSource::CustomBackend,
            min_score: 0.85,
            total_lines: 1,
            pages: vec![OcrPageResult {
                output_page_number: 1,
                source_input_page: 1,
                image_width_px: 100,
                image_height_px: 100,
                crop_box: PdfRect::new(0.0, 0.0, 100.0, 100.0),
                rotation_degrees: 0,
                vertical_layout: false,
                lines: vec![OcrTextLine {
                    text: "hello".to_string(),
                    confidence: 0.9,
                    quad: [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
                    polygon: vec![],
                    vertical: false,
                }],
            }],
        };
        (dir, input, output, sidecar_dir, doc, report, ocr)
    }

    #[test]
    fn commit_failure_restores_existing_output_via_drop() {
        let (dir, input, output, sidecar_dir, mut doc, report, ocr) = failing_sidecar_fixture();
        let err = commit_document_with_sidecar(
            &input,
            &output,
            &mut doc,
            &report,
            Some(&ocr),
            None,
            TextEmbedMode::KeepExisting,
            Some(&sidecar_dir),
            true,
        )
        .expect_err("embedding into a document without pages must fail");
        assert!(matches!(err, PdfukeiError::PdfStructure(_)), "{err:?}");
        assert_eq!(
            std::fs::read(&output).unwrap(),
            b"old pdf bytes",
            "existing output must be restored by OutputBackup::drop"
        );
        assert_eq!(
            std::fs::read_to_string(sidecar_dir.join("scan.md")).unwrap(),
            "old md"
        );
        assert_eq!(
            std::fs::read_to_string(sidecar_dir.join("scan.html")).unwrap(),
            "old html"
        );
        let hidden: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with('.'))
            .collect();
        assert!(hidden.is_empty(), "no backup leftovers: {hidden:?}");
        let sidecar_names: Vec<String> = std::fs::read_dir(&sidecar_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            sidecar_names.len(),
            2,
            "no staged temp leftovers: {sidecar_names:?}"
        );
    }

    #[test]
    fn successful_sidecar_commit_discards_backup_and_replaces_files() {
        let (dir, input, output, sidecar_dir, _doc, report, ocr) = failing_sidecar_fixture();
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let content_id = doc.add_object(lopdf::Stream::new(dictionary! {}, Vec::new()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        doc.objects.insert(
            pages_id,
            lopdf::Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![lopdf::Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);

        let paths = commit_document_with_sidecar(
            &input,
            &output,
            &mut doc,
            &report,
            Some(&ocr),
            None,
            TextEmbedMode::KeepExisting,
            Some(&sidecar_dir),
            true,
        )
        .expect("commit must succeed")
        .expect("sidecar paths");
        assert_eq!(paths.markdown, sidecar_dir.join("scan.md"));
        assert_ne!(std::fs::read(&output).unwrap(), b"old pdf bytes");
        assert_ne!(
            std::fs::read_to_string(sidecar_dir.join("scan.md")).unwrap(),
            "old md"
        );
        let hidden: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with('.'))
            .collect();
        assert!(hidden.is_empty(), "backup must be discarded: {hidden:?}");
    }
}
