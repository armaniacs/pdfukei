//! Raster image pipeline: placement matrices, visible geometry, generic
//! decoded-sample cropping/blanking, and image classification.

use lopdf::content::Operation;
use lopdf::{Dictionary, Document, Object, Stream};

use super::{err, redact_message};
use crate::geometry::PdfRect;
use crate::pdf_obj::{MAX_DECOMPRESSED_BYTES, decode_stream_with_limit_detailed, deref_object};
use crate::{PdfukeiError, Result};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Matrix {
    pub(super) a: f64,
    pub(super) b: f64,
    pub(super) c: f64,
    pub(super) d: f64,
    pub(super) e: f64,
    pub(super) f: f64,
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
    pub(super) fn compose(outer: Self, inner: Self) -> Self {
        Self {
            a: outer.a * inner.a + outer.c * inner.b,
            b: outer.b * inner.a + outer.d * inner.b,
            c: outer.a * inner.c + outer.c * inner.d,
            d: outer.b * inner.c + outer.d * inner.d,
            e: outer.a * inner.e + outer.c * inner.f + outer.e,
            f: outer.b * inner.e + outer.d * inner.f + outer.f,
        }
    }

    pub(super) fn invert(self) -> Option<Self> {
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

pub(super) enum DrawSource {
    XObject(Vec<u8>),
    Inline(Stream),
}

pub(super) struct ImageDraw {
    pub(super) op_index: usize,
    pub(super) source: DrawSource,
    pub(super) transform: Matrix,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct VisibleRect {
    /// Normalized image column range (0 = left, 1 = right).
    pub(super) u0: f64,
    pub(super) u1: f64,
    /// Normalized image row range (0 = top, 1 = bottom).
    pub(super) t0: f64,
    pub(super) t1: f64,
}

impl VisibleRect {
    pub(super) fn contains_center(self, x: f64, y: f64) -> bool {
        x >= self.u0 && x <= self.u1 && y >= self.t0 && y <= self.t1
    }

    fn approx_eq(self, other: Self) -> bool {
        (self.u0 - other.u0).abs() < 1e-9
            && (self.u1 - other.u1).abs() < 1e-9
            && (self.t0 - other.t0).abs() < 1e-9
            && (self.t1 - other.t1).abs() < 1e-9
    }
}

/// One or more visible image-space rectangles for a shared image XObject.
#[derive(Clone, Debug)]
pub(super) struct VisibleSet {
    rects: Vec<VisibleRect>,
}

impl VisibleSet {
    pub(super) fn new(rects: Vec<VisibleRect>) -> Self {
        Self { rects }
    }

    pub(super) fn rects(&self) -> &[VisibleRect] {
        &self.rects
    }

    /// The single visible rectangle when every draw sees the same region.
    pub(super) fn uniform(&self) -> Option<VisibleRect> {
        let first = *self.rects.first()?;
        if self.rects[1..].iter().all(|r| r.approx_eq(first)) {
            Some(first)
        } else {
            None
        }
    }

    pub(super) fn contains_center(&self, x: f64, y: f64) -> bool {
        self.rects.iter().any(|rect| rect.contains_center(x, y))
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct CropInfo {
    pub(super) old_width: usize,
    pub(super) old_height: usize,
    pub(super) col_start: usize,
    pub(super) col_end: usize,
    pub(super) row_start: usize,
    pub(super) row_end: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImageKind {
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

pub(super) fn parse_image_draws(ops: &[Operation], page_number: usize) -> Result<Vec<ImageDraw>> {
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
                    "page has existing text operators (including OCR transparent text); hidden-side text redaction is not supported yet",
                ));
            }
            "BI" => {
                let inline = match op.operands.as_slice() {
                    [Object::Stream(stream)] => stream.clone(),
                    _ => {
                        return Err(err(
                            page_number,
                            "inline image could not be extracted safely (unsupported or malformed inline image data)",
                        ));
                    }
                };
                draws.push(ImageDraw {
                    op_index: idx,
                    source: DrawSource::Inline(inline),
                    transform: ctm,
                });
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
                    source: DrawSource::XObject(name),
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

/// Validate that a draw placement is a degenerate-free axis-aligned transform,
/// including mirroring and rotations by multiples of 90 degrees.
pub(super) fn validate_placement(matrix: Matrix, page_number: usize) -> Result<()> {
    let linear = matrix
        .a
        .abs()
        .max(matrix.b.abs())
        .max(matrix.c.abs())
        .max(matrix.d.abs());
    if !linear.is_finite() || linear <= 0.0 {
        return Err(err(page_number, "degenerate image placement matrix"));
    }
    let det = matrix.a * matrix.d - matrix.b * matrix.c;
    if !det.is_finite() || det.abs() < 1e-9 {
        return Err(err(page_number, "degenerate image placement matrix"));
    }
    let tol = 1e-6 * linear.max(1.0);
    let axis_aligned = matrix.b.abs() <= tol
        && matrix.c.abs() <= tol
        && matrix.a.abs() > tol
        && matrix.d.abs() > tol;
    let rotated_90 = matrix.a.abs() <= tol
        && matrix.d.abs() <= tol
        && matrix.b.abs() > tol
        && matrix.c.abs() > tol;
    if !axis_aligned && !rotated_90 {
        return Err(err(
            page_number,
            "sheared or non-90-degree rotated image placement is not supported",
        ));
    }
    Ok(())
}

pub(super) fn visible_rect(
    matrix: Matrix,
    kept: PdfRect,
    page_number: usize,
) -> Result<Option<VisibleRect>> {
    validate_placement(matrix, page_number)?;
    let inv = matrix
        .invert()
        .ok_or_else(|| err(page_number, "cannot invert image placement matrix"))?;
    let corners = [
        (kept.x0, kept.y0),
        (kept.x1, kept.y0),
        (kept.x0, kept.y1),
        (kept.x1, kept.y1),
    ];
    let mut min_u = f64::INFINITY;
    let mut max_u = f64::NEG_INFINITY;
    let mut min_t = f64::INFINITY;
    let mut max_t = f64::NEG_INFINITY;
    for (x, y) in corners {
        let u = inv.a * x + inv.c * y + inv.e;
        let image_y = inv.b * x + inv.d * y + inv.f;
        let t = 1.0 - image_y;
        min_u = min_u.min(u);
        max_u = max_u.max(u);
        min_t = min_t.min(t);
        max_t = max_t.max(t);
    }
    let clamp = |v: f64| v.clamp(0.0, 1.0);
    let visible = VisibleRect {
        u0: clamp(min_u),
        u1: clamp(max_u),
        t0: clamp(min_t),
        t1: clamp(max_t),
    };
    if visible.u1 - visible.u0 <= 1e-9 || visible.t1 - visible.t0 <= 1e-9 {
        return Ok(None);
    }
    Ok(Some(visible))
}

/// Convert an inline image stream's abbreviated dictionary keys into a regular
/// image XObject dictionary so the shared redaction pipeline can process it.
pub(super) fn normalize_inline_image(mut stream: Stream) -> Stream {
    const ABBREVIATIONS: &[(&[u8], &str)] = &[
        (b"BPC", "BitsPerComponent"),
        (b"CS", "ColorSpace"),
        (b"D", "Decode"),
        (b"DP", "DecodeParms"),
        (b"F", "Filter"),
        (b"H", "Height"),
        (b"IM", "ImageMask"),
        (b"I", "Interpolate"),
        (b"W", "Width"),
    ];
    for &(abbr, full) in ABBREVIATIONS {
        if let Ok(value) = stream.dict.get(abbr).cloned() {
            stream.dict.remove(abbr);
            if stream.dict.get(full.as_bytes()).is_err() {
                stream.dict.set(full, value);
            }
        }
    }
    stream.dict.set("Type", Object::Name(b"XObject".to_vec()));
    stream.dict.set("Subtype", Object::Name(b"Image".to_vec()));
    stream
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

pub(super) fn image_kind(dict: &Dictionary) -> Result<ImageKind> {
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

/// Upper bound for a single image dimension (`/Width` or `/Height`).
pub(super) const MAX_IMAGE_DIMENSION: usize = 100_000;
/// Upper bound for the total pixel count (`width * height`) of one image.
pub(super) const MAX_IMAGE_PIXELS: usize = 100_000_000;

pub(super) fn dict_usize(dict: &Dictionary, key: &[u8]) -> Result<usize> {
    let name = String::from_utf8_lossy(key);
    let value = match dict.get(key) {
        Ok(Object::Integer(i)) => {
            if *i <= 0 {
                return Err(PdfukeiError::Redact(format!(
                    "invalid /{name}: must be a positive integer"
                )));
            }
            usize::try_from(*i).map_err(|_| {
                PdfukeiError::Redact(format!("invalid /{name}: {i} does not fit in usize"))
            })?
        }
        Ok(Object::Real(f)) => {
            if !f.is_finite() || *f <= 0.0 || f.fract() != 0.0 {
                return Err(PdfukeiError::Redact(format!(
                    "invalid /{name}: must be a positive finite integer"
                )));
            }
            if *f > MAX_IMAGE_DIMENSION as f64 {
                return Err(PdfukeiError::Redact(format!(
                    "invalid /{name}: dimension {f} exceeds maximum {MAX_IMAGE_DIMENSION}"
                )));
            }
            *f as usize
        }
        _ => {
            return Err(PdfukeiError::Redact(format!("missing or invalid /{name}")));
        }
    };
    if value > MAX_IMAGE_DIMENSION {
        return Err(PdfukeiError::Redact(format!(
            "invalid /{name}: dimension {value} exceeds maximum {MAX_IMAGE_DIMENSION}"
        )));
    }
    Ok(value)
}

/// Validate that an image's dimensions are positive, within the per-side cap,
/// and that the total pixel count does not overflow or exceed the pixel cap.
pub(super) fn validate_dimensions(width: usize, height: usize) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(PdfukeiError::Redact(
            "image dimensions must be positive".to_string(),
        ));
    }
    if width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return Err(PdfukeiError::Redact(format!(
            "image dimension {width}x{height} exceeds maximum side {MAX_IMAGE_DIMENSION}"
        )));
    }
    let pixels = width.checked_mul(height).ok_or_else(|| {
        PdfukeiError::Redact(format!("image dimensions {width}x{height} overflow"))
    })?;
    if pixels > MAX_IMAGE_PIXELS {
        return Err(PdfukeiError::Redact(format!(
            "image dimensions {width}x{height} exceed maximum {MAX_IMAGE_PIXELS} pixels"
        )));
    }
    Ok(())
}

fn image_spec(doc: &Document, dict: &Dictionary) -> Result<ImageSpec> {
    let width = dict_usize(dict, b"Width")?;
    let height = dict_usize(dict, b"Height")?;
    validate_dimensions(width, height)?;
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

fn color_components(doc: &Document, obj: &Object) -> Result<usize> {
    let resolved = deref_object(doc, obj)?;
    match resolved {
        Object::Name(name) => color_space_name_components(name),
        Object::Array(items) => {
            let first = match items.first() {
                Some(o) => deref_object(doc, o)?.as_name().ok(),
                None => None,
            }
            .ok_or_else(|| PdfukeiError::Redact("invalid /ColorSpace array".to_string()))?;
            match first {
                b"Indexed" | b"I" | b"Separation" => Ok(1),
                b"ICCBased" => {
                    let n = match items.get(1) {
                        Some(o) => deref_object(doc, o)?
                            .as_dict()
                            .ok()
                            .and_then(|d| d.get(b"N").ok())
                            .and_then(|o| o.as_i64().ok())
                            .and_then(|n| usize::try_from(n).ok())
                            .filter(|n| *n > 0),
                        None => None,
                    };
                    n.ok_or_else(|| PdfukeiError::Redact("invalid ICCBased /N".to_string()))
                }
                b"DeviceN" => {
                    let count = match items.get(1) {
                        Some(o) => deref_object(doc, o)?
                            .as_array()
                            .ok()
                            .map(|a| a.len())
                            .filter(|n| *n > 0),
                        None => None,
                    };
                    count.ok_or_else(|| PdfukeiError::Redact("invalid DeviceN names".to_string()))
                }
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

fn row_bytes(width: usize, spec: &ImageSpec) -> Result<usize> {
    let bits = width
        .checked_mul(spec.components)
        .and_then(|v| v.checked_mul(spec.bpc as usize))
        .and_then(|v| v.checked_add(7))
        .ok_or_else(|| PdfukeiError::Redact(format!("image row size overflows (width {width})")))?;
    Ok(bits / 8)
}

fn required_image_bytes(row_bytes: usize, height: usize) -> Result<usize> {
    row_bytes.checked_mul(height).ok_or_else(|| {
        PdfukeiError::Redact(format!(
            "image data size overflows ({row_bytes} bytes/row x {height} rows)"
        ))
    })
}

pub(super) fn pixel_crop_bounds(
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
    visible: &VisibleSet,
    crop: bool,
    page_number: usize,
) -> Result<(Vec<u8>, Option<CropInfo>)> {
    let old_rb = row_bytes(spec.width, spec).map_err(|e| err(page_number, redact_message(e)))?;
    let expected_len = required_image_bytes(old_rb, spec.height)
        .map_err(|e| err(page_number, redact_message(e)))?;
    if raw.len() < expected_len {
        return Err(err(
            page_number,
            format!(
                "image stream is shorter than expected ({} < {})",
                raw.len(),
                expected_len
            ),
        ));
    }
    if crop && let Some(rect) = visible.uniform() {
        let (cs, ce, rs, re) = pixel_crop_bounds(rect, spec.width, spec.height);
        if ce <= cs || re <= rs {
            return Err(err(
                page_number,
                "no fully-visible image pixels remain after cropping",
            ));
        }
        let new_w = ce - cs;
        let new_h = re - rs;
        let new_rb = row_bytes(new_w, spec).map_err(|e| err(page_number, redact_message(e)))?;
        let new_len =
            required_image_bytes(new_rb, new_h).map_err(|e| err(page_number, redact_message(e)))?;
        let mut out = vec![0u8; new_len];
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
        let mut out = raw[..expected_len].to_vec();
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

fn decode_image_data_with_limit(
    stream: &Stream,
    page_number: usize,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    decode_stream_with_limit_detailed(stream, max_bytes).map_err(|e| {
        err(
            page_number,
            format!("cannot decode image data (limit {max_bytes} bytes): {e}"),
        )
    })
}

pub(super) fn redact_generic_stream(
    doc: &Document,
    stream: &Stream,
    visible: &VisibleSet,
    crop: bool,
    page_number: usize,
) -> Result<(Stream, Option<CropInfo>)> {
    let spec = image_spec(doc, &stream.dict).map_err(|e| err(page_number, redact_message(e)))?;
    let raw = decode_image_data_with_limit(stream, page_number, MAX_DECOMPRESSED_BYTES)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    #[test]
    fn decode_image_data_preserves_page_limit_error_wording() {
        let raw = Stream::new(Dictionary::new(), vec![0u8; 64]);
        assert_eq!(decode_image_data_with_limit(&raw, 6, 64).unwrap().len(), 64);
        let err = decode_image_data_with_limit(&raw, 6, 63).unwrap_err();
        assert!(matches!(err, PdfukeiError::Redact(_)));
        let msg = err.to_string();
        assert!(
            msg.contains("page 6: cannot decode image data (limit 63 bytes): "),
            "unexpected message: {msg}"
        );

        let mut dict = Dictionary::new();
        dict.set("Filter", Object::Name(b"UnknownFilter".to_vec()));
        let corrupt = Stream::new(dict, vec![0, 1, 2, 3]);
        let err = decode_image_data_with_limit(&corrupt, 8, MAX_DECOMPRESSED_BYTES).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("page 8: cannot decode image data (limit 536870912 bytes): "),
            "unexpected message: {msg}"
        );
    }

    #[test]
    fn color_components_propagates_unresolved_reference() {
        let doc = Document::new();
        let err = color_components(&doc, &Object::Reference((999, 0))).unwrap_err();
        assert!(matches!(err, PdfukeiError::PdfStructure(_)));
        assert!(format!("{err}").contains("Failed to dereference"));
    }

    #[test]
    fn color_components_resolves_indirect_colorspace_objects() {
        let mut doc = Document::new();
        let dict_id = doc.add_object(Object::Dictionary(dictionary! { "N" => 4 }));
        let cs_id = doc.add_object(Object::Array(vec![
            Object::Name(b"ICCBased".to_vec()),
            Object::Reference(dict_id),
        ]));
        assert_eq!(
            color_components(&doc, &Object::Reference(cs_id)).unwrap(),
            4
        );
    }

    #[test]
    fn redact_generic_stream_wraps_unresolved_colorspace_with_page_context() {
        let doc = Document::new();
        let mut dict = Dictionary::new();
        dict.set("Width", 2i64);
        dict.set("Height", 2i64);
        dict.set("ColorSpace", Object::Reference((999, 0)));
        let stream = Stream::new(dict, vec![0u8; 4]);
        let visible = VisibleSet::new(vec![VisibleRect {
            u0: 0.0,
            u1: 0.5,
            t0: 0.0,
            t1: 1.0,
        }]);
        let err = redact_generic_stream(&doc, &stream, &visible, false, 7).unwrap_err();
        assert!(matches!(err, PdfukeiError::Redact(_)));
        let msg = format!("{err}");
        assert!(
            msg.contains("page 7: Failed to dereference"),
            "unexpected message: {msg}"
        );
    }

    #[test]
    fn dict_usize_rejects_non_positive_non_finite_fractional_and_huge_values() {
        let mut dict = Dictionary::new();
        assert!(dict_usize(&dict, b"Width").is_err());
        for bad in [
            Object::Integer(0),
            Object::Integer(-1),
            Object::Integer(i64::MAX),
            Object::Integer(MAX_IMAGE_DIMENSION as i64 + 1),
            Object::Real(0.0),
            Object::Real(-1.0),
            Object::Real(1.5),
            Object::Real(f64::NAN),
            Object::Real(f64::INFINITY),
            Object::Real(f64::NEG_INFINITY),
            Object::Real(1e308),
            Object::Real(MAX_IMAGE_DIMENSION as f64 + 1.0),
        ] {
            dict.set("Width", bad.clone());
            let err = dict_usize(&dict, b"Width").unwrap_err();
            assert!(matches!(err, PdfukeiError::Redact(_)), "{bad:?}: {err}");
        }
        dict.set("Width", MAX_IMAGE_DIMENSION as i64);
        assert_eq!(dict_usize(&dict, b"Width").unwrap(), MAX_IMAGE_DIMENSION);
        dict.set("Width", MAX_IMAGE_DIMENSION as i64 - 1);
        assert_eq!(
            dict_usize(&dict, b"Width").unwrap(),
            MAX_IMAGE_DIMENSION - 1
        );
        dict.set("Width", Object::Real(MAX_IMAGE_DIMENSION as f64));
        assert_eq!(dict_usize(&dict, b"Width").unwrap(), MAX_IMAGE_DIMENSION);
        dict.set("Width", Object::Real(10.0));
        assert_eq!(dict_usize(&dict, b"Width").unwrap(), 10);
        let err = dict_usize(&Dictionary::new(), b"Height").unwrap_err();
        assert!(err.to_string().contains("/Height"), "{err}");
    }

    #[test]
    fn validate_dimensions_enforces_side_and_pixel_caps() {
        assert!(validate_dimensions(MAX_IMAGE_DIMENSION, 1_000).is_ok());
        assert!(validate_dimensions(MAX_IMAGE_DIMENSION, 1_001).is_err());
        assert!(validate_dimensions(MAX_IMAGE_DIMENSION + 1, 1).is_err());
        assert!(validate_dimensions(1, MAX_IMAGE_DIMENSION + 1).is_err());
        assert!(validate_dimensions(0, 1).is_err());
        assert!(validate_dimensions(1, 0).is_err());
    }

    #[test]
    fn row_bytes_and_required_size_use_checked_arithmetic() {
        let rgb8 = ImageSpec {
            width: 100,
            height: 40,
            components: 3,
            bpc: 8,
        };
        assert_eq!(row_bytes(100, &rgb8).unwrap(), 300);
        let bw = ImageSpec {
            width: 9,
            height: 1,
            components: 1,
            bpc: 1,
        };
        assert_eq!(row_bytes(9, &bw).unwrap(), 2);

        let huge = ImageSpec {
            width: usize::MAX,
            height: 1,
            components: 3,
            bpc: 8,
        };
        assert!(row_bytes(usize::MAX, &huge).is_err());

        let wide_bpc = ImageSpec {
            width: 1,
            height: 1,
            components: 1,
            bpc: 16,
        };
        assert!(row_bytes(usize::MAX / 8, &wide_bpc).is_err());

        let packed = ImageSpec {
            width: 1,
            height: 1,
            components: 1,
            bpc: 4,
        };
        assert!(row_bytes(usize::MAX / 4, &packed).is_err());

        assert_eq!(required_image_bytes(300, 40).unwrap(), 12_000);
        let err = required_image_bytes(usize::MAX, 2).unwrap_err();
        assert!(matches!(err, PdfukeiError::Redact(_)), "{err}");
    }

    #[test]
    fn rewrite_generic_samples_wraps_dimension_overflow_with_page_context() {
        let spec = ImageSpec {
            width: usize::MAX,
            height: 1,
            components: 3,
            bpc: 8,
        };
        let visible = VisibleSet::new(vec![VisibleRect {
            u0: 0.0,
            u1: 1.0,
            t0: 0.0,
            t1: 1.0,
        }]);
        let err = rewrite_generic_samples(&[], &spec, &visible, false, 9).unwrap_err();
        assert!(matches!(err, PdfukeiError::Redact(_)), "{err}");
        let msg = format!("{err}");
        assert!(msg.contains("page 9") && msg.contains("overflows"), "{msg}");
    }

    #[test]
    fn color_space_name_components_resolves_every_supported_name() {
        for (name, expected) in [
            (b"DeviceGray".as_slice(), 1usize),
            (b"G", 1),
            (b"CalGray", 1),
            (b"DeviceRGB", 3),
            (b"RGB", 3),
            (b"CalRGB", 3),
            (b"Lab", 3),
            (b"DeviceCMYK", 4),
            (b"CMYK", 4),
        ] {
            assert_eq!(
                color_space_name_components(name).unwrap(),
                expected,
                "{}",
                String::from_utf8_lossy(name)
            );
        }
        let err = color_space_name_components(b"Unknown").unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("unsupported /ColorSpace /Unknown"), "{msg}");
    }

    #[test]
    fn color_components_array_delegates_cal_and_lab_and_keeps_special_cases() {
        let mut doc = Document::new();
        let icc_id = doc.add_object(Object::Dictionary(dictionary! { "N" => 4 }));
        let icc_missing_n = doc.add_object(Object::Dictionary(dictionary! {}));

        for (first, expected) in [
            (b"CalGray".as_slice(), 1usize),
            (b"CalRGB", 3),
            (b"Lab", 3),
            (b"DeviceGray", 1),
            (b"DeviceRGB", 3),
            (b"DeviceCMYK", 4),
            (b"Indexed", 1),
            (b"I", 1),
            (b"Separation", 1),
        ] {
            let cs = Object::Array(vec![Object::Name(first.to_vec())]);
            assert_eq!(
                color_components(&doc, &cs).unwrap(),
                expected,
                "{}",
                String::from_utf8_lossy(first)
            );
        }

        assert_eq!(
            color_components(
                &doc,
                &Object::Array(vec![
                    Object::Name(b"ICCBased".to_vec()),
                    Object::Reference(icc_id),
                ])
            )
            .unwrap(),
            4
        );
        let err = color_components(
            &doc,
            &Object::Array(vec![
                Object::Name(b"ICCBased".to_vec()),
                Object::Reference(icc_missing_n),
            ]),
        )
        .unwrap_err();
        assert!(format!("{err}").contains("invalid ICCBased /N"), "{err}");

        let devicen = Object::Array(vec![
            Object::Name(b"DeviceN".to_vec()),
            Object::Array(vec![
                Object::Name(b"Cyan".to_vec()),
                Object::Name(b"Magenta".to_vec()),
            ]),
        ]);
        assert_eq!(color_components(&doc, &devicen).unwrap(), 2);
        let err = color_components(
            &doc,
            &Object::Array(vec![Object::Name(b"DeviceN".to_vec())]),
        )
        .unwrap_err();
        assert!(format!("{err}").contains("invalid DeviceN names"), "{err}");

        // Bare names use the same name resolution helper.
        assert_eq!(
            color_components(&doc, &Object::Name(b"CalGray".to_vec())).unwrap(),
            1
        );
        assert_eq!(
            color_components(&doc, &Object::Name(b"CalRGB".to_vec())).unwrap(),
            3
        );
        let err = color_components(&doc, &Object::Array(vec![Object::Name(b"Bogus".to_vec())]))
            .unwrap_err();
        assert!(
            format!("{err}").contains("unsupported /ColorSpace /Bogus"),
            "{err}"
        );
    }
}
