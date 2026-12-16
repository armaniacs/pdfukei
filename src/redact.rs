#![allow(clippy::needless_range_loop)]
//! Opt-in removal of hidden-side image data (`--redact-hidden`).
//!
//! The default splitter only rewrites `CropBox`, so the hidden half of a
//! left-only/right-only page remains recoverable from image streams. This
//! module implements the explicit redaction path for pages whose decision is
//! `KeepLeftOnly` / `KeepRightOnly`.
//!
//! Slice 1 scope: a single page-wide image XObject per page with axis-aligned
//! placement, plus its `/SMask` / `/Mask` stream. Supported image data:
//!
//! - Flate / LZW / RunLength / ASCII85 / ASCIIHex / unfiltered (pixels equal, re-encoded losslessly)
//! - CCITT G4 (`fax`, pixels equal, re-encoded losslessly)
//! - JPEG baseline (`dct-io`; hidden blocks zeroed, boundary blocks re-encoded and visible blocks untouched)
//!
//! Anything that cannot be removed safely is rejected with a page+reason
//! error instead of returning a success that still hides data.

use std::collections::HashSet;

use dct_io::{JpegCoefficients, inspect as dct_inspect, read_coefficients, write_coefficients};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::geometry::PdfRect;
use crate::{PdfukeiError, Result};

pub(crate) struct RedactPageTarget {
    pub page_id: ObjectId,
    pub page_number: usize,
    pub original_box: PdfRect,
    pub kept_box: PdfRect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Matrix {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

impl Matrix {
    fn identity() -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }

    /// `outer(inner(p))` (PDF `cm` concatenation: new matrix applies first).
    fn compose(outer: Self, inner: Self) -> Self {
        Self {
            a: outer.a * inner.a + outer.c * inner.b,
            b: outer.b * inner.a + outer.d * inner.b,
            c: outer.a * inner.c + outer.c * inner.d,
            d: outer.b * inner.c + outer.d * inner.d,
            e: outer.a * inner.e + outer.c * inner.f + outer.e,
            f: outer.b * inner.e + outer.d * inner.f + outer.f,
        }
    }

    fn invert(self) -> Option<Self> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-12 {
            return None;
        }
        let a = self.d / det;
        let b = -self.b / det;
        let c = -self.c / det;
        let d = self.a / det;
        let e = -(a * self.e + c * self.f);
        let f = -(b * self.e + d * self.f);
        Some(Self { a, b, c, d, e, f })
    }
}

struct ImageDraw {
    op_index: usize,
    name: Vec<u8>,
    transform: Matrix,
}

#[derive(Clone, Copy, Debug)]
struct VisibleRect {
    /// Normalized image column range (0 = left, 1 = right).
    u0: f64,
    u1: f64,
    /// Normalized image row range (0 = top, 1 = bottom).
    t0: f64,
    t1: f64,
}

impl VisibleRect {
    fn contains_center(self, x: f64, y: f64) -> bool {
        x >= self.u0 && x <= self.u1 && y >= self.t0 && y <= self.t1
    }
}

#[derive(Clone, Copy, Debug)]
struct CropInfo {
    old_width: usize,
    old_height: usize,
    col_start: usize,
    col_end: usize,
    row_start: usize,
    row_end: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImageKind {
    Generic,
    Ccitt,
    Jpeg,
}

#[derive(Clone, Debug)]
struct ImageSpec {
    width: usize,
    height: usize,
    components: usize,
    bpc: u32,
}

fn err(page: usize, message: impl Into<String>) -> PdfukeiError {
    PdfukeiError::Redact(format!("page {page}: {}", message.into()))
}

fn redact_message(error: PdfukeiError) -> String {
    match error {
        PdfukeiError::Redact(message) => message,
        other => other.to_string(),
    }
}

/// Upper bound for decoded page/image streams during redaction (about 512 MiB).
const MAX_DECOMPRESSED_BYTES: usize = 512 * 1024 * 1024;

/// Maximum nesting depth when following references for cleanup.
const MAX_OBJECT_NESTING_DEPTH: usize = 256;

/// Redact hidden-side image data for every left-only/right-only page target.
pub(crate) fn redact_pages(doc: &mut Document, targets: &[RedactPageTarget]) -> Result<()> {
    // Snapshot what was reachable before redaction. Afterwards, anything that
    // became unreachable from the trailer is part of the replaced resource
    // graph (old image, masks, content, nested XObject/Pattern dictionaries)
    // and must be removed because `Document::save` serializes all objects.
    let before = reachable_objects(doc);
    let mut candidates: Vec<ObjectId> = Vec::new();
    for target in targets {
        redact_page(doc, target, &mut candidates)?;
    }
    let after = reachable_objects(doc);
    for id in before.difference(&after) {
        doc.objects.remove(id);
    }
    for id in candidates {
        if !after.contains(&id) {
            doc.objects.remove(&id);
        }
    }
    Ok(())
}

fn redact_page(
    doc: &mut Document,
    target: &RedactPageTarget,
    candidates: &mut Vec<ObjectId>,
) -> Result<()> {
    let page_id = target.page_id;
    let page_number = target.page_number;

    let page_dict = doc
        .get_dictionary(page_id)
        .map_err(|e| err(page_number, format!("page dictionary unavailable: {e}")))?
        .clone();

    match page_dict.get(b"Annots") {
        Ok(Object::Array(items)) if items.is_empty() => {}
        Ok(_) => {
            return Err(err(
                page_number,
                "annotations are not supported yet for redaction",
            ));
        }
        Err(_) => {}
    }

    let (resources, old_resources_id) = page_resources(doc, page_id, page_number)?;
    let xobjects = resource_xobjects(doc, &resources, page_number)?;
    let content_ids = doc.get_page_contents(page_id);
    if content_ids.len() != 1 {
        return Err(err(
            page_number,
            format!(
                "expected a single content stream, found {}",
                content_ids.len()
            ),
        ));
    }
    let old_content_id = content_ids[0];
    let content_stream = doc
        .get_object(old_content_id)
        .map_err(|e| err(page_number, format!("content stream missing: {e}")))?
        .as_stream()
        .map_err(|e| err(page_number, format!("content stream invalid: {e}")))?
        .clone();
    let content_bytes = content_stream
        .decompressed_content_with_limit(MAX_DECOMPRESSED_BYTES)
        .map_err(|e| {
            err(
                page_number,
                format!("cannot decode page content (limit {MAX_DECOMPRESSED_BYTES} bytes): {e}"),
            )
        })?;
    let content = Content::decode(&content_bytes)
        .map_err(|e| err(page_number, format!("cannot parse page content: {e}")))?;

    let mut draws = parse_image_draws(&content.operations, page_number)?;
    ensure_no_pattern_or_soft_mask_resources(doc, &resources, page_number)?;

    // Always drop the page thumbnail (it can expose the hidden half).
    let mut new_page_dict = page_dict.clone();
    if let Some(Object::Reference(id)) = new_page_dict.remove(b"Thumb") {
        candidates.push(id);
    }

    if draws.is_empty() {
        if !xobjects.is_empty() {
            return Err(err(
                page_number,
                "page has /XObject resources but content draws no direct image; refusing silent success",
            ));
        }
        doc.objects
            .insert(page_id, Object::Dictionary(new_page_dict));
        return Ok(());
    }
    if draws.len() != 1 {
        return Err(err(
            page_number,
            format!(
                "page draws {} XObjects; only a single page-wide image is supported yet",
                draws.len()
            ),
        ));
    }
    let draw = draws.remove(0);
    let (old_image_id, old_image_stream) = lookup_xobject(doc, &xobjects, &draw.name, page_number)?;
    ensure_only_target_xobject(doc, &xobjects, &draw.name, old_image_id, page_number)?;
    if old_image_stream
        .dict
        .get(b"Subtype")
        .and_then(Object::as_name)
        .ok()
        != Some(b"Image")
    {
        return Err(err(
            page_number,
            format!(
                "XObject /{} is not an image",
                String::from_utf8_lossy(&draw.name)
            ),
        ));
    }

    let matrix = draw.transform;
    if matrix.b.abs() > 1e-6 || matrix.c.abs() > 1e-6 {
        return Err(err(
            page_number,
            "rotated/sheared image placement is not supported yet",
        ));
    }
    if matrix.a.abs() < 1e-9 || matrix.d.abs() < 1e-9 {
        return Err(err(page_number, "degenerate image placement matrix"));
    }
    let image_x0 = matrix.e.min(matrix.e + matrix.a);
    let image_x1 = matrix.e.max(matrix.e + matrix.a);
    let image_y0 = matrix.f.min(matrix.f + matrix.d);
    let image_y1 = matrix.f.max(matrix.f + matrix.d);
    let eps = 0.01;
    if image_x0 > target.original_box.x0 + eps
        || image_x1 < target.original_box.x1 - eps
        || image_y0 > target.original_box.y0 + eps
        || image_y1 < target.original_box.y1 - eps
    {
        return Err(err(
            page_number,
            "image does not cover the page; partial page placement is not supported yet",
        ));
    }

    let visible = visible_rect(matrix, target.kept_box, page_number)?;
    let (new_image_id, old_deps, crop_info) =
        redact_image_tree(doc, page_number, &old_image_stream, visible)?;
    candidates.extend(old_deps);
    if let Some(id) = old_image_id {
        candidates.push(id);
    }

    // Clone the resource dictionaries so other pages sharing them keep their
    // original objects.
    if let Some(id) = old_resources_id {
        candidates.push(id);
    }
    let mut new_xobjects = xobjects.clone();
    // Drop alternate names that point at the same old image so the old
    // stream cannot leak through an unused resource entry.
    if let Some(old_id) = old_image_id {
        let stale: Vec<Vec<u8>> = new_xobjects
            .iter()
            .filter(|(name, value)| {
                name.as_slice() != draw.name.as_slice()
                    && matches!(value, Object::Reference(id) if *id == old_id)
            })
            .map(|(name, _)| name.clone())
            .collect();
        for name in stale {
            new_xobjects.remove(&name);
        }
    }
    new_xobjects.set(draw.name.clone(), Object::Reference(new_image_id));
    let mut new_resources = resources.clone();
    new_resources.set("XObject", Object::Dictionary(new_xobjects));
    new_page_dict.set("Resources", Object::Dictionary(new_resources));

    // Rewrite the content stream only when the image dimensions changed
    // (cropping shifts/scales the placement; JPEG keeps its dimensions).
    if let Some(crop) = crop_info {
        let old_w = crop.old_width as f64;
        let old_h = crop.old_height as f64;
        let du = (crop.col_end - crop.col_start) as f64 / old_w;
        let dv = (crop.row_end - crop.row_start) as f64 / old_h;
        let u0 = crop.col_start as f64 / old_w;
        let v0 = 1.0 - crop.row_end as f64 / old_h;
        let scale = Matrix {
            a: du,
            b: 0.0,
            c: 0.0,
            d: dv,
            e: u0,
            f: v0,
        };
        let new_transform = Matrix::compose(matrix, scale);
        let inv = matrix
            .invert()
            .ok_or_else(|| err(page_number, "cannot invert image placement matrix"))?;
        let relative = Matrix::compose(inv, new_transform);
        let mut new_ops = Vec::with_capacity(content.operations.len() + 4);
        for (idx, op) in content.operations.iter().enumerate() {
            if idx == draw.op_index {
                new_ops.push(Operation::new("q", vec![]));
                new_ops.push(Operation::new(
                    "cm",
                    vec![
                        Object::Real(relative.a),
                        Object::Real(relative.b),
                        Object::Real(relative.c),
                        Object::Real(relative.d),
                        Object::Real(relative.e),
                        Object::Real(relative.f),
                    ],
                ));
                new_ops.push(op.clone());
                new_ops.push(Operation::new("Q", vec![]));
            } else {
                new_ops.push(op.clone());
            }
        }
        let encoded = Content {
            operations: new_ops,
        }
        .encode()
        .map_err(|e| err(page_number, format!("cannot encode page content: {e}")))?;
        let mut new_stream = Stream::new(Dictionary::new(), encoded);
        let _ = new_stream.compress();
        let new_content_id = doc.add_object(Object::Stream(new_stream));
        new_page_dict.set("Contents", Object::Reference(new_content_id));
        candidates.push(old_content_id);
    }

    doc.objects
        .insert(page_id, Object::Dictionary(new_page_dict));
    Ok(())
}

fn page_resources(
    doc: &Document,
    page_id: ObjectId,
    page_number: usize,
) -> Result<(Dictionary, Option<ObjectId>)> {
    let page = doc
        .get_dictionary(page_id)
        .map_err(|e| err(page_number, format!("cannot read page dictionary: {e}")))?;
    match page.get(b"Resources") {
        Ok(Object::Dictionary(dict)) => Ok((dict.clone(), None)),
        Ok(Object::Reference(id)) => {
            let dict = doc
                .get_dictionary(*id)
                .map_err(|e| err(page_number, format!("cannot read resources: {e}")))?
                .clone();
            Ok((dict, Some(*id)))
        }
        Ok(_) => Err(err(page_number, "invalid /Resources object")),
        Err(_) => Err(err(page_number, "page has no /Resources dictionary")),
    }
}

fn resource_xobjects(
    doc: &Document,
    resources: &Dictionary,
    page_number: usize,
) -> Result<Dictionary> {
    match resources.get(b"XObject") {
        Ok(Object::Dictionary(dict)) => Ok(dict.clone()),
        Ok(Object::Reference(id)) => {
            let dict = doc
                .get_dictionary(*id)
                .map_err(|e| err(page_number, format!("cannot read /XObject dictionary: {e}")))?;
            Ok(dict.clone())
        }
        Ok(_) => Err(err(page_number, "invalid /XObject dictionary")),
        Err(_) => Ok(Dictionary::new()),
    }
}

fn resolve_resource_dict(
    doc: &Document,
    resources: &Dictionary,
    key: &[u8],
    page_number: usize,
) -> Result<Option<Dictionary>> {
    match resources.get(key) {
        Err(_) => Ok(None),
        Ok(Object::Dictionary(dict)) => Ok(Some(dict.clone())),
        Ok(Object::Reference(id)) => {
            let obj = doc.get_object(*id).map_err(|e| {
                err(
                    page_number,
                    format!(
                        "cannot resolve /{} resources: {e}",
                        String::from_utf8_lossy(key)
                    ),
                )
            })?;
            obj.as_dict().map(|dict| Some(dict.clone())).map_err(|_| {
                err(
                    page_number,
                    format!(
                        "/{} resources is not a dictionary",
                        String::from_utf8_lossy(key)
                    ),
                )
            })
        }
        Ok(_) => Err(err(
            page_number,
            format!(
                "/{} resources is not a dictionary",
                String::from_utf8_lossy(key)
            ),
        )),
    }
}

fn ensure_no_pattern_or_soft_mask_resources(
    doc: &Document,
    resources: &Dictionary,
    page_number: usize,
) -> Result<()> {
    if let Some(patterns) = resolve_resource_dict(doc, resources, b"Pattern", page_number)?
        && !patterns.is_empty()
    {
        return Err(err(
            page_number,
            "pattern resources are not supported yet for hidden-side redaction",
        ));
    }
    if let Some(states) = resolve_resource_dict(doc, resources, b"ExtGState", page_number)? {
        for (name, value) in states.iter() {
            let resolved = match value {
                Object::Reference(id) => doc.get_object(*id).map_err(|e| {
                    err(
                        page_number,
                        format!(
                            "cannot resolve ExtGState /{}: {e}",
                            String::from_utf8_lossy(name)
                        ),
                    )
                })?,
                other => other,
            };
            if let Ok(dict) = resolved.as_dict()
                && let Ok(smask) = dict.get(b"SMask")
            {
                let disabled = matches!(smask, Object::Name(n) if n.as_slice() == b"None");
                if !disabled {
                    return Err(err(
                        page_number,
                        format!(
                            "ExtGState /{} uses a soft mask; not supported yet for hidden-side redaction",
                            String::from_utf8_lossy(name)
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn ensure_only_target_xobject(
    doc: &Document,
    xobjects: &Dictionary,
    target_name: &[u8],
    old_image_id: Option<ObjectId>,
    page_number: usize,
) -> Result<()> {
    for (name, value) in xobjects.iter() {
        if name.as_slice() == target_name {
            continue;
        }
        let same_old_image = old_image_id.is_some_and(|id| {
            if matches!(value, Object::Reference(actual) if *actual == id) {
                return true;
            }
            let resolved = match value {
                Object::Reference(actual) => doc.get_object(*actual).ok(),
                other => Some(other),
            };
            matches!(resolved, Some(Object::Reference(actual)) if *actual == id)
        });
        if same_old_image {
            continue;
        }
        return Err(err(
            page_number,
            format!(
                "additional XObject resource /{} is not supported yet for hidden-side redaction",
                String::from_utf8_lossy(name)
            ),
        ));
    }
    Ok(())
}

fn lookup_xobject(
    doc: &Document,
    xobjects: &Dictionary,
    name: &[u8],
    page_number: usize,
) -> Result<(Option<ObjectId>, Stream)> {
    let obj = xobjects.get(name).map_err(|_| {
        err(
            page_number,
            format!("resource /{} not found", String::from_utf8_lossy(name)),
        )
    })?;
    match obj {
        Object::Reference(id) => {
            let stream = doc
                .get_object(*id)
                .map_err(|e| err(page_number, format!("XObject missing: {e}")))?
                .as_stream()
                .map_err(|e| err(page_number, format!("XObject is not a stream: {e}")))?
                .clone();
            Ok((Some(*id), stream))
        }
        Object::Stream(stream) => Ok((None, stream.clone())),
        _ => Err(err(
            page_number,
            format!(
                "resource /{} is not a stream",
                String::from_utf8_lossy(name)
            ),
        )),
    }
}

fn parse_image_draws(ops: &[Operation], page_number: usize) -> Result<Vec<ImageDraw>> {
    let mut stack: Vec<Matrix> = Vec::new();
    let mut ctm = Matrix::identity();
    let mut draws = Vec::new();
    for (idx, op) in ops.iter().enumerate() {
        match op.operator.as_str() {
            "q" => stack.push(ctm),
            "Q" => {
                if let Some(prev) = stack.pop() {
                    ctm = prev;
                }
            }
            "cm" => {
                let m = matrix_from_operands(&op.operands)
                    .ok_or_else(|| err(page_number, "invalid cm operands"))?;
                ctm = Matrix::compose(ctm, m);
            }
            "Tj" | "TJ" | "'" | "\"" => {
                return Err(err(
                    page_number,
                    "page has existing text operators; hidden-side text redaction is not supported yet",
                ));
            }
            "BI" => {
                return Err(err(page_number, "inline images are not supported yet"));
            }
            "Do" => {
                let name = op
                    .operands
                    .first()
                    .and_then(|o| o.as_name().ok())
                    .ok_or_else(|| err(page_number, "invalid Do operand"))?
                    .to_vec();
                draws.push(ImageDraw {
                    op_index: idx,
                    name,
                    transform: ctm,
                });
            }
            _ => {}
        }
    }
    Ok(draws)
}

fn matrix_from_operands(operands: &[Object]) -> Option<Matrix> {
    if operands.len() != 6 {
        return None;
    }
    let mut v = [0.0f64; 6];
    for (slot, obj) in v.iter_mut().zip(operands) {
        *slot = match obj {
            Object::Integer(i) => *i as f64,
            Object::Real(f) => *f,
            _ => return None,
        };
    }
    Some(Matrix {
        a: v[0],
        b: v[1],
        c: v[2],
        d: v[3],
        e: v[4],
        f: v[5],
    })
}

fn visible_rect(matrix: Matrix, kept: PdfRect, page_number: usize) -> Result<VisibleRect> {
    let ux0 = (kept.x0 - matrix.e) / matrix.a;
    let ux1 = (kept.x1 - matrix.e) / matrix.a;
    let (u0, u1) = if ux0 <= ux1 { (ux0, ux1) } else { (ux1, ux0) };
    let ty0 = 1.0 - (kept.y0 - matrix.f) / matrix.d;
    let ty1 = 1.0 - (kept.y1 - matrix.f) / matrix.d;
    let (t0, t1) = if ty0 <= ty1 { (ty0, ty1) } else { (ty1, ty0) };
    let clamp = |v: f64| v.clamp(0.0, 1.0);
    let visible = VisibleRect {
        u0: clamp(u0),
        u1: clamp(u1),
        t0: clamp(t0),
        t1: clamp(t1),
    };
    if visible.u1 - visible.u0 <= 1e-9 || visible.t1 - visible.t0 <= 1e-9 {
        return Err(err(
            page_number,
            "visible image area is empty after mapping the kept CropBox",
        ));
    }
    Ok(visible)
}

fn filter_names(dict: &Dictionary) -> Result<Vec<Vec<u8>>> {
    match dict.get(b"Filter") {
        Err(_) => Ok(Vec::new()),
        Ok(Object::Name(name)) => Ok(vec![name.clone()]),
        Ok(Object::Array(items)) => items
            .iter()
            .map(|obj| {
                obj.as_name()
                    .map(|n| n.to_vec())
                    .map_err(|_| PdfukeiError::Redact("invalid image /Filter entry".to_string()))
            })
            .collect(),
        Ok(_) => Err(PdfukeiError::Redact("invalid image /Filter".to_string())),
    }
}

fn is_generic_filter(name: &[u8]) -> bool {
    matches!(
        name,
        b"FlateDecode"
            | b"Fl"
            | b"LZWDecode"
            | b"LZW"
            | b"RunLengthDecode"
            | b"RL"
            | b"ASCII85Decode"
            | b"A85"
            | b"ASCIIHexDecode"
            | b"AHx"
    )
}

fn image_kind(dict: &Dictionary) -> Result<ImageKind> {
    let filters = filter_names(dict)?;
    if filters.is_empty() {
        return Ok(ImageKind::Generic);
    }
    if filters.iter().all(|f| is_generic_filter(f)) {
        return Ok(ImageKind::Generic);
    }
    if filters.len() == 1 {
        return match filters[0].as_slice() {
            b"DCTDecode" | b"DCT" => Ok(ImageKind::Jpeg),
            b"CCITTFaxDecode" | b"CCF" => Ok(ImageKind::Ccitt),
            other => Err(PdfukeiError::Redact(format!(
                "unsupported image filter /{}",
                String::from_utf8_lossy(other)
            ))),
        };
    }
    Err(PdfukeiError::Redact(
        "unsupported combined image filter chain".to_string(),
    ))
}

fn dict_usize(dict: &Dictionary, key: &[u8]) -> Result<usize> {
    match dict.get(key) {
        Ok(Object::Integer(i)) if *i > 0 => Ok(*i as usize),
        Ok(Object::Real(f)) if *f > 0.0 => Ok(*f as usize),
        _ => Err(PdfukeiError::Redact(format!(
            "missing or invalid /{}",
            String::from_utf8_lossy(key)
        ))),
    }
}

fn image_spec(doc: &Document, dict: &Dictionary) -> Result<ImageSpec> {
    let width = dict_usize(dict, b"Width")?;
    let height = dict_usize(dict, b"Height")?;
    let image_mask = matches!(dict.get(b"ImageMask"), Ok(Object::Boolean(true)));
    let bpc = if image_mask {
        1
    } else {
        dict.get(b"BitsPerComponent")
            .ok()
            .and_then(|o| match o {
                Object::Integer(i) => Some(*i),
                _ => None,
            })
            .unwrap_or(8) as u32
    };
    if image_mask {
        return Ok(ImageSpec {
            width,
            height,
            components: 1,
            bpc: 1,
        });
    }
    let cs = dict
        .get(b"ColorSpace")
        .map_err(|_| PdfukeiError::Redact("image has no /ColorSpace".to_string()))?;
    let components = color_components(doc, cs)?;
    if !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
        return Err(PdfukeiError::Redact(format!(
            "unsupported BitsPerComponent {bpc}"
        )));
    }
    Ok(ImageSpec {
        width,
        height,
        components,
        bpc,
    })
}

fn deref_object<'a>(doc: &'a Document, obj: &'a Object) -> &'a Object {
    match obj {
        Object::Reference(id) => doc.get_object(*id).unwrap_or(obj),
        other => other,
    }
}

fn color_components(doc: &Document, obj: &Object) -> Result<usize> {
    let resolved = deref_object(doc, obj);
    match resolved {
        Object::Name(name) => color_space_name_components(name),
        Object::Array(items) => {
            let first = items
                .first()
                .and_then(|o| deref_object(doc, o).as_name().ok())
                .ok_or_else(|| PdfukeiError::Redact("invalid /ColorSpace array".to_string()))?;
            match first {
                b"Indexed" | b"I" | b"Separation" => Ok(1),
                b"ICCBased" => items
                    .get(1)
                    .and_then(|o| deref_object(doc, o).as_dict().ok())
                    .and_then(|d| d.get(b"N").ok())
                    .and_then(|o| o.as_i64().ok())
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| PdfukeiError::Redact("invalid ICCBased /N".to_string())),
                b"DeviceN" => items
                    .get(1)
                    .and_then(|o| deref_object(doc, o).as_array().ok())
                    .map(|a| a.len())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| PdfukeiError::Redact("invalid DeviceN names".to_string())),
                b"CalGray" => Ok(1),
                b"CalRGB" | b"Lab" => Ok(3),
                other => color_space_name_components(other),
            }
        }
        _ => Err(PdfukeiError::Redact(
            "unsupported /ColorSpace object".to_string(),
        )),
    }
}

fn color_space_name_components(name: &[u8]) -> Result<usize> {
    match name {
        b"DeviceGray" | b"G" | b"CalGray" => Ok(1),
        b"DeviceRGB" | b"RGB" | b"CalRGB" | b"Lab" => Ok(3),
        b"DeviceCMYK" | b"CMYK" => Ok(4),
        other => Err(PdfukeiError::Redact(format!(
            "unsupported /ColorSpace /{}",
            String::from_utf8_lossy(other)
        ))),
    }
}

fn read_sample(row: &[u8], index: usize, bpc: u32) -> u16 {
    match bpc {
        8 => row.get(index).copied().unwrap_or(0) as u16,
        16 => {
            let p = index * 2;
            let hi = row.get(p).copied().unwrap_or(0);
            let lo = row.get(p + 1).copied().unwrap_or(0);
            u16::from_be_bytes([hi, lo])
        }
        bits => {
            let bit_start = index * bits as usize;
            let mut value = 0u16;
            for b in 0..bits as usize {
                let bit = bit_start + b;
                let byte = row.get(bit / 8).copied().unwrap_or(0);
                let v = (byte >> (7 - (bit % 8))) & 1;
                value = (value << 1) | v as u16;
            }
            value
        }
    }
}

fn write_sample(row: &mut [u8], index: usize, value: u16, bpc: u32) {
    match bpc {
        8 => {
            if let Some(slot) = row.get_mut(index) {
                *slot = value as u8;
            }
        }
        16 => {
            let p = index * 2;
            if p + 1 < row.len() {
                let bytes = value.to_be_bytes();
                row[p] = bytes[0];
                row[p + 1] = bytes[1];
            }
        }
        bits => {
            let bit_start = index * bits as usize;
            for b in 0..bits as usize {
                let bit = bit_start + b;
                if bit / 8 < row.len() {
                    let bit_val = ((value >> (bits as usize - 1 - b)) & 1) as u8;
                    let mask = 1u8 << (7 - (bit % 8));
                    if bit_val != 0 {
                        row[bit / 8] |= mask;
                    } else {
                        row[bit / 8] &= !mask;
                    }
                }
            }
        }
    }
}

fn row_bytes(width: usize, spec: &ImageSpec) -> usize {
    (width * spec.components * spec.bpc as usize).div_ceil(8)
}

fn pixel_crop_bounds(
    visible: VisibleRect,
    width: usize,
    height: usize,
) -> (usize, usize, usize, usize) {
    let eps = 1e-6;
    let col_start = (visible.u0 * width as f64 - eps).ceil().max(0.0) as usize;
    let col_end = (visible.u1 * width as f64 + eps)
        .floor()
        .clamp(0.0, width as f64) as usize;
    let row_start = (visible.t0 * height as f64 - eps).ceil().max(0.0) as usize;
    let row_end = (visible.t1 * height as f64 + eps)
        .floor()
        .clamp(0.0, height as f64) as usize;
    (
        col_start.min(width),
        col_end.min(width),
        row_start.min(height),
        row_end.min(height),
    )
}

/// Rewrite raw samples: either crop to the fully-visible rectangle or keep
/// dimensions and blank pixels whose centers lie in the hidden region.
fn rewrite_generic_samples(
    raw: &[u8],
    spec: &ImageSpec,
    visible: VisibleRect,
    crop: bool,
    page_number: usize,
) -> Result<(Vec<u8>, Option<CropInfo>)> {
    let old_rb = row_bytes(spec.width, spec);
    if raw.len() < old_rb * spec.height {
        return Err(err(
            page_number,
            format!(
                "image stream is shorter than expected ({} < {})",
                raw.len(),
                old_rb * spec.height
            ),
        ));
    }
    if crop {
        let (cs, ce, rs, re) = pixel_crop_bounds(visible, spec.width, spec.height);
        if ce <= cs || re <= rs {
            return Err(err(
                page_number,
                "no fully-visible image pixels remain after cropping",
            ));
        }
        let new_w = ce - cs;
        let new_h = re - rs;
        let new_rb = row_bytes(new_w, spec);
        let mut out = vec![0u8; new_rb * new_h];
        for y in 0..new_h {
            let src_row = &raw[(rs + y) * old_rb..(rs + y + 1) * old_rb];
            let dst_row = &mut out[y * new_rb..(y + 1) * new_rb];
            for x in 0..new_w {
                for c in 0..spec.components {
                    let src_idx = (cs + x) * spec.components + c;
                    let dst_idx = x * spec.components + c;
                    let value = read_sample(src_row, src_idx, spec.bpc);
                    write_sample(dst_row, dst_idx, value, spec.bpc);
                }
            }
        }
        Ok((
            out,
            Some(CropInfo {
                old_width: spec.width,
                old_height: spec.height,
                col_start: cs,
                col_end: ce,
                row_start: rs,
                row_end: re,
            }),
        ))
    } else {
        let mut out = raw[..old_rb * spec.height].to_vec();
        for y in 0..spec.height {
            let t = (y as f64 + 0.5) / spec.height as f64;
            let row = &mut out[y * old_rb..(y + 1) * old_rb];
            for x in 0..spec.width {
                let u = (x as f64 + 0.5) / spec.width as f64;
                if !visible.contains_center(u, t) {
                    for c in 0..spec.components {
                        write_sample(row, x * spec.components + c, 0, spec.bpc);
                    }
                }
            }
        }
        Ok((out, None))
    }
}

fn redact_generic_stream(
    doc: &Document,
    stream: &Stream,
    visible: VisibleRect,
    crop: bool,
    page_number: usize,
) -> Result<(Stream, Option<CropInfo>)> {
    let spec = image_spec(doc, &stream.dict).map_err(|e| err(page_number, redact_message(e)))?;
    let raw = stream
        .decompressed_content_with_limit(MAX_DECOMPRESSED_BYTES)
        .map_err(|e| {
            err(
                page_number,
                format!("cannot decode image data (limit {MAX_DECOMPRESSED_BYTES} bytes): {e}"),
            )
        })?;
    let (new_raw, crop_info) = rewrite_generic_samples(&raw, &spec, visible, crop, page_number)?;
    let mut new_stream = stream.clone();
    if let Some(info) = crop_info {
        new_stream
            .dict
            .set("Width", (info.col_end - info.col_start) as i64);
        new_stream
            .dict
            .set("Height", (info.row_end - info.row_start) as i64);
    }
    new_stream.set_plain_content(new_raw);
    let _ = new_stream.compress();
    Ok((new_stream, crop_info))
}

fn ccitt_redact_stream(
    doc: &Document,
    stream: &Stream,
    visible: VisibleRect,
    crop: bool,
    page_number: usize,
) -> Result<(Stream, Option<CropInfo>)> {
    let width = dict_usize(&stream.dict, b"Width")
        .map_err(|e| err(page_number, format!("CCITT image: {e}")))?;
    let height = dict_usize(&stream.dict, b"Height")
        .map_err(|e| err(page_number, format!("CCITT image: {e}")))?;
    if width > u32::MAX as usize || height > u32::MAX as usize {
        return Err(err(page_number, "CCITT image is too large"));
    }
    let decode_parms = match stream.dict.get(b"DecodeParms") {
        Ok(Object::Dictionary(d)) => Some(d.clone()),
        Ok(Object::Reference(id)) => {
            let dict = doc
                .get_dictionary(*id)
                .map_err(|e| err(page_number, format!("cannot read CCITT DecodeParms: {e}")))?;
            Some(dict.clone())
        }
        Ok(_) | Err(_) => None,
    };
    let k = decode_parms
        .as_ref()
        .and_then(|d| d.get(b"K").ok())
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0);
    if k >= 0 {
        return Err(err(page_number, "only CCITT Group 4 (K < 0) is supported"));
    }
    if let Some(parms) = &decode_parms {
        if matches!(parms.get(b"EndOfLine"), Ok(Object::Boolean(true))) {
            return Err(err(
                page_number,
                "CCITT DecodeParms /EndOfLine true is not supported",
            ));
        }
        if matches!(parms.get(b"EncodedByteAlign"), Ok(Object::Boolean(true))) {
            return Err(err(
                page_number,
                "CCITT DecodeParms /EncodedByteAlign true is not supported",
            ));
        }
        if matches!(parms.get(b"EndOfBlock"), Ok(Object::Boolean(false))) {
            return Err(err(
                page_number,
                "CCITT DecodeParms /EndOfBlock false is not supported",
            ));
        }
        if let Ok(Object::Integer(damaged)) = parms.get(b"DamagedRowsBeforeError")
            && *damaged != 0
        {
            return Err(err(
                page_number,
                "CCITT DecodeParms /DamagedRowsBeforeError is not supported",
            ));
        }
    }
    let mut rows: Vec<Vec<bool>> = Vec::with_capacity(height);
    let decoded = fax::decoder::decode_g4(
        stream.content.iter().copied(),
        width as u32,
        Some(height as u32),
        |transitions| {
            let row: Vec<bool> = fax::decoder::pels(transitions, width as u32)
                .map(|c| matches!(c, fax::Color::Black))
                .collect();
            rows.push(row);
        },
    );
    if decoded.is_none() || rows.len() != height {
        return Err(err(page_number, "cannot decode CCITT G4 image data"));
    }

    let (new_w, new_h, crop_info) = if crop {
        let (cs, ce, rs, re) = pixel_crop_bounds(visible, width, height);
        if ce <= cs || re <= rs {
            return Err(err(
                page_number,
                "no fully-visible CCITT pixels remain after cropping",
            ));
        }
        let mut cropped = Vec::with_capacity(re - rs);
        for row in &rows[rs..re] {
            cropped.push(row[cs..ce].to_vec());
        }
        (
            ce - cs,
            re - rs,
            Some(CropInfo {
                old_width: width,
                old_height: height,
                col_start: cs,
                col_end: ce,
                row_start: rs,
                row_end: re,
            }),
        )
    } else {
        let mut modified = rows.clone();
        for (y, row) in modified.iter_mut().enumerate() {
            let t = (y as f64 + 0.5) / height as f64;
            for (x, bit) in row.iter_mut().enumerate() {
                let u = (x as f64 + 0.5) / width as f64;
                if !visible.contains_center(u, t) {
                    *bit = false;
                }
            }
        }
        rows = modified;
        (width, height, None)
    };

    let mut encoder = fax::encoder::Encoder::new(fax::VecWriter::new());
    for row in rows {
        let pels = row.into_iter().map(|black| {
            if black {
                fax::Color::Black
            } else {
                fax::Color::White
            }
        });
        encoder
            .encode_line(pels, new_w as u32)
            .map_err(|_| err(page_number, "cannot encode CCITT G4 image data"))?;
    }
    let writer = encoder
        .finish()
        .map_err(|_| err(page_number, "cannot finish CCITT G4 encoding"))?;
    let bytes = writer.finish();

    let mut new_stream = stream.clone();
    new_stream.dict.set("Width", new_w as i64);
    new_stream.dict.set("Height", new_h as i64);
    let mut new_parms = Dictionary::new();
    new_parms.set("K", -1i64);
    new_parms.set("Columns", new_w as i64);
    new_parms.set("Rows", new_h as i64);
    if let Some(old) = &decode_parms
        && old.has(b"BlackIs1")
    {
        new_parms.set("BlackIs1", old.get(b"BlackIs1").unwrap().clone());
    }
    new_stream
        .dict
        .set("DecodeParms", Object::Dictionary(new_parms));
    new_stream.set_content(bytes);
    Ok((new_stream, crop_info))
}

// ---------------------------------------------------------------------------
// JPEG baseline redaction
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct JpegComponentMeta {
    id: u8,
    h: usize,
    v: usize,
    quant: [u16; 64], // natural order (row*8+col)
}

struct JpegMeta {
    width: usize,
    height: usize,
    components: Vec<JpegComponentMeta>,
}

// Natural flat index (row*8+col) for zigzag scan position k.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

fn parse_jpeg_meta(jpeg: &[u8]) -> Result<JpegMeta> {
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return Err(PdfukeiError::Redact("not a JPEG stream".to_string()));
    }
    let mut quant: [Option<[u16; 64]>; 4] = [None; 4];
    let mut sampling: Vec<(u8, usize, usize, usize)> = Vec::new();
    let mut width = 0usize;
    let mut height = 0usize;
    let mut pos = 2usize;
    while pos + 1 < jpeg.len() {
        if jpeg[pos] != 0xFF {
            pos += 1;
            continue;
        }
        while pos < jpeg.len() && jpeg[pos] == 0xFF {
            pos += 1;
        }
        if pos >= jpeg.len() {
            break;
        }
        let marker = jpeg[pos];
        pos += 1;
        if marker == 0xD8 || marker == 0xD9 || (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            continue;
        }
        if pos + 2 > jpeg.len() {
            return Err(PdfukeiError::Redact("truncated JPEG marker".to_string()));
        }
        let len = u16::from_be_bytes([jpeg[pos], jpeg[pos + 1]]) as usize;
        if len < 2 || pos + len > jpeg.len() {
            return Err(PdfukeiError::Redact("truncated JPEG segment".to_string()));
        }
        let seg = &jpeg[pos + 2..pos + len];
        match marker {
            0xC0 | 0xC1 => {
                if seg.len() < 6 {
                    return Err(PdfukeiError::Redact("truncated JPEG SOF".to_string()));
                }
                height = u16::from_be_bytes([seg[1], seg[2]]) as usize;
                width = u16::from_be_bytes([seg[3], seg[4]]) as usize;
                let n = seg[5] as usize;
                if seg.len() < 6 + 3 * n {
                    return Err(PdfukeiError::Redact(
                        "truncated JPEG SOF components".to_string(),
                    ));
                }
                sampling.clear();
                for i in 0..n {
                    let id = seg[6 + 3 * i];
                    let hv = seg[7 + 3 * i];
                    let h = (hv >> 4) as usize;
                    let v = (hv & 0x0F) as usize;
                    let tq = seg[8 + 3 * i] as usize;
                    if h == 0 || v == 0 || tq >= 4 {
                        return Err(PdfukeiError::Redact(
                            "invalid JPEG sampling factor".to_string(),
                        ));
                    }
                    sampling.push((id, h, v, tq));
                }
            }
            0xC2 | 0xC3 | 0xC5 | 0xC6 | 0xC7 | 0xC9 | 0xCA | 0xCB | 0xCD | 0xCE | 0xCF => {
                return Err(PdfukeiError::Redact(
                    "progressive/lossless/arithmetic JPEG is not supported".to_string(),
                ));
            }
            0xDB => {
                let mut p = 0usize;
                while p < seg.len() {
                    let pq_tq = seg[p];
                    p += 1;
                    let pq = pq_tq >> 4;
                    let tq = (pq_tq & 0x0F) as usize;
                    if tq >= 4 {
                        return Err(PdfukeiError::Redact(
                            "invalid JPEG DQT table id".to_string(),
                        ));
                    }
                    let mut table = [0u16; 64];
                    if pq == 0 {
                        if p + 64 > seg.len() {
                            return Err(PdfukeiError::Redact("truncated JPEG DQT".to_string()));
                        }
                        for (k, slot) in table.iter_mut().enumerate() {
                            *slot = seg[p + k] as u16;
                        }
                        p += 64;
                    } else if pq == 1 {
                        if p + 128 > seg.len() {
                            return Err(PdfukeiError::Redact("truncated JPEG DQT".to_string()));
                        }
                        for (k, slot) in table.iter_mut().enumerate() {
                            *slot = u16::from_be_bytes([seg[p + 2 * k], seg[p + 2 * k + 1]]);
                        }
                        p += 128;
                    } else {
                        return Err(PdfukeiError::Redact(
                            "unsupported JPEG DQT precision".to_string(),
                        ));
                    }
                    quant[tq] = Some(table);
                }
            }
            0xDA => break,
            _ => {}
        }
        pos += len;
    }
    if width == 0 || height == 0 || sampling.is_empty() {
        return Err(PdfukeiError::Redact(
            "JPEG lacks a baseline SOF frame".to_string(),
        ));
    }
    let mut components = Vec::with_capacity(sampling.len());
    for (id, h, v, tq) in sampling {
        let table = quant[tq].ok_or_else(|| {
            PdfukeiError::Redact(format!(
                "JPEG component {id} references a missing DQT table"
            ))
        })?;
        // DQT stores values in zigzag order; keep coefficient index natural.
        let mut natural = [0u16; 64];
        for (k, value) in table.iter().enumerate() {
            natural[ZIGZAG[k]] = *value;
        }
        components.push(JpegComponentMeta {
            id,
            h,
            v,
            quant: natural,
        });
    }
    Ok(JpegMeta {
        width,
        height,
        components,
    })
}

fn cos_table() -> [[f64; 8]; 8] {
    let mut table = [[0.0f64; 8]; 8];
    for u in 0..8 {
        for x in 0..8 {
            let angle = ((2 * x + 1) as f64) * (u as f64) * std::f64::consts::PI / 16.0;
            table[u][x] = angle.cos();
        }
    }
    table
}

fn c_factor(u: usize) -> f64 {
    if u == 0 { 1.0 / 2f64.sqrt() } else { 1.0 }
}

fn idct_block(coeff: &[i16; 64], quant: &[u16; 64], cos: &[[f64; 8]; 8]) -> [[u8; 8]; 8] {
    let mut out = [[0u8; 8]; 8];
    for y in 0..8 {
        for x in 0..8 {
            let mut sum = 0.0f64;
            for v in 0..8 {
                for u in 0..8 {
                    let idx = v * 8 + u;
                    let deq = coeff[idx] as f64 * quant[idx] as f64;
                    sum += c_factor(u) * c_factor(v) * deq * cos[u][x] * cos[v][y];
                }
            }
            out[y][x] = (sum / 4.0 + 128.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn fdct_quantize(pixels: &[[u8; 8]; 8], quant: &[u16; 64], cos: &[[f64; 8]; 8]) -> [i16; 64] {
    let mut coeff = [0i16; 64];
    for v in 0..8 {
        for u in 0..8 {
            let mut sum = 0.0f64;
            for y in 0..8 {
                for x in 0..8 {
                    sum += (pixels[y][x] as f64 - 128.0) * cos[u][x] * cos[v][y];
                }
            }
            let value = 0.25 * c_factor(u) * c_factor(v) * sum;
            let q = quant[v * 8 + u].max(1) as f64;
            let scaled = value / q;
            let rounded = if scaled >= 0.0 {
                (scaled + 0.5).floor()
            } else {
                -((-scaled + 0.5).floor())
            };
            coeff[v * 8 + u] = rounded.clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        }
    }
    coeff
}

fn block_vec_index(bx: usize, by: usize, h: usize, v: usize, mcu_cols: usize) -> usize {
    let mcu_x = bx / h;
    let mcu_y = by / v;
    (mcu_y * mcu_cols + mcu_x) * (h * v) + (by % v) * h + (bx % h)
}

fn redact_jpeg_coefficients(
    jpeg: &[u8],
    visible: VisibleRect,
    page_number: usize,
) -> Result<Vec<u8>> {
    dct_inspect(jpeg).map_err(|e| err(page_number, format!("unsupported JPEG image: {e}")))?;
    let meta = parse_jpeg_meta(jpeg).map_err(|e| err(page_number, redact_message(e)))?;
    let mut coeffs: JpegCoefficients = read_coefficients(jpeg)
        .map_err(|e| err(page_number, format!("cannot read JPEG coefficients: {e}")))?;
    if coeffs.components.len() != meta.components.len() {
        return Err(err(page_number, "JPEG component count mismatch"));
    }
    let max_h = meta.components.iter().map(|c| c.h).max().unwrap_or(1);
    let max_v = meta.components.iter().map(|c| c.v).max().unwrap_or(1);
    let mcu_cols = meta.width.div_ceil(max_h * 8);
    let mcu_rows = meta.height.div_ceil(max_v * 8);
    let x0f = visible.u0 * meta.width as f64;
    let x1f = visible.u1 * meta.width as f64;
    let y0f = visible.t0 * meta.height as f64;
    let y1f = visible.t1 * meta.height as f64;
    let cos = cos_table();
    let eps = 1e-6;

    let mut boundary_blocks: Vec<(usize, usize)> = Vec::new();

    for (ci, spec) in meta.components.iter().enumerate() {
        let comp = &mut coeffs.components[ci];
        if comp.id != spec.id {
            return Err(err(page_number, "JPEG component id mismatch"));
        }
        let h = spec.h;
        let v = spec.v;
        let block_cols = mcu_cols * h;
        let block_rows = mcu_rows * v;
        if comp.blocks.len() != block_cols * block_rows {
            return Err(err(
                page_number,
                format!(
                    "JPEG component block count mismatch ({} != {})",
                    comp.blocks.len(),
                    block_cols * block_rows
                ),
            ));
        }
        let block_w_full = (max_h as f64 / h as f64) * 8.0;
        let block_h_full = (max_v as f64 / v as f64) * 8.0;
        for by in 0..block_rows {
            for bx in 0..block_cols {
                let fx0 = bx as f64 * block_w_full;
                let fx1 = (bx + 1) as f64 * block_w_full;
                let fy0 = by as f64 * block_h_full;
                let fy1 = (by + 1) as f64 * block_h_full;
                let overlap =
                    fx1 > x0f + eps && fx0 < x1f - eps && fy1 > y0f + eps && fy0 < y1f - eps;
                let idx = block_vec_index(bx, by, h, v, mcu_cols);
                if !overlap {
                    comp.blocks[idx] = [0i16; 64];
                    continue;
                }
                let fully_visible =
                    fx0 >= x0f - eps && fx1 <= x1f + eps && fy0 >= y0f - eps && fy1 <= y1f + eps;
                if fully_visible {
                    continue;
                }
                // Boundary block: reconstruct pixels, replace hidden samples
                // with copies of visible samples, forward DCT and quantize.
                let original = comp.blocks[idx];
                let pixels = idct_block(&original, &spec.quant, &cos);
                let mut visible_samples: Vec<(usize, usize, u8)> = Vec::new();
                for y in 0..8 {
                    for x in 0..8 {
                        // Compare in full-resolution coordinates (component
                        // sample centers scale by max_h/h).
                        let full_cx = ((bx * 8 + x) as f64 + 0.5) * max_h as f64 / h as f64;
                        let full_cy = ((by * 8 + y) as f64 + 0.5) * max_v as f64 / v as f64;
                        let is_visible = full_cx >= x0f - eps
                            && full_cx <= x1f + eps
                            && full_cy >= y0f - eps
                            && full_cy <= y1f + eps;
                        if is_visible {
                            visible_samples.push((x, y, pixels[y][x]));
                        }
                    }
                }
                if visible_samples.is_empty() {
                    comp.blocks[idx] = [0i16; 64];
                    continue;
                }
                let mut modified = pixels;
                for y in 0..8 {
                    for x in 0..8 {
                        let full_cx = ((bx * 8 + x) as f64 + 0.5) * max_h as f64 / h as f64;
                        let full_cy = ((by * 8 + y) as f64 + 0.5) * max_v as f64 / v as f64;
                        let is_visible = full_cx >= x0f - eps
                            && full_cx <= x1f + eps
                            && full_cy >= y0f - eps
                            && full_cy <= y1f + eps;
                        if !is_visible {
                            let (nx, ny, val) = *visible_samples
                                .iter()
                                .min_by_key(|(vx, vy, _)| {
                                    let dx = *vx as isize - x as isize;
                                    let dy = *vy as isize - y as isize;
                                    dx * dx + dy * dy
                                })
                                .expect("visible_samples is non-empty");
                            let _ = (nx, ny);
                            modified[y][x] = val;
                        }
                    }
                }
                comp.blocks[idx] = fdct_quantize(&modified, &spec.quant, &cos);
                boundary_blocks.push((ci, idx));
            }
        }
    }

    match write_coefficients(jpeg, &coeffs) {
        Ok(bytes) => Ok(bytes),
        Err(first_err) => {
            // Fallback: zero the boundary blocks if the original Huffman tables
            // cannot represent a recomputed coefficient.
            let mut fallback = coeffs.clone();
            for (ci, idx) in &boundary_blocks {
                fallback.components[*ci].blocks[*idx] = [0i16; 64];
            }
            write_coefficients(jpeg, &fallback).map_err(|_| {
                err(
                    page_number,
                    format!("cannot re-encode JPEG coefficients: {first_err}"),
                )
            })
        }
    }
}

fn strip_jpeg_metadata_segments(jpeg: &[u8]) -> Result<Vec<u8>> {
    if jpeg.len() < 2 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return Err(PdfukeiError::Redact("not a JPEG stream".to_string()));
    }
    let mut out = Vec::with_capacity(jpeg.len());
    out.extend_from_slice(&jpeg[..2]);
    let mut pos = 2usize;
    while pos < jpeg.len() {
        if jpeg[pos] != 0xFF {
            return Err(PdfukeiError::Redact(
                "malformed JPEG marker stream".to_string(),
            ));
        }
        let marker_start = pos;
        while pos < jpeg.len() && jpeg[pos] == 0xFF {
            pos += 1;
        }
        if pos >= jpeg.len() {
            return Err(PdfukeiError::Redact("truncated JPEG marker".to_string()));
        }
        let marker = jpeg[pos];
        pos += 1;
        if marker == 0xD9 {
            out.extend_from_slice(&jpeg[marker_start..pos]);
            break;
        }
        if marker == 0xD8 || (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            out.extend_from_slice(&jpeg[marker_start..pos]);
            continue;
        }
        if pos + 2 > jpeg.len() {
            return Err(PdfukeiError::Redact("truncated JPEG segment".to_string()));
        }
        let len = u16::from_be_bytes([jpeg[pos], jpeg[pos + 1]]) as usize;
        if len < 2 || pos + len > jpeg.len() {
            return Err(PdfukeiError::Redact("truncated JPEG segment".to_string()));
        }
        let seg_end = pos + len;
        let is_metadata = (0xE0..=0xEF).contains(&marker) || marker == 0xFE;
        if !is_metadata {
            out.extend_from_slice(&jpeg[marker_start..seg_end]);
        }
        if marker == 0xDA {
            out.extend_from_slice(&jpeg[seg_end..]);
            break;
        }
        pos = seg_end;
    }
    Ok(out)
}

fn redact_jpeg_stream(stream: &Stream, visible: VisibleRect, page_number: usize) -> Result<Stream> {
    let meta = parse_jpeg_meta(&stream.content).map_err(|e| err(page_number, redact_message(e)))?;
    let pdf_w = dict_usize(&stream.dict, b"Width")
        .map_err(|e| err(page_number, format!("JPEG image: {e}")))?;
    let pdf_h = dict_usize(&stream.dict, b"Height")
        .map_err(|e| err(page_number, format!("JPEG image: {e}")))?;
    if meta.width != pdf_w || meta.height != pdf_h {
        return Err(err(
            page_number,
            format!(
                "JPEG dimensions {}x{} do not match PDF image dictionary {}x{}",
                meta.width, meta.height, pdf_w, pdf_h
            ),
        ));
    }
    let bytes = redact_jpeg_coefficients(&stream.content, visible, page_number)?;
    let bytes =
        strip_jpeg_metadata_segments(&bytes).map_err(|e| err(page_number, redact_message(e)))?;
    let mut new_stream = stream.clone();
    new_stream.set_content(bytes);
    Ok(new_stream)
}

// ---------------------------------------------------------------------------
// Image tree (base image + SMask/Mask)
// ---------------------------------------------------------------------------

fn stream_attr(
    doc: &Document,
    dict: &Dictionary,
    key: &[u8],
    page_number: usize,
) -> Result<Option<(Option<ObjectId>, Stream)>> {
    let obj = match dict.get(key) {
        Ok(o) => o,
        Err(_) => return Ok(None),
    };
    match obj {
        Object::Reference(id) => {
            let resolved = doc.get_object(*id).map_err(|e| {
                err(
                    page_number,
                    format!("cannot resolve /{}: {e}", String::from_utf8_lossy(key)),
                )
            })?;
            if resolved.as_stream().is_err() {
                return Ok(None);
            }
            Ok(Some((Some(*id), resolved.as_stream().unwrap().clone())))
        }
        Object::Stream(stream) => Ok(Some((None, stream.clone()))),
        Object::Array(_) => Ok(None),
        _ => Ok(None),
    }
}

fn redact_image_tree(
    doc: &mut Document,
    page_number: usize,
    old_stream: &Stream,
    visible: VisibleRect,
) -> Result<(ObjectId, Vec<ObjectId>, Option<CropInfo>)> {
    let kind = image_kind(&old_stream.dict).map_err(|e| err(page_number, redact_message(e)))?;
    let base_crop = kind != ImageKind::Jpeg;
    let mut candidates = Vec::new();
    let (mut new_stream, base_crop_info) = match kind {
        ImageKind::Generic => {
            let (stream, crop) =
                redact_generic_stream(doc, old_stream, visible, base_crop, page_number)?;
            (stream, crop)
        }
        ImageKind::Ccitt => {
            let (stream, crop) =
                ccitt_redact_stream(doc, old_stream, visible, base_crop, page_number)?;
            (stream, crop)
        }
        ImageKind::Jpeg => (redact_jpeg_stream(old_stream, visible, page_number)?, None),
    };
    let new_w = dict_usize(&new_stream.dict, b"Width")
        .map_err(|e| err(page_number, format!("redacted image: {e}")))?;
    let new_h = dict_usize(&new_stream.dict, b"Height")
        .map_err(|e| err(page_number, format!("redacted image: {e}")))?;
    let mut new_dict = new_stream.dict.clone();

    for key in [b"SMask".as_slice(), b"Mask".as_slice()] {
        let Some((old_attr_id, old_attr_stream)) =
            stream_attr(doc, &old_stream.dict, key, page_number)?
        else {
            continue;
        };
        let attr_kind =
            image_kind(&old_attr_stream.dict).map_err(|e| err(page_number, redact_message(e)))?;
        let attr_is_crop = if base_crop {
            if attr_kind == ImageKind::Jpeg {
                return Err(err(
                    page_number,
                    format!(
                        "/{} uses JPEG; cannot crop it to the redacted base image",
                        String::from_utf8_lossy(key)
                    ),
                ));
            }
            true
        } else {
            false
        };
        let attr_new = match attr_kind {
            ImageKind::Generic => {
                redact_generic_stream(doc, &old_attr_stream, visible, attr_is_crop, page_number)?.0
            }
            ImageKind::Ccitt => {
                ccitt_redact_stream(doc, &old_attr_stream, visible, attr_is_crop, page_number)?.0
            }
            ImageKind::Jpeg => {
                if attr_is_crop {
                    return Err(err(page_number, "cannot crop JPEG mask"));
                }
                redact_jpeg_stream(&old_attr_stream, visible, page_number)?
            }
        };
        let attr_w = dict_usize(&attr_new.dict, b"Width")
            .map_err(|e| err(page_number, format!("mask image: {e}")))?;
        let attr_h = dict_usize(&attr_new.dict, b"Height")
            .map_err(|e| err(page_number, format!("mask image: {e}")))?;
        if attr_w != new_w || attr_h != new_h {
            return Err(err(
                page_number,
                format!(
                    "/{} dimensions {}x{} do not match the base image {}x{} after redaction",
                    String::from_utf8_lossy(key),
                    attr_w,
                    attr_h,
                    new_w,
                    new_h
                ),
            ));
        }
        let attr_id = doc.add_object(Object::Stream(attr_new));
        new_dict.set(key.to_vec(), Object::Reference(attr_id));
        if let Some(id) = old_attr_id {
            candidates.push(id);
        }
    }
    new_stream.dict = new_dict;
    let new_id = doc.add_object(Object::Stream(new_stream));
    Ok((new_id, candidates, base_crop_info))
}

// ---------------------------------------------------------------------------
// Reachability cleanup
// ---------------------------------------------------------------------------

fn collect_refs(obj: &Object, doc: &Document, seen: &mut HashSet<ObjectId>, depth: usize) {
    if depth > MAX_OBJECT_NESTING_DEPTH {
        return;
    }
    match obj {
        Object::Reference(id) => {
            if seen.insert(*id)
                && let Some(child) = doc.objects.get(id)
            {
                collect_refs(child, doc, seen, depth + 1);
            }
        }
        Object::Array(items) => {
            for item in items {
                collect_refs(item, doc, seen, depth + 1);
            }
        }
        Object::Dictionary(dict) => {
            for (_, value) in dict.iter() {
                collect_refs(value, doc, seen, depth + 1);
            }
        }
        Object::Stream(stream) => {
            for (_, value) in stream.dict.iter() {
                collect_refs(value, doc, seen, depth + 1);
            }
        }
        _ => {}
    }
}

fn reachable_objects(doc: &Document) -> HashSet<ObjectId> {
    let mut seen = HashSet::new();
    for (_, value) in doc.trailer.iter() {
        collect_refs(value, doc, &mut seen, 0);
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_refs_stops_at_depth_limit_without_panicking() {
        let doc = Document::new();
        let mut nested = Object::Integer(1);
        for _ in 0..(MAX_OBJECT_NESTING_DEPTH + 50) {
            nested = Object::Array(vec![nested]);
        }
        let mut seen = HashSet::new();
        collect_refs(&nested, &doc, &mut seen, 0);
        assert!(seen.is_empty());
    }
}
