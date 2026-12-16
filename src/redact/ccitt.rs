//! CCITT Group 4 image decoding/encoding for redaction.

use lopdf::{Dictionary, Document, Object, Stream};

use super::err;
use super::raster::{CropInfo, VisibleRect, dict_usize, pixel_crop_bounds};
use crate::Result;

pub(super) fn ccitt_redact_stream(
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
