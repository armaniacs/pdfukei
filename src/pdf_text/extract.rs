//! Bounded PDF content-stream inspection, text extraction, and operator stripping.

use std::collections::BTreeMap;

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream};

use crate::pdf_obj::{MAX_DECOMPRESSED_BYTES, decode_stream_with_limit};
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

use super::cmap::{decode_text_with_cmap, page_to_unicode_maps_with_limit};

/// Text-showing operators: pages containing any of these keep their existing
/// text layer and are skipped unless `--force-ocr` is given.
const TEXT_SHOW_OPS: [&str; 4] = ["Tj", "TJ", "'", "\""];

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

/// Resolve one 1-based output page number in the document page tree.
pub(super) fn output_page_id(
    page_map: &BTreeMap<u32, ObjectId>,
    output_page_number: usize,
) -> Result<ObjectId> {
    page_map
        .get(&(output_page_number as u32))
        .copied()
        .ok_or_else(|| {
            PdfukeiError::PdfStructure(format!(
                "Output page {} missing from document page tree",
                output_page_number
            ))
        })
}

/// Decode one content stream with a bounded decompression helper.
fn decode_content_stream_with_limit(
    stream: &Stream,
    id: ObjectId,
    max_bytes: usize,
) -> Result<Content<Vec<Operation>>> {
    let bytes = decode_stream_with_limit(stream, max_bytes).map_err(|e| {
        PdfukeiError::PdfStructure(format!("Failed to parse content stream {id:?}: {e}"))
    })?;
    Content::decode(&bytes).map_err(|e| {
        PdfukeiError::PdfStructure(format!("Failed to parse content stream {id:?}: {e}"))
    })
}

/// Dereference and decode content stream `id` of `doc` with a bounded limit.
fn decode_page_content_stream(
    doc: &Document,
    id: ObjectId,
    max_bytes: usize,
) -> Result<Content<Vec<Operation>>> {
    let stream = doc
        .get_object(id)
        .map_err(|_| PdfukeiError::PdfStructure(format!("Failed to dereference content {id:?}")))?;
    let stream = stream
        .as_stream()
        .map_err(|_| PdfukeiError::PdfStructure(format!("Content {id:?} is not a stream")))?;
    decode_content_stream_with_limit(stream, id, max_bytes)
}

/// `true` when any content stream of `page_id` contains a text-showing
/// operator (`Tj` / `TJ` / `'` / `"`).
pub fn has_existing_text_operations(doc: &Document, page_id: ObjectId) -> Result<bool> {
    has_existing_text_operations_with_limit(doc, page_id, MAX_DECOMPRESSED_BYTES)
}

pub(super) fn has_existing_text_operations_with_limit(
    doc: &Document,
    page_id: ObjectId,
    max_bytes: usize,
) -> Result<bool> {
    for id in page_content_ids(doc, page_id)? {
        let decoded = decode_page_content_stream(doc, id, max_bytes)?;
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

/// Outcome of [`strip_text_showing_operators`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StrippedStats {
    /// Content streams rewritten.
    pub streams_rewritten: usize,
    /// Text-showing operations removed.
    pub ops_removed: usize,
}

/// Remove text-showing operators (`Tj` / `TJ` / `'` / `"`) from every content
/// stream of `page_id`, leaving all other operations (including empty
/// `BT...ET` blocks and text-state operators) untouched.
///
/// Re-encoded with `set_plain_content`, so a stale `Filter` can never make
/// viewers decompress plain bytes. Image `XObject`s are never touched.
pub fn strip_text_showing_operators(
    doc: &mut Document,
    page_id: ObjectId,
) -> Result<StrippedStats> {
    strip_text_showing_operators_with_limit(doc, page_id, MAX_DECOMPRESSED_BYTES)
}

pub(super) fn strip_text_showing_operators_with_limit(
    doc: &mut Document,
    page_id: ObjectId,
    max_bytes: usize,
) -> Result<StrippedStats> {
    let mut stats = StrippedStats::default();
    for id in page_content_ids(doc, page_id)? {
        let kept: Vec<Operation> = {
            decode_page_content_stream(doc, id, max_bytes)?
                .operations
                .into_iter()
                .filter(|op| {
                    let keep = !TEXT_SHOW_OPS.contains(&op.operator.as_str());
                    if !keep {
                        stats.ops_removed += 1;
                    }
                    keep
                })
                .collect()
        };
        let bytes = Content { operations: kept }.encode().map_err(|e| {
            PdfukeiError::PdfStructure(format!("Failed to re-encode content stream {id:?}: {e}"))
        })?;
        match doc.get_object_mut(id).map_err(|_| {
            PdfukeiError::PdfStructure(format!("Failed to dereference content {id:?}"))
        })? {
            Object::Stream(s) => s.set_plain_content(bytes),
            _ => {
                return Err(PdfukeiError::PdfStructure(format!(
                    "Content {id:?} is not a stream"
                )));
            }
        }
        stats.streams_rewritten += 1;
    }
    Ok(stats)
}

/// Best-effort per-page text of an already-loaded document, in page-tree order.
///
/// Decodes `Tj` / `TJ` / `'` / `"` string operands using the active font's
/// `/ToUnicode` CMap when present (so Type0/CIDFont Japanese PDFs and
/// `pdfukei --ocr` outputs round-trip cleanly), falling back to UTF-16BE BOM
/// or UTF-8 decoding. Scanned pages without text contribute empty strings.
pub fn extract_document_text(doc: &Document) -> Vec<String> {
    extract_document_text_with_limit(doc, MAX_DECOMPRESSED_BYTES)
}

pub(super) fn extract_document_text_with_limit(doc: &Document, max_bytes: usize) -> Vec<String> {
    let mut pages = Vec::new();
    for (_, page_id) in doc.get_pages() {
        let font_maps = page_to_unicode_maps_with_limit(doc, page_id, max_bytes);
        let mut current_font: Option<Vec<u8>> = None;
        let mut chunks = Vec::new();
        if let Ok(ids) = page_content_ids(doc, page_id) {
            for id in ids {
                let Ok(obj) = doc.get_object(id) else {
                    continue;
                };
                let Ok(stream) = obj.as_stream() else {
                    continue;
                };
                let Ok(bytes) = decode_stream_with_limit(stream, max_bytes) else {
                    continue;
                };
                let Ok(decoded) = Content::decode(&bytes) else {
                    continue;
                };
                for op in &decoded.operations {
                    match op.operator.as_str() {
                        "Tf" => {
                            if let Some(Object::Name(name)) = op.operands.first() {
                                current_font = Some(name.clone());
                            }
                        }
                        "Tj" | "'" => {
                            if let Some(Object::String(bytes, _)) = op.operands.first() {
                                let cmap = current_font.as_deref().and_then(|f| font_maps.get(f));
                                chunks.push(decode_text_with_cmap(bytes, cmap));
                            }
                        }
                        "\"" => {
                            if let Some(Object::String(bytes, _)) = op.operands.last() {
                                let cmap = current_font.as_deref().and_then(|f| font_maps.get(f));
                                chunks.push(decode_text_with_cmap(bytes, cmap));
                            }
                        }
                        "TJ" => {
                            if let Some(Object::Array(items)) = op.operands.first() {
                                let cmap = current_font.as_deref().and_then(|f| font_maps.get(f));
                                let mut run = String::new();
                                for item in items {
                                    if let Object::String(bytes, _) = item {
                                        run.push_str(&decode_text_with_cmap(bytes, cmap));
                                    }
                                }
                                chunks.push(run);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        pages.push(chunks.join("\n"));
    }
    pages
}

/// Per-output-page text-layer presence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextLayerPage {
    /// 1-based page index in the post-split output PDF.
    pub output_page_number: usize,
    /// 1-based page index in the original input PDF.
    pub source_input_page: usize,
    /// Whether the page already carries an embedded text layer.
    pub has_text_layer: bool,
}

/// Report embedded-text presence for each post-split output page.
pub fn page_text_presence(
    doc: &Document,
    output_layout: &[OutputPageLayout],
) -> Result<Vec<TextLayerPage>> {
    let page_map = doc.get_pages();
    output_layout
        .iter()
        .map(|layout| {
            let page_id = output_page_id(&page_map, layout.output_page_number)?;
            Ok(TextLayerPage {
                output_page_number: layout.output_page_number,
                source_input_page: layout.source_input_page,
                has_text_layer: has_existing_text_operations(doc, page_id)?,
            })
        })
        .collect()
}
