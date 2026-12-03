use std::sync::Arc;

use anyhow::{Result, anyhow};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use rayon::prelude::*;

/// Blank-page overall luminance standard-deviation threshold.
pub const BLANK_PAGE_STDDEV_THRESHOLD: f64 = 10.0;

/// Configuration for the two-stage spread detector.
#[derive(Debug, Clone, Copy)]
pub struct DetectorConfig {
    pub ratio: f64,
    pub no_visual: bool,
    pub gutter_threshold: f64,
}

/// Geometry summary for a single PDF page used during detection.
#[derive(Debug, Clone, Copy)]
pub struct PageMetrics {
    /// 1-based page number.
    pub page_number: usize,
    /// Display width after `/Rotate`.
    pub display_width: f64,
    /// Display height after `/Rotate`.
    pub display_height: f64,
}

impl PageMetrics {
    pub fn aspect_ratio(self) -> f64 {
        if self.display_height <= 0.0 {
            0.0
        } else {
            self.display_width / self.display_height
        }
    }
}

/// Reason why a page is kept as a single page.
#[derive(Debug, Clone, PartialEq)]
pub enum KeepReason {
    AspectRatioBelowThreshold,
    BlankPage {
        page_stddev: f64,
    },
    ContentAcrossCenter {
        min_col_stddev: f64,
        page_stddev: f64,
    },
    RenderError {
        message: String,
    },
}

/// Reason why a page is split into two single pages.
#[derive(Debug, Clone, PartialEq)]
pub enum SplitReason {
    AspectRatioOnly,
    VisualGutter {
        min_col_stddev: f64,
        page_stddev: f64,
    },
}

/// Final classification for a page.
#[derive(Debug, Clone, PartialEq)]
pub enum SplitDecision {
    KeepSingle(KeepReason),
    SplitSpread(SplitReason),
}

impl SplitDecision {
    pub fn should_split(&self) -> bool {
        matches!(self, Self::SplitSpread(_))
    }
}

/// Detection outcome for one input page.
#[derive(Debug, Clone)]
pub struct PageDetection {
    pub page_number: usize,
    pub aspect_ratio: f64,
    pub decision: SplitDecision,
}

impl PageDetection {
    /// Format a concise human-readable log line for this page.
    pub fn format_log(&self) -> String {
        match &self.decision {
            SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold) => format!(
                "Page {:>4}: KEEP  (ratio={:.2}, below threshold)",
                self.page_number, self.aspect_ratio
            ),
            SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev }) => format!(
                "Page {:>4}: KEEP  (ratio={:.2}, blank page: stddev={:.2})",
                self.page_number, self.aspect_ratio, page_stddev
            ),
            SplitDecision::KeepSingle(KeepReason::ContentAcrossCenter {
                min_col_stddev,
                page_stddev,
            }) => format!(
                "Page {:>4}: KEEP  (ratio={:.2}, content across center: min_col_stddev={:.2}, page_stddev={:.2})",
                self.page_number, self.aspect_ratio, min_col_stddev, page_stddev
            ),
            SplitDecision::KeepSingle(KeepReason::RenderError { message }) => format!(
                "Page {:>4}: KEEP  (ratio={:.2}, visual render failed: {})",
                self.page_number, self.aspect_ratio, message
            ),
            SplitDecision::SplitSpread(SplitReason::AspectRatioOnly) => format!(
                "Page {:>4}: SPLIT (ratio={:.2}, visual check skipped)",
                self.page_number, self.aspect_ratio
            ),
            SplitDecision::SplitSpread(SplitReason::VisualGutter {
                min_col_stddev,
                page_stddev,
            }) => format!(
                "Page {:>4}: SPLIT (ratio={:.2}, gutter detected: min_col_stddev={:.2}, page_stddev={:.2})",
                self.page_number, self.aspect_ratio, min_col_stddev, page_stddev
            ),
        }
    }
}

/// Run the two-stage detection across all pages (using `rayon` for visual rendering).
pub fn detect_pages(
    pdf_bytes: Arc<Vec<u8>>,
    metrics: &[PageMetrics],
    config: DetectorConfig,
) -> Result<Vec<PageDetection>> {
    // Check if any page needs visual inspection.
    let needs_visual =
        !config.no_visual && metrics.iter().any(|m| m.aspect_ratio() >= config.ratio);

    let hayro_pdf = if needs_visual {
        Some(
            Pdf::new(pdf_bytes)
                .map_err(|e| anyhow!("Failed to parse PDF for visual gutter detection: {e:?}"))?,
        )
    } else {
        None
    };

    let interpreter_settings = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    let pixmap_settings = PixmapSettings {
        x_scale: 1.0,
        y_scale: 1.0,
        ..Default::default()
    };

    let results: Vec<PageDetection> = metrics
        .par_iter()
        .enumerate()
        .map_init(RenderCache::new, |cache, (idx, m)| {
            let aspect_ratio = m.aspect_ratio();

            // Step 1: Aspect ratio gate
            if aspect_ratio < config.ratio {
                return PageDetection {
                    page_number: m.page_number,
                    aspect_ratio,
                    decision: SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold),
                };
            }

            if config.no_visual {
                return PageDetection {
                    page_number: m.page_number,
                    aspect_ratio,
                    decision: SplitDecision::SplitSpread(SplitReason::AspectRatioOnly),
                };
            }

            // Step 2: Visual gutter detection via 72dpi grayscale rendering
            let Some(pdf) = hayro_pdf.as_ref() else {
                return PageDetection {
                    page_number: m.page_number,
                    aspect_ratio,
                    decision: SplitDecision::KeepSingle(KeepReason::RenderError {
                        message: "renderer unavailable".to_string(),
                    }),
                };
            };

            let pages = pdf.pages();
            let Some(page) = pages.get(idx) else {
                return PageDetection {
                    page_number: m.page_number,
                    aspect_ratio,
                    decision: SplitDecision::KeepSingle(KeepReason::RenderError {
                        message: format!("page index {idx} out of range"),
                    }),
                };
            };

            let pixmap = render(
                page,
                cache,
                &interpreter_settings,
                &render_settings,
                &pixmap_settings,
            );
            let width = pixmap.width() as usize;
            let height = pixmap.height() as usize;
            let gray = rgba_premul_to_grayscale_on_white(pixmap.data_as_u8_slice());

            let decision = analyze_grayscale_gutter(&gray, width, height, config.gutter_threshold);

            PageDetection {
                page_number: m.page_number,
                aspect_ratio,
                decision,
            }
        })
        .collect();

    Ok(results)
}

/// Convert premultiplied RGBA8 pixels into grayscale luminance `[0.0, 255.0]`,
/// compositing transparent areas over a white background.
pub fn rgba_premul_to_grayscale_on_white(rgba: &[u8]) -> Vec<f64> {
    let mut gray = Vec::with_capacity(rgba.len() / 4);
    for px in rgba.as_chunks::<4>().0 {
        let a = px[3] as f64;
        // Premultiplied over opaque white: out = c_premul + (255 - a)
        let inv_a = 255.0 - a;
        let r = (px[0] as f64 + inv_a).min(255.0);
        let g = (px[1] as f64 + inv_a).min(255.0);
        let b = (px[2] as f64 + inv_a).min(255.0);
        gray.push(0.299 * r + 0.587 * g + 0.114 * b);
    }
    gray
}

/// Classify a rendered grayscale page image into `SplitSpread` or `KeepSingle`.
///
/// - Computes overall luminance standard deviation; if `< 10.0`, treats the page as blank.
/// - Excludes top/bottom 10% margins and inspects a vertical center band (~4% of width).
/// - Computes luminance standard deviation for each vertical column in the center band.
/// - If the minimum column std-dev is `<= gutter_threshold`, classifies as a two-page spread.
pub fn analyze_grayscale_gutter(
    gray: &[f64],
    width: usize,
    height: usize,
    gutter_threshold: f64,
) -> SplitDecision {
    if width == 0 || height == 0 || gray.len() < width * height {
        return SplitDecision::KeepSingle(KeepReason::RenderError {
            message: "empty rasterized image".to_string(),
        });
    }

    let total_pixels = width * height;
    let page_stddev = slice_stddev(&gray[..total_pixels]);
    if page_stddev < BLANK_PAGE_STDDEV_THRESHOLD {
        return SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev });
    }

    // Exclude top 10% and bottom 10% (headers / page numbers).
    let y_start = ((height as f64) * 0.10).round() as usize;
    let y_end = (((height as f64) * 0.90).round() as usize).min(height);
    let (y_start, y_end) = if y_end > y_start {
        (y_start, y_end)
    } else {
        (0, height)
    };

    // Extract center vertical band (~4% of total width, at least 1 column).
    let band_width = ((width as f64) * 0.04).round().max(1.0) as usize;
    let half_band = band_width / 2;
    let x_center = width / 2;
    let x_start = x_center.saturating_sub(half_band);
    let x_end = (x_start + band_width).min(width);

    let mut min_col_stddev = f64::INFINITY;
    for x in x_start..x_end {
        let col_stddev = column_stddev(gray, width, x, y_start, y_end);
        if col_stddev < min_col_stddev {
            min_col_stddev = col_stddev;
        }
    }

    if min_col_stddev <= gutter_threshold {
        SplitDecision::SplitSpread(SplitReason::VisualGutter {
            min_col_stddev,
            page_stddev,
        })
    } else {
        SplitDecision::KeepSingle(KeepReason::ContentAcrossCenter {
            min_col_stddev,
            page_stddev,
        })
    }
}

fn slice_stddev(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let var = values.iter().map(|&v| (v - mean).powi(2)).sum::<f64>() / n;
    var.sqrt()
}

fn column_stddev(gray: &[f64], width: usize, x: usize, y_start: usize, y_end: usize) -> f64 {
    let count = y_end.saturating_sub(y_start);
    if count == 0 {
        return 0.0;
    }
    let n = count as f64;
    let mut sum = 0.0;
    for y in y_start..y_end {
        sum += gray[y * width + x];
    }
    let mean = sum / n;
    let mut sq_sum = 0.0;
    for y in y_start..y_end {
        let diff = gray[y * width + x] - mean;
        sq_sum += diff * diff;
    }
    (sq_sum / n).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_page_is_kept() {
        let w = 200;
        let h = 100;
        let gray = vec![255.0; w * h];
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(matches!(
            decision,
            SplitDecision::KeepSingle(KeepReason::BlankPage { .. })
        ));
    }

    #[test]
    fn spread_with_dark_shadow_gutter_is_split() {
        let w = 200;
        let h = 100;
        // White page with dark text blocks on left and right, plus a uniform gray gutter shadow in center.
        let mut gray = vec![250.0; w * h];
        // Uniform dark shadow spanning top-to-bottom along the center gutter
        for y in 0..h {
            for x in 96..104 {
                gray[y * w + x] = 140.0;
            }
        }
        for y in 15..85 {
            for x in 10..85 {
                if (y / 4) % 2 == 0 {
                    gray[y * w + x] = 20.0;
                }
            }
            for x in 115..190 {
                if (y / 4) % 2 == 0 {
                    gray[y * w + x] = 20.0;
                }
            }
        }
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(matches!(
            decision,
            SplitDecision::SplitSpread(SplitReason::VisualGutter { .. })
        ));
    }

    #[test]
    fn landscape_figure_crossing_center_is_kept() {
        let w = 200;
        let h = 100;
        let mut gray = vec![255.0; w * h];
        // Horizontal black bars crossing the entire width (including center band).
        for y in 20..80 {
            if (y / 5) % 2 == 0 {
                for x in 10..190 {
                    gray[y * w + x] = 0.0;
                }
            }
        }
        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(matches!(
            decision,
            SplitDecision::KeepSingle(KeepReason::ContentAcrossCenter { .. })
        ));
    }
}
