use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::Parser;
use image::DynamicImage;

use pdfukei::ai::openai_compat::{AiNetworkEvent, NetworkReporter};
use pdfukei::ai::{AiProvider, MetadataSuggestion, OpenAiCompatRequest, SuggestionRequest};
use pdfukei::clean::CleanReport;
use pdfukei::clean::super_res::{DocRestorationBackend, SuperResBackend, resolve_cached_backend};
use pdfukei::cli::{AiRequest, Cli};
use pdfukei::ocr::measurement::OcrMeasurement;
use pdfukei::ocr::model_store::OcrModelSource;
use pdfukei::ocr::{
    ModelDownloadProgress, OcrBackend, OcrDocumentResult, OcrOptions, OcrRawLine,
    build_backend_with_progress,
};
use pdfukei::output_policy::{
    RenamedReservation, ensure_writable_output, file_name_of, resolve_batch_output_path,
};
use pdfukei::pdf_text::{TextEmbedMode, TextLayerPage, extract_document_text, page_text_presence};
use pdfukei::pipeline::{
    commit_document_with_sidecar, metadata_pages, resolve_output_path, resolve_rename_decision,
    split_pdf_file_with_ocr_and_super_res, suggest_metadata_for_pages,
};
use pdfukei::preview::inspect_pdf_file;
use pdfukei::report::{DryRunOutcome, RenderedReport, ReportEvent, RunOutcome, render_report};
use pdfukei::splitter::{
    SplitOptions, SplitReport, read_input_bytes, split_pdf_bytes_with_cancel_and_super_res,
};

/// Reusable OCR backend borrowed across pages and batch files.
type OcrBackendSlot<'a> = Option<&'a mut (dyn OcrBackend + 'static)>;

/// OCR backend holder for the batch loop that survives contained panics.
///
/// The loop reuses one OCR backend across files (model load and warmup are
/// the expensive part). A contained panic (see [`with_panic_contained`]) can
/// unwind through an engine's inference call, leaving third-party runtime
/// state (tract plans, ONNX sessions) in a condition nobody has verified.
/// Rather than betting on it, the holder drops the instance when a panic
/// unwinds through any of its methods and rebuilds a fresh backend from the
/// local model files before the next file's first inference. The models were
/// just used by the failed file, so the rebuild reads local files (no
/// download); the cost is one model load per panic — rare by construction —
/// while reuse across successful files stays exactly as before. Resetting
/// intentionally does not touch `ocr_measurement`, whose partial update after
/// a failure remains the accepted aggregate-report behavior.
struct RebuildingOcrBackend<R> {
    backend: Option<Box<dyn OcrBackend>>,
    /// Engine labels frozen from the wrapped backend. They are reported even
    /// while a panicked instance is dropped and before the next use rebuilds
    /// (e.g. a document with no renderable pages runs no inference but still
    /// labels its result). A rebuild passes the same [`OcrOptions`], so the
    /// labels describe the replacement backend too.
    engine: (String, String, OcrModelSource),
    supports_page_stream: bool,
    rebuild: R,
}

impl<R: FnMut() -> Result<Box<dyn OcrBackend>>> RebuildingOcrBackend<R> {
    /// Wrap an initial backend, freezing its engine labels for reports.
    fn new(backend: Box<dyn OcrBackend>, rebuild: R) -> Self {
        let engine = (
            backend.engine_id().to_string(),
            backend.model_variant().to_string(),
            backend.model_source(),
        );
        let supports_page_stream = backend.supports_page_stream();
        Self {
            backend: Some(backend),
            engine,
            supports_page_stream,
            rebuild,
        }
    }

    /// Current backend, lazily rebuilding when a previous panic dropped the
    /// instance. A rebuild failure surfaces as a regular OCR-model error.
    fn ensure_backend(&mut self) -> pdfukei::Result<&mut (dyn OcrBackend + 'static)> {
        if self.backend.is_none() {
            self.backend = Some((self.rebuild)().map_err(|err| {
                pdfukei::PdfukeiError::OcrModel(format!("OCR backend rebuild failed: {err:#}"))
            })?);
        }
        Ok(self
            .backend
            .as_mut()
            .expect("backend is present after the rebuild check")
            .as_mut())
    }

    /// Run the `Result`-returning backend method `f`, dropping the instance
    /// when a panic unwinds through it. A panic is resumed — the containment
    /// boundary (`with_panic_contained`) converts it into a per-file error
    /// as before.
    fn with_backend<T>(
        &mut self,
        f: impl FnOnce(&mut dyn OcrBackend) -> pdfukei::Result<T>,
    ) -> pdfukei::Result<T> {
        // AssertUnwindSafe mirrors `catch_panic`: the callers capture `&mut`
        // state that is not statically unwind-safe; a panic here is resumed,
        // never swallowed.
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self.ensure_backend()?))) {
            Ok(outcome) => outcome,
            Err(payload) => {
                // The panic unwound through engine internals whose state is
                // unverified: drop the instance so the next use rebuilds.
                self.backend = None;
                std::panic::resume_unwind(payload);
            }
        }
    }
}

impl<R: FnMut() -> Result<Box<dyn OcrBackend>>> OcrBackend for RebuildingOcrBackend<R> {
    fn model_source(&self) -> OcrModelSource {
        self.engine.2
    }

    fn engine_id(&self) -> &str {
        &self.engine.0
    }

    fn model_variant(&self) -> &str {
        &self.engine.1
    }

    fn warmup_once(&mut self, width: u32, height: u32) -> pdfukei::Result<()> {
        self.with_backend(|backend| backend.warmup_once(width, height))
    }

    fn recognize_image(&mut self, image: &DynamicImage) -> pdfukei::Result<Vec<OcrRawLine>> {
        self.with_backend(|backend| backend.recognize_image(image))
    }

    fn recognize_images(
        &mut self,
        images: &[&DynamicImage],
        on_page_done: &mut dyn FnMut(usize),
    ) -> Option<pdfukei::Result<Vec<Vec<OcrRawLine>>>> {
        // `ensure_backend` runs inside the same unwind guard so a panic while
        // rebuilding or recognizing drops the instance; a rebuild failure is
        // reported as a regular OCR-model error on this batch path.
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.ensure_backend()
                .map(|backend| backend.recognize_images(images, on_page_done))
        })) {
            Ok(Ok(batch)) => batch,
            Ok(Err(err)) => Some(Err(err)),
            Err(payload) => {
                self.backend = None;
                std::panic::resume_unwind(payload);
            }
        }
    }

    fn supports_page_stream(&self) -> bool {
        self.supports_page_stream
    }

    fn recognize_page_stream(
        &mut self,
        total_pages: usize,
        pages: &mut (dyn Iterator<Item = pdfukei::Result<DynamicImage>> + Send),
        on_page_done: &mut dyn FnMut(usize),
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Option<pdfukei::Result<Vec<Vec<OcrRawLine>>>> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.ensure_backend().map(|backend| {
                backend.recognize_page_stream(total_pages, pages, on_page_done, cancel)
            })
        })) {
            Ok(Ok(batch)) => batch,
            Ok(Err(err)) => Some(Err(err)),
            Err(payload) => {
                self.backend = None;
                std::panic::resume_unwind(payload);
            }
        }
    }
}

const MIB: f64 = 1024.0 * 1024.0;

/// Progress step (10% of the file, or 8 MiB when the size is unknown) used to throttle stderr lines.
fn download_progress_step(p: &ModelDownloadProgress) -> u64 {
    match p.bytes_total {
        Some(total) if total > 0 => p.bytes_done * 10 / total,
        _ => p.bytes_done / (8 * 1024 * 1024),
    }
}

#[cfg(test)]
fn format_download_progress(p: &ModelDownloadProgress) -> String {
    format_named_download_progress("OCR model", p)
}

fn format_named_download_progress(label: &str, p: &ModelDownloadProgress) -> String {
    let amount = match p.bytes_total {
        Some(total) => format!(
            "{:.1}/{:.1} MB",
            p.bytes_done as f64 / MIB,
            total as f64 / MIB
        ),
        None => format!("{:.1} MB", p.bytes_done as f64 / MIB),
    };
    format!(
        "Downloading {label}: {} ({}/{}) {amount}",
        p.file_name,
        p.file_index + 1,
        p.file_count
    )
}

/// Build a throttled stderr reporter for model download progress.
///
/// Prints at most once per 10% step (or 8 MiB when the total size is unknown),
/// keyed by file index so each file reports its own progress independently.
fn download_progress_reporter(label: &'static str) -> impl Fn(&ModelDownloadProgress) {
    let last_printed = std::cell::Cell::new(None::<(usize, u64)>);
    move |p: &ModelDownloadProgress| {
        let key = (p.file_index, download_progress_step(p));
        if last_printed.get() != Some(key) {
            last_printed.set(Some(key));
            eprintln!("{}", format_named_download_progress(label, p));
        }
    }
}

/// Build the super-resolution backend (fail-fast), printing download progress to stderr.
fn resolve_super_res_reporting_downloads(
    explicit_dir: Option<&Path>,
) -> Result<std::sync::Arc<DocRestorationBackend>> {
    let report = download_progress_reporter("super-resolution model");
    Ok(resolve_cached_backend(explicit_dir, Some(&report))?)
}

/// Build the OCR backend, printing model download progress to stderr (stdout carries the results).
fn build_backend_reporting_downloads(ocr_options: &OcrOptions) -> Result<Box<dyn OcrBackend>> {
    let report = download_progress_reporter("OCR model");
    Ok(build_backend_with_progress(ocr_options, Some(&report))?)
}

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
    let ocr_options = cli.to_ocr_options()?;

    if cli.inputs.len() > 1 && cli.output.is_some() {
        return Err(pdfukei::PdfukeiError::MultipleInputsWithSingleOutput.into());
    }
    cli.validate_ocr_sidecar_outputs()?;

    let super_res_backend = if options.clean.super_res {
        Some(resolve_super_res_reporting_downloads(
            options.clean.super_res_model_dir.as_deref(),
        )?)
    } else {
        None
    };
    let super_res_ref: Option<&dyn SuperResBackend> = super_res_backend
        .as_deref()
        .map(|b| b as &dyn SuperResBackend);

    let mut ocr_backend = if cli.ocr {
        Some(build_backend_reporting_downloads(&ocr_options)?)
    } else {
        None
    };

    let mut ocr_measurement: Option<OcrMeasurement> = None;
    let outcome = if cli.inputs.len() == 1 {
        run_single(
            &cli,
            &options,
            &ocr_options,
            ocr_backend.as_deref_mut(),
            super_res_ref,
            &mut ocr_measurement,
        )
    } else {
        run_batch(
            &cli,
            &options,
            &ocr_options,
            ocr_backend,
            super_res_ref,
            &mut ocr_measurement,
        )
    };
    if cli.ocr_report {
        print_ocr_report(ocr_measurement.as_ref());
    }
    outcome
}

/// Printed to stderr so `--format json` on stdout stays machine-readable.
fn print_ocr_report(measurement: Option<&OcrMeasurement>) {
    match measurement {
        Some(measurement) => eprintln!(
            "\n{}",
            measurement.to_markdown(pdfukei::ocr::measurement::peak_rss_bytes())
        ),
        None => eprintln!("\nOCR measurement: nothing was OCR'd"),
    }
}

/// Contain one unit of untrusted-input processing: run `work` and convert a
/// panic from third-party crates (lopdf, hayro, dct-io, doc-restoration, …)
/// into a regular error, so the boundary survives and the panic flows through
/// the existing error path.
///
/// The containment unit is the per-file analysis and conversion only. Report
/// rendering and printing are never wrapped: they do not touch untrusted
/// input, and wrapping them would misreport a print failure (a closed stdout
/// surfaces as a `println!` panic because Rust ignores SIGPIPE) as an
/// analysis error. A print panic therefore unwinds as a raw panic (exit 101),
/// identically on the single and batch paths — see `src/panic_guard.rs` for
/// the full boundary contract.
fn with_panic_contained<T>(work: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
    match pdfukei::panic_guard::catch_panic(work) {
        Ok(outcome) => outcome,
        Err(err) => Err(err.into()),
    }
}

/// Whether the run requested `--apply-rename` (a rename, not just a plain
/// suggestion): the fact the dry-run rename note is gated on. The note
/// wording and placement live in `pdfukei::report`; this is the caller-side
/// derivation from the parsed AI request.
fn apply_rename_requested(ai_request: Option<&AiRequest>) -> bool {
    matches!(ai_request, Some(AiRequest::SuggestAndRename(_)))
}

fn run_single(
    cli: &Cli,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    ocr_backend: OcrBackendSlot<'_>,
    super_res_backend: Option<&dyn SuperResBackend>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<()> {
    let input = cli.single_input()?;
    let ai_request = cli.ai_request()?;
    let mut ocr_backend = ocr_backend;

    if cli.dry_run {
        // Containment unit: only the untrusted-input processing, the same
        // seam as the batch `work` closure. The report print below (which
        // carries the apply-rename note) stays outside it (see
        // `with_panic_contained`).
        let dry_run_outcome = with_panic_contained(|| {
            inspect_dry_run(
                cli,
                input,
                options,
                ocr_options,
                ai_request,
                &mut ocr_backend,
                super_res_backend,
                ocr_measurement,
            )
        })?;
        emit_report_now(render_report(
            ReportEvent::SingleDryRun {
                outcome: &dry_run_outcome,
                apply_rename_requested: apply_rename_requested(ai_request.as_ref()),
            },
            cli.format,
            cli.quiet,
        ));
        return Ok(());
    }

    // Containment unit: only the untrusted-input processing (split, OCR, AI
    // metadata, document save) — the same seam as the batch `work` closure.
    // The report print below stays outside it (see `with_panic_contained`).
    let outcome = with_panic_contained(|| -> Result<RunOutcome> {
        let (mut doc, report, ocr_result) = split_and_extract_ocr(
            input,
            options,
            ocr_options,
            ocr_backend,
            super_res_backend,
            ocr_measurement,
        )?;
        let mut used_names = std::collections::HashSet::new();
        let base_output = cli.resolved_output_path()?;
        let (metadata, output_path, renamed) = resolve_real_output(
            cli,
            input,
            &base_output,
            ai_request,
            ocr_result.as_ref(),
            &doc,
            &mut used_names,
        )?;
        // Release the reservation if the write never happens (Err or panic);
        // commit keeps it only after a successful save. One file runs here,
        // so the ghost hazard is theoretical — the lifecycle is kept uniform
        // with the batch path.
        let reservation = RenamedReservation::acquire(renamed, &output_path, &mut used_names);
        let sidecar = embed_and_save(
            input,
            &output_path,
            &mut doc,
            &report,
            ocr_result.as_ref(),
            metadata.as_ref(),
            cli.force_ocr,
            cli.ocr_sidecar.as_deref(),
            cli.force,
        )?;
        reservation.commit();
        Ok(RunOutcome {
            report,
            ocr_result,
            metadata,
            output_path,
            sidecar,
        })
    })?;

    emit_report_now(render_report(
        ReportEvent::SingleRun {
            input,
            outcome: &outcome,
        },
        cli.format,
        cli.quiet,
    ));
    Ok(())
}

/// Print rendered Text lines: stderr first, then stdout (historical order).
///
/// Printing is outside the panic containment: a failing stream (e.g. a stdout
/// reader that exited first) panics here and unwinds as a raw panic
/// (exit 101), never as the contained analysis error — see
/// `with_panic_contained` and `src/panic_guard.rs`.
fn print_report_lines(stderr: &[String], stdout: &[String]) {
    for line in stderr {
        eprintln!("{line}");
    }
    for line in stdout {
        println!("{line}");
    }
}

/// Emit a fully rendered report: Text lines to their streams, JSON values
/// straight to stdout (single runs and the batch summary print immediately).
/// Must be called outside the panic containment — see `print_report_lines`.
fn emit_report_now(rendered: RenderedReport) {
    match rendered {
        RenderedReport::Text { stderr, stdout } => print_report_lines(&stderr, &stdout),
        RenderedReport::Json(value) => println!("{value}"),
    }
}

/// Emit one per-file batch report: Text lines to their streams, JSON entries
/// collected into `results` for the final batch document.
fn emit_batch_entry(rendered: RenderedReport, results: &mut Vec<serde_json::Value>) {
    match rendered {
        RenderedReport::Text { stderr, stdout } => print_report_lines(&stderr, &stdout),
        RenderedReport::Json(value) => results.push(value),
    }
}

/// stderr live indicator for explicit OpenAI-compatible requests.
/// Always printed, even under `--quiet` (external communication must be visible).
fn stderr_reporter() -> NetworkReporter {
    std::sync::Arc::new(|event| match event {
        AiNetworkEvent::Started {
            base_url, model, ..
        } => {
            eprintln!("[AI] Communicating with {base_url} (model={model})...");
        }
        AiNetworkEvent::Finished {
            status_code,
            elapsed_ms,
        } => {
            let status = status_code
                .map(|code| code.to_string())
                .unwrap_or_else(|| "error".to_string());
            eprintln!("[AI] Finished ({status}, {elapsed_ms}ms)");
        }
    })
}

/// Resolve a metadata suggestion for `provider`, building the
/// OpenAI-compatible advisor (the only network path) on explicit selection.
fn resolve_suggestion(
    cli: &Cli,
    provider: AiProvider,
    input: &Path,
    pages: &[String],
) -> Result<MetadataSuggestion> {
    let request = SuggestionRequest {
        provider,
        heuristic_refine: !cli.no_ai_heuristic,
        openai: matches!(provider, AiProvider::OpenAiCompat).then(|| OpenAiCompatRequest {
            base_url: cli.ai_base_url.clone(),
            model: cli.ai_model.clone(),
            api_key_env: cli.ai_api_key_env.clone(),
            api_key_session: None,
            timeout_secs: cli.ai_timeout_secs,
            comm_log: cli.ai_comm_log.clone(),
            file_name: Some(file_name_of(input)),
            reporter: stderr_reporter(),
        }),
    };
    Ok(suggest_metadata_for_pages(pages, &request)?)
}

/// Load the input file and extract its embedded text layer (best effort).
fn embedded_text_of_input(input: &Path) -> Result<Vec<String>> {
    let raw_bytes = read_input_bytes(input)?;
    let doc = lopdf::Document::load_mem(&raw_bytes).map_err(pdfukei::PdfukeiError::PdfParse)?;
    Ok(extract_document_text(&doc))
}

/// Resolve the real-run output path, running the metadata suggestion first so
/// `--apply-rename` can redirect the file name. `base_output` is the default
/// output path (single-run resolved path or batch per-file path). Returns the
/// suggestion, the resolved path, and whether that path is a rename
/// reservation (see [`RenamedReservation`] for the reservation lifecycle).
#[allow(clippy::type_complexity)]
fn resolve_real_output(
    cli: &Cli,
    input: &Path,
    base_output: &Path,
    ai_request: Option<AiRequest>,
    ocr_result: Option<&OcrDocumentResult>,
    split_doc: &lopdf::Document,
    used_names: &mut std::collections::HashSet<String>,
) -> Result<(Option<MetadataSuggestion>, std::path::PathBuf, bool)> {
    let Some(ai_request) = ai_request else {
        ensure_writable_output(input, base_output, cli.force)?;
        return Ok((None, base_output.to_path_buf(), false));
    };
    let apply_rename = matches!(ai_request, AiRequest::SuggestAndRename(_));
    let provider = match ai_request {
        AiRequest::Suggest(provider) | AiRequest::SuggestAndRename(provider) => provider,
    };
    let pages = metadata_pages(ocr_result, split_doc);
    let suggestion = resolve_suggestion(cli, provider.into(), input, &pages)?;
    if !apply_rename {
        ensure_writable_output(input, base_output, cli.force)?;
        return Ok((Some(suggestion), base_output.to_path_buf(), false));
    }
    let action = resolve_rename_decision(None, Some(suggestion.suggested_filename.as_str()), true);
    let (path, renamed) = resolve_output_path(input, base_output, action, used_names, cli.force)?;
    Ok((Some(suggestion), path, renamed))
}

/// Shared dry-run inspection path for single and batch runs. Pure data:
/// display (format, quiet, note wording) is the caller's job via
/// `pdfukei::report`.
#[allow(clippy::too_many_arguments)]
fn inspect_dry_run(
    cli: &Cli,
    input: &Path,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    ai_request: Option<AiRequest>,
    ocr_backend: &mut OcrBackendSlot<'_>,
    super_res_backend: Option<&dyn SuperResBackend>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<DryRunOutcome> {
    let inspection = inspect_pdf_file(input, options)?;
    let (split_doc, ocr_res, text_layer, clean) = if ocr_backend.is_some() {
        let (split_doc, report, ocr_res) = split_and_extract_ocr(
            input,
            options,
            ocr_options,
            ocr_backend.as_deref_mut(),
            super_res_backend,
            ocr_measurement,
        )?;
        let text_layer = page_text_presence(&split_doc, &report.output_layout).ok();
        (Some(split_doc), ocr_res, text_layer, report.clean)
    } else {
        // Presence display & Layer 1 dry-run clean analysis split in-memory once.
        let (text_layer, clean) =
            best_effort_text_layer_and_clean(input, options, super_res_backend);
        (None, None, text_layer, clean)
    };
    let metadata = match (ai_request, ocr_res.as_ref()) {
        (Some(AiRequest::Suggest(provider)), _) => {
            let pages = match (ocr_res.as_ref(), split_doc.as_ref()) {
                (Some(ocr), _) => ocr.pages.iter().map(|p| p.full_text()).collect::<Vec<_>>(),
                (None, Some(doc)) => extract_document_text(doc),
                (None, None) => embedded_text_of_input(input)?,
            };
            Some(resolve_suggestion(cli, provider.into(), input, &pages)?)
        }
        (Some(AiRequest::SuggestAndRename(_)), _) => None,
        (None, _) => None,
    };
    Ok(DryRunOutcome {
        inspection,
        ocr_result: ocr_res,
        metadata,
        text_layer,
        clean,
    })
}

/// What one batch input's processing produced. The batch loop renders the
/// matching per-file report entry from it; the variant records which mode ran
/// so the loop picks the right event.
enum BatchWorkOutcome {
    DryRun(DryRunOutcome),
    Run(RunOutcome),
}

/// Counters and per-file JSON entries collected by the batch loop. The batch
/// summary is rendered from this tally. `panicked` counts the failures that
/// were contained panics (a subset of `failed`) so the JSON summary can
/// distinguish them from ordinary per-file failures.
struct BatchTally {
    succeeded: usize,
    failed: usize,
    panicked: usize,
    results: Vec<serde_json::Value>,
}

/// Process every batch input through `work` and collect the per-file report
/// entries. A per-file error — including a panic from `work`, contained here —
/// becomes a failure entry and the loop continues with the remaining inputs.
/// Display (report entries, including the apply-rename note) happens outside
/// the contained work. Returns the tally the batch summary is rendered from.
fn run_batch_files<W>(
    cli: &Cli,
    inputs: &[PathBuf],
    ai_request: Option<AiRequest>,
    mut work: W,
) -> BatchTally
where
    W: FnMut(&Path) -> anyhow::Result<BatchWorkOutcome>,
{
    let mut tally = BatchTally {
        succeeded: 0,
        failed: 0,
        panicked: 0,
        results: Vec::with_capacity(inputs.len()),
    };
    // The rename note is a dry-run-only display, emitted once per successful
    // dry-run file as part of that file's rendered report.
    let apply_rename_requested = apply_rename_requested(ai_request.as_ref());
    for input in inputs {
        // Containment unit: only the per-file untrusted-input processing
        // (`work`) is wrapped; rendering and printing stay outside so a panic
        // is reported through the per-file error path, not swallowed here.
        let outcome: anyhow::Result<BatchWorkOutcome> = with_panic_contained(|| work(input));
        match outcome {
            Ok(BatchWorkOutcome::DryRun(out)) => {
                tally.succeeded += 1;
                emit_batch_entry(
                    render_report(
                        ReportEvent::BatchDryRunFile {
                            input,
                            outcome: &out,
                            apply_rename_requested,
                        },
                        cli.format,
                        cli.quiet,
                    ),
                    &mut tally.results,
                );
            }
            Ok(BatchWorkOutcome::Run(out)) => {
                tally.succeeded += 1;
                emit_batch_entry(
                    render_report(
                        ReportEvent::BatchRunFile {
                            input,
                            outcome: &out,
                        },
                        cli.format,
                        cli.quiet,
                    ),
                    &mut tally.results,
                );
            }
            Err(err) => {
                tally.failed += 1;
                // A contained panic is tallied separately so the JSON summary
                // can count it (`panicked`), and its recorded position
                // travels only in the structured `panic_location` field: the
                // error message itself is assembled report-side (anyhow
                // chain format), so the Text `Failed:` line and the JSON
                // `error` value stay byte-identical (docs/cli.html#json-output).
                let panic_location = match err.downcast_ref::<pdfukei::PdfukeiError>() {
                    Some(pdfukei::PdfukeiError::Panic { location, .. }) => {
                        tally.panicked += 1;
                        location.clone()
                    }
                    _ => None,
                };
                let event = if cli.dry_run {
                    ReportEvent::BatchDryRunFileFailed {
                        input,
                        error: &err,
                        panic_location: panic_location.as_deref(),
                    }
                } else {
                    ReportEvent::BatchRunFileFailed {
                        input,
                        error: &err,
                        panic_location: panic_location.as_deref(),
                    }
                };
                emit_batch_entry(
                    render_report(event, cli.format, cli.quiet),
                    &mut tally.results,
                );
            }
        }
    }
    tally
}

fn run_batch(
    cli: &Cli,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    ocr_backend: Option<Box<dyn OcrBackend>>,
    super_res_backend: Option<&dyn SuperResBackend>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<()> {
    if let Some(dup) = cli.find_duplicate_input() {
        return Err(pdfukei::PdfukeiError::DuplicateInput { path: dup }.into());
    }
    let total_files = cli.inputs.len();
    let ai_request = cli.ai_request()?;
    let mut used_names = std::collections::HashSet::new();

    // The OCR backend is reused across files; a contained panic unwinding
    // through inference drops the instance and the next file rebuilds it
    // from the local model files (see `RebuildingOcrBackend`).
    let mut ocr_backend = ocr_backend.map(|backend| {
        let ocr_options = ocr_options.clone();
        RebuildingOcrBackend::new(backend, move || {
            build_backend_reporting_downloads(&ocr_options)
        })
    });

    // One input's work: dry-run inspection or a real split/save. Only this
    // untrusted-input processing runs inside the loop's panic containment;
    // display happens in `run_batch_files`, outside the contained work.
    let work = |input: &Path| -> anyhow::Result<BatchWorkOutcome> {
        if cli.dry_run {
            let mut backend_slot: OcrBackendSlot<'_> = ocr_backend
                .as_mut()
                .map(|b| b as &mut (dyn OcrBackend + 'static));
            let outcome = inspect_dry_run(
                cli,
                input,
                options,
                ocr_options,
                ai_request,
                &mut backend_slot,
                super_res_backend,
                ocr_measurement,
            )?;
            Ok(BatchWorkOutcome::DryRun(outcome))
        } else {
            let backend_slot: OcrBackendSlot<'_> = ocr_backend
                .as_mut()
                .map(|b| b as &mut (dyn OcrBackend + 'static));
            let base_output = resolve_batch_output_path(input, cli.output_dir.as_deref());
            let (mut doc, report, ocr_res) = split_and_extract_ocr(
                input,
                options,
                ocr_options,
                backend_slot,
                super_res_backend,
                ocr_measurement,
            )?;
            let (metadata, output_path, renamed) = resolve_real_output(
                cli,
                input,
                &base_output,
                ai_request,
                ocr_res.as_ref(),
                &doc,
                &mut used_names,
            )?;
            // Release the reservation if the write never happens (Err or
            // panic); commit keeps it only after a successful save. Without
            // this, one failed file would haunt later same-suggestion files
            // with needless `_2` suffixes.
            let reservation = RenamedReservation::acquire(renamed, &output_path, &mut used_names);
            let sidecar = embed_and_save(
                input,
                &output_path,
                &mut doc,
                &report,
                ocr_res.as_ref(),
                metadata.as_ref(),
                cli.force_ocr,
                cli.ocr_sidecar.as_deref(),
                cli.force,
            )?;
            reservation.commit();
            Ok(BatchWorkOutcome::Run(RunOutcome {
                report,
                ocr_result: ocr_res,
                metadata,
                output_path,
                sidecar,
            }))
        }
    };

    let tally = run_batch_files(cli, &cli.inputs, ai_request, work);

    emit_report_now(render_report(
        ReportEvent::BatchSummary {
            total_files,
            succeeded: tally.succeeded,
            failed: tally.failed,
            panicked: tally.panicked,
            results: &tally.results,
        },
        cli.format,
        cli.quiet,
    ));

    if tally.failed > 0 {
        return Err(anyhow::anyhow!(
            "batch finished with {} failure(s) out of {total_files}",
            tally.failed
        ));
    }
    Ok(())
}

/// Split `input` and optionally run OCR extraction (no embedding, no saving).
fn split_and_extract_ocr(
    input: &Path,
    options: &SplitOptions,
    ocr_options: &OcrOptions,
    ocr_backend: OcrBackendSlot<'_>,
    super_res_backend: Option<&dyn SuperResBackend>,
    ocr_measurement: &mut Option<OcrMeasurement>,
) -> Result<(lopdf::Document, SplitReport, Option<OcrDocumentResult>)> {
    let prepared = split_pdf_file_with_ocr_and_super_res(
        input,
        options,
        Some(ocr_options),
        ocr_backend,
        None,
        ocr_measurement,
        super_res_backend,
        None,
    )?;
    Ok((prepared.doc, prepared.report, prepared.ocr))
}

/// Embed the OCR text layer and AI metadata (when present), atomically save
/// the document, and optionally publish structured OCR sidecars.
#[allow(clippy::too_many_arguments)]
fn embed_and_save(
    input: &Path,
    output_path: &Path,
    doc: &mut lopdf::Document,
    report: &SplitReport,
    ocr_result: Option<&OcrDocumentResult>,
    metadata: Option<&MetadataSuggestion>,
    force_ocr: bool,
    sidecar_dir: Option<&Path>,
    force: bool,
) -> Result<Option<pdfukei::ocr::SidecarPaths>> {
    let sidecar = commit_document_with_sidecar(
        input,
        output_path,
        doc,
        report,
        ocr_result,
        metadata,
        TextEmbedMode::from(force_ocr),
        sidecar_dir,
        force,
    )?;
    Ok(sidecar)
}

/// Best-effort embedded-text presence and clean report for dry-run display:
/// splits in-memory once and never fails the inspection.
fn best_effort_text_layer_and_clean(
    input: &Path,
    options: &SplitOptions,
    super_res_backend: Option<&dyn SuperResBackend>,
) -> (Option<Vec<TextLayerPage>>, Option<CleanReport>) {
    let Some(raw) = read_input_bytes(input).ok() else {
        return (None, None);
    };
    let Ok((doc, report)) =
        split_pdf_bytes_with_cancel_and_super_res(raw, options, None, super_res_backend, None)
    else {
        return (None, None);
    };
    let text_layer = page_text_presence(&doc, &report.output_layout).ok();
    (text_layer, report.clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Object, Stream, dictionary};
    use pdfukei::detector::DetectedDirection;
    use pdfukei::preview::PdfInspection;

    fn progress(done: u64, total: Option<u64>) -> ModelDownloadProgress {
        ModelDownloadProgress {
            file_name: "koume_int8_light.onnx".to_string(),
            file_index: 1,
            file_count: 4,
            bytes_done: done,
            bytes_total: total,
        }
    }

    #[test]
    fn download_line_shows_file_position_and_megabytes() {
        let total = 22 * 1024 * 1024;
        assert_eq!(
            format_download_progress(&progress(total / 2, Some(total))),
            "Downloading OCR model: koume_int8_light.onnx (2/4) 11.0/22.0 MB"
        );
        assert_eq!(
            format_download_progress(&progress(1024 * 1024, None)),
            "Downloading OCR model: koume_int8_light.onnx (2/4) 1.0 MB"
        );
    }

    #[test]
    fn download_step_throttles_to_ten_percent_steps() {
        let total = 100;
        assert_eq!(download_progress_step(&progress(0, Some(total))), 0);
        assert_eq!(download_progress_step(&progress(9, Some(total))), 0);
        assert_eq!(download_progress_step(&progress(10, Some(total))), 1);
        assert_eq!(download_progress_step(&progress(100, Some(total))), 10);
        assert_eq!(download_progress_step(&progress(5 << 20, None)), 0);
        assert_eq!(download_progress_step(&progress(9 << 20, None)), 1);
    }

    #[test]
    fn named_download_progress_keeps_label_and_amount_wording() {
        let total = 4 * 1024 * 1024;
        assert_eq!(
            format_named_download_progress(
                "super-resolution model",
                &progress(2 * 1024 * 1024, Some(total))
            ),
            "Downloading super-resolution model: koume_int8_light.onnx (2/4) 2.0/4.0 MB"
        );
        assert_eq!(
            format_named_download_progress("OCR model", &progress(1024 * 1024, None)),
            "Downloading OCR model: koume_int8_light.onnx (2/4) 1.0 MB"
        );
    }

    #[test]
    fn apply_rename_requested_covers_the_rename_variant_only() {
        // The note flag's derivation: a plain suggestion never renames, so
        // only `SuggestAndRename` turns the dry-run note on.
        assert!(!apply_rename_requested(None));
        assert!(!apply_rename_requested(Some(&AiRequest::Suggest(
            pdfukei::cli::CliAiProvider::Heuristic
        ))));
        assert!(apply_rename_requested(Some(&AiRequest::SuggestAndRename(
            pdfukei::cli::CliAiProvider::Heuristic
        ))));
    }

    #[test]
    fn panic_containment_helper_converts_panic_to_regular_error() {
        // Unit test for the with_panic_contained helper itself: an injected
        // panic becomes a regular Err carrying the payload. The run_batch loop
        // wiring around it (per-file failure entries, counters, continuation,
        // summary) is covered by
        // batch_loop_contains_injected_panic_as_per_file_failure_and_continues.
        let outcome: anyhow::Result<()> = with_panic_contained(|| {
            panic!("boom: malformed pdf");
        });
        let err = outcome.expect_err("panic must convert to Err");
        assert!(err.to_string().contains("boom: malformed pdf"));
    }

    #[test]
    fn panic_containment_helper_passes_success_through_unchanged() {
        let outcome: anyhow::Result<u32> = with_panic_contained(|| Ok(40 + 2));
        assert_eq!(outcome.unwrap(), 42);
    }

    fn loop_test_dry_run_outcome() -> DryRunOutcome {
        DryRunOutcome {
            inspection: PdfInspection {
                input_pages: 1,
                split_count: 0,
                dropped_count: 0,
                output_pages: 1,
                detected_direction: DetectedDirection::HorizontalLtr,
                effective_rtl: false,
                direction_reason: "loop test".to_string(),
                pages: Vec::new(),
            },
            ocr_result: None,
            metadata: None,
            text_layer: None,
            clean: None,
        }
    }

    #[test]
    fn batch_loop_contains_injected_panic_as_per_file_failure_and_continues() {
        // Negative verification (recorded in the PR): with the per-file
        // containment in run_batch_files removed, this test fails by the
        // injected panic unwinding out of the loop.
        //
        // The work closure is the injection seam: no PDF fixture can panic
        // deterministically (malformed bytes produce ordinary errors), so the
        // loop is driven directly. The first input panics like a third-party
        // renderer would; the second returns a normal dry-run outcome.
        let cli = Cli::parse_from([
            "pdfukei",
            "--dry-run",
            "--format",
            "json",
            "broken.pdf",
            "good.pdf",
        ]);
        let inputs = cli.inputs.clone();
        let mut processed = Vec::new();
        let work = |input: &Path| -> anyhow::Result<BatchWorkOutcome> {
            processed.push(input.to_path_buf());
            if input.file_name() == Some(std::ffi::OsStr::new("broken.pdf")) {
                panic!("boom: malformed pdf");
            }
            Ok(BatchWorkOutcome::DryRun(loop_test_dry_run_outcome()))
        };

        let tally = run_batch_files(&cli, &inputs, cli.ai_request().unwrap(), work);

        // The loop continued after the panic: both inputs were processed in
        // order, and the tally carries one failure plus one success.
        assert_eq!(processed, inputs, "both inputs must be processed in order");
        assert_eq!(tally.failed, 1, "the panic must count as one failure");
        assert_eq!(
            tally.panicked, 1,
            "the panic must be counted in the machine-readable panic tally"
        );
        assert_eq!(tally.succeeded, 1, "the good file must still succeed");
        assert_eq!(tally.results.len(), 2);
        assert_eq!(tally.results[0]["ok"], false);
        assert!(
            tally.results[0]["error"]
                .as_str()
                .unwrap()
                .contains("boom: malformed pdf"),
            "panic payload must reach the per-file error: {}",
            tally.results[0]["error"]
        );
        // The error string keeps its historical wording (no position inside);
        // the panic position travels only in the structured field.
        assert!(
            !tally.results[0]["error"]
                .as_str()
                .unwrap()
                .contains("main.rs"),
            "the error string must not embed the panic position: {}",
            tally.results[0]["error"]
        );
        let location = tally.results[0]["panic_location"]
            .as_str()
            .expect("a same-thread injected panic must record its position");
        assert!(
            location.contains("main.rs") && location.contains(':'),
            "the recorded position must point at the panic site: {location}"
        );
        assert_eq!(tally.results[1]["ok"], true);

        // The batch summary is rendered from exactly this tally.
        let summary = render_report(
            ReportEvent::BatchSummary {
                total_files: inputs.len(),
                succeeded: tally.succeeded,
                failed: tally.failed,
                panicked: tally.panicked,
                results: &tally.results,
            },
            cli.format,
            cli.quiet,
        );
        match summary {
            RenderedReport::Json(value) => {
                assert_eq!(value["total_files"], 2);
                assert_eq!(value["succeeded"], 1);
                assert_eq!(value["failed"], 1);
                assert_eq!(
                    value["panicked"], 1,
                    "the summary must expose the panic count as a JSON key"
                );
                assert_eq!(value["results"].as_array().unwrap().len(), 2);
            }
            RenderedReport::Text { .. } => panic!("json format must render a JSON summary"),
        }
    }

    #[test]
    fn batch_summary_distinguishes_panic_failures_from_regular_ones() {
        // BDD scenario: a batch with a panicking file and a regularly failing
        // file counts the panic in `panicked` while the regular failure stays
        // out of it (both still count in `failed`).
        let cli = Cli::parse_from([
            "pdfukei",
            "--dry-run",
            "--format",
            "json",
            "broken.pdf",
            "regular.pdf",
            "good.pdf",
        ]);
        let inputs = cli.inputs.clone();
        let work = |input: &Path| -> anyhow::Result<BatchWorkOutcome> {
            match input.file_name().and_then(|n| n.to_str()) {
                Some("broken.pdf") => panic!("boom: malformed pdf"),
                Some("regular.pdf") => {
                    Err(pdfukei::PdfukeiError::PdfStructure("bad dict".to_string()).into())
                }
                _ => Ok(BatchWorkOutcome::DryRun(loop_test_dry_run_outcome())),
            }
        };

        let tally = run_batch_files(&cli, &inputs, cli.ai_request().unwrap(), work);

        assert_eq!(tally.failed, 2, "both failures count in failed");
        assert_eq!(
            tally.panicked, 1,
            "only the contained panic counts in panicked"
        );
        assert_eq!(tally.succeeded, 1);

        // The panic entry carries the structured position; the regular
        // failure entry never does.
        assert!(tally.results[0]["panic_location"].is_string());
        assert!(
            tally.results[1].get("panic_location").is_none(),
            "a regular failure must not carry a panic_location: {}",
            tally.results[1]
        );

        let summary = render_report(
            ReportEvent::BatchSummary {
                total_files: inputs.len(),
                succeeded: tally.succeeded,
                failed: tally.failed,
                panicked: tally.panicked,
                results: &tally.results,
            },
            cli.format,
            cli.quiet,
        );
        match summary {
            RenderedReport::Json(value) => {
                assert_eq!(value["failed"], 2);
                assert_eq!(value["panicked"], 1);
            }
            RenderedReport::Text { .. } => panic!("json format must render a JSON summary"),
        }
    }

    /// Write a minimal single-page PDF (no text content) for pipeline tests.
    fn write_single_page_pdf(path: &Path) {
        let mut doc = lopdf::Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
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
        std::fs::write(path, buf).unwrap();
    }

    /// OCR double with no lines per page and an optional inference panic.
    /// Warmup calls are shared through `Rc` so tests can observe re-warmups.
    struct FakeLoopOcrBackend {
        panic_on_recognize: bool,
        warmups: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl OcrBackend for FakeLoopOcrBackend {
        fn warmup_once(&mut self, _width: u32, _height: u32) -> pdfukei::Result<()> {
            self.warmups.set(self.warmups.get() + 1);
            Ok(())
        }

        fn recognize_image(&mut self, _image: &DynamicImage) -> pdfukei::Result<Vec<OcrRawLine>> {
            if self.panic_on_recognize {
                panic!("boom: inference panic");
            }
            Ok(Vec::new())
        }
    }

    #[test]
    fn batch_apply_rename_releases_reservation_when_write_never_happens() {
        // Negative verification (recorded in the PR): with the reservation
        // guard removed from the run_batch work closure, the first file's
        // name stays reserved after its write failure and the second file is
        // forced to `<suggestion>_2.pdf`, failing this test.
        //
        // The failure is injected after the rename reservation (made in
        // resolve_real_output) and before the PDF save: file a's sidecar
        // target is pre-created as a directory, and sidecar validation runs
        // before any PDF byte is written. The OCR double keeps the run
        // deterministic without model files.
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.pdf");
        let b = dir.path().join("b.pdf");
        write_single_page_pdf(&a);
        write_single_page_pdf(&b);
        let out_dir = dir.path().join("out");
        let sidecar_dir = dir.path().join("sidecars");
        std::fs::create_dir_all(&out_dir).unwrap();
        std::fs::create_dir_all(&sidecar_dir).unwrap();
        std::fs::create_dir_all(sidecar_dir.join("a.md")).unwrap();

        let cli = Cli::parse_from([
            "pdfukei",
            "--ocr",
            "--suggest-metadata",
            "--apply-rename",
            "--ai-provider",
            "heuristic",
            "--output-dir",
            out_dir.to_str().unwrap(),
            "--ocr-sidecar",
            sidecar_dir.to_str().unwrap(),
            "--format",
            "json",
            a.to_str().unwrap(),
            b.to_str().unwrap(),
        ]);
        let options = cli.to_split_options().unwrap();
        let mut ocr_measurement = None;
        let backend: Box<dyn OcrBackend> = Box::new(FakeLoopOcrBackend {
            panic_on_recognize: false,
            warmups: std::rc::Rc::new(std::cell::Cell::new(0)),
        });

        let result = run_batch(
            &cli,
            &options,
            &OcrOptions::default(),
            Some(backend),
            None,
            &mut ocr_measurement,
        );
        let err = result.expect_err("file a must fail and the batch must report it");
        assert!(err.to_string().contains("1 failure"), "{err}");

        // The expected name comes from the production suggestion path.
        let ai_request = cli.ai_request().unwrap().expect("suggest requested");
        let provider = match ai_request {
            AiRequest::Suggest(provider) | AiRequest::SuggestAndRename(provider) => provider,
        };
        let suggestion = resolve_suggestion(&cli, provider.into(), &a, &[String::new()]).unwrap();
        let expected = out_dir.join(format!("{}.pdf", suggestion.suggested_filename));
        let ghost = out_dir.join(format!("{}_2.pdf", suggestion.suggested_filename));
        assert!(
            expected.is_file(),
            "file b must be saved under the unsuffixed suggestion: {}",
            expected.display()
        );
        assert!(!ghost.exists(), "no ghost _2 output may exist");
        let pdfs: Vec<String> = std::fs::read_dir(&out_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            pdfs,
            vec![expected.file_name().unwrap().to_string_lossy().to_string()],
            "exactly one PDF (file b's) may exist"
        );
        // b's sidecars were written; a's blocked target is untouched.
        assert!(sidecar_dir.join("b.md").is_file());
        assert!(sidecar_dir.join("a.md").is_dir());
    }

    #[test]
    fn rebuilding_ocr_backend_drops_panicked_instance_and_rewarms_fresh_one() {
        // Negative verification (recorded in the PR): without the
        // `self.backend = None` drop in `with_backend`'s panic arm, the
        // panicked instance is reused and no rebuild/re-warmup happens,
        // failing this test.
        let first_warmups = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let second_warmups = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let rebuilds = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let image = DynamicImage::ImageRgb8(image::RgbImage::new(4, 4));

        let mut backend = RebuildingOcrBackend::new(
            Box::new(FakeLoopOcrBackend {
                panic_on_recognize: true,
                warmups: first_warmups.clone(),
            }),
            {
                let rebuilds = rebuilds.clone();
                let second_warmups = second_warmups.clone();
                move || {
                    rebuilds.set(rebuilds.get() + 1);
                    Ok(Box::new(FakeLoopOcrBackend {
                        panic_on_recognize: false,
                        warmups: second_warmups.clone(),
                    }) as Box<dyn OcrBackend>)
                }
            },
        );

        // File 1: warmup succeeds, then inference panics.
        backend.warmup_once(4, 4).unwrap();
        let err =
            pdfukei::panic_guard::catch_panic(|| backend.recognize_image(&image)).unwrap_err();
        assert!(err.to_string().contains("boom: inference panic"));
        assert_eq!(first_warmups.get(), 1);
        assert_eq!(rebuilds.get(), 0, "the rebuild is lazy until the next use");

        // File 2: the first backend use rebuilds a fresh instance and warms
        // it up again — the panicked instance is never reused.
        backend.warmup_once(4, 4).unwrap();
        assert_eq!(rebuilds.get(), 1, "the panicked instance must be rebuilt");
        assert_eq!(second_warmups.get(), 1, "the fresh instance re-warms");
        assert_eq!(
            first_warmups.get(),
            1,
            "the old instance is never touched again"
        );
    }

    struct FakeStreamingOcrBackend {
        panic_on_stream: bool,
        stream_calls: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl OcrBackend for FakeStreamingOcrBackend {
        fn supports_page_stream(&self) -> bool {
            true
        }

        fn recognize_image(&mut self, _image: &DynamicImage) -> pdfukei::Result<Vec<OcrRawLine>> {
            panic!("streaming wrapper must forward to recognize_page_stream");
        }

        fn recognize_page_stream(
            &mut self,
            _total_pages: usize,
            pages: &mut (dyn Iterator<Item = pdfukei::Result<DynamicImage>> + Send),
            on_page_done: &mut dyn FnMut(usize),
            _cancel: Option<&std::sync::atomic::AtomicBool>,
        ) -> Option<pdfukei::Result<Vec<Vec<OcrRawLine>>>> {
            self.stream_calls.set(self.stream_calls.get() + 1);
            if self.panic_on_stream {
                panic!("boom: stream panic");
            }
            let mut out = Vec::new();
            for (idx, img) in pages.enumerate() {
                if let Err(err) = img {
                    return Some(Err(err));
                }
                out.push(Vec::new());
                on_page_done(idx + 1);
            }
            Some(Ok(out))
        }
    }

    #[test]
    fn rebuilding_ocr_backend_forwards_page_stream_and_drops_on_panic() {
        let calls1 = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let calls2 = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let rebuilds = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let mut backend = RebuildingOcrBackend::new(
            Box::new(FakeStreamingOcrBackend {
                panic_on_stream: true,
                stream_calls: calls1.clone(),
            }),
            {
                let rebuilds = rebuilds.clone();
                let calls2 = calls2.clone();
                move || {
                    rebuilds.set(rebuilds.get() + 1);
                    Ok(Box::new(FakeStreamingOcrBackend {
                        panic_on_stream: false,
                        stream_calls: calls2.clone(),
                    }) as Box<dyn OcrBackend>)
                }
            },
        );
        assert!(backend.supports_page_stream());
        let mut iter1 = std::iter::once(Ok(DynamicImage::ImageRgb8(image::RgbImage::new(4, 4))));
        let err = pdfukei::panic_guard::catch_panic(|| {
            backend.recognize_page_stream(1, &mut iter1, &mut |_| {}, None)
        })
        .unwrap_err();
        assert!(err.to_string().contains("boom: stream panic"));
        assert_eq!(calls1.get(), 1);
        assert_eq!(rebuilds.get(), 0);
        // Frozen supports_page_stream stays true while backend is dropped.
        assert!(backend.supports_page_stream());

        let mut iter2 = std::iter::once(Ok(DynamicImage::ImageRgb8(image::RgbImage::new(4, 4))));
        let res = backend
            .recognize_page_stream(1, &mut iter2, &mut |_| {}, None)
            .expect("stream result")
            .unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(rebuilds.get(), 1);
        assert_eq!(calls2.get(), 1);
        assert_eq!(calls1.get(), 1);
    }
}
