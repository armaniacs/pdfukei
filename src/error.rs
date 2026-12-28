use std::path::PathBuf;

use thiserror::Error;

/// Crate-wide result type for `pdfukei` core operations.
pub type Result<T> = std::result::Result<T, PdfukeiError>;

/// Domain error type for `pdfukei` configuration, PDF parsing, and splitting operations.
#[derive(Debug, Error)]
pub enum PdfukeiError {
    /// `--ratio` is non-finite or `<= 0.0`.
    #[error("--ratio must be a finite positive number (got {0})")]
    InvalidRatio(f64),

    /// `--overlap` is outside `[0.0, 0.5)`.
    #[error("--overlap must be in the range [0.0, 0.5) (got {0})")]
    InvalidOverlap(f64),

    /// `--gutter-threshold` is non-finite or negative.
    #[error("--gutter-threshold must be a finite non-negative number (got {0})")]
    InvalidGutterThreshold(f64),

    /// `--ocr-min-score` is non-finite or outside `[0.0, 1.0]`.
    #[error("--ocr-min-score must be in the range [0.0, 1.0] (got {0})")]
    InvalidOcrMinScore(f64),

    /// Unrecognized `--ocr-model` variant string.
    #[error("Invalid OCR model variant '{0}' (expected 'small' or 'medium')")]
    InvalidOcrModel(String),

    /// `--ocr-engine` names an engine that is not compiled into this build.
    #[error(
        "Unknown OCR engine '{id}' (available: {available}; other engines require a build with their cargo feature enabled)"
    )]
    UnknownOcrEngine { id: String, available: String },

    /// The model variant is not offered by the selected OCR engine.
    #[error(
        "OCR engine '{engine}' does not support model variant '{variant}' (supported: {supported})"
    )]
    UnsupportedOcrModel {
        engine: String,
        variant: String,
        supported: String,
    },

    /// A 0 page number was passed to a 1-based override flag.
    #[error("{flag} expects 1-based page numbers (got 0)")]
    ZeroPageNumber { flag: &'static str },

    /// Same page specified in multiple override flags.
    #[error("Page {0} cannot be specified in multiple override flags")]
    ConflictingPageOverride(usize),

    /// Unrecognized reading direction string.
    #[error("Invalid reading direction mode: {0}")]
    InvalidDirectionMode(String),

    /// Unrecognized per-page override action string.
    #[error("Invalid page override for page {page}: {value}")]
    InvalidPageOverride { page: usize, value: String },

    /// Filesystem I/O failure when reading an input file.
    #[error("Failed to read PDF '{}': {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// `lopdf` failed to parse the input PDF.
    #[error("Failed to parse input PDF with lopdf: {0}")]
    PdfParse(#[source] lopdf::Error),

    /// Failed to write the output PDF file.
    #[error("Failed to save output PDF '{}': {source}", path.display())]
    PdfSave {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// Malformed or missing required PDF object / dictionary structure.
    #[error("{0}")]
    PdfStructure(String),

    /// Input PDF has zero pages.
    #[error("Input PDF contains no pages")]
    EmptyPdf,

    /// Every page in the document was dropped, leaving 0 output pages.
    #[error("All pages were dropped; output PDF would contain 0 pages")]
    AllPagesDropped,

    /// Refusing to use the input file as the output path (data-loss guard).
    #[error("Refusing to write output to the input file itself: '{path}'", path = path.display())]
    OutputSameAsInput { path: PathBuf },

    /// Refusing to overwrite an existing output file without `--force`.
    #[error("Output file '{path}' already exists (use --force to overwrite)", path = path.display())]
    OutputExists { path: PathBuf },

    /// Refusing to combine `-o/--output` with multiple inputs (use `--output-dir`).
    #[error("Cannot use -o/--output with multiple inputs (use --output-dir)")]
    MultipleInputsWithSingleOutput,

    /// `--apply-rename` was given without `--suggest-metadata`.
    #[error("--apply-rename requires --suggest-metadata")]
    ApplyRenameWithoutSuggest,

    /// The same input file was listed more than once in a batch run.
    #[error("Duplicate input file specified: '{path}' (list each input only once)", path = path.display())]
    DuplicateInput { path: PathBuf },

    /// Requested 1-based page number exceeds total page count.
    #[error("Page {page} out of range (total {total})")]
    PageOutOfRange { page: usize, total: usize },

    /// `hayro` failed to parse or encode visual preview / analysis output.
    #[error("{0}")]
    VisualRender(String),

    /// OCR model resolution, validation, or SHA-256 verification failed.
    #[error("OCR model error: {0}")]
    OcrModel(String),

    /// On-device OCR engine initialization or page inference failed.
    #[error("OCR inference failed: {0}")]
    OcrInference(String),

    /// AI metadata suggestion failed.
    #[error("AI metadata suggestion failed: {0}")]
    AiMetadata(String),

    /// Transparent text layer embedding failed.
    #[error("Transparent text embedding failed: {0}")]
    TransparentText(String),

    /// Structured OCR Markdown / HTML sidecar output failed.
    #[error("OCR sidecar output failed: {0}")]
    Sidecar(String),

    /// Hidden-side image data could not be removed (`--redact-hidden`).
    #[error("Cannot remove hidden-side image data: {0}")]
    Redact(String),

    /// `--whiten-strength` is non-finite or outside `[0.0, 1.0]`.
    #[error("--whiten-strength must be in the range [0.0, 1.0] (got {0})")]
    InvalidWhitenStrength(f64),

    /// `--ink-strength` is non-finite or outside `[0.0, 1.0]`.
    #[error("--ink-strength must be in the range [0.0, 1.0] (got {0})")]
    InvalidInkStrength(f64),

    /// `--enhance-strength` is non-finite or outside `[0.0, 1.0]`.
    #[error("--enhance-strength must be in the range [0.0, 1.0] (got {0})")]
    InvalidEnhanceStrength(f64),

    /// `--clean-dpi` is non-finite or outside `[72.0, 600.0]`.
    #[error("--clean-dpi must be in the range [72.0, 600.0] (got {0})")]
    InvalidCleanDpi(f32),

    /// Unrecognized `--margin-mode` value.
    #[error("Invalid margin mode '{0}' (expected keep-size, trim, a4, or b5)")]
    InvalidMarginMode(String),

    /// Unrecognized `--clean-mode` value.
    #[error("Invalid clean mode '{0}' (expected auto, gray, or mono)")]
    InvalidCleanMode(String),

    /// Malformed `--rotate-pages` specification.
    #[error(
        "Invalid --rotate-pages specification '{0}' (expected <1-based page>:<multiple-of-90 deg>)"
    )]
    InvalidRotatePageSpec(String),

    /// Malformed `--content-box` specification.
    #[error("Invalid --content-box specification '{0}'")]
    InvalidContentBoxSpec(String),

    /// Malformed `--clean-mode-pages` specification.
    #[error("Invalid --clean-mode-pages specification '{0}'")]
    InvalidCleanModePageSpec(String),

    /// Malformed or geometrically invalid `--dewarp-mesh` specification.
    #[error("Invalid --dewarp-mesh specification '{0}'")]
    InvalidDewarpMeshSpec(String),

    /// `--dewarp-depth` is non-finite or outside `[0.5, 5.0]`.
    #[error("--dewarp-depth must be in the range [0.5, 5.0] (got {0})")]
    InvalidDewarpDepth(f64),

    /// Malformed `--dewarp-pages` specification.
    #[error("Invalid --dewarp-pages specification '{0}' (expected <1-based page>:<auto|off>)")]
    InvalidDewarpPageSpec(String),

    /// Cooperative cancellation of background/speculative cleanup.
    #[error("Scan cleanup was cancelled")]
    CleanCancelled,

    /// Layer 2 re-encoding failed.
    #[error("Failed to encode cleaned page image: {0}")]
    CleanEncode(String),

    /// Super-resolution model resolution, validation, or SHA-256 verification failed.
    #[error("Super-resolution model error: {0}")]
    SuperResModel(String),

    /// Super-resolution initialization, inference, or output validation failed.
    #[error("Super-resolution inference failed: {0}")]
    SuperResInference(String),

    /// Background speculative execution failed outside a specific processing stage.
    #[error("Speculative execution failed: {0}")]
    Speculative(String),

    /// A panic from untrusted-input processing (third-party crates), contained
    /// at every per-file execution boundary: CLI single input, CLI batch
    /// real-run and `--dry-run` per-file work, and GUI batch file processing.
    /// Report printing is outside the containment — a print panic (e.g. EPIPE
    /// from a closed stdout) unwinds as a raw panic (exit 101) on the single
    /// and batch paths alike and never becomes this error.
    ///
    /// `location` is the `src/…:line:col` position recorded on the thread
    /// that caught the panic (see `panic_guard` for the attribution policy);
    /// it stays `None` when no position could be determined. It is
    /// diagnostic data only — the `Display` text, and therefore every CLI
    /// error line, keeps the historical wording without the position;
    /// consumers read the field directly or through the JSON
    /// `panic_location` key.
    #[error("unexpected panic while processing: {message}")]
    Panic {
        message: String,
        location: Option<String>,
    },
}
