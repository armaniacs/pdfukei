use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::{Document, Object};
use rayon::prelude::*;

/// Blank-page overall luminance standard-deviation threshold.
pub const BLANK_PAGE_STDDEV_THRESHOLD: f64 = 10.0;

/// User-specified page reading/splitting order mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DirectionMode {
    /// Automatically detect whether the PDF is vertical (RTL) or horizontal (LTR).
    #[default]
    Auto,
    /// Force left-to-right (horizontal text: left page -> right page).
    Ltr,
    /// Force right-to-left (vertical Japanese text / manga: right page -> left page).
    Rtl,
}

/// Automatically detected writing direction of the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedDirection {
    VerticalRtl,
    HorizontalLtr,
    Unknown,
}

impl DetectedDirection {
    pub fn is_rtl(self) -> bool {
        matches!(self, Self::VerticalRtl)
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::VerticalRtl => "vertical_rtl",
            Self::HorizontalLtr => "horizontal_ltr",
            Self::Unknown => "unknown",
        }
    }
}

/// Per-page manual override chosen by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageOverride {
    ForceSplit,
    ForceKeep,
    ForceLeftOnly,
    ForceRightOnly,
    ForceDrop,
}

/// Configuration for the spread and document-layout detector.
#[derive(Debug, Clone)]
pub struct DetectorConfig {
    pub ratio: f64,
    pub no_visual: bool,
    pub gutter_threshold: f64,
    pub direction_mode: DirectionMode,
    /// Automatically drop nearly-blank pages and nearly-blank halves of spreads.
    pub drop_blank_pages: bool,
    pub page_overrides: BTreeMap<usize, PageOverride>,
}

impl Default for DetectorConfig {
    fn default() -> Self {
        Self {
            ratio: 1.2,
            no_visual: false,
            gutter_threshold: 18.0,
            direction_mode: DirectionMode::Auto,
            drop_blank_pages: false,
            page_overrides: BTreeMap::new(),
        }
    }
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
    /// Japanese exam answer sheet / ruled grid / form crossing the center.
    AnswerSheetGrid {
        vertical_rules: usize,
        horizontal_rules: usize,
        crossing_lines: usize,
    },
    /// Narrow 1-2px whitespace gap (e.g. between grid cells) rather than a true spread gutter.
    NarrowGapNotGutter {
        contiguous_cols: usize,
        required_cols: usize,
    },
    ManualOverride,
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
    ManualOverride,
}

/// Reason why a page or half-page is dropped.
#[derive(Debug, Clone, PartialEq)]
pub enum DropReason {
    BlankPage { page_stddev: f64 },
    ManualOverride,
}

/// Reason why only one half of a spread is kept (the other half is dropped).
#[derive(Debug, Clone, PartialEq)]
pub enum HalfKeepReason {
    OtherHalfBlank { blank_half_stddev: f64 },
    ManualOverride,
}

/// Final classification for a page.
#[derive(Debug, Clone, PartialEq)]
pub enum SplitDecision {
    KeepSingle(KeepReason),
    SplitSpread(SplitReason),
    KeepLeftOnly(HalfKeepReason),
    KeepRightOnly(HalfKeepReason),
    DropPage(DropReason),
}

impl SplitDecision {
    pub fn should_split(&self) -> bool {
        matches!(self, Self::SplitSpread(_))
    }

    pub fn output_page_count(&self) -> usize {
        match self {
            Self::SplitSpread(_) => 2,
            Self::KeepSingle(_) | Self::KeepLeftOnly(_) | Self::KeepRightOnly(_) => 1,
            Self::DropPage(_) => 0,
        }
    }
}

/// Detection outcome for one input page.
#[derive(Debug, Clone)]
pub struct PageDetection {
    pub page_number: usize,
    pub aspect_ratio: f64,
    pub decision: SplitDecision,
    /// The automatic decision before any manual override was applied.
    pub auto_decision: SplitDecision,
    pub manual_override: Option<PageOverride>,
    /// Whether the entire page was detected as nearly blank.
    pub whole_page_blank: bool,
    /// Whether the visual left half of the page was detected as nearly blank.
    pub left_half_blank: bool,
    /// Whether the visual right half of the page was detected as nearly blank.
    pub right_half_blank: bool,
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
            SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid {
                vertical_rules,
                horizontal_rules,
                crossing_lines,
            }) => format!(
                "Page {:>4}: KEEP  (ratio={:.2}, answer sheet/grid detected: v_rules={}, h_rules={}, crossing={})",
                self.page_number,
                self.aspect_ratio,
                vertical_rules,
                horizontal_rules,
                crossing_lines
            ),
            SplitDecision::KeepSingle(KeepReason::NarrowGapNotGutter {
                contiguous_cols,
                required_cols,
            }) => format!(
                "Page {:>4}: KEEP  (ratio={:.2}, narrow center gap: {}px < {}px)",
                self.page_number, self.aspect_ratio, contiguous_cols, required_cols
            ),
            SplitDecision::KeepSingle(KeepReason::ManualOverride) => format!(
                "Page {:>4}: KEEP  (ratio={:.2}, manual override)",
                self.page_number, self.aspect_ratio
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
            SplitDecision::SplitSpread(SplitReason::ManualOverride) => format!(
                "Page {:>4}: SPLIT (ratio={:.2}, manual override)",
                self.page_number, self.aspect_ratio
            ),
            SplitDecision::KeepLeftOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                format!(
                    "Page {:>4}: LEFT  (ratio={:.2}, right half nearly blank: stddev={:.2})",
                    self.page_number, self.aspect_ratio, blank_half_stddev
                )
            }
            SplitDecision::KeepLeftOnly(HalfKeepReason::ManualOverride) => format!(
                "Page {:>4}: LEFT  (ratio={:.2}, manual override: drop right)",
                self.page_number, self.aspect_ratio
            ),
            SplitDecision::KeepRightOnly(HalfKeepReason::OtherHalfBlank { blank_half_stddev }) => {
                format!(
                    "Page {:>4}: RIGHT (ratio={:.2}, left half nearly blank: stddev={:.2})",
                    self.page_number, self.aspect_ratio, blank_half_stddev
                )
            }
            SplitDecision::KeepRightOnly(HalfKeepReason::ManualOverride) => format!(
                "Page {:>4}: RIGHT (ratio={:.2}, manual override: drop left)",
                self.page_number, self.aspect_ratio
            ),
            SplitDecision::DropPage(DropReason::BlankPage { page_stddev }) => format!(
                "Page {:>4}: DROP  (ratio={:.2}, nearly blank page: stddev={:.2})",
                self.page_number, self.aspect_ratio, page_stddev
            ),
            SplitDecision::DropPage(DropReason::ManualOverride) => format!(
                "Page {:>4}: DROP  (ratio={:.2}, manual override)",
                self.page_number, self.aspect_ratio
            ),
        }
    }
}

/// Combined document-level detection result (per-page decisions + writing direction).
#[derive(Debug, Clone)]
pub struct DocumentAnalysis {
    pub detections: Vec<PageDetection>,
    pub detected_direction: DetectedDirection,
    pub effective_rtl: bool,
    pub direction_reason: String,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct OrientationVote {
    pub vertical_score: f64,
    pub horizontal_score: f64,
    pub usable: bool,
}

/// Run the full detection pipeline across all pages (including writing direction and exam-format heuristics).
pub fn analyze_document(
    doc: &Document,
    pdf_bytes: Arc<Vec<u8>>,
    metrics: &[PageMetrics],
    config: &DetectorConfig,
) -> Result<DocumentAnalysis> {
    let needs_visual_spread = !config.no_visual
        && (config.drop_blank_pages || metrics.iter().any(|m| m.aspect_ratio() >= config.ratio));
    let metadata_direction = detect_direction_from_pdf_metadata(doc);
    let needs_visual_direction = !config.no_visual
        && config.direction_mode == DirectionMode::Auto
        && metadata_direction.is_none();

    let hayro_pdf = if needs_visual_spread || needs_visual_direction {
        Some(
            Pdf::new(pdf_bytes)
                .map_err(|e| anyhow!("Failed to parse PDF for visual analysis: {e:?}"))?,
        )
    } else {
        None
    };

    // Sample up to 6 spread/content pages for writing-direction voting when needed.
    let dir_sample_limit = 6usize;

    let interpreter_settings = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    let pixmap_settings = PixmapSettings {
        x_scale: 1.0,
        y_scale: 1.0,
        ..Default::default()
    };

    let per_page: Vec<(PageDetection, OrientationVote)> = metrics
        .par_iter()
        .enumerate()
        .map_init(RenderCache::new, |cache, (idx, m)| {
            let aspect_ratio = m.aspect_ratio();
            let override_val = config.page_overrides.get(&m.page_number).copied();

            let mut rendered_gray: Option<(Vec<f64>, usize, usize)> = None;
            let render_page = || -> Result<(Vec<f64>, usize, usize), String> {
                let pdf = hayro_pdf
                    .as_ref()
                    .ok_or_else(|| "renderer unavailable".to_string())?;
                let pages = pdf.pages();
                let page = pages
                    .get(idx)
                    .ok_or_else(|| format!("page index {idx} out of range"))?;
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
                Ok((gray, width, height))
            };

            let mut whole_page_blank = false;
            let mut left_half_blank = false;
            let mut right_half_blank = false;

            let auto_decision = if aspect_ratio < config.ratio {
                if config.drop_blank_pages && !config.no_visual {
                    match render_page() {
                        Ok((gray, w, h)) => {
                            let blank =
                                analyze_region_blankness(&gray, w, h, 0.04, 0.96, 0.04, 0.96);
                            rendered_gray = Some((gray, w, h));
                            if blank.is_blank {
                                whole_page_blank = true;
                                SplitDecision::DropPage(DropReason::BlankPage {
                                    page_stddev: blank.stddev,
                                })
                            } else {
                                SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold)
                            }
                        }
                        Err(_) => SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold),
                    }
                } else {
                    SplitDecision::KeepSingle(KeepReason::AspectRatioBelowThreshold)
                }
            } else if config.no_visual {
                SplitDecision::SplitSpread(SplitReason::AspectRatioOnly)
            } else {
                match render_page() {
                    Ok((gray, w, h)) => {
                        let base_dec =
                            analyze_grayscale_gutter(&gray, w, h, config.gutter_threshold);
                        let (l_blank, r_blank) = analyze_spread_halves_blankness(&gray, w, h);
                        left_half_blank = l_blank.is_blank;
                        right_half_blank = r_blank.is_blank;

                        let final_dec = match base_dec {
                            SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev }) => {
                                whole_page_blank = true;
                                if config.drop_blank_pages {
                                    SplitDecision::DropPage(DropReason::BlankPage { page_stddev })
                                } else {
                                    SplitDecision::KeepSingle(KeepReason::BlankPage { page_stddev })
                                }
                            }
                            SplitDecision::SplitSpread(reason) => {
                                if config.drop_blank_pages {
                                    match (l_blank.is_blank, r_blank.is_blank) {
                                        (true, true) => {
                                            whole_page_blank = true;
                                            SplitDecision::DropPage(DropReason::BlankPage {
                                                page_stddev: l_blank.stddev.max(r_blank.stddev),
                                            })
                                        }
                                        (false, true) => SplitDecision::KeepLeftOnly(
                                            HalfKeepReason::OtherHalfBlank {
                                                blank_half_stddev: r_blank.stddev,
                                            },
                                        ),
                                        (true, false) => SplitDecision::KeepRightOnly(
                                            HalfKeepReason::OtherHalfBlank {
                                                blank_half_stddev: l_blank.stddev,
                                            },
                                        ),
                                        (false, false) => SplitDecision::SplitSpread(reason),
                                    }
                                } else {
                                    SplitDecision::SplitSpread(reason)
                                }
                            }
                            other => other,
                        };
                        rendered_gray = Some((gray, w, h));
                        final_dec
                    }
                    Err(message) => SplitDecision::KeepSingle(KeepReason::RenderError { message }),
                }
            };

            // Collect writing-direction vote on non-grid, non-blank pages.
            let mut vote = OrientationVote::default();
            if needs_visual_direction && idx < dir_sample_limit {
                let skip_for_dir = whole_page_blank
                    || matches!(
                        auto_decision,
                        SplitDecision::KeepSingle(
                            KeepReason::BlankPage { .. } | KeepReason::AnswerSheetGrid { .. }
                        ) | SplitDecision::DropPage(_)
                    );
                if !skip_for_dir {
                    if rendered_gray.is_none()
                        && let Ok(r) = render_page()
                    {
                        rendered_gray = Some(r);
                    }
                    if let Some((ref gray, w, h)) = rendered_gray {
                        let is_spread = matches!(
                            auto_decision,
                            SplitDecision::SplitSpread(_)
                                | SplitDecision::KeepLeftOnly(_)
                                | SplitDecision::KeepRightOnly(_)
                        );
                        vote = analyze_writing_direction_vote(gray, w, h, is_spread);
                    }
                }
            }

            let decision = match override_val {
                Some(PageOverride::ForceSplit) => {
                    SplitDecision::SplitSpread(SplitReason::ManualOverride)
                }
                Some(PageOverride::ForceKeep) => {
                    SplitDecision::KeepSingle(KeepReason::ManualOverride)
                }
                Some(PageOverride::ForceLeftOnly) => {
                    SplitDecision::KeepLeftOnly(HalfKeepReason::ManualOverride)
                }
                Some(PageOverride::ForceRightOnly) => {
                    SplitDecision::KeepRightOnly(HalfKeepReason::ManualOverride)
                }
                Some(PageOverride::ForceDrop) => {
                    SplitDecision::DropPage(DropReason::ManualOverride)
                }
                None => auto_decision.clone(),
            };

            (
                PageDetection {
                    page_number: m.page_number,
                    aspect_ratio,
                    decision,
                    auto_decision,
                    manual_override: override_val,
                    whole_page_blank,
                    left_half_blank,
                    right_half_blank,
                },
                vote,
            )
        })
        .collect();

    let mut detections = Vec::with_capacity(per_page.len());
    let mut total_v = 0.0;
    let mut total_h = 0.0;
    let mut usable_pages = 0usize;

    for (det, vote) in per_page {
        detections.push(det);
        if vote.usable {
            total_v += vote.vertical_score;
            total_h += vote.horizontal_score;
            usable_pages += 1;
        }
    }

    let (detected_direction, auto_reason) = if let Some((dir, reason)) = metadata_direction {
        (dir, reason)
    } else if usable_pages == 0 {
        (
            DetectedDirection::Unknown,
            "自動判定対象なし（標準: 左開き）".to_string(),
        )
    } else if total_v > total_h * 1.12 {
        (
            DetectedDirection::VerticalRtl,
            format!("縦書き検出（右開き: 右 → 左 / 縦スコア={total_v:.1}, 横スコア={total_h:.1}）"),
        )
    } else if total_h > total_v * 1.12 {
        (
            DetectedDirection::HorizontalLtr,
            format!("横書き検出（左開き: 左 → 右 / 横スコア={total_h:.1}, 縦スコア={total_v:.1}）"),
        )
    } else {
        (
            DetectedDirection::Unknown,
            format!("縦横拮抗のため標準（左開き / 縦={total_v:.1}, 横={total_h:.1}）"),
        )
    };

    let (effective_rtl, direction_reason) = match config.direction_mode {
        DirectionMode::Auto => (detected_direction.is_rtl(), auto_reason),
        DirectionMode::Rtl => (true, "手動指定: 右開き（右 → 左）".to_string()),
        DirectionMode::Ltr => (false, "手動指定: 左開き（左 → 右）".to_string()),
    };

    Ok(DocumentAnalysis {
        detections,
        detected_direction,
        effective_rtl,
        direction_reason,
    })
}

/// Inspect PDF Catalog `/ViewerPreferences /Direction` and embedded font `/Encoding`
/// for explicit vertical (`-V`) or `/R2L` indicators.
fn detect_direction_from_pdf_metadata(doc: &Document) -> Option<(DetectedDirection, String)> {
    if let Ok(catalog) = doc.catalog()
        && let Ok(vp_obj) = catalog.get(b"ViewerPreferences")
    {
        let vp_dict = match vp_obj {
            Object::Dictionary(d) => Some(d),
            Object::Reference(id) => doc.get_dictionary(*id).ok(),
            _ => None,
        };
        if let Some(vp) = vp_dict
            && let Ok(dir_obj) = vp.get(b"Direction")
            && let Ok(name) = dir_obj.as_name()
        {
            if name == b"R2L" {
                return Some((
                    DetectedDirection::VerticalRtl,
                    "PDFメタデータ (/ViewerPreferences /R2L) により右開き判定".to_string(),
                ));
            }
            if name == b"L2R" {
                return Some((
                    DetectedDirection::HorizontalLtr,
                    "PDFメタデータ (/ViewerPreferences /L2R) により左開き判定".to_string(),
                ));
            }
        }
    }

    // Check embedded font encodings for Japanese vertical CMap names (e.g. Identity-V, 90ms-RKSJ-V).
    let mut vertical_fonts = 0usize;
    let mut horizontal_cjk_fonts = 0usize;
    for obj in doc.objects.values() {
        if let Object::Dictionary(dict) = obj
            && let Ok(t) = dict.get(b"Type")
            && t.as_name().ok() == Some(b"Font")
            && let Ok(enc) = dict.get(b"Encoding")
            && let Ok(enc_name) = enc.as_name()
        {
            let name_str = String::from_utf8_lossy(enc_name);
            if name_str.ends_with("-V") {
                vertical_fonts += 1;
            } else if name_str.ends_with("-H") {
                horizontal_cjk_fonts += 1;
            }
        }
    }

    if vertical_fonts > 0 && vertical_fonts >= horizontal_cjk_fonts {
        return Some((
            DetectedDirection::VerticalRtl,
            format!(
                "縦書きフォントエンコーディング検出（縦={vertical_fonts}, 横={horizontal_cjk_fonts}）"
            ),
        ));
    }

    None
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
/// Includes Japanese exam answer-sheet protection:
/// - Rejects blank pages (`page_stddev < 10.0`).
/// - Rejects pages with content crossing the center (`min_col_stddev > gutter_threshold`).
/// - Detects ruled grid / answer-sheet forms (multiple vertical & horizontal grid lines or
///   multiple horizontal rules crossing the center band) and keeps them as single pages.
/// - Requires a contiguous low-variance gutter width (`>= 1.0%` of page width, min 2px) so
///   narrow 1-2px gaps between grid boxes are not mistaken for a book gutter.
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
    let mut cur_run = 0usize;
    let mut max_run = 0usize;

    for x in x_start..x_end {
        let col_stddev = column_stddev(gray, width, x, y_start, y_end);
        if col_stddev < min_col_stddev {
            min_col_stddev = col_stddev;
        }
        if col_stddev <= gutter_threshold {
            cur_run += 1;
            if cur_run > max_run {
                max_run = cur_run;
            }
        } else {
            cur_run = 0;
        }
    }

    // Japanese exam answer-sheet / ruled-grid check (runs before generic content-across-center
    // so answer sheets are clearly classified even when horizontal grid rules cross the center).
    let grid = detect_grid_and_center_rules(gray, width, y_start, y_end);
    let is_exam_grid = (grid.vertical_rules >= 6 && grid.horizontal_rules >= 4)
        || (grid.vertical_rules >= 4 && grid.crossing_lines >= 2)
        || (grid.vertical_rules >= 10 && grid.crossing_lines >= 1);
    if is_exam_grid {
        return SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid {
            vertical_rules: grid.vertical_rules,
            horizontal_rules: grid.horizontal_rules,
            crossing_lines: grid.crossing_lines,
        });
    }

    if min_col_stddev > gutter_threshold {
        return SplitDecision::KeepSingle(KeepReason::ContentAcrossCenter {
            min_col_stddev,
            page_stddev,
        });
    }

    // Require contiguous gutter width >= 1% of page width (clamped to [2, band_width]).
    let required_cols = (((width as f64) * 0.01).floor() as usize)
        .max(2)
        .min(band_width);
    if max_run < required_cols {
        return SplitDecision::KeepSingle(KeepReason::NarrowGapNotGutter {
            contiguous_cols: max_run,
            required_cols,
        });
    }

    SplitDecision::SplitSpread(SplitReason::VisualGutter {
        min_col_stddev,
        page_stddev,
    })
}

#[derive(Debug, Clone, Copy, Default)]
struct GridStats {
    vertical_rules: usize,
    horizontal_rules: usize,
    crossing_lines: usize,
}

/// Detect long vertical/horizontal ruled lines (typical of Japanese genkoyoshi / exam answer sheets)
/// and horizontal lines crossing the center spine region.
fn detect_grid_and_center_rules(
    gray: &[f64],
    width: usize,
    y_start: usize,
    y_end: usize,
) -> GridStats {
    let x_margin_l = ((width as f64) * 0.08).round() as usize;
    let x_margin_r = (((width as f64) * 0.92).round() as usize).min(width);
    let inner_w = x_margin_r.saturating_sub(x_margin_l);
    let inner_h = y_end.saturating_sub(y_start);
    if inner_w < 20 || inner_h < 20 {
        return GridStats::default();
    }

    // Threshold for faint/thin scanned grid lines (slightly below white background).
    const LINE_LUMA_THRESHOLD: f64 = 232.0;

    // 1. Count distinct thin vertical ruled lines (dark along >= 45% of inner height).
    // Guard against thick dark solid blocks by requiring line thickness <= 6px.
    let mut vertical_rules = 0usize;
    let mut in_v_line = false;
    let mut v_run_width = 0usize;
    for x in x_margin_l..x_margin_r {
        let mut dark = 0usize;
        for y in y_start..y_end {
            if gray[y * width + x] < LINE_LUMA_THRESHOLD {
                dark += 1;
            }
        }
        let is_rule_col = (dark as f64) / (inner_h as f64) >= 0.45;
        if is_rule_col {
            if !in_v_line {
                in_v_line = true;
                v_run_width = 1;
            } else {
                v_run_width += 1;
            }
        } else if in_v_line {
            if v_run_width <= 6 {
                vertical_rules += 1;
            }
            in_v_line = false;
            v_run_width = 0;
        }
    }
    if in_v_line && v_run_width <= 6 {
        vertical_rules += 1;
    }

    // 2. Count distinct thin horizontal ruled lines (dark along >= 30% of inner width)
    // and horizontal lines continuously crossing the center 12% region (44%..56%).
    let cx0 = ((width as f64) * 0.44).round() as usize;
    let cx1 = (((width as f64) * 0.56).round() as usize).min(width);
    let center_w = cx1.saturating_sub(cx0).max(1);

    let mut horizontal_rules = 0usize;
    let mut in_h_line = false;
    let mut h_run_height = 0usize;

    let mut crossing_lines = 0usize;
    let mut in_cross_line = false;
    let mut cross_run_height = 0usize;

    for y in y_start..y_end {
        let row_offset = y * width;
        let mut dark_inner = 0usize;
        for x in x_margin_l..x_margin_r {
            if gray[row_offset + x] < LINE_LUMA_THRESHOLD {
                dark_inner += 1;
            }
        }
        let is_h_rule = (dark_inner as f64) / (inner_w as f64) >= 0.30;
        if is_h_rule {
            if !in_h_line {
                in_h_line = true;
                h_run_height = 1;
            } else {
                h_run_height += 1;
            }
        } else if in_h_line {
            if h_run_height <= 6 {
                horizontal_rules += 1;
            }
            in_h_line = false;
            h_run_height = 0;
        }

        let mut dark_center = 0usize;
        for x in cx0..cx1 {
            if gray[row_offset + x] < LINE_LUMA_THRESHOLD {
                dark_center += 1;
            }
        }
        let is_cross = (dark_center as f64) / (center_w as f64) >= 0.70;
        if is_cross {
            if !in_cross_line {
                in_cross_line = true;
                cross_run_height = 1;
            } else {
                cross_run_height += 1;
            }
        } else if in_cross_line {
            if cross_run_height <= 8 {
                crossing_lines += 1;
            }
            in_cross_line = false;
            cross_run_height = 0;
        }
    }
    if in_h_line && h_run_height <= 6 {
        horizontal_rules += 1;
    }
    if in_cross_line && cross_run_height <= 8 {
        crossing_lines += 1;
    }

    GridStats {
        vertical_rules,
        horizontal_rules,
        crossing_lines,
    }
}

/// Blankness statistics for a rectangular region of a grayscale page image.
#[derive(Debug, Clone, Copy)]
pub struct RegionBlankness {
    pub stddev: f64,
    pub dark_ratio: f64,
    pub is_blank: bool,
}

/// Evaluate whether a normalized sub-region (`x0..x1`, `y0..y1` in `[0.0, 1.0]`) is nearly blank.
///
/// Margins exclude edge scan borders and center staple marks / gutter shadows.
pub fn analyze_region_blankness(
    gray: &[f64],
    width: usize,
    height: usize,
    x0_frac: f64,
    x1_frac: f64,
    y0_frac: f64,
    y1_frac: f64,
) -> RegionBlankness {
    if width == 0 || height == 0 || gray.len() < width * height {
        return RegionBlankness {
            stddev: 0.0,
            dark_ratio: 0.0,
            is_blank: false,
        };
    }

    let x0 = ((width as f64) * x0_frac).round() as usize;
    let x1 = (((width as f64) * x1_frac).round() as usize).min(width);
    let y0 = ((height as f64) * y0_frac).round() as usize;
    let y1 = (((height as f64) * y1_frac).round() as usize).min(height);

    if x1 <= x0 || y1 <= y0 {
        return RegionBlankness {
            stddev: 0.0,
            dark_ratio: 0.0,
            is_blank: false,
        };
    }

    let mut sum = 0.0;
    let mut dark = 0usize;
    let count = (x1 - x0) * (y1 - y0);

    for y in y0..y1 {
        let row = y * width;
        for x in x0..x1 {
            let v = gray[row + x];
            sum += v;
            if v < 210.0 {
                dark += 1;
            }
        }
    }

    let n = count as f64;
    let mean = sum / n;
    let mut sq = 0.0;
    for y in y0..y1 {
        let row = y * width;
        for x in x0..x1 {
            let diff = gray[row + x] - mean;
            sq += diff * diff;
        }
    }

    let stddev = (sq / n).sqrt();
    let dark_ratio = (dark as f64) / n;
    let is_blank = stddev < BLANK_PAGE_STDDEV_THRESHOLD || dark_ratio < 0.002;

    RegionBlankness {
        stddev,
        dark_ratio,
        is_blank,
    }
}

/// Evaluate left and right halves of a spread for near-blankness (ignoring outer 4% border
/// and inner 4% center gutter/staple margin on each side).
pub fn analyze_spread_halves_blankness(
    gray: &[f64],
    width: usize,
    height: usize,
) -> (RegionBlankness, RegionBlankness) {
    let left = analyze_region_blankness(gray, width, height, 0.04, 0.46, 0.04, 0.96);
    let right = analyze_region_blankness(gray, width, height, 0.54, 0.96, 0.04, 0.96);
    (left, right)
}

/// Analyze text-line projection anisotropy on a rendered grayscale page to vote for
/// vertical writing (RTL) vs horizontal writing (LTR).
pub fn analyze_writing_direction_vote(
    gray: &[f64],
    width: usize,
    height: usize,
    is_spread: bool,
) -> OrientationVote {
    if width < 40 || height < 40 || gray.len() < width * height {
        return OrientationVote::default();
    }

    let y0 = ((height as f64) * 0.12).round() as usize;
    let y1 = (((height as f64) * 0.88).round() as usize).min(height);
    if y1 <= y0 + 10 {
        return OrientationVote::default();
    }

    // For spread pages, analyze left and right halves separately to avoid the center gutter.
    let regions: Vec<(usize, usize)> = if is_spread {
        let lx0 = ((width as f64) * 0.06).round() as usize;
        let lx1 = ((width as f64) * 0.45).round() as usize;
        let rx0 = ((width as f64) * 0.55).round() as usize;
        let rx1 = ((width as f64) * 0.94).round() as usize;
        vec![(lx0, lx1), (rx0, rx1)]
    } else {
        let x0 = ((width as f64) * 0.08).round() as usize;
        let x1 = ((width as f64) * 0.92).round() as usize;
        vec![(x0, x1)]
    };

    const INK_THRESHOLD: f64 = 205.0;
    let mut v_total = 0.0;
    let mut h_total = 0.0;
    let mut any_usable = false;

    for (x0, x1) in regions {
        if x1 <= x0 + 10 {
            continue;
        }
        let rw = x1 - x0;
        let rh = y1 - y0;

        let mut col_ink = vec![0.0f64; rw];
        let mut row_ink = vec![0.0f64; rh];
        let mut ink_count = 0usize;

        for (ry, y) in (y0..y1).enumerate() {
            let row_off = y * width;
            for (rx, x) in (x0..x1).enumerate() {
                if gray[row_off + x] < INK_THRESHOLD {
                    col_ink[rx] += 1.0;
                    row_ink[ry] += 1.0;
                    ink_count += 1;
                }
            }
        }

        let ink_ratio = (ink_count as f64) / ((rw * rh) as f64);
        if ink_ratio < 0.008 {
            continue;
        }

        for v in &mut col_ink {
            *v /= rh as f64;
        }
        for v in &mut row_ink {
            *v /= rw as f64;
        }

        let v_std = slice_stddev(&col_ink);
        let h_std = slice_stddev(&row_ink);
        let v_trans = count_line_transitions(&col_ink);
        let h_trans = count_line_transitions(&row_ink);
        let v_gap = whitespace_gap_ratio(&col_ink);
        let h_gap = whitespace_gap_ratio(&row_ink);

        // Text lines create strong periodic alternating bands of ink and clean whitespace gaps.
        v_total += v_std * (0.15 + v_gap) * (1.0 + 0.15 * (v_trans as f64));
        h_total += h_std * (0.15 + h_gap) * (1.0 + 0.15 * (h_trans as f64));
        any_usable = true;
    }

    OrientationVote {
        vertical_score: v_total,
        horizontal_score: h_total,
        usable: any_usable,
    }
}

/// Fraction of projection bins that are nearly pure whitespace (inter-line gaps).
fn whitespace_gap_ratio(profile: &[f64]) -> f64 {
    if profile.is_empty() {
        return 0.0;
    }
    let gaps = profile.iter().filter(|&&v| v <= 0.015).count();
    (gaps as f64) / (profile.len() as f64)
}

/// Count transitions between ink-bearing bands and whitespace gaps along a 1D ink projection.
fn count_line_transitions(profile: &[f64]) -> usize {
    let mut in_band = false;
    let mut transitions = 0usize;
    for &v in profile {
        if !in_band && v >= 0.05 {
            in_band = true;
            transitions += 1;
        } else if in_band && v <= 0.015 {
            in_band = false;
        }
    }
    transitions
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
        let mut gray = vec![250.0; w * h];
        // Uniform dark shadow spanning top-to-bottom along the center gutter (8px = 4%)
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

    #[test]
    fn japanese_exam_answer_sheet_grid_is_kept() {
        // Simulate a B4 landscape Japanese exam answer sheet (genkoyoshi grid)
        // with a clean white vertical gap between two columns right at x=center.
        let w = 400;
        let h = 280;
        let mut gray = vec![252.0; w * h];

        // 16 thin vertical ruled lines across the sheet (leaving center x=196..204 white)
        for col_idx in 0..18 {
            let x = 35 + col_idx * 19;
            if (194..=206).contains(&x) {
                continue;
            }
            for y in 30..250 {
                gray[y * w + x] = 120.0;
            }
        }
        // 10 thin horizontal ruled lines spanning the sheet (including across center)
        for row_idx in 0..10 {
            let y = 30 + row_idx * 24;
            for x in 35..365 {
                gray[y * w + x] = 120.0;
            }
        }

        let decision = analyze_grayscale_gutter(&gray, w, h, 18.0);
        assert!(
            matches!(
                decision,
                SplitDecision::KeepSingle(KeepReason::AnswerSheetGrid { .. })
            ),
            "Expected AnswerSheetGrid, got {decision:?}"
        );
    }

    #[test]
    fn vertical_and_horizontal_text_direction_votes_work() {
        let w = 400;
        let h = 280;

        // Vertical text: alternating vertical ink columns (staggered glyphs per column) and white gaps
        let mut v_gray = vec![255.0; w * h];
        for col in 0..14 {
            let x0 = 30 + col * 24;
            let phase = (col * 3) % 7;
            for x in x0..(x0 + 8) {
                for y in 40..240 {
                    if ((y + phase) / 7) % 2 == 0 {
                        v_gray[y * w + x] = 30.0;
                    }
                }
            }
        }
        let v_vote = analyze_writing_direction_vote(&v_gray, w, h, false);
        assert!(v_vote.usable);
        assert!(
            v_vote.vertical_score > v_vote.horizontal_score * 1.5,
            "v={} h={}",
            v_vote.vertical_score,
            v_vote.horizontal_score
        );

        // Horizontal text: alternating horizontal ink rows (staggered glyphs per row) and white gaps
        let mut h_gray = vec![255.0; w * h];
        for row in 0..10 {
            let y0 = 35 + row * 21;
            let phase = (row * 3) % 7;
            for y in y0..(y0 + 7) {
                for x in 40..360 {
                    if ((x + phase) / 7) % 2 == 0 {
                        h_gray[y * w + x] = 30.0;
                    }
                }
            }
        }
        let h_vote = analyze_writing_direction_vote(&h_gray, w, h, false);
        assert!(h_vote.usable);
        assert!(
            h_vote.horizontal_score > v_vote.horizontal_score
                && h_vote.horizontal_score > h_vote.vertical_score * 1.5,
            "v={} h={}",
            h_vote.vertical_score,
            h_vote.horizontal_score
        );
    }
}
