//! Lossless transparent-text overlay embedding using a shared glyphless font.

use std::collections::BTreeMap;

use lopdf::{Document, Object, ObjectId, Stream, StringFormat, dictionary};

use crate::geometry::Rotation;
use crate::ocr::OcrPageResult;
use crate::pdf_obj::deref_dict;
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

use super::coords::line_text_matrix;
use super::extract::{has_existing_text_operations, output_page_id, strip_text_showing_operators};
use super::font::{GlyphlessFont, build_glyphless_font, to_unicode_cmap};

/// Resource name of the shared overlay font (avoids collisions with `/F1` etc.).
pub const OVERLAY_FONT_RESOURCE_NAME: &str = "PdfukeiOcr0";
/// Base font name shared by the `Type0` font, its `CIDFontType2` descendant,
/// and the embedded `FontDescriptor` (must match the TTF PostScript name).
pub const OVERLAY_BASE_FONT_NAME: &str = "PdfukeiOcr";

/// Outcome of [`embed_transparent_text_layer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbedSummary {
    /// Pages that gained a transparent-text overlay.
    pub embedded_pages: usize,
    /// Pages left untouched (no OCR lines, or pre-existing text in Keep mode).
    pub skipped_pages: usize,
    /// Pages whose pre-existing text layer was stripped before embedding.
    pub stripped_pages: usize,
}

/// Format a PDF number: whole values as integers, others trimmed to 3 decimals.
fn fmt_num(v: f64) -> String {
    let v = if v.abs() < 1e-9 { 0.0 } else { v };
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.3}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" {
            "0".to_string()
        } else {
            trimmed.to_string()
        }
    }
}

/// Build one overlay content stream for a page: `q BT ... ET Q` with invisible
/// (`3 Tr`) glyph runs placed at user-space line boxes.
pub(super) fn build_overlay_stream(page: &OcrPageResult, font: &GlyphlessFont) -> Result<Vec<u8>> {
    let rotation = Rotation::from_degrees(page.rotation_degrees);
    let mut out = String::from("q\n");
    for line in &page.lines {
        if line.text.is_empty() {
            continue;
        }
        let char_count = line.text.chars().count();
        let [a, b, c, d, tx, ty] = line_text_matrix(
            &line.quad,
            char_count,
            line.vertical,
            page.crop_box,
            rotation,
            page.image_width_px,
            page.image_height_px,
        );
        let mut cid_bytes: Vec<u8> = Vec::with_capacity(char_count * 2);
        for ch in line.text.chars() {
            let cid = font.cid_of(ch).ok_or_else(|| {
                PdfukeiError::PdfStructure(format!(
                    "Overlay font is missing glyph mapping for {ch:?} on output page {}",
                    page.output_page_number
                ))
            })?;
            cid_bytes.extend_from_slice(&(cid as u16).to_be_bytes());
        }
        let hex: String = cid_bytes.iter().map(|b| format!("{b:02X}")).collect();
        out.push_str(&format!(
            "BT /{OVERLAY_FONT_RESOURCE_NAME} 1 Tf 3 Tr {} {} {} {} {} {} Tm <{hex}> Tj ET\n",
            fmt_num(a),
            fmt_num(b),
            fmt_num(c),
            fmt_num(d),
            fmt_num(tx),
            fmt_num(ty),
        ));
    }
    out.push_str("Q\n");
    Ok(out.into_bytes())
}

/// How [`embed_transparent_text_layer`] treats pages that already carry text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextEmbedMode {
    /// Leave text pages untouched (previous default behavior).
    #[default]
    KeepExisting,
    /// Strip the pre-existing text layer, then embed fresh OCR text.
    /// Pages where OCR produced no lines are still left untouched (never
    /// destroy the only text a page has).
    ReplaceExisting,
}

impl From<bool> for TextEmbedMode {
    /// Maps the legacy `--force-ocr` flag: `true` replaces, `false` keeps.
    fn from(force_ocr: bool) -> Self {
        if force_ocr {
            Self::ReplaceExisting
        } else {
            Self::KeepExisting
        }
    }
}

/// Build a fresh `/Resources` dictionary for `page_id` with the overlay font
/// added, preserving every other entry (`/XObject`, `/ProcSet`, existing
/// `/Font`, ...). Always creates a new object; callers decide reuse.
pub(super) fn rewrite_resources_with_overlay_font(
    doc: &mut Document,
    page_id: ObjectId,
    type0_id: ObjectId,
) -> Result<ObjectId> {
    let page_dict = doc.get_dictionary(page_id).map_err(|_| {
        PdfukeiError::PdfStructure(format!("Missing page dictionary for page {page_id:?}"))
    })?;
    let base_dict = match page_dict.get(b"Resources") {
        Ok(obj) => deref_dict(doc, obj)?,
        Err(_) => dictionary! {},
    };
    let mut fonts_dict = match base_dict.get(b"Font") {
        Ok(obj) => deref_dict(doc, obj)?,
        Err(_) => dictionary! {},
    };
    fonts_dict.set(OVERLAY_FONT_RESOURCE_NAME, Object::Reference(type0_id));
    let mut new_resources = base_dict;
    new_resources.set("Font", Object::Dictionary(fonts_dict));
    Ok(doc.add_object(Object::Dictionary(new_resources)))
}

/// Build the error for a page object whose dictionary cannot be fetched.
fn missing_page_dictionary(page_id: ObjectId) -> PdfukeiError {
    PdfukeiError::PdfStructure(format!("Missing page dictionary {page_id:?}"))
}

/// Add the shared glyphless font object graph to `doc` and return it with the
/// Type0 font object id referenced from each page's `/Resources /Font`.
fn add_shared_overlay_font(doc: &mut Document, all_text: &str) -> (GlyphlessFont, ObjectId) {
    let font = build_glyphless_font(all_text);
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
    (font, type0_id)
}

/// Append transparent-text overlays for `ocr_pages` to the already-split `doc`.
///
/// Pages that already carry text are skipped unless `mode` is `ReplaceExisting`; pages
/// without OCR lines are always skipped. Returns per-page outcome counts.
/// When nothing needs embedding, the document is left completely untouched
/// (no font objects are added).
pub fn embed_transparent_text_layer(
    doc: &mut Document,
    output_layout: &[OutputPageLayout],
    ocr_pages: &[OcrPageResult],
    mode: TextEmbedMode,
) -> Result<EmbedSummary> {
    let page_map = doc.get_pages();
    let ocr_by_page: BTreeMap<usize, &OcrPageResult> = ocr_pages
        .iter()
        .map(|p| (p.output_page_number, p))
        .collect();

    // Decide per page first so a no-op run adds zero objects.
    let mut plan: Vec<(OutputPageLayout, &OcrPageResult)> = Vec::new();
    let mut skipped_pages = 0usize;
    let mut stripped_pages = 0usize;
    for layout in output_layout {
        let page_id = output_page_id(&page_map, layout.output_page_number)?;
        let Some(ocr) = ocr_by_page
            .get(&layout.output_page_number)
            .copied()
            .filter(|ocr| !ocr.lines.is_empty())
        else {
            skipped_pages += 1;
            continue;
        };
        let has_text = has_existing_text_operations(doc, page_id)?;
        match (mode, has_text) {
            (_, false) => {}
            (TextEmbedMode::KeepExisting, true) => {
                skipped_pages += 1;
                continue;
            }
            (TextEmbedMode::ReplaceExisting, true) => {
                strip_text_showing_operators(doc, page_id)?;
                stripped_pages += 1;
            }
        }
        plan.push((*layout, ocr));
    }
    if plan.is_empty() {
        return Ok(EmbedSummary {
            embedded_pages: 0,
            skipped_pages,
            stripped_pages,
        });
    }

    // One shared subset font for the whole document.
    let all_text: String = plan
        .iter()
        .flat_map(|(_, p)| p.lines.iter().map(|l| l.text.as_str()))
        .collect();
    let (font, type0_id) = add_shared_overlay_font(doc, &all_text);

    // Pages split from one spread share a `/Resources` reference; reuse the
    // rewritten dictionary instead of duplicating the font entry per page.
    // NOTE: only shared *references* may be reused. Inline (direct)
    // `/Resources` dicts must always be rewritten per page: two pages can
    // carry structurally identical inline dicts pointing at different
    // `/XObject` images, and reusing the first page's rewrite orphans the
    // other pages' images (blank output pages).
    let mut resources_cache: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
    let mut embedded_pages = 0usize;
    for (layout, ocr_page) in &plan {
        let page_id = output_page_id(&page_map, layout.output_page_number)?;

        let overlay_stream = build_overlay_stream(ocr_page, &font)?;
        let overlay_id = doc.add_object(Stream::new(dictionary! {}, overlay_stream));
        {
            let page_dict = doc
                .get_dictionary_mut(page_id)
                .map_err(|_| missing_page_dictionary(page_id))?;
            match page_dict.get_mut(b"Contents") {
                Ok(Object::Reference(old)) => {
                    let old_id = *old;
                    page_dict.set(
                        "Contents",
                        Object::Array(vec![
                            Object::Reference(old_id),
                            Object::Reference(overlay_id),
                        ]),
                    );
                }
                Ok(Object::Array(items)) => {
                    items.push(Object::Reference(overlay_id));
                }
                _ => {
                    page_dict.set(
                        "Contents",
                        Object::Array(vec![Object::Reference(overlay_id)]),
                    );
                }
            }
        }

        let resources_obj = doc
            .get_dictionary(page_id)
            .map_err(|_| missing_page_dictionary(page_id))?
            .get(b"Resources")
            .cloned();
        let new_resources_id = match resources_obj {
            Ok(Object::Reference(id)) => match resources_cache.entry(id) {
                std::collections::btree_map::Entry::Occupied(occupied) => *occupied.get(),
                std::collections::btree_map::Entry::Vacant(vacant) => {
                    let new_id = rewrite_resources_with_overlay_font(doc, page_id, type0_id)?;
                    *vacant.insert(new_id)
                }
            },
            // Inline or missing `/Resources`: always rewrite per page, never
            // reuse another page's dictionary (see cache comment above).
            _ => rewrite_resources_with_overlay_font(doc, page_id, type0_id)?,
        };
        doc.get_dictionary_mut(page_id)
            .map_err(|_| missing_page_dictionary(page_id))?
            .set("Resources", Object::Reference(new_resources_id));
        embedded_pages += 1;
    }

    Ok(EmbedSummary {
        embedded_pages,
        skipped_pages,
        stripped_pages,
    })
}
