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

pub(super) fn redact_image_tree(
    doc: &mut Document,
    page_number: usize,
    old_stream: &Stream,
    visible: &VisibleSet,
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
