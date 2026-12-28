//! CCITT Group 4 image decoding/encoding for redaction.

use lopdf::{Dictionary, Document, Object, Stream};

use super::raster::{CropInfo, VisibleSet, dict_usize, pixel_crop_bounds, validate_dimensions};
use super::{err, redact_message};
use crate::Result;

pub(super) fn ccitt_redact_stream(
    doc: &Document,
    stream: &Stream,
    visible: &VisibleSet,
    crop: bool,
    page_number: usize,
) -> Result<(Stream, Option<CropInfo>)> {
    let width = dict_usize(&stream.dict, b"Width")
        .map_err(|e| err(page_number, format!("CCITT image: {e}")))?;
    let height = dict_usize(&stream.dict, b"Height")
        .map_err(|e| err(page_number, format!("CCITT image: {e}")))?;
    validate_dimensions(width, height)
        .map_err(|e| err(page_number, format!("CCITT image: {}", redact_message(e))))?;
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

    let (new_w, new_h, crop_info) = if crop && let Some(rect) = visible.uniform() {
        let (cs, ce, rs, re) = pixel_crop_bounds(rect, width, height);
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
        rows = cropped;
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
        for (y, row) in rows.iter_mut().enumerate() {
            let t = (y as f64 + 0.5) / height as f64;
            for (x, bit) in row.iter_mut().enumerate() {
                let u = (x as f64 + 0.5) / width as f64;
                if !visible.contains_center(u, t) {
                    *bit = false;
                }
            }
        }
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

#[cfg(test)]
mod tests {
    use super::super::raster::VisibleRect;
    use super::*;
    use lopdf::dictionary;

    fn visible_all() -> VisibleSet {
        VisibleSet::new(vec![VisibleRect {
            u0: 0.0,
            u1: 1.0,
            t0: 0.0,
            t1: 1.0,
        }])
    }

    fn ccitt_stream(width: i64, height: i64) -> Stream {
        let mut dict = Dictionary::new();
        dict.set("Type", Object::Name(b"XObject".to_vec()));
        dict.set("Subtype", Object::Name(b"Image".to_vec()));
        dict.set("Width", width);
        dict.set("Height", height);
        dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        dict.set("BitsPerComponent", 1i64);
        dict.set("Filter", Object::Name(b"CCITTFaxDecode".to_vec()));
        dict.set(
            "DecodeParms",
            Object::Dictionary(dictionary! { "K" => -1i64 }),
        );
        Stream::new(dict, Vec::new())
    }

    #[test]
    fn rejects_huge_height_before_allocating_rows() {
        let doc = Document::new();
        let stream = ccitt_stream(100, 200_000);
        let err = ccitt_redact_stream(&doc, &stream, &visible_all(), true, 3).unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, crate::PdfukeiError::Redact(_)));
        assert!(
            msg.contains("page 3") && msg.contains("exceeds maximum"),
            "{msg}"
        );
    }

    #[test]
    fn rejects_huge_width_before_calling_fax_decoder() {
        let doc = Document::new();
        let stream = ccitt_stream(200_000, 10);
        let err = ccitt_redact_stream(&doc, &stream, &visible_all(), true, 4).unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, crate::PdfukeiError::Redact(_)));
        assert!(
            msg.contains("page 4") && msg.contains("/Width") && msg.contains("exceeds maximum"),
            "{msg}"
        );
    }

    #[test]
    fn rejects_excessive_pixel_count_before_calling_fax_decoder() {
        let doc = Document::new();
        let stream = ccitt_stream(100_000, 2_000);
        let err = ccitt_redact_stream(&doc, &stream, &visible_all(), true, 5).unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, crate::PdfukeiError::Redact(_)));
        assert!(msg.contains("page 5") && msg.contains("pixels"), "{msg}");
    }

    fn encode_g4_rows(rows: &[Vec<bool>], width: usize) -> Vec<u8> {
        let mut encoder = fax::encoder::Encoder::new(fax::VecWriter::new());
        for row in rows {
            let pels = row.iter().map(|&black| {
                if black {
                    fax::Color::Black
                } else {
                    fax::Color::White
                }
            });
            encoder.encode_line(pels, width as u32).unwrap();
        }
        encoder.finish().unwrap().finish()
    }

    fn decode_g4_rows(bytes: &[u8], width: usize, height: usize) -> Vec<Vec<bool>> {
        let mut rows = Vec::new();
        let decoded = fax::decoder::decode_g4(
            bytes.iter().copied(),
            width as u32,
            Some(height as u32),
            |transitions| {
                rows.push(
                    fax::decoder::pels(transitions, width as u32)
                        .map(|c| matches!(c, fax::Color::Black))
                        .collect(),
                );
            },
        );
        assert!(decoded.is_some());
        assert_eq!(rows.len(), height);
        rows
    }

    #[test]
    fn blanking_hidden_pixels_in_place_produces_identical_deterministic_bytes() {
        let doc = Document::new();
        let width = 8usize;
        let height = 8usize;
        let rows: Vec<Vec<bool>> = (0..height)
            .map(|y| (0..width).map(|x| (x + y) % 2 == 0).collect())
            .collect();
        let mut stream = ccitt_stream(width as i64, height as i64);
        stream.content = encode_g4_rows(&rows, width);

        let visible = VisibleSet::new(vec![VisibleRect {
            u0: 0.5,
            u1: 1.0,
            t0: 0.0,
            t1: 1.0,
        }]);
        let (first, crop_info) = ccitt_redact_stream(&doc, &stream, &visible, false, 1).unwrap();
        assert!(crop_info.is_none());
        assert_eq!(first.dict.get(b"Width").unwrap().as_i64().unwrap(), 8);
        assert_eq!(first.dict.get(b"Height").unwrap().as_i64().unwrap(), 8);

        let decoded = decode_g4_rows(&first.content, width, height);
        for y in 0..height {
            for x in 0..width {
                let expected = x >= 4 && rows[y][x];
                assert_eq!(decoded[y][x], expected, "pixel ({x},{y})");
            }
        }

        let (second, _) = ccitt_redact_stream(&doc, &stream, &visible, false, 1).unwrap();
        assert_eq!(first.content, second.content);
    }
}
