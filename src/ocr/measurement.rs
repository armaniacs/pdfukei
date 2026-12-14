//! Anonymous OCR measurement report (`--ocr-report`).
//!
//! The body is built from an explicit allowlist of coarse numbers. Recognized text, file names,
//! paths, host and user names never reach it, and nothing is sent anywhere: the user decides
//! whether to paste it into an issue. Numbers are rounded so one run cannot be re-identified
//! from its exact timings.

use std::sync::Mutex;
use std::time::Duration;

use super::OcrDocumentResult;

/// Accumulated totals over every document OCR'd in one process.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OcrMeasurement {
    pub engine: String,
    pub model: String,
    pub model_source: String,
    pub min_score: f64,
    pub pages: usize,
    pub lines: usize,
    pub confidence_sum: f64,
    pub elapsed: Duration,
}

impl OcrMeasurement {
    /// Fold one OCR'd document into the totals.
    pub fn add(&mut self, result: &OcrDocumentResult, elapsed: Duration) {
        self.engine.clone_from(&result.engine);
        self.model.clone_from(&result.model);
        self.model_source = result.model_source.as_code().to_string();
        self.min_score = result.min_score;
        self.pages += result.pages.len();
        for page in &result.pages {
            self.lines += page.lines.len();
            self.confidence_sum += page.lines.iter().map(|l| l.confidence).sum::<f64>();
        }
        self.elapsed += elapsed;
    }

    /// Issue-ready Markdown. `peak_rss_bytes` is `None` where the platform offers no cheap reading.
    pub fn to_markdown(&self, peak_rss_bytes: Option<u64>) -> String {
        let mut out = String::from("## OCR measurement\n\n");
        out.push_str(&format!("- pdfukei: {}\n", env!("CARGO_PKG_VERSION")));
        out.push_str(&format!(
            "- platform: {} {}\n",
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        out.push_str(&format!("- engine: {} / {}\n", self.engine, self.model));
        out.push_str(&format!("- model source: {}\n", self.model_source));
        out.push_str(&format!("- min score: {:.2}\n", self.min_score));
        out.push_str(&format!("- pages: {}\n", self.pages));
        out.push_str(&format!("- lines: {}\n", self.lines));
        if self.lines > 0 {
            out.push_str(&format!(
                "- mean confidence: {:.2}\n",
                self.confidence_sum / self.lines as f64
            ));
        }
        if self.pages > 0 {
            let per_page = self.elapsed.as_secs_f64() / self.pages as f64;
            out.push_str(&format!("- seconds per page: {:.1}\n", per_page));
        }
        if let Some(bytes) = peak_rss_bytes {
            let mib = bytes / (1024 * 1024);
            out.push_str(&format!(
                "- peak RSS (MiB, rounded to 10): {}\n",
                mib / 10 * 10
            ));
        }
        out
    }
}

static RUN_TOTALS: Mutex<Option<OcrMeasurement>> = Mutex::new(None);

/// Record one OCR'd document into the process-wide totals.
pub fn record(result: &OcrDocumentResult, elapsed: Duration) {
    let mut guard = RUN_TOTALS.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .get_or_insert_with(OcrMeasurement::default)
        .add(result, elapsed);
}

/// Report for what has been recorded so far, without consuming it (`None` when nothing was OCR'd).
pub fn current_report() -> Option<String> {
    let guard = RUN_TOTALS.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().map(|m| m.to_markdown(peak_rss_bytes()))
}

/// Forget everything recorded so far (the GUI starts each batch from zero).
pub fn reset_recorded() {
    RUN_TOTALS.lock().unwrap_or_else(|e| e.into_inner()).take();
}

/// Take the totals recorded so far (`None` when nothing was OCR'd).
pub fn take_recorded() -> Option<OcrMeasurement> {
    RUN_TOTALS.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Peak resident set size of this process in bytes, where the platform reports it cheaply.
#[cfg(unix)]
pub fn peak_rss_bytes() -> Option<u64> {
    // SAFETY: `getrusage` only writes into the zeroed struct we pass it.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut usage) != 0 {
            return None;
        }
        usage
    };
    let raw = u64::try_from(usage.ru_maxrss).ok()?;
    // macOS reports bytes; Linux and the BSDs report KiB.
    Some(if cfg!(target_os = "macos") {
        raw
    } else {
        raw * 1024
    })
}

#[cfg(not(unix))]
pub fn peak_rss_bytes() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::PdfRect;
    use crate::ocr::{OcrModelSource, OcrPageResult, OcrTextLine};

    fn line(text: &str, confidence: f64) -> OcrTextLine {
        OcrTextLine {
            text: text.to_string(),
            confidence,
            vertical: false,
            quad: [[0.0; 2]; 4],
            polygon: vec![[0.0; 2]; 4],
        }
    }

    fn result(lines: Vec<OcrTextLine>) -> OcrDocumentResult {
        OcrDocumentResult {
            engine: "orono-tiny".to_string(),
            model: "tiny".to_string(),
            model_source: OcrModelSource::Bundled,
            min_score: 0.5,
            total_lines: lines.len(),
            pages: vec![OcrPageResult {
                output_page_number: 1,
                source_input_page: 1,
                image_width_px: 100,
                image_height_px: 100,
                crop_box: PdfRect {
                    x0: 0.0,
                    y0: 0.0,
                    x1: 1.0,
                    y1: 1.0,
                },
                rotation_degrees: 0,
                vertical_layout: false,
                lines,
            }],
        }
    }

    #[test]
    fn report_never_contains_recognized_text_or_paths() {
        let secret = "山田太郎の住所 /Users/yamada/secret.pdf";
        let mut m = OcrMeasurement::default();
        m.add(
            &result(vec![line(secret, 0.9)]),
            Duration::from_millis(2600),
        );
        let body = m.to_markdown(Some(540 * 1024 * 1024));
        assert!(!body.contains("山田"), "{body}");
        assert!(!body.contains("/Users"), "{body}");
        assert!(!body.contains("secret"), "{body}");
    }

    #[test]
    fn report_lists_exactly_the_allowlisted_fields() {
        let mut m = OcrMeasurement::default();
        m.add(&result(vec![line("a", 0.9)]), Duration::from_secs(3));
        let body = m.to_markdown(Some(540 * 1024 * 1024));
        let keys: Vec<&str> = body
            .lines()
            .filter_map(|l| l.strip_prefix("- "))
            .filter_map(|l| l.split(':').next())
            .collect();
        assert_eq!(
            keys,
            [
                "pdfukei",
                "platform",
                "engine",
                "model source",
                "min score",
                "pages",
                "lines",
                "mean confidence",
                "seconds per page",
                "peak RSS (MiB, rounded to 10)",
            ]
        );
    }

    #[test]
    fn numbers_are_rounded_and_averaged_over_all_documents() {
        let mut m = OcrMeasurement::default();
        m.add(&result(vec![line("a", 0.9)]), Duration::from_millis(2000));
        m.add(&result(vec![line("b", 0.5)]), Duration::from_millis(3000));
        let body = m.to_markdown(Some(547 * 1024 * 1024));
        assert!(body.contains("- pages: 2\n"), "{body}");
        assert!(body.contains("- mean confidence: 0.70\n"), "{body}");
        assert!(body.contains("- seconds per page: 2.5\n"), "{body}");
        assert!(body.contains("rounded to 10): 540\n"), "{body}");
    }

    #[test]
    fn recorded_totals_can_be_read_repeatedly_then_reset() {
        reset_recorded();
        assert_eq!(current_report(), None);
        record(&result(vec![line("a", 0.9)]), Duration::from_secs(2));
        let first = current_report().expect("report after record");
        assert!(first.contains("- pages: 1\n"), "{first}");
        assert_eq!(current_report().as_deref(), Some(first.as_str()));
        reset_recorded();
        assert_eq!(current_report(), None);
    }

    #[test]
    fn missing_rss_and_empty_runs_omit_their_fields() {
        let m = OcrMeasurement::default();
        let body = m.to_markdown(None);
        assert!(!body.contains("peak RSS"), "{body}");
        assert!(!body.contains("mean confidence"), "{body}");
        assert!(!body.contains("seconds per page"), "{body}");
    }
}
