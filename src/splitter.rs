//! Lossless `CropBox`-based PDF spread splitting via `lopdf`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lopdf::{Document, Object, ObjectId};
use sha2::{Digest, Sha256};

use crate::fingerprint::{digest_bool, digest_f64, digest_str};

use crate::clean::CleanOptions;
use crate::detector::{
    DetectedDirection, DetectorConfig, DirectionMode, DocumentAnalysis, PageDetection, PageMetrics,
    PageOverride, SplitAxisMode, SplitDecision, VerticalOrder, analyze_document_with_cancel,
};
use crate::geometry::{PdfRect, Rotation, SplitAxis};
pub use crate::metadata::pdfukei_producer_tag;
use crate::metadata::{preserve_file_metadata, stamp_pdfukei_producer};
use crate::pdf_obj::{as_i64, deref_object, parse_pdf_rect};
use crate::{PdfukeiError, Result};

/// Options controlling PDF spread detection and splitting.
#[derive(Debug, Clone)]
pub struct SplitOptions {
    /// Shorthand to force right-to-left order (`true` overrides `direction_mode` to `Rtl`).
    pub rtl: bool,
    /// Page reading/splitting order (`Auto`, `Ltr`, or `Rtl`).
    pub direction_mode: DirectionMode,
    pub ratio: f64,
    pub overlap: f64,
    pub no_visual: bool,
    /// Disable automatic spread splitting (`--no-split`), keeping pages single unless overridden.
    pub no_split: bool,
    pub gutter_threshold: f64,
    /// Automatically drop nearly-blank pages and nearly-blank halves of spreads.
    pub drop_blank_pages: bool,
    /// Physically remove dropped pages and unreferenced objects from the output PDF.
    pub prune_dropped_pages: bool,
    /// Remove the hidden side's image data on pages kept as left-only/right-only.
    pub redact_hidden: bool,
    /// Per-page manual Split/Keep/LeftOnly/RightOnly/Drop overrides (1-based page number).
    pub page_overrides: BTreeMap<usize, PageOverride>,
    /// Axis automatic detection may split along (`--split-axis`).
    pub split_axis: SplitAxisMode,
    /// Output order of top/bottom split pages (`--vertical-order`).
    pub vertical_order: VerticalOrder,
    /// Scan-cleanup pipeline options (orientation, adaptive gutter, Layer 1/2).
    pub clean: CleanOptions,
}

impl Default for SplitOptions {
    fn default() -> Self {
        Self {
            rtl: false,
            direction_mode: DirectionMode::Auto,
            ratio: 1.2,
            overlap: 0.0,
            no_visual: false,
            no_split: false,
            gutter_threshold: 18.0,
            drop_blank_pages: false,
            prune_dropped_pages: false,
            redact_hidden: false,
            page_overrides: BTreeMap::new(),
            split_axis: SplitAxisMode::Auto,
            vertical_order: VerticalOrder::TopToBottom,
            clean: CleanOptions::default(),
        }
    }
}

fn direction_mode_fingerprint_code(mode: DirectionMode) -> &'static str {
    match mode {
        DirectionMode::Auto => "auto",
        DirectionMode::Ltr => "ltr",
        DirectionMode::Rtl => "rtl",
    }
}

impl SplitOptions {
    /// Feed the canonical fingerprint representation of these options.
    /// Exhaustive destructuring makes a newly added option a compile error
    /// until it participates in speculative cache fingerprints.
    pub(crate) fn fingerprint(&self, h: &mut Sha256) {
        let SplitOptions {
            rtl,
            direction_mode,
            ratio,
            overlap,
            no_visual,
            no_split,
            gutter_threshold,
            drop_blank_pages,
            prune_dropped_pages,
            redact_hidden,
            page_overrides,
            split_axis,
            vertical_order,
            clean,
        } = self;
        digest_str(h, "split-v1");
        digest_str(h, split_axis.as_code());
        digest_str(h, vertical_order.as_code());
        digest_bool(h, *rtl);
        digest_str(h, direction_mode_fingerprint_code(*direction_mode));
        digest_f64(h, *ratio);
        digest_f64(h, *overlap);
        digest_bool(h, *no_visual);
        digest_bool(h, *no_split);
        digest_f64(h, *gutter_threshold);
        digest_bool(h, *drop_blank_pages);
        digest_bool(h, *prune_dropped_pages);
        digest_bool(h, *redact_hidden);
        for (&page, ov) in page_overrides {
            h.update((page as u64).to_le_bytes());
            digest_str(h, ov.as_code());
        }
        digest_str(h, "clean-v1");
        clean.fingerprint(h);
    }

    /// Resolve the requested direction mode (`rtl: true` takes precedence for backward compatibility).
    pub fn resolved_direction_mode(&self) -> DirectionMode {
        if self.rtl {
            DirectionMode::Rtl
        } else {
            self.direction_mode
        }
    }

    /// Validate all numeric bounds and 1-based page override keys.
    ///
    /// ```
    /// use pdfukei::splitter::SplitOptions;
    ///
    /// let mut opts = SplitOptions::default();
    /// assert!(opts.validate().is_ok());
    ///
    /// opts.overlap = 0.5;
    /// assert!(opts.validate().is_err());
    /// ```
    pub fn validate(&self) -> Result<()> {
        if !self.ratio.is_finite() || self.ratio <= 0.0 {
            return Err(PdfukeiError::InvalidRatio(self.ratio));
        }
        if !self.overlap.is_finite() || !(0.0..0.5).contains(&self.overlap) {
            return Err(PdfukeiError::InvalidOverlap(self.overlap));
        }
        if !self.gutter_threshold.is_finite() || self.gutter_threshold < 0.0 {
            return Err(PdfukeiError::InvalidGutterThreshold(self.gutter_threshold));
        }
        if self.page_overrides.contains_key(&0) {
            return Err(PdfukeiError::ZeroPageNumber {
                flag: "page_overrides",
            });
        }
        self.clean.validate()?;
        Ok(())
    }

    /// Convert into [`DetectorConfig`] for document analysis.
    pub fn to_detector_config(&self) -> DetectorConfig {
        DetectorConfig {
            ratio: self.ratio,
            no_visual: self.no_visual,
            no_split: self.no_split,
            gutter_threshold: self.gutter_threshold,
            adaptive_gutter: self.clean.adaptive_gutter,
            direction_mode: self.resolved_direction_mode(),
            drop_blank_pages: self.drop_blank_pages,
            page_overrides: self.page_overrides.clone(),
            split_axis: self.split_axis,
        }
    }
}

/// Geometry and provenance metadata for a single 1-based post-split output page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutputPageLayout {
    /// 1-based page index in the post-split output PDF.
    pub output_page_number: usize,
    /// 1-based page index in the original input PDF.
    pub source_input_page: usize,
    /// Effective visible box (`CropBox` or `MediaBox`) in PDF user space (pt).
    pub crop_box: PdfRect,
    /// Normalized `/Rotate` of this output page (`0`, `90`, `180`, `270`).
    pub rotation: Rotation,
}

/// Summary report produced after splitting a PDF.
#[derive(Debug, Clone)]
pub struct SplitReport {
    pub input_pages: usize,
    pub output_pages: usize,
    pub split_count: usize,
    pub dropped_count: usize,
    pub detected_direction: DetectedDirection,
    pub effective_rtl: bool,
    pub direction_reason: String,
    pub detections: Vec<PageDetection>,
    pub output_layout: Vec<OutputPageLayout>,
    pub clean: Option<crate::clean::CleanReport>,
}

/// Resolved inheritable attributes for a single PDF page.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedPageInfo {
    pub(crate) page_number: usize,
    pub(crate) page_id: ObjectId,
    /// Effective visible box (`CropBox` if present, otherwise `MediaBox`).
    pub(crate) effective_box: PdfRect,
    /// Normalized `/Rotate` value.
    pub(crate) rotation: Rotation,
    /// Inherited `/MediaBox` object (copied onto the page if it was inherited from an ancestor).
    pub(crate) inherited_media_box: Option<Object>,
    /// Inherited `/Resources` object (copied onto the page if it was inherited from an ancestor).
    pub(crate) inherited_resources: Option<Object>,
    /// Inherited `/Rotate` object (copied onto the page if it was inherited from an ancestor).
    pub(crate) inherited_rotate: Option<Object>,
}

/// Shared load → page-resolution → metrics → analysis pipeline.
///
/// Single source of truth for the front half of [`split_pdf_bytes`] and
/// `preview::inspect_pdf_bytes`, so dry-run decisions always match real splits
/// and both paths fail with the same error classification and message.
pub(crate) struct LoadedAnalysis {
    pub(crate) doc: Document,
    pub(crate) pages_root_id: ObjectId,
    pub(crate) page_infos: Vec<ResolvedPageInfo>,
    pub(crate) metrics: Vec<PageMetrics>,
    pub(crate) analysis: DocumentAnalysis,
}

/// Load `raw_bytes`, resolve inheritable page attributes with the full
/// `resolve_page_info` implementation, build [`PageMetrics`], and run
/// [`analyze_document`].
pub(crate) fn load_and_analyze(
    raw_bytes: Vec<u8>,
    options: &SplitOptions,
    cancel: Option<&AtomicBool>,
) -> Result<LoadedAnalysis> {
    check_split_cancel(cancel)?;
    options.validate()?;

    let pdf_bytes = Arc::new(raw_bytes);
    let mut doc = Document::load_mem(&pdf_bytes).map_err(PdfukeiError::PdfParse)?;

    let pages_root_id = find_pages_root_id(&doc)?;
    let page_map = doc.get_pages();
    if page_map.is_empty() {
        return Err(PdfukeiError::EmptyPdf);
    }

    let mut page_infos = Vec::with_capacity(page_map.len());
    let mut metrics = Vec::with_capacity(page_map.len());

    for (page_num, page_id) in page_map {
        check_split_cancel(cancel)?;
        let info = resolve_page_info(&doc, page_num as usize, page_id)?;
        let (display_width, display_height) = info.effective_box.display_size(info.rotation);
        if !display_width.is_finite()
            || !display_height.is_finite()
            || display_width <= 0.0
            || display_height <= 0.0
        {
            return Err(PdfukeiError::PdfStructure(format!(
                "Page {} has invalid display dimensions ({} x {})",
                info.page_number, display_width, display_height
            )));
        }
        metrics.push(PageMetrics {
            page_number: info.page_number,
            display_width,
            display_height,
        });
        page_infos.push(info);
    }

    check_split_cancel(cancel)?;
    let orientation_modified = crate::clean::orientation::apply_input_orientation(
        &mut doc,
        &pdf_bytes,
        &mut page_infos,
        &mut metrics,
        &options.clean,
        options.no_visual,
        cancel,
    )?;
    check_split_cancel(cancel)?;

    let analysis_pdf_bytes = if orientation_modified {
        let mut updated = Vec::new();
        doc.save_to(&mut updated)
            .map_err(|source| PdfukeiError::Io {
                path: PathBuf::from("<in-memory-orientation>"),
                source,
            })?;
        Arc::new(updated)
    } else {
        pdf_bytes
    };

    let detector_config = options.to_detector_config();
    let analysis =
        analyze_document_with_cancel(&doc, analysis_pdf_bytes, &metrics, &detector_config, cancel)?;
    check_split_cancel(cancel)?;

    Ok(LoadedAnalysis {
        doc,
        pages_root_id,
        page_infos,
        metrics,
        analysis,
    })
}

/// Save an already-split [`Document`] to `output` and preserve extended file metadata from `input`.
///
/// The document is written to a temporary file in the same directory first
/// and then atomically renamed, so an interrupted run or a mid-write I/O
/// error never leaves a truncated `output` behind (and never touches `input`).
pub fn save_split_document(input: &Path, output: &Path, doc: &mut Document) -> Result<()> {
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|source| PdfukeiError::PdfSave {
            path: output.to_path_buf(),
            source,
        })?;
    }
    crate::safe_fs::write_atomic_with(
        output,
        || tmp_sibling_path(output),
        |file| doc.save_to(file),
    )
    .map_err(|source| PdfukeiError::PdfSave {
        path: output.to_path_buf(),
        source,
    })?;
    preserve_file_metadata(input, output);
    Ok(())
}

/// Temporary sibling of `output` used by [`save_split_document`].
/// Lives in the same directory so the final rename is atomic, and is hidden
/// (dot-prefixed) with a unique suffix so concurrent runs never collide.
fn tmp_sibling_path(output: &Path) -> PathBuf {
    crate::safe_fs::unique_temp_path(output, "tmp-pdfukei")
}

/// Read `input` PDF, detect spreads, split them losslessly by rewriting `CropBox`,
/// stamp `pdfukei` version into PDF `/Info` `/Producer`, write to `output`,
/// and preserve macOS extended metadata (`kMDItemWhereFroms` etc.).
pub fn split_pdf_file(input: &Path, output: &Path, options: &SplitOptions) -> Result<SplitReport> {
    options.validate()?;
    let raw_bytes = std::fs::read(input).map_err(|source| PdfukeiError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    let (mut doc, report) = split_pdf_bytes(raw_bytes, options)?;
    save_split_document(input, output, &mut doc)?;
    Ok(report)
}

/// In-memory PDF splitting entry point (convenient for tests and library callers).
pub fn split_pdf_bytes(
    raw_bytes: Vec<u8>,
    options: &SplitOptions,
) -> Result<(Document, SplitReport)> {
    split_pdf_bytes_with_cancel(raw_bytes, options, None)
}

fn check_split_cancel(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(PdfukeiError::CleanCancelled);
    }
    Ok(())
}

/// One planned output page produced from an input page decision.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlannedOutputPage {
    pub(crate) source_index: usize,
    pub(crate) output_page_number: usize,
    pub(crate) crop_box: PdfRect,
    pub(crate) rotation: Rotation,
    /// `Some(0)` for the first half of a split spread, `Some(1)` for the second.
    pub(crate) split_part: Option<u8>,
    /// Step-2 redaction target when `--redact-hidden` applies to this output page.
    pub(crate) redaction: Option<crate::redact::RedactPageTarget>,
}

/// Pure output-page planner shared by splitting and preview text-layer summaries.
///
/// It owns all `SplitDecision` -> output page/CropBox/RTL order/redaction target
/// decisions so the two callers cannot drift.
pub(crate) fn plan_output_pages(
    doc: &Document,
    page_infos: &[ResolvedPageInfo],
    detections: &[PageDetection],
    options: &SplitOptions,
    effective_rtl: bool,
) -> Result<Vec<PlannedOutputPage>> {
    let mut planned = Vec::with_capacity(page_infos.len() * 2);
    for (source_index, (info, detection)) in page_infos.iter().zip(detections.iter()).enumerate() {
        let split_frac = detection.split_frac.unwrap_or(0.5);
        match detection.decision {
            SplitDecision::DropPage(_) => {}
            SplitDecision::SplitSpread(_) | SplitDecision::SplitVerticalSpread(_) => {
                let ordered = if detection.decision.axis() == SplitAxis::TopBottom {
                    let (top_box, bottom_box) = info.effective_box.split_visual_top_bottom_at(
                        info.rotation,
                        split_frac,
                        options.overlap,
                    );
                    match options.vertical_order {
                        VerticalOrder::TopToBottom => [top_box, bottom_box],
                        VerticalOrder::BottomToTop => [bottom_box, top_box],
                    }
                } else {
                    let (left_box, right_box) = info.effective_box.split_visual_left_right_at(
                        info.rotation,
                        split_frac,
                        options.overlap,
                    );
                    if effective_rtl {
                        [right_box, left_box]
                    } else {
                        [left_box, right_box]
                    }
                };
                for (part, crop_box) in ordered.into_iter().enumerate() {
                    planned.push(PlannedOutputPage {
                        source_index,
                        output_page_number: planned.len() + 1,
                        crop_box,
                        rotation: info.rotation,
                        split_part: Some(part as u8),
                        redaction: None,
                    });
                }
            }
            SplitDecision::KeepLeftOnly(_)
            | SplitDecision::KeepRightOnly(_)
            | SplitDecision::KeepTopOnly(_)
            | SplitDecision::KeepBottomOnly(_) => {
                let out_num = planned.len() + 1;
                let (first_box, second_box) = if detection.decision.axis() == SplitAxis::TopBottom {
                    info.effective_box.split_visual_top_bottom_at(
                        info.rotation,
                        split_frac,
                        options.overlap,
                    )
                } else {
                    info.effective_box.split_visual_left_right_at(
                        info.rotation,
                        split_frac,
                        options.overlap,
                    )
                };
                let crop_box = if matches!(
                    detection.decision,
                    SplitDecision::KeepLeftOnly(_) | SplitDecision::KeepTopOnly(_)
                ) {
                    first_box
                } else {
                    second_box
                };
                let redaction = if options.redact_hidden {
                    let decision = if options.clean.is_layer2_enabled() {
                        crate::clean::plan::decide_page_for_doc(
                            doc,
                            info.page_id,
                            &options.clean,
                            out_num,
                        )?
                    } else {
                        crate::clean::plan::decide_page(
                            &options.clean,
                            out_num,
                            crate::clean::plan::PageFacts::default(),
                        )
                    };
                    if decision.layer2_replaces_page {
                        None
                    } else {
                        Some(crate::redact::RedactPageTarget {
                            page_id: info.page_id,
                            page_number: info.page_number,
                            original_box: info.effective_box,
                            kept_box: crop_box,
                        })
                    }
                } else {
                    None
                };
                planned.push(PlannedOutputPage {
                    source_index,
                    output_page_number: out_num,
                    crop_box,
                    rotation: info.rotation,
                    split_part: None,
                    redaction,
                });
            }
            SplitDecision::KeepSingle(_) => {
                planned.push(PlannedOutputPage {
                    source_index,
                    output_page_number: planned.len() + 1,
                    crop_box: info.effective_box,
                    rotation: info.rotation,
                    split_part: None,
                    redaction: None,
                });
            }
        }
    }
    Ok(planned)
}

/// In-memory PDF splitting with cooperative cancellation checked at page
/// boundaries (and forwarded to Layer 1/2 cleanup loops).
pub fn split_pdf_bytes_with_cancel(
    raw_bytes: Vec<u8>,
    options: &SplitOptions,
    cancel: Option<&AtomicBool>,
) -> Result<(Document, SplitReport)> {
    split_pdf_bytes_with_cancel_and_super_res(raw_bytes, options, cancel, None, None)
}

/// [`split_pdf_bytes_with_cancel`] accepting a pre-resolved super-resolution backend and page progress callback.
pub fn split_pdf_bytes_with_cancel_and_super_res(
    raw_bytes: Vec<u8>,
    options: &SplitOptions,
    cancel: Option<&AtomicBool>,
    super_res_backend: Option<&dyn crate::clean::super_res::SuperResBackend>,
    super_res_progress: Option<&dyn Fn(usize, usize)>,
) -> Result<(Document, SplitReport)> {
    check_split_cancel(cancel)?;
    let LoadedAnalysis {
        mut doc,
        pages_root_id,
        page_infos,
        analysis,
        ..
    } = load_and_analyze(raw_bytes, options, cancel)?;
    check_split_cancel(cancel)?;
    let effective_rtl = analysis.effective_rtl;

    let mut new_kids: Vec<Object> = Vec::with_capacity(page_infos.len() * 2);
    let mut output_layout: Vec<OutputPageLayout> = Vec::with_capacity(page_infos.len() * 2);
    let mut split_count = 0usize;
    let mut dropped_count = 0usize;
    let mut dropped_page_ids: Vec<ObjectId> = Vec::new();
    let mut redact_targets: Vec<crate::redact::RedactPageTarget> = Vec::new();
    let planned = plan_output_pages(
        &doc,
        &page_infos,
        &analysis.detections,
        options,
        effective_rtl,
    )?;
    let mut plan_cursor = 0usize;

    for (source_index, (info, detection)) in page_infos
        .iter()
        .zip(analysis.detections.iter())
        .enumerate()
    {
        check_split_cancel(cancel)?;
        if matches!(detection.decision, SplitDecision::DropPage(_)) {
            dropped_count += 1;
            dropped_page_ids.push(info.page_id);
            continue;
        }

        // Materialize any inherited attributes onto the page dictionary before flattening `/Pages`.
        let mut base_dict = doc
            .get_dictionary(info.page_id)
            .map_err(|_| {
                PdfukeiError::PdfStructure(format!(
                    "Missing page dictionary for page {}",
                    info.page_number
                ))
            })?
            .clone();

        if !base_dict.has(b"MediaBox")
            && let Some(mb) = &info.inherited_media_box
        {
            base_dict.set("MediaBox", mb.clone());
        }
        if !base_dict.has(b"Resources")
            && let Some(res) = &info.inherited_resources
        {
            base_dict.set("Resources", res.clone());
        }
        if !base_dict.has(b"Rotate")
            && let Some(rot) = &info.inherited_rotate
        {
            base_dict.set("Rotate", rot.clone());
        }
        base_dict.set("Parent", Object::Reference(pages_root_id));

        match detection.decision {
            SplitDecision::SplitSpread(_) | SplitDecision::SplitVerticalSpread(_) => {
                split_count += 1
            }
            SplitDecision::KeepLeftOnly(_)
            | SplitDecision::KeepRightOnly(_)
            | SplitDecision::KeepTopOnly(_)
            | SplitDecision::KeepBottomOnly(_) => {
                dropped_count += 1;
            }
            SplitDecision::KeepSingle(_) => {}
            SplitDecision::DropPage(_) => unreachable!("dropped pages are handled above"),
        }

        let start = plan_cursor;
        while plan_cursor < planned.len() && planned[plan_cursor].source_index == source_index {
            plan_cursor += 1;
        }
        let entries = &planned[start..plan_cursor];
        debug_assert!(!entries.is_empty());
        for entry in entries {
            let page_id = if entry.split_part == Some(1) {
                doc.add_object(Object::Dictionary(base_dict.clone()))
            } else {
                info.page_id
            };
            let mut page_dict = base_dict.clone();
            if !matches!(detection.decision, SplitDecision::KeepSingle(_)) {
                page_dict.set("CropBox", rect_to_pdf_array(entry.crop_box));
            }
            doc.objects.insert(page_id, Object::Dictionary(page_dict));
            new_kids.push(Object::Reference(page_id));
            output_layout.push(OutputPageLayout {
                output_page_number: entry.output_page_number,
                source_input_page: info.page_number,
                crop_box: entry.crop_box,
                rotation: entry.rotation,
            });
            if let Some(target) = entry.redaction {
                redact_targets.push(target);
            }
        }
    }

    if new_kids.is_empty() {
        return Err(PdfukeiError::AllPagesDropped);
    }

    let output_pages = new_kids.len();
    {
        let pages_dict = doc.get_dictionary_mut(pages_root_id).map_err(|_| {
            PdfukeiError::PdfStructure("Failed to get root /Pages dictionary".to_string())
        })?;
        pages_dict.set("Kids", Object::Array(new_kids));
        pages_dict.set("Count", Object::Integer(output_pages as i64));
    }

    if !redact_targets.is_empty() {
        check_split_cancel(cancel)?;
        crate::redact::redact_pages_with_cancel(&mut doc, &redact_targets, cancel)?;
    }

    check_split_cancel(cancel)?;
    let single_kept_flags = single_kept_flags_for_layout(&output_layout, &analysis.detections);
    let all_indices: Vec<usize> = (0..output_layout.len()).collect();
    let resolved_dewarp = crate::clean::dewarp::resolve_dewarp_for_pages(
        &mut doc,
        &output_layout,
        &all_indices,
        &options.clean,
        cancel,
    )?;
    check_split_cancel(cancel)?;
    let layer1 = if options.clean.is_layer1_enabled() {
        Some(crate::clean::compose::apply_layer1_clean(
            &mut doc,
            &mut output_layout,
            &options.clean,
            &single_kept_flags,
            &resolved_dewarp,
            cancel,
        )?)
    } else {
        None
    };
    check_split_cancel(cancel)?;
    let layer2 = if options.clean.is_layer2_enabled() {
        Some(crate::clean::enhance::apply_layer2_whiten_with_super_res(
            &mut doc,
            &mut output_layout,
            &options.clean,
            &single_kept_flags,
            &resolved_dewarp,
            cancel,
            super_res_backend,
            super_res_progress,
        )?)
    } else {
        None
    };
    let clean = if layer1.is_some() || layer2.is_some() {
        crate::clean::merge_clean_reports(layer1, layer2, &output_layout)
    } else if options.clean.is_any_enabled() {
        Some(crate::clean::build_pass_through_clean_report(
            &output_layout,
        ))
    } else {
        None
    };

    stamp_pdfukei_producer(&mut doc);

    if options.prune_dropped_pages && !dropped_page_ids.is_empty() {
        // Remove references (e.g. outlines) to dropped pages, then prune every
        // object that is no longer reachable from the trailer. Resources shared
        // with kept pages stay because they remain reachable.
        for page_id in &dropped_page_ids {
            let _ = doc.delete_object(*page_id);
        }
        doc.prune_objects();
    }

    let report = SplitReport {
        input_pages: page_infos.len(),
        output_pages,
        split_count,
        dropped_count,
        detected_direction: analysis.detected_direction,
        effective_rtl,
        direction_reason: analysis.direction_reason,
        detections: analysis.detections,
        output_layout,
        clean,
    };

    Ok((doc, report))
}

/// Mark output pages that came from input pages kept as single pages
/// (`SplitDecision::KeepSingle`), as opposed to split-derived or half-kept pages.
pub(crate) fn single_kept_flags_for_layout(
    output_layout: &[OutputPageLayout],
    detections: &[PageDetection],
) -> Vec<bool> {
    output_layout
        .iter()
        .map(|layout| {
            detections.iter().any(|det| {
                det.page_number == layout.source_input_page
                    && matches!(det.decision, SplitDecision::KeepSingle(_))
            })
        })
        .collect()
}

/// Read the effective `CropBox` (or fallback `MediaBox`) of a page from a `lopdf::Document`.
pub fn read_page_effective_box(doc: &Document, page_id: ObjectId) -> Result<PdfRect> {
    if let Some(obj) = get_inheritable_attr(doc, page_id, b"CropBox") {
        return parse_pdf_rect(doc, obj);
    }
    if let Some(obj) = get_inheritable_attr(doc, page_id, b"MediaBox") {
        return parse_pdf_rect(doc, obj);
    }
    Err(PdfukeiError::PdfStructure(format!(
        "Page {page_id:?} has neither CropBox nor MediaBox"
    )))
}

/// Read the normalized `/Rotate` of a page from a `lopdf::Document`.
pub fn read_page_rotation(doc: &Document, page_id: ObjectId) -> Result<Rotation> {
    if let Some(obj) = get_inheritable_attr(doc, page_id, b"Rotate") {
        let resolved = deref_object(doc, obj)?;
        let deg = as_i64(resolved).ok_or_else(|| {
            PdfukeiError::PdfStructure(format!(
                "Invalid /Rotate value on page {page_id:?}: {resolved:?}"
            ))
        })?;
        return Ok(Rotation::from_degrees(deg));
    }
    Ok(Rotation::Deg0)
}

fn resolve_page_info(
    doc: &Document,
    page_number: usize,
    page_id: ObjectId,
) -> Result<ResolvedPageInfo> {
    let effective_box = read_page_effective_box(doc, page_id).map_err(|e| {
        PdfukeiError::PdfStructure(format!(
            "Failed to read page box on page {page_number}: {e}"
        ))
    })?;
    let rotation = read_page_rotation(doc, page_id).map_err(|e| {
        PdfukeiError::PdfStructure(format!("Failed to read /Rotate on page {page_number}: {e}"))
    })?;

    let page_dict = doc.get_dictionary(page_id).map_err(|_| {
        PdfukeiError::PdfStructure(format!("Missing dictionary for page {page_number}"))
    })?;

    let inherited_media_box = if page_dict.has(b"MediaBox") {
        None
    } else {
        get_inheritable_attr(doc, page_id, b"MediaBox").cloned()
    };
    let inherited_resources = if page_dict.has(b"Resources") {
        None
    } else {
        get_inheritable_attr(doc, page_id, b"Resources").cloned()
    };
    let inherited_rotate = if page_dict.has(b"Rotate") {
        None
    } else {
        get_inheritable_attr(doc, page_id, b"Rotate").cloned()
    };

    Ok(ResolvedPageInfo {
        page_number,
        page_id,
        effective_box,
        rotation,
        inherited_media_box,
        inherited_resources,
        inherited_rotate,
    })
}

fn find_pages_root_id(doc: &Document) -> Result<ObjectId> {
    let catalog = doc.catalog().map_err(|e| {
        PdfukeiError::PdfStructure(format!("PDF is missing a Catalog dictionary: {e}"))
    })?;
    let pages_ref = catalog.get(b"Pages").map_err(|e| {
        PdfukeiError::PdfStructure(format!("PDF Catalog is missing /Pages entry: {e}"))
    })?;
    pages_ref.as_reference().map_err(|e| {
        PdfukeiError::PdfStructure(format!(
            "PDF Catalog /Pages entry is not an indirect reference: {e}"
        ))
    })
}

/// Walk up `/Parent` pointers to look up an inheritable PDF page attribute by reference.
fn get_inheritable_attr<'a>(
    doc: &'a Document,
    start_id: ObjectId,
    key: &[u8],
) -> Option<&'a Object> {
    let mut current_id = Some(start_id);
    // Guard against malformed cyclic parent references.
    for _ in 0..64 {
        let id = current_id?;
        let dict = doc.get_dictionary(id).ok()?;
        if let Ok(val) = dict.get(key) {
            return Some(val);
        }
        current_id = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
    None
}

fn rect_to_pdf_array(r: PdfRect) -> Object {
    Object::Array(vec![
        Object::Real(r.x0),
        Object::Real(r.y0),
        Object::Real(r.x1),
        Object::Real(r.y1),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Stream, dictionary};

    fn fingerprint_hex(options: &SplitOptions) -> Vec<u8> {
        let mut h = Sha256::new();
        options.fingerprint(&mut h);
        h.finalize().to_vec()
    }

    #[test]
    fn fingerprint_changes_with_top_bottom_options() {
        let base = fingerprint_hex(&SplitOptions::default());
        let mut variants = Vec::new();
        for page_override in [
            PageOverride::ForceSplitTopBottom,
            PageOverride::ForceTopOnly,
            PageOverride::ForceBottomOnly,
        ] {
            let mut o = SplitOptions::default();
            o.page_overrides.insert(1, page_override);
            variants.push(fingerprint_hex(&o));
        }
        variants.push(fingerprint_hex(&SplitOptions {
            vertical_order: VerticalOrder::BottomToTop,
            ..SplitOptions::default()
        }));
        variants.push(fingerprint_hex(&SplitOptions {
            split_axis: SplitAxisMode::TopBottom,
            ..SplitOptions::default()
        }));
        for (i, v) in variants.iter().enumerate() {
            assert_ne!(v, &base, "variant {i} must change the fingerprint");
            for w in &variants[i + 1..] {
                assert_ne!(v, w);
            }
        }
    }

    fn tiny_doc() -> Document {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => Vec::<Object>::new(),
                "Count" => 0,
            }),
        );
        let catalog_id = doc.new_object_id();
        doc.objects.insert(
            catalog_id,
            Object::Dictionary(dictionary! {
                "Type" => "Catalog",
                "Pages" => pages_id,
            }),
        );
        doc.trailer.set("Root", catalog_id);
        doc
    }

    #[test]
    fn save_is_atomic_and_leaves_no_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.pdf");
        std::fs::write(&input, b"%PDF-1.7 dummy").unwrap();
        let output = dir.path().join("sub").join("out.pdf");
        let mut doc = tiny_doc();
        save_split_document(&input, &output, &mut doc).unwrap();
        assert!(output.is_file(), "output must exist after save");
        let leftovers: Vec<_> = walkdir_lite(dir.path())
            .into_iter()
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.contains("tmp-pdfukei"))
            })
            .collect();
        assert!(
            leftovers.is_empty(),
            "no temp files may remain: {leftovers:?}"
        );
        // Reload the saved document to prove it is complete, not truncated.
        let reloaded = Document::load(&output).unwrap();
        assert_eq!(reloaded.get_pages().len(), 0);
    }

    #[test]
    fn tmp_sibling_path_is_unique_per_call() {
        let output = Path::new("/tmp/pdfukei-unique-output.pdf");
        assert_ne!(
            tmp_sibling_path(output),
            tmp_sibling_path(output),
            "each temp path must be unique so concurrent saves never collide"
        );
    }

    #[cfg(unix)]
    #[test]
    fn save_ignores_predictable_pid_symlink() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.pdf");
        std::fs::write(&input, b"%PDF-1.7 dummy").unwrap();
        let output = dir.path().join("out.pdf");
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"untouched").unwrap();
        // Simulate an attacker pre-creating the old predictable PID-based temp
        // path as a symlink to a victim file.
        let legacy_tmp = dir
            .path()
            .join(format!(".out.pdf.tmp-pdfukei-{}", std::process::id()));
        symlink(&victim, &legacy_tmp).unwrap();

        let mut doc = tiny_doc();
        save_split_document(&input, &output, &mut doc).unwrap();

        assert_eq!(
            std::fs::read(&victim).unwrap(),
            b"untouched",
            "temp file creation must not follow a pre-existing symlink"
        );
        assert!(output.is_file(), "output must exist after save");
        let reloaded = Document::load(&output).unwrap();
        assert_eq!(reloaded.get_pages().len(), 0);
    }

    #[test]
    fn save_failure_cleans_up_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.pdf");
        std::fs::write(&input, b"%PDF-1.7 dummy").unwrap();
        // `output` is an existing directory: writing the temp file succeeds
        // but the atomic rename onto it fails.
        let output = dir.path().join("is-a-dir");
        std::fs::create_dir(&output).unwrap();
        let mut doc = tiny_doc();
        let err = save_split_document(&input, &output, &mut doc).unwrap_err();
        assert!(
            format!("{err:?}").contains("is-a-dir"),
            "error must name the output path: {err:?}"
        );
        let leftovers: Vec<_> = walkdir_lite(dir.path())
            .into_iter()
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.contains("tmp-pdfukei"))
            })
            .collect();
        assert!(
            leftovers.is_empty(),
            "failed save must remove its temp file: {leftovers:?}"
        );
        assert!(output.is_dir(), "must not clobber the directory");
    }

    fn walkdir_lite(root: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        stack.push(path);
                    } else {
                        out.push(path);
                    }
                }
            }
        }
        out
    }
    fn single_page_pdf_bytes() -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 300.into()],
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
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn load_and_analyze_honors_cancel_flag() {
        let cancel = AtomicBool::new(true);
        let mut opts = SplitOptions::default();
        opts.clean.auto_rotate = true;
        let err = match load_and_analyze(single_page_pdf_bytes(), &opts, Some(&cancel)) {
            Err(err) => err,
            Ok(_) => panic!("expected cancellation"),
        };
        assert!(matches!(err, PdfukeiError::CleanCancelled));

        let cancel_false = AtomicBool::new(false);
        let loaded = load_and_analyze(single_page_pdf_bytes(), &opts, Some(&cancel_false)).unwrap();
        assert_eq!(loaded.page_infos.len(), 1);
    }
}
