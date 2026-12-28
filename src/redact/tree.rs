//! Image tree traversal: redacting the base image together with its
//! `/SMask` / `/Mask` streams.

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use super::ccitt::ccitt_redact_stream;
use super::jpeg::redact_jpeg_stream;
use super::raster::{
    CropInfo, ImageKind, VisibleSet, dict_usize, image_kind, redact_generic_stream,
};
use super::{err, redact_message};
use crate::Result;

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

fn redact_stream_by_kind(
    doc: &Document,
    stream: &Stream,
    kind: ImageKind,
    visible: &VisibleSet,
    crop: bool,
    page_number: usize,
) -> Result<(Stream, Option<CropInfo>)> {
    match kind {
        ImageKind::Generic => redact_generic_stream(doc, stream, visible, crop, page_number),
        ImageKind::Ccitt => ccitt_redact_stream(doc, stream, visible, crop, page_number),
        ImageKind::Jpeg => {
            if crop {
                return Err(err(page_number, "cannot crop JPEG mask"));
            }
            Ok((redact_jpeg_stream(stream, visible, page_number)?, None))
        }
    }
}

pub(super) fn redact_image_tree(
    doc: &mut Document,
    page_number: usize,
    old_stream: &Stream,
    visible: &VisibleSet,
) -> Result<(ObjectId, Vec<ObjectId>, Option<CropInfo>)> {
    let kind = image_kind(&old_stream.dict).map_err(|e| err(page_number, redact_message(e)))?;
    let base_crop = kind != ImageKind::Jpeg;
    let mut candidates = Vec::new();
    let (mut new_stream, base_crop_info) =
        redact_stream_by_kind(doc, old_stream, kind, visible, base_crop, page_number)?;
    let base_was_cropped = base_crop_info.is_some();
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
        let attr_is_crop = if base_was_cropped {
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
        let (attr_new, _) = redact_stream_by_kind(
            doc,
            &old_attr_stream,
            attr_kind,
            visible,
            attr_is_crop,
            page_number,
        )?;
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

#[cfg(test)]
mod tests {
    use super::super::raster::VisibleRect;
    use super::*;
    use lopdf::dictionary;

    const GRAY_JPEG: &[u8] = include_bytes!("../../tests/fixtures/redact_gray.jpg");

    fn visible_left_half() -> VisibleSet {
        VisibleSet::new(vec![VisibleRect {
            u0: 0.0,
            u1: 0.5,
            t0: 0.0,
            t1: 1.0,
        }])
    }

    fn generic_stream() -> Stream {
        let dict = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 8i64,
            "Height" => 8i64,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8i64,
        };
        let mut raw = Vec::with_capacity(8 * 8 * 3);
        for y in 0..8u8 {
            for x in 0..8u8 {
                raw.extend_from_slice(&[x * 30, y * 30, 200]);
            }
        }
        Stream::new(dict, raw)
    }

    fn ccitt_stream() -> Stream {
        let width = 8usize;
        let height = 8usize;
        let mut encoder = fax::encoder::Encoder::new(fax::VecWriter::new());
        for y in 0..height as u32 {
            let pels = (0..width as u32).map(|x| {
                if (x + y) % 2 == 0 {
                    fax::Color::Black
                } else {
                    fax::Color::White
                }
            });
            encoder.encode_line(pels, width as u32).unwrap();
        }
        let bytes = encoder.finish().unwrap().finish();
        let dict = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => width as i64,
            "Height" => height as i64,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 1i64,
            "Filter" => "CCITTFaxDecode",
            "DecodeParms" => dictionary! {
                "K" => -1i64,
                "Columns" => width as i64,
                "Rows" => height as i64,
            },
        };
        Stream::new(dict, bytes)
    }

    fn jpeg_stream() -> Stream {
        let dict = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 100i64,
            "Height" => 40i64,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 8i64,
            "Filter" => "DCTDecode",
        };
        Stream::new(dict, GRAY_JPEG.to_vec())
    }

    #[test]
    fn redact_stream_by_kind_matches_direct_pipeline_for_every_image_kind() {
        let doc = Document::new();
        let visible = visible_left_half();

        // Generic (base and mask both use crop=true when the visible region is uniform).
        let generic = generic_stream();
        let (generic_base, generic_crop) =
            redact_stream_by_kind(&doc, &generic, ImageKind::Generic, &visible, true, 7).unwrap();
        let (generic_mask, mask_crop) =
            redact_stream_by_kind(&doc, &generic, ImageKind::Generic, &visible, true, 7).unwrap();
        let (generic_direct, direct_crop) =
            redact_generic_stream(&doc, &generic, &visible, true, 7).unwrap();
        assert_eq!(generic_base.content, generic_mask.content);
        assert_eq!(generic_base.content, generic_direct.content);
        assert_eq!(generic_crop.is_some(), mask_crop.is_some());
        assert_eq!(generic_crop.is_some(), direct_crop.is_some());
        assert_eq!(
            generic_base.dict.get(b"Width").unwrap().as_i64().unwrap(),
            4
        );
        assert_eq!(
            generic_base.dict.get(b"Height").unwrap().as_i64().unwrap(),
            8
        );

        // CCITT.
        let ccitt = ccitt_stream();
        let (ccitt_base, ccitt_crop) =
            redact_stream_by_kind(&doc, &ccitt, ImageKind::Ccitt, &visible, true, 7).unwrap();
        let (ccitt_mask, mask_crop) =
            redact_stream_by_kind(&doc, &ccitt, ImageKind::Ccitt, &visible, true, 7).unwrap();
        let (ccitt_direct, direct_crop) =
            ccitt_redact_stream(&doc, &ccitt, &visible, true, 7).unwrap();
        assert_eq!(ccitt_base.content, ccitt_mask.content);
        assert_eq!(ccitt_base.content, ccitt_direct.content);
        assert_eq!(ccitt_crop.is_some(), mask_crop.is_some());
        assert_eq!(ccitt_crop.is_some(), direct_crop.is_some());
        assert_eq!(ccitt_base.dict.get(b"Width").unwrap().as_i64().unwrap(), 4);
        assert_eq!(ccitt_base.dict.get(b"Height").unwrap().as_i64().unwrap(), 8);

        // JPEG (base and mask both use crop=false; cropping JPEG is rejected).
        let jpeg = jpeg_stream();
        let (jpeg_base, jpeg_crop) =
            redact_stream_by_kind(&doc, &jpeg, ImageKind::Jpeg, &visible, false, 7).unwrap();
        let (jpeg_mask, _) =
            redact_stream_by_kind(&doc, &jpeg, ImageKind::Jpeg, &visible, false, 7).unwrap();
        let jpeg_direct = redact_jpeg_stream(&jpeg, &visible, 7).unwrap();
        assert!(jpeg_crop.is_none());
        assert_eq!(jpeg_base.content, jpeg_mask.content);
        assert_eq!(jpeg_base.content, jpeg_direct.content);
        assert_eq!(jpeg_base.dict.get(b"Width").unwrap().as_i64().unwrap(), 100);
        assert_eq!(jpeg_base.dict.get(b"Height").unwrap().as_i64().unwrap(), 40);

        let err =
            redact_stream_by_kind(&doc, &jpeg, ImageKind::Jpeg, &visible, true, 7).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Cannot remove hidden-side image data: page 7: cannot crop JPEG mask"
        );
    }
}
