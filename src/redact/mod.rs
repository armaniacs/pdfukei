#![allow(clippy::needless_range_loop)]
//! Opt-in removal of hidden-side image data (`--redact-hidden`).
//!
//! The default splitter only rewrites `CropBox`, so the hidden half of a
//! left-only/right-only page remains recoverable from image streams. This
//! module implements the explicit redaction path for pages whose decision is
//! `KeepLeftOnly` / `KeepRightOnly`.
//!
//! Slice 1+2 scope: page-wide and partial/off-page axis-aligned placements
//! (including mirroring and 90-degree rotations), multiple images/tiles per
//! page, CCITT stencils (`/ImageMask`), inline images, shared XObjects, and
//! each image's `/SMask` / `/Mask` streams. Supported image data:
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

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::cancel::check_cancel;
use crate::geometry::PdfRect;
use crate::pdf_obj::{MAX_DECOMPRESSED_BYTES, decode_stream_with_limit_detailed};
use crate::{PdfukeiError, Result};

pub(crate) use cleanup::reachable_objects;
use raster::{
    CropInfo, DrawSource, ImageDraw, Matrix, VisibleRect, VisibleSet, normalize_inline_image,
    parse_image_draws, visible_rect,
};
use resources::{
    ensure_no_pattern_or_soft_mask_resources, ensure_xobjects_accounted_for, lookup_xobject,
    page_resources, resource_xobjects,
};
use tree::redact_image_tree;

#[derive(Debug, Clone, Copy)]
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

fn decode_page_content_with_limit(
    stream: &Stream,
    page_number: usize,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    decode_stream_with_limit_detailed(stream, max_bytes).map_err(|e| {
        err(
            page_number,
            format!("cannot decode page content (limit {max_bytes} bytes): {e}"),
        )
    })
}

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
    check_cancel(cancel)?;
    // Snapshot what was reachable before redaction. Afterwards, anything that
    // became unreachable from the trailer is part of the replaced resource
    // graph (old image, masks, content, nested XObject/Pattern dictionaries)
    // and must be removed because `Document::save` serializes all objects.
    let before = reachable_objects(doc);
    let mut candidates: Vec<ObjectId> = Vec::new();
    for target in targets {
        check_cancel(cancel)?;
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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum TargetKey {
    Object(ObjectId),
    ResourceName(Vec<u8>),
    Inline(usize),
}

struct ImageTarget {
    old_id: Option<ObjectId>,
    old_stream: Stream,
    names: Vec<Vec<u8>>,
    inline: bool,
    draw_indices: Vec<usize>,
}

struct DrawPlan {
    op_index: usize,
    transform: Matrix,
    name: Vec<u8>,
    was_inline: bool,
    visible: Option<VisibleRect>,
    replacement: Option<DrawReplacement>,
}

struct DrawReplacement {
    name: Vec<u8>,
    crop: Option<CropInfo>,
}

fn new_inline_resource_name(
    reserved: &mut HashSet<Vec<u8>>,
    new_xobjects: &Dictionary,
    counter: &mut usize,
) -> Vec<u8> {
    loop {
        let candidate = format!("ImRedacted{}", *counter).into_bytes();
        *counter += 1;
        if !reserved.contains(&candidate) && new_xobjects.get(&candidate).is_err() {
            reserved.insert(candidate.clone());
            return candidate;
        }
    }
}

type ResolvedXObjects = HashMap<Vec<u8>, (Option<ObjectId>, Stream)>;

/// Loaded page metadata, resources, content stream, and image draws.
struct RedactionContext {
    page_dict: Dictionary,
    resources: Dictionary,
    old_resources_id: Option<ObjectId>,
    xobjects: Dictionary,
    old_content_id: ObjectId,
    content: Content,
    draws: Vec<ImageDraw>,
}

/// Read and validate the page dictionary, annotations, resources, content
/// stream, and image draw statements in the same order as the original pass.
fn load_redaction_context(doc: &Document, target: &RedactPageTarget) -> Result<RedactionContext> {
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
    let content_bytes =
        decode_page_content_with_limit(&content_stream, page_number, MAX_DECOMPRESSED_BYTES)?;
    let content = Content::decode(&content_bytes)
        .map_err(|e| err(page_number, format!("cannot parse page content: {e}")))?;

    let draws = parse_image_draws(&content.operations, page_number)?;
    ensure_no_pattern_or_soft_mask_resources(doc, &resources, page_number)?;
    Ok(RedactionContext {
        page_dict,
        resources,
        old_resources_id,
        xobjects,
        old_content_id,
        content,
        draws,
    })
}

/// Clone the page dictionary and drop page thumbnails / XMP metadata, recording
/// their object ids as cleanup candidates.
fn strip_page_metadata(page_dict: &Dictionary, candidates: &mut Vec<ObjectId>) -> Dictionary {
    // Always drop page thumbnails and page-level XMP metadata: both can expose
    // hidden-side content independently of the image streams.
    let mut new_page_dict = page_dict.clone();
    if let Some(Object::Reference(id)) = new_page_dict.remove(b"Thumb") {
        candidates.push(id);
    }
    if let Some(Object::Reference(id)) = new_page_dict.remove(b"Metadata") {
        candidates.push(id);
    }
    new_page_dict
}

/// Resolve every direct-drawn XObject name to its object/stream and verify that
/// image resources are fully accounted for.
fn resolve_drawn_xobjects(
    doc: &Document,
    xobjects: &Dictionary,
    draws: &[ImageDraw],
    page_number: usize,
) -> Result<ResolvedXObjects> {
    let mut drawn_names: HashSet<Vec<u8>> = HashSet::new();
    for draw in draws {
        if let DrawSource::XObject(name) = &draw.source {
            drawn_names.insert(name.clone());
        }
    }
    let mut resolved_xobjects: ResolvedXObjects = HashMap::new();
    let mut drawn_ids: HashSet<ObjectId> = HashSet::new();
    for name in &drawn_names {
        let (old_id, stream) = lookup_xobject(doc, xobjects, name, page_number)?;
        if stream.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Image") {
            return Err(err(
                page_number,
                format!("XObject /{} is not an image", String::from_utf8_lossy(name)),
            ));
        }
        if let Some(id) = old_id {
            drawn_ids.insert(id);
        }
        resolved_xobjects.insert(name.clone(), (old_id, stream));
    }
    ensure_xobjects_accounted_for(doc, xobjects, &drawn_names, &drawn_ids, page_number)?;
    Ok(resolved_xobjects)
}

/// Build draw plans and group repeated draws of the same image into targets.
fn plan_image_draws(
    draws: Vec<ImageDraw>,
    resolved_xobjects: &ResolvedXObjects,
    kept_box: PdfRect,
    page_number: usize,
) -> Result<(Vec<DrawPlan>, Vec<ImageTarget>)> {
    let mut plans: Vec<DrawPlan> = Vec::with_capacity(draws.len());
    let mut targets: Vec<ImageTarget> = Vec::new();
    let mut target_by_key: HashMap<TargetKey, usize> = HashMap::new();
    for draw in draws {
        let visible = visible_rect(draw.transform, kept_box, page_number)?;
        let (key, old_id, old_stream, inline, resource_name) = match draw.source {
            DrawSource::XObject(name) => {
                let (old_id, stream) = resolved_xobjects
                    .get(&name)
                    .cloned()
                    .expect("drawn XObject resource was resolved above");
                let key = match old_id {
                    Some(id) => TargetKey::Object(id),
                    None => TargetKey::ResourceName(name.clone()),
                };
                (key, old_id, stream, false, Some(name))
            }
            DrawSource::Inline(stream) => {
                let key = TargetKey::Inline(draw.op_index);
                (key, None, normalize_inline_image(stream), true, None)
            }
        };
        let target_idx = match target_by_key.get(&key) {
            Some(&idx) => idx,
            None => {
                let idx = targets.len();
                targets.push(ImageTarget {
                    old_id,
                    old_stream,
                    names: Vec::new(),
                    inline,
                    draw_indices: Vec::new(),
                });
                target_by_key.insert(key, idx);
                idx
            }
        };
        if let Some(name) = &resource_name
            && !targets[target_idx].names.contains(name)
        {
            targets[target_idx].names.push(name.clone());
        }
        let plan_idx = plans.len();
        targets[target_idx].draw_indices.push(plan_idx);
        plans.push(DrawPlan {
            op_index: draw.op_index,
            transform: draw.transform,
            name: resource_name.unwrap_or_default(),
            was_inline: inline,
            visible,
            replacement: None,
        });
    }
    Ok((plans, targets))
}

/// Redact each image target's tree and populate the replacement XObject dictionary.
fn build_redacted_xobjects(
    doc: &mut Document,
    page_number: usize,
    targets: &[ImageTarget],
    plans: &mut [DrawPlan],
    xobjects: &Dictionary,
    candidates: &mut Vec<ObjectId>,
) -> Result<Dictionary> {
    let mut new_xobjects = Dictionary::new();
    let mut reserved_names: HashSet<Vec<u8>> =
        xobjects.iter().map(|(name, _)| name.clone()).collect();
    let mut generated_counter = 0usize;

    for target_info in targets {
        let retained: Vec<usize> = target_info
            .draw_indices
            .iter()
            .copied()
            .filter(|&pi| plans[pi].visible.is_some())
            .collect();
        if let Some(id) = target_info.old_id {
            candidates.push(id);
        }
        if retained.is_empty() {
            // Every draw lies entirely outside the kept area: omit the resource
            // (and the draws below), leaving old data unreachable for cleanup.
            continue;
        }
        let rects: Vec<VisibleRect> = retained
            .iter()
            .filter_map(|&pi| plans[pi].visible)
            .collect();
        let visible_set = VisibleSet::new(rects);
        let (new_image_id, old_deps, crop_info) =
            redact_image_tree(doc, page_number, &target_info.old_stream, &visible_set)?;
        candidates.extend(old_deps);
        if target_info.inline {
            let name = new_inline_resource_name(
                &mut reserved_names,
                &new_xobjects,
                &mut generated_counter,
            );
            new_xobjects.set(name.clone(), Object::Reference(new_image_id));
            for &pi in &retained {
                plans[pi].replacement = Some(DrawReplacement {
                    name: name.clone(),
                    crop: crop_info,
                });
            }
        } else {
            for name in &target_info.names {
                new_xobjects.set(name.clone(), Object::Reference(new_image_id));
            }
            for &pi in &retained {
                plans[pi].replacement = Some(DrawReplacement {
                    name: plans[pi].name.clone(),
                    crop: crop_info,
                });
            }
        }
    }
    Ok(new_xobjects)
}

/// Whether any draw needs content stream rewriting (inline replacement, dropped
/// draw, or cropped visible region).
fn page_content_needs_rewrite(plans: &[DrawPlan]) -> bool {
    plans.iter().any(|plan| {
        plan.was_inline
            || plan.replacement.is_none()
            || plan
                .replacement
                .as_ref()
                .is_some_and(|replacement| replacement.crop.is_some())
    })
}

/// Rebuild and encode the page content stream from draw plans, recording the old
/// content stream as a cleanup candidate.
fn rewrite_page_content(
    doc: &mut Document,
    page_number: usize,
    content: &Content,
    plans: &[DrawPlan],
    old_content_id: ObjectId,
    new_page_dict: &mut Dictionary,
    candidates: &mut Vec<ObjectId>,
) -> Result<()> {
    let plan_by_op: HashMap<usize, usize> = plans
        .iter()
        .enumerate()
        .map(|(pi, plan)| (plan.op_index, pi))
        .collect();
    let mut new_ops = Vec::with_capacity(content.operations.len() + plans.len() * 3);
    for (idx, op) in content.operations.iter().enumerate() {
        let Some(&pi) = plan_by_op.get(&idx) else {
            new_ops.push(op.clone());
            continue;
        };
        let plan = &plans[pi];
        let Some(replacement) = &plan.replacement else {
            continue;
        };
        let do_op = Operation::new("Do", vec![Object::Name(replacement.name.clone())]);
        if let Some(crop) = replacement.crop {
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
            let new_transform = Matrix::compose(plan.transform, scale);
            let inv = plan
                .transform
                .invert()
                .ok_or_else(|| err(page_number, "cannot invert image placement matrix"))?;
            let relative = Matrix::compose(inv, new_transform);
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
            new_ops.push(do_op);
            new_ops.push(Operation::new("Q", vec![]));
        } else {
            new_ops.push(do_op);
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
    Ok(())
}

/// Install the cloned resources with the replaced XObject dictionary and write
/// the updated page dictionary back into the document.
fn install_redacted_page(
    doc: &mut Document,
    page_id: ObjectId,
    resources: &Dictionary,
    old_resources_id: Option<ObjectId>,
    new_xobjects: Dictionary,
    mut new_page_dict: Dictionary,
    candidates: &mut Vec<ObjectId>,
) {
    // Clone the resource dictionaries so other pages sharing them keep their
    // original objects.
    if let Some(id) = old_resources_id {
        candidates.push(id);
    }
    let mut new_resources = resources.clone();
    new_resources.set("XObject", Object::Dictionary(new_xobjects));
    new_page_dict.set("Resources", Object::Dictionary(new_resources));

    doc.objects
        .insert(page_id, Object::Dictionary(new_page_dict));
}

fn redact_page(
    doc: &mut Document,
    target: &RedactPageTarget,
    candidates: &mut Vec<ObjectId>,
) -> Result<()> {
    let RedactionContext {
        page_dict,
        resources,
        old_resources_id,
        xobjects,
        old_content_id,
        content,
        draws,
    } = load_redaction_context(doc, target)?;
    let page_number = target.page_number;

    let mut new_page_dict = strip_page_metadata(&page_dict, candidates);
    if draws.is_empty() {
        if !xobjects.is_empty() {
            return Err(err(
                page_number,
                "page has /XObject resources but content draws no direct image; refusing silent success",
            ));
        }
        doc.objects
            .insert(target.page_id, Object::Dictionary(new_page_dict));
        return Ok(());
    }
    // The kept CropBox already clips the hidden area; original_box is not
    // needed for partial/off-page placement (intersection is with kept_box).
    let _ = target.original_box;

    let resolved_xobjects = resolve_drawn_xobjects(doc, &xobjects, &draws, page_number)?;
    let (mut plans, targets) =
        plan_image_draws(draws, &resolved_xobjects, target.kept_box, page_number)?;
    let new_xobjects = build_redacted_xobjects(
        doc,
        page_number,
        &targets,
        &mut plans,
        &xobjects,
        candidates,
    )?;
    if page_content_needs_rewrite(&plans) {
        rewrite_page_content(
            doc,
            page_number,
            &content,
            &plans,
            old_content_id,
            &mut new_page_dict,
            candidates,
        )?;
    }
    install_redacted_page(
        doc,
        target.page_id,
        &resources,
        old_resources_id,
        new_xobjects,
        new_page_dict,
        candidates,
    );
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

    #[test]
    fn strip_page_metadata_removes_thumb_and_metadata_in_order() {
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Thumb", Object::Reference((5, 0)));
        page.set("Metadata", Object::Reference((6, 0)));
        page.set("Keep", Object::Integer(7));

        let mut candidates = vec![(1, 0)];
        let stripped = strip_page_metadata(&page, &mut candidates);

        assert!(stripped.get(b"Thumb").is_err());
        assert!(stripped.get(b"Metadata").is_err());
        assert_eq!(stripped.get(b"Keep").unwrap(), &Object::Integer(7));
        assert_eq!(candidates, vec![(1, 0), (5, 0), (6, 0)]);
    }

    #[test]
    fn page_content_needs_rewrite_covers_replacement_and_crop_boundaries() {
        let base_plan = |op_index: usize| DrawPlan {
            op_index,
            transform: Matrix {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                e: 0.0,
                f: 0.0,
            },
            name: b"Im1".to_vec(),
            was_inline: false,
            visible: None,
            replacement: None,
        };

        // Missing replacement (dropped draw) or inline draws always rewrite.
        assert!(page_content_needs_rewrite(&[base_plan(0)]));
        let mut inline = base_plan(1);
        inline.was_inline = true;
        inline.replacement = Some(DrawReplacement {
            name: b"Im2".to_vec(),
            crop: None,
        });
        assert!(page_content_needs_rewrite(&[inline]));

        // Uncropped XObject replacement alone needs no rewrite; adding any crop does.
        let mut plain = base_plan(2);
        plain.replacement = Some(DrawReplacement {
            name: b"Im3".to_vec(),
            crop: None,
        });
        assert!(!page_content_needs_rewrite(&[plain]));

        let mut cropped = base_plan(3);
        cropped.replacement = Some(DrawReplacement {
            name: b"Im4".to_vec(),
            crop: Some(CropInfo {
                old_width: 10,
                old_height: 10,
                col_start: 0,
                col_end: 5,
                row_start: 0,
                row_end: 10,
            }),
        });
        assert!(page_content_needs_rewrite(&[cropped]));
    }

    #[test]
    fn decode_page_content_preserves_page_limit_error_wording() {
        let raw = Stream::new(Dictionary::new(), vec![0u8; 64]);
        assert_eq!(
            decode_page_content_with_limit(&raw, 4, 64).unwrap().len(),
            64
        );
        let err = decode_page_content_with_limit(&raw, 4, 63).unwrap_err();
        assert!(matches!(err, PdfukeiError::Redact(_)));
        let msg = err.to_string();
        assert!(
            msg.contains("page 4: cannot decode page content (limit 63 bytes): "),
            "unexpected message: {msg}"
        );

        let mut dict = Dictionary::new();
        dict.set("Filter", Object::Name(b"UnknownFilter".to_vec()));
        let corrupt = Stream::new(dict, vec![0, 1, 2, 3]);
        let err = decode_page_content_with_limit(&corrupt, 5, MAX_DECOMPRESSED_BYTES).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("page 5: cannot decode page content (limit 536870912 bytes): "),
            "unexpected message: {msg}"
        );
    }

    #[test]
    fn load_redaction_context_rejects_annotations_with_page_error() {
        let mut doc = Document::new();
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Annots", Object::Array(vec![Object::Null]));
        let page_id = doc.add_object(Object::Dictionary(page));
        let target = RedactPageTarget {
            page_id,
            page_number: 3,
            original_box: PdfRect::new(0.0, 0.0, 100.0, 100.0),
            kept_box: PdfRect::new(0.0, 0.0, 50.0, 100.0),
        };
        let err = match load_redaction_context(&doc, &target) {
            Err(err) => err,
            Ok(_) => panic!("annotations must be rejected"),
        };
        assert_eq!(
            err.to_string(),
            "Cannot remove hidden-side image data: page 3: annotations are not supported yet for redaction"
        );
    }
}
