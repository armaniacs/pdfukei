//! JPEG baseline redaction: coefficient-level hidden-block removal,
//! boundary-block re-encoding, and metadata stripping.

use dct_io::{JpegCoefficients, inspect as dct_inspect, read_coefficients, write_coefficients};
use lopdf::Stream;

use super::raster::{VisibleSet, dict_usize, validate_dimensions};
use super::{err, redact_message};
use crate::{PdfukeiError, Result};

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
    if sampling.len() != 1 && sampling.len() != 3 {
        return Err(PdfukeiError::Redact(format!(
            "unsupported JPEG component count {} (CMYK/4-component JPEG is not supported)",
            sampling.len()
        )));
    }
    validate_dimensions(width, height)?;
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
    visible: &VisibleSet,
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
    let full_w = meta.width as f64;
    let full_h = meta.height as f64;
    let rects: Vec<(f64, f64, f64, f64)> = visible
        .rects()
        .iter()
        .map(|rect| {
            (
                rect.u0 * full_w,
                rect.t0 * full_h,
                rect.u1 * full_w,
                rect.t1 * full_h,
            )
        })
        .collect();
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
                let overlap = rects.iter().any(|&(x0f, y0f, x1f, y1f)| {
                    fx1 > x0f + eps && fx0 < x1f - eps && fy1 > y0f + eps && fy0 < y1f - eps
                });
                let idx = block_vec_index(bx, by, h, v, mcu_cols);
                if !overlap {
                    comp.blocks[idx] = [0i16; 64];
                    continue;
                }
                let fully_visible = rects.iter().any(|&(x0f, y0f, x1f, y1f)| {
                    fx0 >= x0f - eps && fx1 <= x1f + eps && fy0 >= y0f - eps && fy1 <= y1f + eps
                });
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
                        let is_visible = rects.iter().any(|&(x0f, y0f, x1f, y1f)| {
                            full_cx >= x0f - eps
                                && full_cx <= x1f + eps
                                && full_cy >= y0f - eps
                                && full_cy <= y1f + eps
                        });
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
                        let is_visible = rects.iter().any(|&(x0f, y0f, x1f, y1f)| {
                            full_cx >= x0f - eps
                                && full_cx <= x1f + eps
                                && full_cy >= y0f - eps
                                && full_cy <= y1f + eps
                        });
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

pub(super) fn redact_jpeg_stream(
    stream: &Stream,
    visible: &VisibleSet,
    page_number: usize,
) -> Result<Stream> {
    let meta = parse_jpeg_meta(&stream.content).map_err(|e| err(page_number, redact_message(e)))?;
    let pdf_w = dict_usize(&stream.dict, b"Width")
        .map_err(|e| err(page_number, format!("JPEG image: {e}")))?;
    let pdf_h = dict_usize(&stream.dict, b"Height")
        .map_err(|e| err(page_number, format!("JPEG image: {e}")))?;
    validate_dimensions(pdf_w, pdf_h)
        .map_err(|e| err(page_number, format!("JPEG image: {}", redact_message(e))))?;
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
