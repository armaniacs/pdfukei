//! Lossless transparent-text PDF embedding for on-device OCR results.
//!
//! [`embed_transparent_text_layer`] takes the post-split [`lopdf::Document`]
//! (already rewritten by [`crate::splitter`]) plus per-page [`OcrPageResult`]
//! lines and appends, per output page, an independent invisible-text stream
//! (`3 Tr`) referencing one shared glyphless font ([`font`]) with a dynamic
//! `ToUnicode` CMap. Original `/Contents` streams and `/XObject` images are
//! never decoded, recompressed, or rewritten — the overlay is appended as a
//! new stream in the page's `/Contents` array — so the I1 lossless invariant
//! (`tests/architecture_guard.rs`) keeps passing.

pub mod coords;
pub mod font;

use std::collections::BTreeMap;

use lopdf::{Document, Object, ObjectId, Stream, StringFormat, dictionary};

use crate::geometry::Rotation;
use crate::ocr::OcrPageResult;
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

use coords::quad_to_user_bbox;
use font::{build_glyphless_font, to_unicode_cmap};

/// Resource name of the shared overlay font (avoids collisions with `/F1` etc.).
pub const OVERLAY_FONT_RESOURCE_NAME: &str = "PdfukeiOcr0";
/// Base font name shared by the `Type0` font, its `CIDFontType2` descendant,
/// and the embedded `FontDescriptor` (must match the TTF PostScript name).
pub const OVERLAY_BASE_FONT_NAME: &str = "PdfukeiOcr";

/// Text-showing operators: pages containing any of these keep their existing
/// text layer and are skipped unless `--force-ocr` is given.
const TEXT_SHOW_OPS: [&str; 4] = ["Tj", "TJ", "'", "\""];

/// Outcome of [`embed_transparent_text_layer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbedSummary {
    /// Pages that gained a transparent-text overlay.
    pub embedded_pages: usize,
    /// Pages left untouched (pre-existing text without `--force-ocr`, or no lines).
    pub skipped_pages: usize,
}

/// Collect the direct content-stream ids of `page_id` (`Reference` or `Array`).
fn page_content_ids(doc: &Document, page_id: ObjectId) -> Result<Vec<ObjectId>> {
    let dict = doc.get_dictionary(page_id).map_err(|_| {
        PdfukeiError::PdfStructure(format!("Missing page dictionary for page {page_id:?}"))
    })?;
    match dict.get(b"Contents") {
        Ok(Object::Reference(id)) => Ok(vec![*id]),
        Ok(Object::Array(arr)) => arr
            .iter()
            .map(|o| {
                o.as_reference().map_err(|_| {
                    PdfukeiError::PdfStructure(format!(
                        "Non-reference in /Contents array on page {page_id:?}"
                    ))
                })
            })
            .collect(),
        Ok(other) => Err(PdfukeiError::PdfStructure(format!(
            "Unexpected /Contents shape on page {page_id:?}: {other:?}"
        ))),
        Err(_) => Ok(Vec::new()),
    }
}

/// `true` when any content stream of `page_id` contains a text-showing
/// operator (`Tj` / `TJ` / `'` / `"`).
pub fn has_existing_text_operations(doc: &Document, page_id: ObjectId) -> Result<bool> {
    for id in page_content_ids(doc, page_id)? {
        let stream = doc.get_object(id).map_err(|_| {
            PdfukeiError::PdfStructure(format!("Failed to dereference content {id:?}"))
        })?;
        let stream = stream
            .as_stream()
            .map_err(|_| PdfukeiError::PdfStructure(format!("Content {id:?} is not a stream")))?;
        let decoded = stream.decode_content().map_err(|e| {
            PdfukeiError::PdfStructure(format!("Failed to parse content stream {id:?}: {e}"))
        })?;
        if decoded
            .operations
            .iter()
            .any(|op| TEXT_SHOW_OPS.contains(&op.operator.as_str()))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Format a PDF number: whole values as integers, others trimmed to 3 decimals.
fn fmt_num(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Resolve a possibly-indirect dictionary object to an owned copy.
fn deref_dict(doc: &Document, obj: &Object) -> Result<lopdf::Dictionary> {
    match obj {
        Object::Reference(id) => doc
            .get_object(*id)
            .map_err(|_| PdfukeiError::PdfStructure(format!("Failed to dereference {id:?}")))?
            .as_dict()
            .cloned()
            .map_err(|_| PdfukeiError::PdfStructure(format!("Object {id:?} is not a dictionary"))),
        Object::Dictionary(d) => Ok(d.clone()),
        other => Err(PdfukeiError::PdfStructure(format!(
            "Expected dictionary or reference, got {other:?}"
        ))),
    }
}

/// Build one overlay content stream for a page: `q BT ... ET Q` with invisible
/// (`3 Tr`) glyph runs placed at user-space line boxes.
fn build_overlay_stream(page: &OcrPageResult, font_cids: &BTreeMap<char, u32>) -> Vec<u8> {
    let rotation = Rotation::from_degrees(page.rotation_degrees);
    let mut out = String::from("q\n");
    for line in &page.lines {
        if line.text.is_empty() {
            continue;
        }
        let (min_x, min_y, max_x, max_y) = quad_to_user_bbox(
            &line.quad,
            page.crop_box,
            rotation,
            page.image_width_px,
            page.image_height_px,
        );
        let mut cid_bytes: Vec<u8> = Vec::with_capacity(line.text.len() * 2);
        for c in line.text.chars() {
            let cid = font_cids
                .get(&c)
                .copied()
                .expect("overlay font is built from the same page text");
            cid_bytes.extend_from_slice(&(cid as u16).to_be_bytes());
        }
        let hex: String = cid_bytes.iter().map(|b| format!("{b:02X}")).collect();
        if line.vertical {
            let size = (max_x - min_x).clamp(1.0, 144.0);
            out.push_str(&format!(
                "BT /{OVERLAY_FONT_RESOURCE_NAME} {} Tf 3 Tr 0 {} {} 0 {} {} Tm <{hex}> Tj ET\n",
                fmt_num(size),
                fmt_num(-size),
                fmt_num(size),
                fmt_num(min_x),
                fmt_num(max_y),
            ));
        } else {
            let size = (max_y - min_y).clamp(1.0, 144.0);
            out.push_str(&format!(
                "BT /{OVERLAY_FONT_RESOURCE_NAME} {} Tf 3 Tr {} 0 0 {} {} {} Tm <{hex}> Tj ET\n",
                fmt_num(size),
                fmt_num(size),
                fmt_num(size),
                fmt_num(min_x),
                fmt_num(min_y),
            ));
        }
    }
    out.push_str("Q\n");
    out.into_bytes()
}

/// Append transparent-text overlays for `ocr_pages` to the already-split `doc`.
///
/// Pages that already carry text are skipped unless `force_ocr` is set; pages
/// without OCR lines are always skipped. Returns per-page outcome counts.
/// When nothing needs embedding, the document is left completely untouched
/// (no font objects are added).
pub fn embed_transparent_text_layer(
    doc: &mut Document,
    output_layout: &[OutputPageLayout],
    ocr_pages: &[OcrPageResult],
    force_ocr: bool,
) -> Result<EmbedSummary> {
    let page_map = doc.get_pages();
    let ocr_by_page: BTreeMap<usize, &OcrPageResult> = ocr_pages
        .iter()
        .map(|p| (p.output_page_number, p))
        .collect();

    // Decide per page first so a no-op run adds zero objects.
    let mut plan: Vec<(OutputPageLayout, &OcrPageResult)> = Vec::new();
    let mut skipped_pages = 0usize;
    for layout in output_layout {
        let page_id = page_map
            .get(&(layout.output_page_number as u32))
            .ok_or_else(|| {
                PdfukeiError::PdfStructure(format!(
                    "Output page {} missing from document page tree",
                    layout.output_page_number
                ))
            })?;
        let ocr = ocr_by_page.get(&layout.output_page_number).copied();
        let has_lines = ocr.is_some_and(|p| !p.lines.is_empty());
        if !has_lines {
            skipped_pages += 1;
            continue;
        }
        if !force_ocr && has_existing_text_operations(doc, *page_id)? {
            skipped_pages += 1;
            continue;
        }
        plan.push((*layout, ocr.expect("checked above")));
    }
    if plan.is_empty() {
        return Ok(EmbedSummary {
            embedded_pages: 0,
            skipped_pages,
        });
    }

    // One shared subset font for the whole document.
    let all_text: String = plan
        .iter()
        .flat_map(|(_, p)| p.lines.iter().map(|l| l.text.as_str()))
        .collect();
    let font = build_glyphless_font(&all_text);
    let font_cids: BTreeMap<char, u32> = font
        .chars_in_order
        .iter()
        .enumerate()
        .map(|(i, c)| (*c, i as u32 + 1))
        .collect();

    let font_file_id = doc.add_object(Stream::new(
        dictionary! {
            "Length1" => Object::Integer(font.ttf_bytes.len() as i64),
        },
        font.ttf_bytes.clone(),
    ));
    let descriptor_id = doc.add_object(Object::Dictionary(dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => Object::Name(OVERLAY_BASE_FONT_NAME.as_bytes().to_vec()),
        "Flags" => Object::Integer(4),
        "FontBBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()],
        "ItalicAngle" => Object::Integer(0),
        "Ascent" => Object::Integer(800),
        "Descent" => Object::Integer(-200),
        "CapHeight" => Object::Integer(700),
        "StemV" => Object::Integer(0),
        "FontFile2" => Object::Reference(font_file_id),
    }));
    let cid_font_id = doc.add_object(Object::Dictionary(dictionary! {
        "Type" => "Font",
        "Subtype" => "CIDFontType2",
        "BaseFont" => Object::Name(OVERLAY_BASE_FONT_NAME.as_bytes().to_vec()),
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::String(b"Adobe".to_vec(), StringFormat::Literal),
            "Ordering" => Object::String(b"Identity".to_vec(), StringFormat::Literal),
            "Supplement" => Object::Integer(0),
        },
        "DW" => Object::Integer(1000),
        "FontDescriptor" => Object::Reference(descriptor_id),
        "CIDToGIDMap" => Object::Name(b"Identity".to_vec()),
    }));
    let cmap_id = doc.add_object(Stream::new(
        dictionary! {},
        to_unicode_cmap(&font.chars_in_order),
    ));
    let type0_id = doc.add_object(Object::Dictionary(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type0",
        "BaseFont" => Object::Name(OVERLAY_BASE_FONT_NAME.as_bytes().to_vec()),
        "Encoding" => Object::Name(b"Identity-H".to_vec()),
        "DescendantFonts" => vec![Object::Reference(cid_font_id)],
        "ToUnicode" => Object::Reference(cmap_id),
    }));

    // Pages split from one spread share a `/Resources` reference; reuse the
    // rewritten dictionary instead of duplicating the font entry per page.
    let mut resources_cache: BTreeMap<Option<ObjectId>, ObjectId> = BTreeMap::new();
    let mut embedded_pages = 0usize;
    for (layout, ocr_page) in &plan {
        let page_id = page_map[&(layout.output_page_number as u32)];

        let overlay_id = doc.add_object(Stream::new(
            dictionary! {},
            build_overlay_stream(ocr_page, &font_cids),
        ));
        {
            let page_dict = doc.get_dictionary_mut(page_id).map_err(|_| {
                PdfukeiError::PdfStructure(format!("Missing page dictionary {page_id:?}"))
            })?;
            match page_dict.get(b"Contents") {
                Ok(Object::Reference(_)) => {
                    let old = page_dict.get(b"Contents").unwrap().clone();
                    page_dict.set(
                        "Contents",
                        Object::Array(vec![old, Object::Reference(overlay_id)]),
                    );
                }
                Ok(Object::Array(_)) => {
                    let arr = page_dict.get_mut(b"Contents").unwrap();
                    if let Object::Array(items) = arr {
                        items.push(Object::Reference(overlay_id));
                    }
                }
                _ => {
                    page_dict.set(
                        "Contents",
                        Object::Array(vec![Object::Reference(overlay_id)]),
                    );
                }
            }
        }

        let old_resources_key: Option<ObjectId> =
            match doc.get_dictionary(page_id).unwrap().get(b"Resources") {
                Ok(Object::Reference(id)) => Some(*id),
                _ => None,
            };
        let new_resources_id = match resources_cache.entry(old_resources_key) {
            std::collections::btree_map::Entry::Occupied(occupied) => *occupied.get(),
            std::collections::btree_map::Entry::Vacant(vacant) => {
                let base_dict = match doc.get_dictionary(page_id).unwrap().get(b"Resources") {
                    Ok(obj) => deref_dict(doc, &obj.clone())?,
                    Err(_) => dictionary! {},
                };
                let mut fonts_dict = match base_dict.get(b"Font") {
                    Ok(obj) => deref_dict(doc, obj)?,
                    Err(_) => dictionary! {},
                };
                fonts_dict.set(OVERLAY_FONT_RESOURCE_NAME, Object::Reference(type0_id));
                let mut new_resources = base_dict;
                new_resources.set("Font", Object::Dictionary(fonts_dict));
                let new_id = doc.add_object(Object::Dictionary(new_resources));
                *vacant.insert(new_id)
            }
        };
        doc.get_dictionary_mut(page_id)
            .unwrap()
            .set("Resources", Object::Reference(new_resources_id));
        embedded_pages += 1;
    }

    Ok(EmbedSummary {
        embedded_pages,
        skipped_pages,
    })
}
