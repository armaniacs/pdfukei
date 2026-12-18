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

mod ccitt;
mod cleanup;
mod jpeg;
mod raster;
mod resources;
mod tree;

use std::sync::atomic::{AtomicBool, Ordering};

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::geometry::PdfRect;
use crate::{PdfukeiError, Result};

pub(crate) use cleanup::reachable_objects;
use raster::{Matrix, parse_image_draws, visible_rect};
use resources::{
    ensure_no_pattern_or_soft_mask_resources, ensure_only_target_xobject, lookup_xobject,
    page_resources, resource_xobjects,
};
use tree::redact_image_tree;

pub(crate) struct RedactPageTarget {
    pub page_id: ObjectId,
    pub page_number: usize,
    pub original_box: PdfRect,
    pub kept_box: PdfRect,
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

/// Redact hidden-side image data for every left-only/right-only page target.
pub(crate) fn redact_pages(doc: &mut Document, targets: &[RedactPageTarget]) -> Result<()> {
    redact_pages_with_cancel(doc, targets, None)
}

/// Like [`redact_pages`], checking `cancel` at each target-page boundary.
pub(crate) fn redact_pages_with_cancel(
    doc: &mut Document,
    targets: &[RedactPageTarget],
    cancel: Option<&AtomicBool>,
) -> Result<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(PdfukeiError::CleanCancelled);
    }
    // Snapshot what was reachable before redaction. Afterwards, anything that
    // became unreachable from the trailer is part of the replaced resource
    // graph (old image, masks, content, nested XObject/Pattern dictionaries)
    // and must be removed because `Document::save` serializes all objects.
    let before = reachable_objects(doc);
    let mut candidates: Vec<ObjectId> = Vec::new();
    for target in targets {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(PdfukeiError::CleanCancelled);
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::PdfRect;

    #[test]
    fn redact_pages_with_cancel_stops_when_flag_is_set() {
        let flag = AtomicBool::new(true);
        let mut doc = Document::new();
        let target = RedactPageTarget {
            page_id: (1, 0),
            page_number: 1,
            original_box: PdfRect::new(0.0, 0.0, 100.0, 100.0),
            kept_box: PdfRect::new(0.0, 0.0, 50.0, 100.0),
        };
        let err = redact_pages_with_cancel(&mut doc, &[target], Some(&flag)).unwrap_err();
        assert!(matches!(err, PdfukeiError::CleanCancelled));

        let flag_false = AtomicBool::new(false);
        assert!(redact_pages_with_cancel(&mut doc, &[], Some(&flag_false)).is_ok());
    }
}
