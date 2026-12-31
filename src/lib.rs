//! `pdfukei` detects two-page spreads in scanned PDFs and splits them losslessly
//! into single pages by rewriting PDF `CropBox` dictionaries.
//!
//! # Architecture
//!
//! - [`geometry`]: Display-space bounding boxes and `/Rotate`-aware left/right crop math.
//! - [`detector`]: Two-stage spread detection, writing-direction voting, and exam grid heuristics.
//! - [`splitter`]: Inheritance resolution and lossless `CropBox` rewriting via `lopdf`.
//!   Shared CLI/GUI options live in [`splitter::options::SplitOptions`].
//! - [`clean`]: Input orientation normalization and scan-cleanup pipeline options.
//! - [`metadata`]: PDF `/Producer` stamping and OS extended metadata preservation.
//! - [`preview`]: Non-destructive inspection and PNG preview rendering for UIs.
//! - [`pipeline`]: Shared split/OCR/embed/save steps used by the CLI and GUI.
//! - [`output_policy`]: Shared output-path naming and overwrite-guard policy for the CLI and GUI.
//! - [`ocr`]: On-device Japanese OCR (`pure-onnx-ocr`) and 3-tier PP-OCRv6 model resolution.
//! - [`ocr::session`]: Reusable OCR backend wrapper that drops and lazily rebuilds after a contained panic.
//! - [`ai`]: AI metadata suggestions (Apple Intelligence + heuristic fallback).
//! - [`pdf_text`]: Lossless transparent-text embedding (glyphless font + `ToUnicode`).
//!
//! # Example
//!
//! ```
//! use pdfukei::geometry::{PdfRect, Rotation};
//! use pdfukei::splitter::SplitOptions;
//!
//! let opts = SplitOptions::default();
//! assert!(opts.validate().is_ok());
//!
//! let spread = PdfRect::new(0.0, 0.0, 1000.0, 700.0);
//! let (left, right) = spread.split_visual_left_right(Rotation::Deg0, opts.overlap);
//! assert_eq!(left.width(), 500.0);
//! assert_eq!(right.width(), 500.0);
//! ```

pub mod ai;
pub(crate) mod cancel;
pub mod clean;
pub mod cli;
pub mod detector;
pub mod error;
pub(crate) mod fingerprint;
pub mod geometry;
pub(crate) mod json_contract;
pub mod metadata;
pub(crate) mod net;
pub mod ocr;
pub mod output_policy;
pub mod panic_guard;
pub(crate) mod pdf_obj;
pub mod pdf_text;
pub mod pipeline;
pub(crate) mod pixel;
pub mod preview;
mod redact;
pub(crate) mod render_session;
pub mod report;
pub(crate) mod safe_fs;
pub mod speculative;
pub mod splitter;

#[cfg(test)]
mod test_support;

pub use error::{PdfukeiError, Result};
