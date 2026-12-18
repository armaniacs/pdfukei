//! Step 1 input `/Rotate` normalization (`--rotate-pages` and `--auto-rotate`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::{Document, Object};

use crate::detector::{
    OrientationVote, PageMetrics, analyze_writing_direction_vote, rgba_premul_to_grayscale_on_white,
};
use crate::geometry::Rotation;
use crate::splitter::ResolvedPageInfo;
use crate::{PdfukeiError, Result};

use super::CleanOptions;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextAxis {
    Horizontal,
    Vertical,
}

const MAJORITY_DIRECTION_SAMPLE_LIMIT: usize = 6;
const AXIS_DOMINANCE_RATIO: f64 = 1.12;
const SWAPPED_SIZE_TOLERANCE: f64 = 0.15;

/// Apply explicit `--rotate-pages` deltas and optional `--auto-rotate` 90°/270°
/// normalization to `doc`, keeping `page_infos` and `metrics` synchronized.
///
/// Returns `true` when at least one page's `/Rotate` was modified in `doc`.
pub(crate) fn apply_input_orientation(
    doc: &mut Document,
    pdf_bytes: &Arc<Vec<u8>>,
    page_infos: &mut [ResolvedPageInfo],
    metrics: &mut [PageMetrics],
    clean: &CleanOptions,
    no_visual: bool,
    cancel: Option<&AtomicBool>,
) -> Result<bool> {
    check_orientation_cancel(cancel)?;
    if !clean.auto_rotate && clean.rotate_pages.is_empty() {
        return Ok(false);
    }

    let mut modified = false;

    // 1. Explicit `--rotate-pages`: additive clockwise rotation onto original `/Rotate`.
    if !clean.rotate_pages.is_empty() {
        for (idx, info) in page_infos.iter_mut().enumerate() {
            check_orientation_cancel(cancel)?;
            if let Some(&delta) = clean.rotate_pages.get(&info.page_number) {
                let new_rot = Rotation::from_degrees(info.rotation.degrees() + delta.degrees());
                if new_rot != info.rotation {
                    set_page_rotation(doc, info, &mut metrics[idx], new_rot)?;
                    modified = true;
                }
            }
        }
    }

    // 2. `--auto-rotate`: align 90°/270° sideways outlier pages to majority orientation.
    if clean.auto_rotate && page_infos.len() >= 2 {
        check_orientation_cancel(cancel)?;
        let auto_modified = apply_auto_rotate(
            doc, pdf_bytes, page_infos, metrics, clean, no_visual, modified, cancel,
        )?;
        modified |= auto_modified;
    }

    Ok(modified)
}

fn check_orientation_cancel(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(PdfukeiError::CleanCancelled);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn apply_auto_rotate(
    doc: &mut Document,
    pdf_bytes: &Arc<Vec<u8>>,
    page_infos: &mut [ResolvedPageInfo],
    metrics: &mut [PageMetrics],
    clean: &CleanOptions,
    no_visual: bool,
    doc_already_modified: bool,
    cancel: Option<&AtomicBool>,
) -> Result<bool> {
    check_orientation_cancel(cancel)?;
    let mut landscape_indices = Vec::new();
    let mut portrait_indices = Vec::new();

    for (idx, m) in metrics.iter().enumerate() {
        if m.display_width >= m.display_height {
            landscape_indices.push(idx);
        } else {
            portrait_indices.push(idx);
        }
    }

    if landscape_indices.is_empty()
        || portrait_indices.is_empty()
        || landscape_indices.len() == portrait_indices.len()
    {
        return Ok(false);
    }

    let (majority_indices, outlier_indices) = if landscape_indices.len() > portrait_indices.len() {
        (&landscape_indices, &portrait_indices)
    } else {
        (&portrait_indices, &landscape_indices)
    };

    let (med_w, med_h) = median_display_size(metrics, majority_indices);
    let majority_rot = modal_rotation(page_infos, majority_indices);

    // Lazily build `hayro` document once only if visual line-direction check is enabled.
    let updated_bytes: Option<Arc<Vec<u8>>> = if !no_visual && doc_already_modified {
        let mut buf = Vec::new();
        doc.save_to(&mut buf).map_err(|e| PdfukeiError::Io {
            path: std::path::PathBuf::from("<in-memory-orientation>"),
            source: e,
        })?;
        Some(Arc::new(buf))
    } else {
        None
    };

    let hayro_pdf = if !no_visual {
        let bytes = updated_bytes.as_ref().unwrap_or(pdf_bytes);
        Some(Pdf::new(Arc::clone(bytes)).map_err(|e| {
            PdfukeiError::VisualRender(format!("Failed to parse PDF for auto-rotate: {e:?}"))
        })?)
    } else {
        None
    };

    let cache = hayro_pdf.as_ref().map(|_| RenderCache::new());
    check_orientation_cancel(cancel)?;
    let majority_axis = match (hayro_pdf.as_ref(), cache.as_ref()) {
        (Some(pdf), Some(cache)) => {
            detect_majority_text_axis(pdf, cache, metrics, majority_indices)
        }
        _ => None,
    };
    check_orientation_cancel(cancel)?;

    let mut modified = false;
    for &idx in outlier_indices {
        check_orientation_cancel(cancel)?;
        let page_num = page_infos[idx].page_number;
        // Explicit `--rotate-pages` always takes precedence over `--auto-rotate`.
        if clean.rotate_pages.contains_key(&page_num) {
            continue;
        }

        let dw = metrics[idx].display_width;
        let dh = metrics[idx].display_height;
        let dims_match_swapped = ((dw - med_h).abs() / med_h.max(1.0)) <= SWAPPED_SIZE_TOLERANCE
            && ((dh - med_w).abs() / med_w.max(1.0)) <= SWAPPED_SIZE_TOLERANCE;

        let visual_says_rotated = match (hayro_pdf.as_ref(), cache.as_ref(), majority_axis) {
            (Some(pdf), Some(cache), Some(maj_axis)) => {
                classify_outlier_axis(pdf, cache, idx, dw, dh)
                    .map(|outlier_axis| outlier_axis != maj_axis)
            }
            _ => None,
        };

        let should_rotate = visual_says_rotated.unwrap_or(dims_match_swapped);
        if !should_rotate {
            continue;
        }

        let orig_rot = page_infos[idx].rotation;
        let cw90 = Rotation::from_degrees(orig_rot.degrees() + 90);
        let ccw90 = Rotation::from_degrees(orig_rot.degrees() + 270);
        let target_rot = if cw90 == majority_rot {
            cw90
        } else if ccw90 == majority_rot {
            ccw90
        } else {
            cw90
        };

        set_page_rotation(doc, &mut page_infos[idx], &mut metrics[idx], target_rot)?;
        modified = true;
    }

    Ok(modified)
}

fn set_page_rotation(
    doc: &mut Document,
    info: &mut ResolvedPageInfo,
    metric: &mut PageMetrics,
    new_rot: Rotation,
) -> Result<()> {
    let page_dict = doc.get_dictionary_mut(info.page_id).map_err(|_| {
        PdfukeiError::PdfStructure(format!(
            "Missing dictionary for page {} while updating /Rotate",
            info.page_number
        ))
    })?;
    page_dict.set("Rotate", Object::Integer(new_rot.degrees()));
    info.rotation = new_rot;
    info.inherited_rotate = None;
    let (dw, dh) = info.effective_box.display_size(new_rot);
    metric.display_width = dw;
    metric.display_height = dh;
    Ok(())
}

fn median_display_size(metrics: &[PageMetrics], indices: &[usize]) -> (f64, f64) {
    let mut ws: Vec<f64> = indices.iter().map(|&i| metrics[i].display_width).collect();
    let mut hs: Vec<f64> = indices.iter().map(|&i| metrics[i].display_height).collect();
    ws.sort_by(f64::total_cmp);
    hs.sort_by(f64::total_cmp);
    (ws[ws.len() / 2], hs[hs.len() / 2])
}

fn modal_rotation(page_infos: &[ResolvedPageInfo], indices: &[usize]) -> Rotation {
    let mut counts = [0usize; 4];
    for &i in indices {
        let slot = match page_infos[i].rotation {
            Rotation::Deg0 => 0,
            Rotation::Deg90 => 1,
            Rotation::Deg180 => 2,
            Rotation::Deg270 => 3,
        };
        counts[slot] += 1;
    }
    let best_slot = (0..4)
        .max_by(|&a, &b| counts[a].cmp(&counts[b]).then_with(|| b.cmp(&a)))
        .unwrap_or(0);
    match best_slot {
        1 => Rotation::Deg90,
        2 => Rotation::Deg180,
        3 => Rotation::Deg270,
        _ => Rotation::Deg0,
    }
}

fn render_direction_vote<'a>(
    pdf: &'a Pdf,
    cache: &RenderCache<'a>,
    idx: usize,
    display_width: f64,
    display_height: f64,
) -> Option<OrientationVote> {
    let page = pdf.pages().get(idx)?;
    let interpreter = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    let pixmap_settings = PixmapSettings::default();
    let pixmap = render(
        page,
        cache,
        &interpreter,
        &render_settings,
        &pixmap_settings,
    );
    let gray = rgba_premul_to_grayscale_on_white(pixmap.data_as_u8_slice());
    let is_spread = display_height > 0.0 && (display_width / display_height) >= 1.2;
    Some(analyze_writing_direction_vote(
        &gray,
        pixmap.width() as usize,
        pixmap.height() as usize,
        is_spread,
    ))
}

fn detect_majority_text_axis<'a>(
    pdf: &'a Pdf,
    cache: &RenderCache<'a>,
    metrics: &[PageMetrics],
    majority_indices: &[usize],
) -> Option<TextAxis> {
    let mut total_v = 0.0;
    let mut total_h = 0.0;
    let mut usable = 0usize;
    for &idx in majority_indices
        .iter()
        .take(MAJORITY_DIRECTION_SAMPLE_LIMIT)
    {
        if let Some(vote) = render_direction_vote(
            pdf,
            cache,
            idx,
            metrics[idx].display_width,
            metrics[idx].display_height,
        ) && vote.usable
        {
            total_v += vote.vertical_score;
            total_h += vote.horizontal_score;
            usable += 1;
        }
    }
    if usable == 0 {
        return None;
    }
    classify_vote_ratio(total_v, total_h)
}

fn classify_outlier_axis<'a>(
    pdf: &'a Pdf,
    cache: &RenderCache<'a>,
    idx: usize,
    display_width: f64,
    display_height: f64,
) -> Option<TextAxis> {
    let vote = render_direction_vote(pdf, cache, idx, display_width, display_height)?;
    if !vote.usable {
        return None;
    }
    classify_vote_ratio(vote.vertical_score, vote.horizontal_score)
}

fn classify_vote_ratio(vertical_score: f64, horizontal_score: f64) -> Option<TextAxis> {
    if vertical_score > horizontal_score * AXIS_DOMINANCE_RATIO {
        Some(TextAxis::Vertical)
    } else if horizontal_score > vertical_score * AXIS_DOMINANCE_RATIO {
        Some(TextAxis::Horizontal)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use lopdf::content::{Content, Operation};
    use lopdf::{Stream, dictionary};

    use crate::splitter::SplitOptions;
    use crate::splitter::split_pdf_bytes;

    use super::*;

    fn push_dark_rect(ops: &mut Vec<Operation>, x: f64, y: f64, w: f64, h: f64) {
        ops.push(Operation::new("g", vec![Object::Real(0.1)]));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(x),
                Object::Real(y),
                Object::Real(w),
                Object::Real(h),
            ],
        ));
        ops.push(Operation::new("f", vec![]));
    }

    fn build_horizontal_spread_ops(w: f64, h: f64) -> Vec<Operation> {
        let mut ops = Vec::new();
        for row in 0..8 {
            let y = h * 0.14 + (row as f64) * (h * 0.09);
            for col in 0..10 {
                let lx = w * 0.07 + (col as f64) * (w * 0.036);
                let rx = w * 0.57 + (col as f64) * (w * 0.036);
                push_dark_rect(&mut ops, lx, y, w * 0.022, h * 0.035);
                push_dark_rect(&mut ops, rx, y, w * 0.022, h * 0.035);
            }
        }
        ops
    }

    fn build_horizontal_portrait_cover_ops(w: f64, h: f64) -> Vec<Operation> {
        let mut ops = Vec::new();
        for row in 0..8 {
            let y = h * 0.16 + (row as f64) * (h * 0.085);
            for col in 0..8 {
                let x = w * 0.14 + (col as f64) * (w * 0.085);
                push_dark_rect(&mut ops, x, y, w * 0.055, h * 0.03);
            }
        }
        ops
    }

    fn build_doc_from_pages(specs: Vec<(i64, i64, Option<i64>, Vec<Operation>)>) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        for (w, h, rot, ops) in specs {
            let bytes = Content { operations: ops }.encode().unwrap();
            let content_id = doc.add_object(Stream::new(dictionary! {}, bytes));
            let mut page_dict = dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), w.into(), h.into()],
                "Contents" => content_id,
                "Resources" => dictionary! {},
            };
            if let Some(r) = rot {
                page_dict.set("Rotate", r);
            }
            let page_id = doc.add_object(page_dict);
            kids.push(Object::Reference(page_id));
        }
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => kids.clone(),
                "Count" => kids.len() as i64,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    #[test]
    fn manual_rotate_pages_adds_clockwise_delta_onto_existing_rotate() {
        let pdf = build_doc_from_pages(vec![
            (
                1000,
                600,
                Some(90),
                build_horizontal_spread_ops(1000.0, 600.0),
            ),
            (
                1000,
                600,
                Some(270),
                build_horizontal_spread_ops(1000.0, 600.0),
            ),
        ]);
        let mut opts = SplitOptions {
            no_visual: true,
            ..Default::default()
        };
        // Page 1: 90 + 270 -> 0; Page 2: 270 + (-90 = 270) -> 180
        opts.clean
            .rotate_pages
            .insert(1, Rotation::from_degrees(-90));
        opts.clean
            .rotate_pages
            .insert(2, Rotation::from_degrees(-90));

        let (out_doc, report) = split_pdf_bytes(pdf, &opts).unwrap();
        assert_eq!(report.output_pages, 4);
        assert_eq!(report.output_layout[0].rotation, Rotation::Deg0);
        assert_eq!(report.output_layout[2].rotation, Rotation::Deg180);

        let out_pages: Vec<_> = out_doc.get_pages().into_values().collect();
        assert_eq!(
            crate::splitter::read_page_rotation(&out_doc, out_pages[0]).unwrap(),
            Rotation::Deg0
        );
        assert_eq!(
            crate::splitter::read_page_rotation(&out_doc, out_pages[2]).unwrap(),
            Rotation::Deg180
        );
    }

    #[test]
    fn auto_rotate_aligns_sideways_page_to_majority_without_rotating_upright_cover() {
        // Pages 1, 3, 4: 1000x600 /Rotate 0 spreads (majority landscape = 3).
        // Page 2: 1000x600 /Rotate 90 sideways spread (text becomes vertical).
        // Page 5: 600x1000 /Rotate 0 upright portrait cover (horizontal text stays horizontal).
        let pdf = build_doc_from_pages(vec![
            (
                1000,
                600,
                Some(0),
                build_horizontal_spread_ops(1000.0, 600.0),
            ),
            (
                1000,
                600,
                Some(90),
                build_horizontal_spread_ops(1000.0, 600.0),
            ),
            (
                1000,
                600,
                Some(0),
                build_horizontal_spread_ops(1000.0, 600.0),
            ),
            (
                1000,
                600,
                Some(0),
                build_horizontal_spread_ops(1000.0, 600.0),
            ),
            (
                600,
                1000,
                Some(0),
                build_horizontal_portrait_cover_ops(600.0, 1000.0),
            ),
        ]);

        let mut opts = SplitOptions::default();
        opts.clean.auto_rotate = true;
        let (_out_doc, report) = split_pdf_bytes(pdf, &opts).unwrap();

        // Pages 1..4 split -> 8 pages; Page 5 upright cover stays single -> 1 page (total 9).
        assert_eq!(report.split_count, 4);
        assert_eq!(report.output_pages, 9);
        assert_eq!(report.output_layout[2].rotation, Rotation::Deg0);
        assert_eq!(report.output_layout[8].source_input_page, 5);
        assert_eq!(report.output_layout[8].rotation, Rotation::Deg0);
    }

    #[test]
    fn auto_rotate_aligns_zero_rotate_outlier_to_270_majority_and_respects_manual_override() {
        // Majority (pages 1 & 3) have portrait canvas 600x1000 + /Rotate 270 (= 1000x600 display).
        // Page 2 has 600x1000 + /Rotate 0 (sideways! displays 600x1000).
        // Vertical bars in 600x1000 raw space become horizontal lines under /Rotate 270!
        let make_raw_vertical_bars = || {
            let mut ops = Vec::new();
            for x_i in 0..8 {
                let x = 80.0 + (x_i as f64) * 56.0;
                for y_i in 0..10 {
                    let ly = 60.0 + (y_i as f64) * 36.0;
                    let ry = 560.0 + (y_i as f64) * 36.0;
                    push_dark_rect(&mut ops, x, ly, 22.0, 22.0);
                    push_dark_rect(&mut ops, x, ry, 22.0, 22.0);
                }
            }
            ops
        };

        let pdf = build_doc_from_pages(vec![
            (600, 1000, Some(270), make_raw_vertical_bars()),
            (600, 1000, Some(0), make_raw_vertical_bars()),
            (600, 1000, Some(270), make_raw_vertical_bars()),
        ]);

        let mut auto_opts = SplitOptions::default();
        auto_opts.clean.auto_rotate = true;
        let (_doc_auto, rep_auto) = split_pdf_bytes(pdf.clone(), &auto_opts).unwrap();
        assert_eq!(rep_auto.split_count, 3);
        assert_eq!(rep_auto.output_layout[2].rotation, Rotation::Deg270);

        // If user overrides page 2 explicitly (`0` delta), auto-rotate must NOT touch page 2.
        let mut override_opts = SplitOptions::default();
        override_opts.clean.auto_rotate = true;
        override_opts.clean.rotate_pages.insert(2, Rotation::Deg0);
        let (_doc_ov, rep_ov) = split_pdf_bytes(pdf, &override_opts).unwrap();
        assert_eq!(rep_ov.split_count, 2);
        assert_eq!(rep_ov.output_layout[2].source_input_page, 2);
        assert_eq!(rep_ov.output_layout[2].rotation, Rotation::Deg0);
    }
    #[test]
    fn orientation_cancel_check_returns_clean_cancelled_when_requested() {
        let flag = AtomicBool::new(true);
        assert!(matches!(
            check_orientation_cancel(Some(&flag)),
            Err(PdfukeiError::CleanCancelled)
        ));
        let flag_false = AtomicBool::new(false);
        assert!(check_orientation_cancel(Some(&flag_false)).is_ok());
        assert!(check_orientation_cancel(None).is_ok());
    }
}
