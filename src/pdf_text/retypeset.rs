//! Experimental OCR visible retypesetting (`--ocr-retypeset`).
//!
//! High-confidence OCR lines are redrawn as PDF vector glyph outlines over a
//! sampled paper-color patch appended as a new content stream. Original page
//! content, image XObjects, and existing text layers are never recompressed or
//! deleted; figure/photograph protection, colored pixels, ruby regions outside
//! the OCR line box, low-confidence lines, and missing-glyph lines stay as the
//! original raster image.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use ttf_parser::{Face, OutlineBuilder};

use crate::clean::protect::{FigureProtectionEstimator, SignalFigureProtectionEstimator};
use crate::geometry::Rotation;
use crate::ocr::render::RenderedOcrPage;
use crate::ocr::{
    OcrPageResult, OcrTextLine, model_store::resolve_retypeset_font_path,
    render_split_document_pages_with_cancel,
};
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

use super::coords::px_to_pdf_user_space;
use super::{TextEmbedMode, fmt_num, has_existing_text_operations};

/// Minimum OCR confidence required for a line to be visible-retypeset.
const RETYPESET_MIN_CONFIDENCE: f64 = 0.75;
/// Padding (render pixels) around an OCR line box when covering the original.
const PATCH_PAD_PX: f64 = 1.0;
/// Skip a line when any pixel in its box has figure protection above this.
const PROTECTION_SKIP_WEIGHT: f32 = 0.1;
/// Skip a line when more than this fraction of its box is chromatic.
const MAX_CHROMA_RATIO: f64 = 0.02;
/// Minimum ratio of bright low-chroma samples in the surrounding paper ring.
const MIN_PAPER_RING_FRACTION: f64 = 0.10;
/// Minimum absolute paper samples required to trust a line background.
const MIN_PAPER_SAMPLES: usize = 8;

/// Summary of one experimental OCR retypeset pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RetypesetSummary {
    /// Pages that gained at least one visible redrawn line.
    pub redrawn_pages: usize,
    /// Lines redrawn as vector outlines.
    pub redrawn_lines: usize,
    /// OCR lines left untouched on the original raster image.
    pub skipped_lines: usize,
}

#[derive(Debug, Clone, Copy)]
struct BoxPx {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl BoxPx {
    fn width(self) -> f64 {
        (self.x1 - self.x0).max(0.0)
    }

    fn height(self) -> f64 {
        (self.y1 - self.y0).max(0.0)
    }

    fn pad(self, pad: f64) -> Self {
        Self {
            x0: self.x0 - pad,
            y0: self.y0 - pad,
            x1: self.x1 + pad,
            y1: self.y1 + pad,
        }
    }

    fn clamp_to(self, width: usize, height: usize) -> Self {
        Self {
            x0: self.x0.clamp(0.0, width as f64),
            y0: self.y0.clamp(0.0, height as f64),
            x1: self.x1.clamp(0.0, width as f64),
            y1: self.y1.clamp(0.0, height as f64),
        }
    }

    fn intersects(self, other: Self) -> bool {
        self.x0 < other.x1 && other.x0 < self.x1 && self.y0 < other.y1 && other.y0 < self.y1
    }
}

#[derive(Debug, Clone, Copy)]
enum OutlineOp {
    Move(f32, f32),
    Line(f32, f32),
    Curve(f32, f32, f32, f32, f32, f32),
    Close,
}

struct GlyphBuilder {
    ops: Vec<OutlineOp>,
    current: (f32, f32),
    start: (f32, f32),
}

impl GlyphBuilder {
    fn new() -> Self {
        Self {
            ops: Vec::new(),
            current: (0.0, 0.0),
            start: (0.0, 0.0),
        }
    }
}

impl OutlineBuilder for GlyphBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.ops.push(OutlineOp::Move(x, y));
        self.current = (x, y);
        self.start = (x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.ops.push(OutlineOp::Line(x, y));
        self.current = (x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x0, y0) = self.current;
        let c1x = x0 + 2.0 / 3.0 * (x1 - x0);
        let c1y = y0 + 2.0 / 3.0 * (y1 - y0);
        let c2x = x + 2.0 / 3.0 * (x1 - x);
        let c2y = y + 2.0 / 3.0 * (y1 - y);
        self.ops.push(OutlineOp::Curve(c1x, c1y, c2x, c2y, x, y));
        self.current = (x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.ops.push(OutlineOp::Curve(x1, y1, x2, y2, x, y));
        self.current = (x, y);
    }

    fn close(&mut self) {
        self.ops.push(OutlineOp::Close);
        self.current = self.start;
    }
}

struct GlyphData {
    advance_units: f64,
    ops: Vec<OutlineOp>,
}

#[derive(Debug, Clone)]
struct CandidateLine {
    text: String,
    vertical: bool,
    bbox: BoxPx,
    patch: BoxPx,
    paper_rgb: [u8; 3],
}

fn finite_clamped_bbox(quad: &[[f64; 2]; 4], width: usize, height: usize) -> Option<BoxPx> {
    let mut x0 = f64::INFINITY;
    let mut y0 = f64::INFINITY;
    let mut x1 = f64::NEG_INFINITY;
    let mut y1 = f64::NEG_INFINITY;
    for [x, y] in quad {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        x0 = x0.min(*x);
        y0 = y0.min(*y);
        x1 = x1.max(*x);
        y1 = y1.max(*y);
    }
    let bbox = BoxPx { x0, y0, x1, y1 }.clamp_to(width, height);
    (bbox.x1 > bbox.x0 && bbox.y1 > bbox.y0).then_some(bbox)
}

fn quad_bbox_px(quad: &[[f64; 2]; 4], width: usize, height: usize) -> Option<BoxPx> {
    let bbox = finite_clamped_bbox(quad, width, height)?;
    if bbox.width() < 2.0 || bbox.height() < 6.0 {
        return None;
    }
    Some(bbox)
}

fn ensure_glyph(
    face: &Face<'_>,
    cache: &mut HashMap<char, Option<GlyphData>>,
    ch: char,
    units_per_em: f64,
) -> bool {
    if let Some(existing) = cache.get(&ch) {
        return existing.is_some();
    }
    let entry = if let Some(glyph_id) = face.glyph_index(ch) {
        let advance_units = face
            .glyph_hor_advance(glyph_id)
            .map(f64::from)
            .unwrap_or(units_per_em);
        let mut builder = GlyphBuilder::new();
        face.outline_glyph(glyph_id, &mut builder);
        Some(GlyphData {
            advance_units,
            ops: builder.ops,
        })
    } else if ch.is_whitespace() {
        let advance_units = if ch == '\u{3000}' {
            units_per_em
        } else {
            units_per_em * 0.5
        };
        Some(GlyphData {
            advance_units,
            ops: Vec::new(),
        })
    } else {
        None
    };
    let ok = entry.is_some();
    cache.insert(ch, entry);
    ok
}

fn pixel_rgb(rgb: &[u8], width: usize, x: usize, y: usize) -> [u8; 3] {
    let idx = (y * width + x) * 3;
    [rgb[idx], rgb[idx + 1], rgb[idx + 2]]
}

fn pixel_chroma(px: [u8; 3]) -> u8 {
    px[0].max(px[1]).max(px[2]) - px[0].min(px[1]).min(px[2])
}

fn pixel_luma(px: [u8; 3]) -> f64 {
    0.299 * f64::from(px[0]) + 0.587 * f64::from(px[1]) + 0.114 * f64::from(px[2])
}

fn sample_paper_rgb(rgb: &[u8], width: usize, height: usize, patch: BoxPx) -> Option<[u8; 3]> {
    let ring = (patch.height() * 0.35).clamp(2.0, 8.0);
    let outer = patch.pad(ring).clamp_to(width, height);
    let ox0 = outer.x0.floor().max(0.0) as usize;
    let oy0 = outer.y0.floor().max(0.0) as usize;
    let ox1 = outer.x1.ceil().min(width as f64) as usize;
    let oy1 = outer.y1.ceil().min(height as f64) as usize;
    let mut samples: Vec<[u8; 3]> = Vec::new();
    let mut ring_total = 0usize;
    for y in oy0..oy1 {
        for x in ox0..ox1 {
            let cx = x as f64 + 0.5;
            let cy = y as f64 + 0.5;
            if cx >= patch.x0 && cx < patch.x1 && cy >= patch.y0 && cy < patch.y1 {
                continue;
            }
            ring_total += 1;
            let px = pixel_rgb(rgb, width, x, y);
            if pixel_chroma(px) <= 24 && pixel_luma(px) >= 100.0 {
                samples.push(px);
            }
        }
    }
    if samples.len() < MIN_PAPER_SAMPLES
        || (samples.len() as f64 / ring_total.max(1) as f64) < MIN_PAPER_RING_FRACTION
    {
        return None;
    }
    let mut rs: Vec<u8> = samples.iter().map(|p| p[0]).collect();
    let mut gs: Vec<u8> = samples.iter().map(|p| p[1]).collect();
    let mut bs: Vec<u8> = samples.iter().map(|p| p[2]).collect();
    rs.sort_unstable();
    gs.sort_unstable();
    bs.sort_unstable();
    let mid = samples.len() / 2;
    Some([rs[mid], gs[mid], bs[mid]])
}

fn bbox_has_protection(
    protection: &crate::clean::protect::FigureProtectionMap,
    width: usize,
    height: usize,
    patch: BoxPx,
) -> bool {
    if protection.is_empty() {
        return false;
    }
    let x0 = patch.x0.floor().max(0.0) as usize;
    let y0 = patch.y0.floor().max(0.0) as usize;
    let x1 = patch.x1.ceil().min(width as f64) as usize;
    let y1 = patch.y1.ceil().min(height as f64) as usize;
    for y in y0..y1 {
        for x in x0..x1 {
            if protection.sample_bilinear(x, y, width, height) >= PROTECTION_SKIP_WEIGHT {
                return true;
            }
        }
    }
    false
}

fn bbox_chroma_ratio(rgb: &[u8], width: usize, height: usize, bbox: BoxPx) -> f64 {
    let x0 = bbox.x0.floor().max(0.0) as usize;
    let y0 = bbox.y0.floor().max(0.0) as usize;
    let x1 = bbox.x1.ceil().min(width as f64) as usize;
    let y1 = bbox.y1.ceil().min(height as f64) as usize;
    let mut chromatic = 0usize;
    let mut total = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let px = pixel_rgb(rgb, width, x, y);
            total += 1;
            if pixel_chroma(px) > 24 && px[0].min(px[1]).min(px[2]) < 220 {
                chromatic += 1;
            }
        }
    }
    chromatic as f64 / total.max(1) as f64
}

#[allow(clippy::too_many_arguments)]
fn classify_line(
    line: &OcrTextLine,
    rgb: &[u8],
    width: usize,
    height: usize,
    protection: &crate::clean::protect::FigureProtectionMap,
    face: &Face<'_>,
    units_per_em: f64,
    glyph_cache: &mut HashMap<char, Option<GlyphData>>,
    rejected_boxes: &mut Vec<BoxPx>,
) -> Option<CandidateLine> {
    let text = line.text.trim();
    if !line.confidence.is_finite()
        || line.confidence < RETYPESET_MIN_CONFIDENCE
        || text.is_empty()
        || text.chars().any(char::is_control)
    {
        if let Some(bbox) = finite_clamped_bbox(&line.quad, width, height) {
            rejected_boxes.push(bbox);
        }
        return None;
    }
    let Some(bbox) = quad_bbox_px(&line.quad, width, height) else {
        if let Some(raw) = finite_clamped_bbox(&line.quad, width, height) {
            rejected_boxes.push(raw);
        }
        return None;
    };
    let patch = bbox.pad(PATCH_PAD_PX).clamp_to(width, height);
    if patch.width() < 2.0 || patch.height() < 6.0 {
        rejected_boxes.push(bbox);
        return None;
    }
    if bbox_has_protection(protection, width, height, patch)
        || bbox_chroma_ratio(rgb, width, height, bbox) > MAX_CHROMA_RATIO
    {
        rejected_boxes.push(bbox);
        return None;
    }
    let Some(paper_rgb) = sample_paper_rgb(rgb, width, height, patch) else {
        rejected_boxes.push(bbox);
        return None;
    };
    for ch in text.chars() {
        if !ensure_glyph(face, glyph_cache, ch, units_per_em) {
            rejected_boxes.push(bbox);
            return None;
        }
    }
    Some(CandidateLine {
        text: text.to_string(),
        vertical: line.vertical,
        bbox,
        patch,
        paper_rgb,
    })
}

fn emit_glyph_path<F: Fn(f64, f64) -> (f64, f64)>(out: &mut String, ops: &[OutlineOp], map: F) {
    for op in ops {
        match *op {
            OutlineOp::Move(x, y) => {
                let (px, py) = map(f64::from(x), f64::from(y));
                out.push_str(&format!("{} {} m\n", fmt_num(px), fmt_num(py)));
            }
            OutlineOp::Line(x, y) => {
                let (px, py) = map(f64::from(x), f64::from(y));
                out.push_str(&format!("{} {} l\n", fmt_num(px), fmt_num(py)));
            }
            OutlineOp::Curve(x1, y1, x2, y2, x3, y3) => {
                let (p1x, p1y) = map(f64::from(x1), f64::from(y1));
                let (p2x, p2y) = map(f64::from(x2), f64::from(y2));
                let (p3x, p3y) = map(f64::from(x3), f64::from(y3));
                out.push_str(&format!(
                    "{} {} {} {} {} {} c\n",
                    fmt_num(p1x),
                    fmt_num(p1y),
                    fmt_num(p2x),
                    fmt_num(p2y),
                    fmt_num(p3x),
                    fmt_num(p3y)
                ));
            }
            OutlineOp::Close => out.push_str("h\n"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PageCoord {
    crop_box: crate::geometry::PdfRect,
    rotation: Rotation,
    image_width_px: u32,
    image_height_px: u32,
}

impl PageCoord {
    fn map_px(self, x: f64, y: f64) -> (f64, f64) {
        px_to_pdf_user_space(
            x,
            y,
            self.crop_box,
            self.rotation,
            self.image_width_px,
            self.image_height_px,
        )
    }
}

fn emit_patch(out: &mut String, patch: BoxPx, paper_rgb: [u8; 3], coord: PageCoord) {
    let r = f64::from(paper_rgb[0]) / 255.0;
    let g = f64::from(paper_rgb[1]) / 255.0;
    let b = f64::from(paper_rgb[2]) / 255.0;
    out.push_str(&format!(
        "{} {} {} rg\n",
        fmt_num(r),
        fmt_num(g),
        fmt_num(b)
    ));
    let corners = [
        coord.map_px(patch.x0, patch.y0),
        coord.map_px(patch.x1, patch.y0),
        coord.map_px(patch.x1, patch.y1),
        coord.map_px(patch.x0, patch.y1),
    ];
    for (idx, (x, y)) in corners.iter().enumerate() {
        out.push_str(&format!(
            "{} {} {}\n",
            fmt_num(*x),
            fmt_num(*y),
            if idx == 0 { "m" } else { "l" }
        ));
    }
    out.push_str("h\nf\n");
}

#[derive(Clone, Copy)]
struct FontMetrics {
    ascender: f64,
    descender: f64,
    height_units: f64,
    units_per_em: f64,
}

fn emit_text_line(
    out: &mut String,
    line: &CandidateLine,
    coord: PageCoord,
    font: FontMetrics,
    glyph_cache: &HashMap<char, Option<GlyphData>>,
) {
    let chars: Vec<char> = line.text.chars().collect();
    if chars.is_empty() {
        return;
    }
    out.push_str("0 0 0 rg\n");
    if line.vertical {
        let n = chars.len() as f64;
        let cell_h = line.bbox.height() / n;
        let scale = (line.bbox.width().min(cell_h) / font.units_per_em).max(1e-6);
        let center_x = (line.bbox.x0 + line.bbox.x1) * 0.5;
        let glyph_center = (font.ascender + font.descender) * 0.5;
        for (idx, ch) in chars.iter().enumerate() {
            let Some(Some(glyph)) = glyph_cache.get(ch) else {
                continue;
            };
            let center_y = line.bbox.y0 + (idx as f64 + 0.5) * cell_h;
            let origin_x = center_x - glyph.advance_units * scale * 0.5;
            let baseline_y = center_y + glyph_center * scale;
            emit_glyph_path(out, &glyph.ops, |fx, fy| {
                coord.map_px(origin_x + fx * scale, baseline_y - fy * scale)
            });
        }
    } else {
        let total_advance: f64 = chars
            .iter()
            .filter_map(|ch| glyph_cache.get(ch).and_then(Option::as_ref))
            .map(|glyph| glyph.advance_units)
            .sum();
        if total_advance <= 1e-9 {
            return;
        }
        let sx = line.bbox.width() / total_advance;
        let sy = line.bbox.height() / font.height_units.max(1.0);
        let baseline_y = line.bbox.y0 + font.ascender * sy;
        let mut pen = 0.0;
        for ch in chars {
            let Some(Some(glyph)) = glyph_cache.get(&ch) else {
                continue;
            };
            let origin_x = line.bbox.x0 + pen * sx;
            emit_glyph_path(out, &glyph.ops, |fx, fy| {
                coord.map_px(origin_x + fx * sx, baseline_y - fy * sy)
            });
            pen += glyph.advance_units;
        }
    }
    out.push_str("f\n");
}

fn append_page_content_stream(doc: &mut Document, page_id: ObjectId, bytes: Vec<u8>) -> Result<()> {
    let stream_id = doc.add_object(Stream::new(dictionary! {}, bytes));
    let page_dict = doc
        .get_dictionary_mut(page_id)
        .map_err(|_| PdfukeiError::PdfStructure(format!("Missing page dictionary {page_id:?}")))?;
    match page_dict.get_mut(b"Contents") {
        Ok(Object::Reference(old)) => {
            let old_id = *old;
            page_dict.set(
                "Contents",
                Object::Array(vec![
                    Object::Reference(old_id),
                    Object::Reference(stream_id),
                ]),
            );
        }
        Ok(Object::Array(items)) => items.push(Object::Reference(stream_id)),
        _ => {
            page_dict.set(
                "Contents",
                Object::Array(vec![Object::Reference(stream_id)]),
            );
        }
    }
    Ok(())
}

/// Apply experimental visible OCR retypesetting to `doc` in place.
///
/// Only appended content streams are added; original page content and images
/// are left byte-identical. Returns counts of pages/lines changed or skipped.
pub fn apply_ocr_retypeset(
    doc: &mut Document,
    output_layout: &[OutputPageLayout],
    ocr_pages: &[OcrPageResult],
    mode: TextEmbedMode,
    dpi: f32,
    font_path: Option<&Path>,
) -> Result<RetypesetSummary> {
    let page_map = doc.get_pages();
    let ocr_by_page: BTreeMap<usize, &OcrPageResult> = ocr_pages
        .iter()
        .map(|p| (p.output_page_number, p))
        .collect();
    let mut summary = RetypesetSummary::default();
    let mut planned: Vec<(OutputPageLayout, ObjectId, &OcrPageResult)> = Vec::new();
    for layout in output_layout {
        let out_num = layout.output_page_number;
        let page_id = *page_map.get(&(out_num as u32)).ok_or_else(|| {
            PdfukeiError::PdfStructure(format!(
                "Output page {out_num} missing from document page tree"
            ))
        })?;
        let Some(ocr) = ocr_by_page.get(&out_num).copied() else {
            continue;
        };
        if ocr.lines.is_empty() {
            continue;
        }
        let any_candidate = ocr.lines.iter().any(|line| {
            line.confidence.is_finite()
                && line.confidence >= RETYPESET_MIN_CONFIDENCE
                && !line.text.trim().is_empty()
        });
        if !any_candidate {
            summary.skipped_lines += ocr.lines.len();
            continue;
        }
        if mode == TextEmbedMode::KeepExisting && has_existing_text_operations(doc, page_id)? {
            summary.skipped_lines += ocr.lines.len();
            continue;
        }
        planned.push((*layout, page_id, ocr));
    }
    if planned.is_empty() {
        return Ok(summary);
    }

    let resolved_font = resolve_retypeset_font_path(font_path)?;
    let font_bytes = std::fs::read(&resolved_font).map_err(|e| {
        PdfukeiError::Retypeset(format!(
            "Failed to read OCR retypeset font '{}': {e}",
            resolved_font.display()
        ))
    })?;
    let face = Face::parse(&font_bytes, 0).map_err(|e| {
        PdfukeiError::Retypeset(format!(
            "Failed to parse OCR retypeset font '{}': {e}",
            resolved_font.display()
        ))
    })?;
    let units_per_em = f64::from(face.units_per_em());
    if units_per_em <= 0.0 {
        return Err(PdfukeiError::Retypeset(
            "OCR retypeset font has an invalid units-per-em".to_string(),
        ));
    }
    let font_metrics = FontMetrics {
        ascender: f64::from(face.ascender()),
        descender: f64::from(face.descender()),
        height_units: (f64::from(face.ascender()) - f64::from(face.descender())).max(1.0),
        units_per_em,
    };
    let mut glyph_cache: HashMap<char, Option<GlyphData>> = HashMap::new();

    let rendered_pages = render_split_document_pages_with_cancel(doc, output_layout, dpi, None)?;
    let rendered_by_page: BTreeMap<usize, &RenderedOcrPage> = rendered_pages
        .iter()
        .map(|page| (page.layout.output_page_number, page))
        .collect();

    for (_layout, page_id, ocr) in planned {
        let Some(rendered) = rendered_by_page.get(&ocr.output_page_number).copied() else {
            summary.skipped_lines += ocr.lines.len();
            continue;
        };
        if rendered.width_px != ocr.image_width_px || rendered.height_px != ocr.image_height_px {
            return Err(PdfukeiError::Retypeset(format!(
                "OCR raster dimensions {}x{} no longer match the rendered page {}x{} (output page {})",
                ocr.image_width_px,
                ocr.image_height_px,
                rendered.width_px,
                rendered.height_px,
                ocr.output_page_number
            )));
        }
        let image = rendered.image.to_rgb8();
        let width = rendered.width_px as usize;
        let height = rendered.height_px as usize;
        let rgb = image.as_raw();
        let rotation = Rotation::from_degrees(ocr.rotation_degrees);
        let (disp_w, _) = ocr.crop_box.display_size(rotation);
        let effective_dpi = if disp_w > 0.0 {
            rendered.width_px as f64 / disp_w * 72.0
        } else {
            150.0
        };
        let protection =
            SignalFigureProtectionEstimator.estimate(rgb, width, height, effective_dpi);

        let mut rejected_boxes: Vec<BoxPx> = Vec::new();
        let mut candidates: Vec<Option<CandidateLine>> = Vec::new();
        let mut page_skipped = 0usize;
        for line in &ocr.lines {
            match classify_line(
                line,
                rgb,
                width,
                height,
                &protection,
                &face,
                units_per_em,
                &mut glyph_cache,
                &mut rejected_boxes,
            ) {
                Some(candidate) => candidates.push(Some(candidate)),
                None => page_skipped += 1,
            }
        }
        // Reject any candidate whose cover patch overlaps a rejected line box:
        // repeated until no newly rejected line invalidates an earlier one.
        loop {
            let mut changed = false;
            for slot in &mut candidates {
                if let Some(candidate) = slot
                    && rejected_boxes
                        .iter()
                        .any(|rejected| candidate.patch.intersects(*rejected))
                {
                    rejected_boxes.push(candidate.bbox);
                    *slot = None;
                    page_skipped += 1;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let accepted: Vec<CandidateLine> = candidates.into_iter().flatten().collect();
        summary.skipped_lines += page_skipped;
        if accepted.is_empty() {
            continue;
        }
        let coord = PageCoord {
            crop_box: ocr.crop_box,
            rotation,
            image_width_px: ocr.image_width_px,
            image_height_px: ocr.image_height_px,
        };
        let mut content = String::from("q\n");
        for line in &accepted {
            emit_patch(&mut content, line.patch, line.paper_rgb, coord);
        }
        for line in &accepted {
            emit_text_line(&mut content, line, coord, font_metrics, &glyph_cache);
        }
        content.push_str("Q\n");
        append_page_content_stream(doc, page_id, content.into_bytes())?;
        summary.redrawn_pages += 1;
        summary.redrawn_lines += accepted.len();
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONT_BYTES: &[u8] = include_bytes!("../../tests/fixtures/retypeset_test_font.ttf");

    #[test]
    fn quad_bbox_clamps_and_rejects_tiny_or_non_finite() {
        let bbox = quad_bbox_px(
            &[[-5.0, 10.0], [50.0, 10.0], [50.0, 40.0], [-5.0, 40.0]],
            100,
            80,
        )
        .unwrap();
        assert_eq!(
            (bbox.x0, bbox.y0, bbox.x1, bbox.y1),
            (0.0, 10.0, 50.0, 40.0)
        );
        assert!(
            quad_bbox_px(&[[0.0, 0.0], [1.0, 0.0], [1.0, 40.0], [0.0, 40.0]], 100, 80).is_none()
        );
        assert!(
            quad_bbox_px(&[[0.0, 0.0], [50.0, 0.0], [50.0, 3.0], [0.0, 3.0]], 100, 80).is_none()
        );
        assert!(
            quad_bbox_px(
                &[[f64::NAN, 0.0], [50.0, 0.0], [50.0, 30.0], [0.0, 30.0]],
                100,
                80
            )
            .is_none()
        );
    }

    #[test]
    fn glyph_builder_converts_quadratic_to_cubic_and_closes() {
        let mut builder = GlyphBuilder::new();
        builder.move_to(0.0, 0.0);
        builder.line_to(10.0, 0.0);
        builder.quad_to(10.0, 10.0, 0.0, 10.0);
        builder.close();
        assert!(matches!(builder.ops[0], OutlineOp::Move(0.0, 0.0)));
        assert!(matches!(builder.ops[1], OutlineOp::Line(10.0, 0.0)));
        match builder.ops[2] {
            OutlineOp::Curve(x1, y1, x2, y2, x, y) => {
                assert!((x1 - 10.0).abs() < 1e-4);
                assert!((y1 - 2.0 / 3.0 * 10.0).abs() < 1e-4);
                assert!((x2 - 2.0 / 3.0 * 10.0).abs() < 1e-4);
                assert!((y2 - 10.0).abs() < 1e-4);
                assert_eq!((x, y), (0.0, 10.0));
            }
            other => panic!("expected cubic curve, got {other:?}"),
        }
        assert!(matches!(builder.ops[3], OutlineOp::Close));
        assert_eq!(builder.current, (0.0, 0.0));
    }

    #[test]
    fn classify_line_skips_protected_or_missing_glyph_and_keeps_paper_color() {
        let face = Face::parse(FONT_BYTES, 0).unwrap();
        let upem = f64::from(face.units_per_em());
        let width = 120usize;
        let height = 100usize;
        let mut rgb = vec![0u8; width * height * 3];
        for px in rgb.as_chunks_mut::<3>().0 {
            px.copy_from_slice(&[240, 237, 232]);
        }
        let line_ok = OcrTextLine {
            text: "日本語".to_string(),
            confidence: 0.99,
            quad: [[20.0, 20.0], [90.0, 20.0], [90.0, 50.0], [20.0, 50.0]],
            polygon: vec![[20.0, 20.0], [90.0, 20.0], [90.0, 50.0], [20.0, 50.0]],
            vertical: false,
        };
        let mut cache = HashMap::new();
        let mut rejected = Vec::new();
        let candidate = classify_line(
            &line_ok,
            &rgb,
            width,
            height,
            &crate::clean::protect::FigureProtectionMap::empty(),
            &face,
            upem,
            &mut cache,
            &mut rejected,
        )
        .expect("clean paper line should be eligible");
        assert_eq!(candidate.paper_rgb, [240, 237, 232]);
        assert!(rejected.is_empty());

        let protected = crate::clean::protect::FigureProtectionMap::from_grid(1, 1, vec![1.0]);
        let mut cache = HashMap::new();
        let mut rejected = Vec::new();
        assert!(
            classify_line(
                &line_ok,
                &rgb,
                width,
                height,
                &protected,
                &face,
                upem,
                &mut cache,
                &mut rejected,
            )
            .is_none()
        );
        assert_eq!(
            rejected.len(),
            1,
            "rejected box must block overlapping patches"
        );

        let mut missing = line_ok.clone();
        missing.text = "龘".to_string();
        let mut cache = HashMap::new();
        let mut rejected = Vec::new();
        assert!(
            classify_line(
                &missing,
                &rgb,
                width,
                height,
                &crate::clean::protect::FigureProtectionMap::empty(),
                &face,
                upem,
                &mut cache,
                &mut rejected,
            )
            .is_none()
        );
        assert_eq!(rejected.len(), 1);
    }
}
