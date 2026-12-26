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

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream, StringFormat, dictionary};

use crate::geometry::Rotation;
use crate::ocr::OcrPageResult;
use crate::pdf_obj::{MAX_DECOMPRESSED_BYTES, decode_stream_with_limit, deref_dict};
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

use coords::line_text_matrix;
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
    /// Pages left untouched (no OCR lines, or pre-existing text in Keep mode).
    pub skipped_pages: usize,
    /// Pages whose pre-existing text layer was stripped before embedding.
    pub stripped_pages: usize,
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

/// `true` when any content stream of `page_id` contains a text-showing
/// operator (`Tj` / `TJ` / `'` / `"`).
pub fn has_existing_text_operations(doc: &Document, page_id: ObjectId) -> Result<bool> {
    has_existing_text_operations_with_limit(doc, page_id, MAX_DECOMPRESSED_BYTES)
}

fn has_existing_text_operations_with_limit(
    doc: &Document,
    page_id: ObjectId,
    max_bytes: usize,
) -> Result<bool> {
    for id in page_content_ids(doc, page_id)? {
        let stream = doc.get_object(id).map_err(|_| {
            PdfukeiError::PdfStructure(format!("Failed to dereference content {id:?}"))
        })?;
        let stream = stream
            .as_stream()
            .map_err(|_| PdfukeiError::PdfStructure(format!("Content {id:?} is not a stream")))?;
        let decoded = decode_content_stream_with_limit(stream, id, max_bytes)?;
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

fn strip_text_showing_operators_with_limit(
    doc: &mut Document,
    page_id: ObjectId,
    max_bytes: usize,
) -> Result<StrippedStats> {
    let mut stats = StrippedStats::default();
    for id in page_content_ids(doc, page_id)? {
        let kept: Vec<Operation> = {
            let stream = doc.get_object(id).map_err(|_| {
                PdfukeiError::PdfStructure(format!("Failed to dereference content {id:?}"))
            })?;
            let stream = stream.as_stream().map_err(|_| {
                PdfukeiError::PdfStructure(format!("Content {id:?} is not a stream"))
            })?;
            let decoded = decode_content_stream_with_limit(stream, id, max_bytes)?;
            decoded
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

/// Best-effort per-page text of an already-loaded document, in page-tree order.
///
/// Decodes `Tj` / `TJ` / `'` / `"` string operands using the active font's
/// `/ToUnicode` CMap when present (so Type0/CIDFont Japanese PDFs and
/// `pdfukei --ocr` outputs round-trip cleanly), falling back to UTF-16BE BOM
/// or UTF-8 decoding. Scanned pages without text contribute empty strings.
pub fn extract_document_text(doc: &Document) -> Vec<String> {
    extract_document_text_with_limit(doc, MAX_DECOMPRESSED_BYTES)
}

fn extract_document_text_with_limit(doc: &Document, max_bytes: usize) -> Vec<String> {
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

#[derive(Debug, Default)]
struct ToUnicodeMap {
    map_1byte: BTreeMap<u8, String>,
    map_2byte: BTreeMap<u16, String>,
    prefer_two_byte: bool,
}

impl ToUnicodeMap {
    fn decode(&self, bytes: &[u8]) -> Option<String> {
        if self.map_1byte.is_empty() && self.map_2byte.is_empty() {
            return None;
        }
        let mut out = String::new();
        let mut i = 0;
        let mut matched_any = false;
        while i < bytes.len() {
            if self.prefer_two_byte && i + 1 < bytes.len() {
                let code = u16::from_be_bytes([bytes[i], bytes[i + 1]]);
                if let Some(s) = self.map_2byte.get(&code) {
                    out.push_str(s);
                    matched_any = true;
                    i += 2;
                    continue;
                }
                if let Some(s) = self.map_1byte.get(&bytes[i]) {
                    out.push_str(s);
                    matched_any = true;
                    i += 1;
                    continue;
                }
                i += 2;
            } else {
                if let Some(s) = self.map_1byte.get(&bytes[i]) {
                    out.push_str(s);
                    matched_any = true;
                    i += 1;
                    continue;
                }
                if i + 1 < bytes.len() {
                    let code = u16::from_be_bytes([bytes[i], bytes[i + 1]]);
                    if let Some(s) = self.map_2byte.get(&code) {
                        out.push_str(s);
                        matched_any = true;
                        i += 2;
                        continue;
                    }
                }
                i += 1;
            }
        }
        matched_any.then_some(out)
    }
}

fn page_to_unicode_maps_with_limit(
    doc: &Document,
    page_id: ObjectId,
    max_bytes: usize,
) -> BTreeMap<Vec<u8>, ToUnicodeMap> {
    let mut maps = BTreeMap::new();
    let Some(res_dict) = resolve_inherited_resources(doc, page_id) else {
        return maps;
    };
    let Ok(font_obj) = res_dict.get(b"Font") else {
        return maps;
    };
    let Ok(font_dict) = deref_dict(doc, font_obj) else {
        return maps;
    };
    for (font_name, entry) in font_dict.iter() {
        let Ok(fdict) = deref_dict(doc, entry) else {
            continue;
        };
        let Ok(tu_obj) = fdict.get(b"ToUnicode") else {
            continue;
        };
        let stream = match tu_obj {
            Object::Reference(id) => doc.get_object(*id).ok().and_then(|o| o.as_stream().ok()),
            Object::Stream(s) => Some(s),
            _ => None,
        };
        let Some(stream) = stream else {
            continue;
        };
        let Ok(bytes) = decode_stream_with_limit(stream, max_bytes) else {
            continue;
        };
        let parsed = parse_to_unicode_cmap(&bytes);
        if !parsed.map_1byte.is_empty() || !parsed.map_2byte.is_empty() {
            maps.insert(font_name.clone(), parsed);
        }
    }
    maps
}

fn resolve_inherited_resources(doc: &Document, mut node_id: ObjectId) -> Option<lopdf::Dictionary> {
    for _ in 0..32 {
        let dict = doc.get_dictionary(node_id).ok()?;
        if let Ok(res_obj) = dict.get(b"Resources")
            && let Ok(res_dict) = deref_dict(doc, res_obj)
        {
            return Some(res_dict);
        }
        match dict.get(b"Parent").ok() {
            Some(Object::Reference(parent_id)) => node_id = *parent_id,
            _ => break,
        }
    }
    None
}

#[derive(Debug, PartialEq, Eq)]
enum CmapToken {
    Hex(Vec<u8>),
    LBracket,
    RBracket,
    Word(String),
}

fn tokenize_cmap(data: &[u8]) -> Vec<CmapToken> {
    let mut tokens = Vec::new();
    let mut i = 0;
    let n = data.len();
    while i < n {
        let b = data[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'%' {
            while i < n && data[i] != b'\n' && data[i] != b'\r' {
                i += 1;
            }
            continue;
        }
        if b == b'<' {
            if i + 1 < n && data[i + 1] == b'<' {
                i += 2;
                continue;
            }
            i += 1;
            let mut hex_digits = Vec::new();
            while i < n && data[i] != b'>' {
                if data[i].is_ascii_hexdigit() {
                    hex_digits.push(data[i]);
                }
                i += 1;
            }
            if i < n && data[i] == b'>' {
                i += 1;
            }
            if hex_digits.len() % 2 == 1 {
                hex_digits.push(b'0');
            }
            let mut bytes = Vec::with_capacity(hex_digits.len() / 2);
            for pair in hex_digits.as_chunks::<2>().0 {
                if let (Some(hi), Some(lo)) = (hex_val(pair[0]), hex_val(pair[1])) {
                    bytes.push((hi << 4) | lo);
                }
            }
            tokens.push(CmapToken::Hex(bytes));
            continue;
        }
        if b == b'>' {
            i += 1;
            continue;
        }
        if b == b'[' {
            tokens.push(CmapToken::LBracket);
            i += 1;
            continue;
        }
        if b == b']' {
            tokens.push(CmapToken::RBracket);
            i += 1;
            continue;
        }
        let start = i;
        while i < n
            && !data[i].is_ascii_whitespace()
            && !matches!(data[i], b'<' | b'>' | b'[' | b']' | b'%')
        {
            i += 1;
        }
        if let Ok(word) = std::str::from_utf8(&data[start..i]) {
            tokens.push(CmapToken::Word(word.to_string()));
        }
    }
    tokens
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_utf16be_hex(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    if bytes.len() == 1 {
        return char::from_u32(u32::from(bytes[0])).map(|c| c.to_string());
    }
    let (chunks, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = chunks.iter().map(|c| u16::from_be_bytes(*c)).collect();
    Some(String::from_utf16_lossy(&units))
}

fn bytes_to_code(bytes: &[u8]) -> Option<(usize, u16)> {
    match bytes.len() {
        1 => Some((1, u16::from(bytes[0]))),
        2 => Some((2, u16::from_be_bytes([bytes[0], bytes[1]]))),
        _ => None,
    }
}

fn parse_to_unicode_cmap(data: &[u8]) -> ToUnicodeMap {
    let tokens = tokenize_cmap(data);
    let mut map = ToUnicodeMap::default();
    let mut i = 0;
    let n = tokens.len();

    while i < n {
        match &tokens[i] {
            CmapToken::Word(w) if w == "begincodespacerange" => {
                i += 1;
                while i < n {
                    if matches!(&tokens[i], CmapToken::Word(end) if end == "endcodespacerange") {
                        i += 1;
                        break;
                    }
                    if let (Some(CmapToken::Hex(lo)), Some(CmapToken::Hex(hi))) =
                        (tokens.get(i), tokens.get(i + 1))
                    {
                        if lo.len() == 2 && hi.len() == 2 {
                            map.prefer_two_byte = true;
                        }
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            CmapToken::Word(w) if w == "beginbfchar" => {
                i += 1;
                while i < n {
                    if matches!(&tokens[i], CmapToken::Word(end) if end == "endbfchar") {
                        i += 1;
                        break;
                    }
                    if let (Some(CmapToken::Hex(src)), Some(CmapToken::Hex(dst))) =
                        (tokens.get(i), tokens.get(i + 1))
                    {
                        if let (Some((len, code)), Some(text)) =
                            (bytes_to_code(src), decode_utf16be_hex(dst))
                        {
                            if len == 1 {
                                map.map_1byte.insert(code as u8, text);
                            } else {
                                map.map_2byte.insert(code, text);
                                map.prefer_two_byte = true;
                            }
                        }
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            CmapToken::Word(w) if w == "beginbfrange" => {
                i += 1;
                while i < n {
                    if matches!(&tokens[i], CmapToken::Word(end) if end == "endbfrange") {
                        i += 1;
                        break;
                    }
                    let (Some(CmapToken::Hex(lo_b)), Some(CmapToken::Hex(hi_b))) =
                        (tokens.get(i), tokens.get(i + 1))
                    else {
                        i += 1;
                        continue;
                    };
                    let (Some((len, lo)), Some((hi_len, hi))) =
                        (bytes_to_code(lo_b), bytes_to_code(hi_b))
                    else {
                        i += 2;
                        continue;
                    };
                    if len != hi_len || lo > hi {
                        i += 2;
                        continue;
                    }
                    match tokens.get(i + 2) {
                        Some(CmapToken::Hex(dst_start)) => {
                            let span = usize::from(hi - lo);
                            if span <= 4096 && !dst_start.is_empty() {
                                let mut dst = dst_start.clone();
                                for offset in 0..=span {
                                    let code = lo + offset as u16;
                                    if let Some(text) = decode_utf16be_hex(&dst) {
                                        if len == 1 {
                                            map.map_1byte.insert(code as u8, text);
                                        } else {
                                            map.map_2byte.insert(code, text);
                                            map.prefer_two_byte = true;
                                        }
                                    }
                                    // Increment last byte(s) big-endian.
                                    if dst.len() >= 2 {
                                        let tail = dst.len() - 2;
                                        let next = u16::from_be_bytes([dst[tail], dst[tail + 1]])
                                            .wrapping_add(1);
                                        let be = next.to_be_bytes();
                                        dst[tail] = be[0];
                                        dst[tail + 1] = be[1];
                                    } else {
                                        dst[0] = dst[0].wrapping_add(1);
                                    }
                                }
                            }
                            i += 3;
                        }
                        Some(CmapToken::LBracket) => {
                            i += 3;
                            let mut offset = 0u16;
                            while i < n {
                                match &tokens[i] {
                                    CmapToken::RBracket => {
                                        i += 1;
                                        break;
                                    }
                                    CmapToken::Hex(dst) => {
                                        if let Some(code) = lo.checked_add(offset)
                                            && code <= hi
                                            && let Some(text) = decode_utf16be_hex(dst)
                                        {
                                            if len == 1 {
                                                map.map_1byte.insert(code as u8, text);
                                            } else {
                                                map.map_2byte.insert(code, text);
                                                map.prefer_two_byte = true;
                                            }
                                        }
                                        offset = offset.saturating_add(1);
                                        i += 1;
                                    }
                                    _ => i += 1,
                                }
                            }
                        }
                        _ => i += 2,
                    }
                }
            }
            _ => i += 1,
        }
    }

    map
}

fn decode_text_with_cmap(bytes: &[u8], cmap: Option<&ToUnicodeMap>) -> String {
    if let Some(map) = cmap
        && let Some(decoded) = map.decode(bytes)
    {
        return decoded;
    }
    decode_text_bytes(bytes)
}

fn decode_text_bytes(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let (chunks, _) = bytes[2..].as_chunks::<2>();
        let units: Vec<u16> = chunks.iter().map(|c| u16::from_be_bytes(*c)).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// Build one overlay content stream for a page: `q BT ... ET Q` with invisible
/// (`3 Tr`) glyph runs placed at user-space line boxes.
fn build_overlay_stream(page: &OcrPageResult, font_cids: &BTreeMap<char, u32>) -> Result<Vec<u8>> {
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
            let cid = font_cids.get(&ch).copied().ok_or_else(|| {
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
            let page_id = page_map
                .get(&(layout.output_page_number as u32))
                .ok_or_else(|| {
                    PdfukeiError::PdfStructure(format!(
                        "Output page {} missing from document page tree",
                        layout.output_page_number
                    ))
                })?;
            Ok(TextLayerPage {
                output_page_number: layout.output_page_number,
                source_input_page: layout.source_input_page,
                has_text_layer: has_existing_text_operations(doc, *page_id)?,
            })
        })
        .collect()
}

/// Build a fresh `/Resources` dictionary for `page_id` with the overlay font
/// added, preserving every other entry (`/XObject`, `/ProcSet`, existing
/// `/Font`, ...). Always creates a new object; callers decide reuse.
fn rewrite_resources_with_overlay_font(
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
        let page_id = page_map
            .get(&(layout.output_page_number as u32))
            .ok_or_else(|| {
                PdfukeiError::PdfStructure(format!(
                    "Output page {} missing from document page tree",
                    layout.output_page_number
                ))
            })?;
        let Some(ocr) = ocr_by_page.get(&layout.output_page_number).copied() else {
            skipped_pages += 1;
            continue;
        };
        if ocr.lines.is_empty() {
            skipped_pages += 1;
            continue;
        }
        let has_text = has_existing_text_operations(doc, *page_id)?;
        match (mode, has_text) {
            (_, false) => {}
            (TextEmbedMode::KeepExisting, true) => {
                skipped_pages += 1;
                continue;
            }
            (TextEmbedMode::ReplaceExisting, true) => {
                strip_text_showing_operators(doc, *page_id)?;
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
    // NOTE: only shared *references* may be reused. Inline (direct)
    // `/Resources` dicts must always be rewritten per page: two pages can
    // carry structurally identical inline dicts pointing at different
    // `/XObject` images, and reusing the first page's rewrite orphans the
    // other pages' images (blank output pages).
    let mut resources_cache: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
    let mut embedded_pages = 0usize;
    for (layout, ocr_page) in &plan {
        let page_id = *page_map
            .get(&(layout.output_page_number as u32))
            .ok_or_else(|| {
                PdfukeiError::PdfStructure(format!(
                    "Output page {} missing from document page tree",
                    layout.output_page_number
                ))
            })?;

        let overlay_stream = build_overlay_stream(ocr_page, &font_cids)?;
        let overlay_id = doc.add_object(Stream::new(dictionary! {}, overlay_stream));
        {
            let page_dict = doc.get_dictionary_mut(page_id).map_err(|_| {
                PdfukeiError::PdfStructure(format!("Missing page dictionary {page_id:?}"))
            })?;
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
            .map_err(|_| {
                PdfukeiError::PdfStructure(format!("Missing page dictionary {page_id:?}"))
            })?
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
            .map_err(|_| {
                PdfukeiError::PdfStructure(format!("Missing page dictionary {page_id:?}"))
            })?
            .set("Resources", Object::Reference(new_resources_id));
        embedded_pages += 1;
    }

    Ok(EmbedSummary {
        embedded_pages,
        skipped_pages,
        stripped_pages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{PdfRect, Rotation};
    use crate::ocr::{OcrPageResult, OcrTextLine};
    use crate::splitter::OutputPageLayout;
    use lopdf::content::{Content, Operation};

    fn text_layer_doc() -> Document {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let ops = vec![
            Operation::new("BT", vec![]),
            Operation::new(
                "Tj",
                vec![Object::String(b"Hello ".to_vec(), StringFormat::Literal)],
            ),
            Operation::new(
                "TJ",
                vec![Object::Array(vec![
                    Object::String(b"wo".to_vec(), StringFormat::Literal),
                    Object::Integer(-40),
                    Object::String(b"rld".to_vec(), StringFormat::Literal),
                ])],
            ),
            Operation::new("ET", vec![]),
        ];
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        // Second page with a BOM-marked UTF-16BE hex string.
        let mut utf16 = vec![0xFEu8, 0xFF];
        for unit in "日本語".encode_utf16() {
            utf16.extend_from_slice(&unit.to_be_bytes());
        }
        let ops2 = vec![Operation::new(
            "Tj",
            vec![Object::String(utf16, StringFormat::Hexadecimal)],
        )];
        let content2_id = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops2 }.encode().unwrap(),
        ));
        let page1 = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        let page2 = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
            "Contents" => content2_id,
            "Resources" => dictionary! {},
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page1), Object::Reference(page2)],
                "Count" => 2,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        doc
    }

    #[test]
    fn extracts_literal_tj_tj_and_utf16be_pages() {
        let doc = text_layer_doc();
        let pages = extract_document_text(&doc);
        assert_eq!(pages.len(), 2);
        assert!(pages[0].contains("Hello"), "got {:?}", pages[0]);
        assert!(
            pages[0].contains("world"),
            "TJ fragments join: {:?}",
            pages[0]
        );
        assert_eq!(pages[1], "日本語");
    }

    #[test]
    fn extracts_japanese_text_from_embedded_to_unicode_cmap() {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let content_id = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let layout = vec![OutputPageLayout {
            output_page_number: 1,
            source_input_page: 1,
            crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
            rotation: Rotation::Deg0,
        }];
        let ocr_pages = vec![OcrPageResult {
            output_page_number: 1,
            source_input_page: 1,
            image_width_px: 600,
            image_height_px: 800,
            crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
            rotation_degrees: 0,
            vertical_layout: false,
            lines: vec![
                OcrTextLine {
                    text: "2023年度 入学試験問題".to_string(),
                    confidence: 0.99,
                    quad: [[50.0, 50.0], [400.0, 50.0], [400.0, 90.0], [50.0, 90.0]],
                    polygon: vec![[50.0, 50.0], [400.0, 50.0], [400.0, 90.0], [50.0, 90.0]],
                    vertical: false,
                },
                OcrTextLine {
                    text: "江戸川学園取手中学校 社会".to_string(),
                    confidence: 0.99,
                    quad: [[50.0, 110.0], [420.0, 110.0], [420.0, 150.0], [50.0, 150.0]],
                    polygon: vec![[50.0, 110.0], [420.0, 110.0], [420.0, 150.0], [50.0, 150.0]],
                    vertical: false,
                },
            ],
        }];
        embed_transparent_text_layer(&mut doc, &layout, &ocr_pages, TextEmbedMode::KeepExisting)
            .unwrap();

        let extracted = extract_document_text(&doc);
        assert_eq!(extracted.len(), 1);
        assert!(
            extracted[0].contains("2023年度 入学試験問題"),
            "got {:?}",
            extracted[0]
        );
        assert!(
            extracted[0].contains("江戸川学園取手中学校 社会"),
            "got {:?}",
            extracted[0]
        );
    }

    #[test]
    fn parses_bfrange_scalar_and_array_to_unicode_cmaps() {
        let cmap = b"
            1 begincodespacerange
            <0000> <FFFF>
            endcodespacerange
            2 beginbfrange
            <0001> <0003> <0041>
            <0010> <0011> [<65E5> <672C>]
            endbfrange
        ";
        let parsed = parse_to_unicode_cmap(cmap);
        assert_eq!(
            parsed.decode(&[0x00, 0x01, 0x00, 0x02, 0x00, 0x03]),
            Some("ABC".to_string())
        );
        assert_eq!(
            parsed.decode(&[0x00, 0x10, 0x00, 0x11]),
            Some("日本".to_string())
        );
    }

    #[test]
    fn strip_removes_only_text_showing_operators() {
        let mut doc = Document::with_version("1.7");
        let ops = vec![
            Operation::new("q", vec![]),
            Operation::new("g", vec![Object::Real(0.5)]),
            Operation::new(
                "Tj",
                vec![Object::String(b"old".to_vec(), StringFormat::Literal)],
            ),
            Operation::new(
                "cm",
                vec![
                    Object::Integer(1),
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Integer(1),
                    Object::Integer(0),
                    Object::Integer(0),
                ],
            ),
            Operation::new(
                "TJ",
                vec![Object::Array(vec![
                    Object::String(b"x".to_vec(), StringFormat::Literal),
                    Object::Integer(-40),
                ])],
            ),
            Operation::new(
                "'",
                vec![Object::String(b"y".to_vec(), StringFormat::Literal)],
            ),
            Operation::new(
                "\"",
                vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::String(b"z".to_vec(), StringFormat::Literal),
                ],
            ),
            Operation::new("Q", vec![]),
        ];
        let bytes = Content { operations: ops }.encode().unwrap();
        let content_id = doc.add_object(Stream::new(dictionary! {}, bytes));
        let page_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Page",
            "Contents" => content_id,
        }));

        let stats = strip_text_showing_operators(&mut doc, page_id).unwrap();

        assert_eq!(stats.ops_removed, 4);
        assert_eq!(stats.streams_rewritten, 1);
        assert!(!has_existing_text_operations(&doc, page_id).unwrap());
        let stream = doc.get_object(content_id).unwrap();
        let decoded = Content::decode(&stream.as_stream().unwrap().content).unwrap();
        let names: Vec<&str> = decoded
            .operations
            .iter()
            .map(|op| op.operator.as_str())
            .collect();
        assert_eq!(names, vec!["q", "g", "cm", "Q"]);
    }

    #[test]
    fn page_text_presence_maps_each_output_page() {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let with_text = doc.add_object(Stream::new(
            dictionary! {},
            Content {
                operations: vec![Operation::new(
                    "Tj",
                    vec![Object::String(b"hi".to_vec(), StringFormat::Literal)],
                )],
            }
            .encode()
            .unwrap(),
        ));
        let plain = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
        let mut mk_page = |contents| {
            doc.add_object(Object::Dictionary(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
                "Contents" => contents,
            }))
        };
        let p1 = mk_page(with_text);
        let p2 = mk_page(plain);
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(p1), Object::Reference(p2)],
                "Count" => 2,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let layout = vec![
            OutputPageLayout {
                output_page_number: 1,
                source_input_page: 1,
                crop_box: PdfRect::new(0.0, 0.0, 100.0, 100.0),
                rotation: Rotation::Deg0,
            },
            OutputPageLayout {
                output_page_number: 2,
                source_input_page: 2,
                crop_box: PdfRect::new(0.0, 0.0, 100.0, 100.0),
                rotation: Rotation::Deg0,
            },
        ];
        let presence = page_text_presence(&doc, &layout).unwrap();
        assert_eq!(
            presence,
            vec![
                TextLayerPage {
                    output_page_number: 1,
                    source_input_page: 1,
                    has_text_layer: true
                },
                TextLayerPage {
                    output_page_number: 2,
                    source_input_page: 2,
                    has_text_layer: false
                },
            ]
        );
    }

    fn single_page_layout() -> Vec<OutputPageLayout> {
        vec![OutputPageLayout {
            output_page_number: 1,
            source_input_page: 1,
            crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
            rotation: Rotation::Deg0,
        }]
    }

    fn single_page_ocr() -> Vec<OcrPageResult> {
        vec![OcrPageResult {
            output_page_number: 1,
            source_input_page: 1,
            image_width_px: 600,
            image_height_px: 800,
            crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
            rotation_degrees: 0,
            vertical_layout: false,
            lines: vec![OcrTextLine {
                text: "OCR".to_string(),
                confidence: 0.9,
                quad: [[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
                polygon: vec![[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
                vertical: false,
            }],
        }]
    }

    fn doc_with_single_page_object(page_object: Object) -> Document {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let page_id = doc.add_object(page_object);
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        doc
    }

    #[test]
    fn embed_rejects_missing_page_dictionary_without_panic() {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let missing_page_id = (999u32, 0u16);
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(missing_page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let err = embed_transparent_text_layer(
            &mut doc,
            &single_page_layout(),
            &single_page_ocr(),
            TextEmbedMode::KeepExisting,
        )
        .unwrap_err();
        assert!(
            matches!(err, PdfukeiError::PdfStructure(_)),
            "expected PdfStructure, got {err:?}"
        );
    }

    #[test]
    fn embed_rejects_invalid_contents_shape_without_panic() {
        let mut doc = doc_with_single_page_object(Object::Dictionary(dictionary! {
            "Type" => "Page",
            "Contents" => Object::Integer(42),
            "Resources" => dictionary! {},
        }));
        let err = embed_transparent_text_layer(
            &mut doc,
            &single_page_layout(),
            &single_page_ocr(),
            TextEmbedMode::KeepExisting,
        )
        .unwrap_err();
        assert!(
            matches!(err, PdfukeiError::PdfStructure(_)),
            "expected PdfStructure, got {err:?}"
        );
    }

    #[test]
    fn embed_rejects_unresolved_resources_without_panic() {
        let mut doc = Document::with_version("1.7");
        let content_id = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
        let missing_resources_id = (999u32, 1u16);
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Contents" => content_id,
            "Resources" => Object::Reference(missing_resources_id),
        });
        let pages_id = doc.add_object(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        });
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let err = embed_transparent_text_layer(
            &mut doc,
            &single_page_layout(),
            &single_page_ocr(),
            TextEmbedMode::KeepExisting,
        )
        .unwrap_err();
        assert!(
            matches!(err, PdfukeiError::PdfStructure(_)),
            "expected PdfStructure, got {err:?}"
        );
    }

    #[test]
    fn embed_rejects_non_dictionary_resources_without_panic() {
        let mut doc = Document::with_version("1.7");
        let content_id = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Contents" => content_id,
            "Resources" => Object::Integer(7),
        });
        let pages_id = doc.add_object(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        });
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let err = embed_transparent_text_layer(
            &mut doc,
            &single_page_layout(),
            &single_page_ocr(),
            TextEmbedMode::KeepExisting,
        )
        .unwrap_err();
        assert!(
            matches!(err, PdfukeiError::PdfStructure(_)),
            "expected PdfStructure, got {err:?}"
        );
    }

    #[test]
    fn rewrite_resources_rejects_missing_page_dictionary() {
        let mut doc = Document::with_version("1.7");
        let type0_id = doc.add_object(Object::Dictionary(dictionary! {}));
        let err =
            rewrite_resources_with_overlay_font(&mut doc, (999u32, 0u16), type0_id).unwrap_err();
        assert!(
            matches!(err, PdfukeiError::PdfStructure(_)),
            "expected PdfStructure, got {err:?}"
        );
    }

    #[test]
    fn build_overlay_stream_rejects_unmapped_glyph_without_panic() {
        let page = single_page_ocr().remove(0);
        let err = build_overlay_stream(&page, &BTreeMap::new()).unwrap_err();
        assert!(
            matches!(err, PdfukeiError::PdfStructure(_)),
            "expected PdfStructure, got {err:?}"
        );
    }

    /// Regression: pages with inline (direct) `/Resources` dicts pointing at
    /// *different* `/XObject` images must keep their own images after
    /// embedding. The old `resources_cache` keyed inline dicts by `None` and
    /// reused page 1's rewrite for every later page, orphaning their images
    /// (blank pages in viewers: `XObject '…' is unknown`).
    #[test]
    fn embed_keeps_per_page_inline_xobjects() {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let img1 = doc.add_object(Stream::new(dictionary! {}, b"img1".to_vec()));
        let img2 = doc.add_object(Stream::new(dictionary! {}, b"img2".to_vec()));
        let c1 = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
        let c2 = doc.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
        let p1 = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
            "Contents" => c1,
            "Resources" => dictionary! {
                "XObject" => dictionary! { "Im1" => img1 },
            },
        });
        let p2 = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
            "Contents" => c2,
            "Resources" => dictionary! {
                "XObject" => dictionary! { "Im2" => img2 },
            },
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(p1), Object::Reference(p2)],
                "Count" => 2,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let layout = vec![
            OutputPageLayout {
                output_page_number: 1,
                source_input_page: 1,
                crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
                rotation: Rotation::Deg0,
            },
            OutputPageLayout {
                output_page_number: 2,
                source_input_page: 2,
                crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
                rotation: Rotation::Deg0,
            },
        ];
        let mk_page = |n: usize, text: &str| OcrPageResult {
            output_page_number: n,
            source_input_page: n,
            image_width_px: 600,
            image_height_px: 800,
            crop_box: PdfRect::new(0.0, 0.0, 600.0, 800.0),
            rotation_degrees: 0,
            vertical_layout: false,
            lines: vec![OcrTextLine {
                text: text.to_string(),
                confidence: 0.9,
                quad: [[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
                polygon: vec![[10.0, 20.0], [120.0, 20.0], [120.0, 45.0], [10.0, 45.0]],
                vertical: false,
            }],
        };
        let ocr_pages = vec![mk_page(1, "page one"), mk_page(2, "page two")];

        let summary = embed_transparent_text_layer(
            &mut doc,
            &layout,
            &ocr_pages,
            TextEmbedMode::KeepExisting,
        )
        .unwrap();
        assert_eq!(summary.embedded_pages, 2);

        for (page_id, img_id, name) in [(p1, img1, "Im1"), (p2, img2, "Im2")] {
            let res_obj = doc
                .get_dictionary(page_id)
                .unwrap()
                .get(b"Resources")
                .unwrap()
                .clone();
            let res_dict = deref_dict(&doc, &res_obj).unwrap();
            // Overlay font must be present.
            let fonts = deref_dict(&doc, res_dict.get(b"Font").unwrap()).unwrap();
            assert!(
                fonts.get(OVERLAY_FONT_RESOURCE_NAME.as_bytes()).is_ok(),
                "page {page_id:?} must reference the overlay font"
            );
            // The page's own image must survive the rewrite.
            let xobjects = deref_dict(&doc, res_dict.get(b"XObject").unwrap()).unwrap();
            let entry = xobjects.get(name.as_bytes()).unwrap().clone();
            assert_eq!(
                entry,
                Object::Reference(img_id),
                "page {page_id:?} must keep its own {name} image"
            );
        }
    }

    fn compressed_stream(bytes: Vec<u8>) -> Stream {
        let mut stream = Stream::new(dictionary! {}, bytes);
        stream.compress().unwrap();
        stream
    }

    #[test]
    fn limited_decode_rejects_oversized_contents_with_limit_error() {
        let mut payload = b"BT (hi) Tj ET".to_vec();
        payload.resize(256, b' ');
        let payload_len = payload.len();

        let mut doc = Document::with_version("1.7");
        let content_id = doc.add_object(compressed_stream(payload));
        let pages_id = doc.new_object_id();
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        assert!(has_existing_text_operations(&doc, page_id).unwrap());
        assert!(has_existing_text_operations_with_limit(&doc, page_id, payload_len).unwrap());

        let err =
            has_existing_text_operations_with_limit(&doc, page_id, payload_len - 1).unwrap_err();
        assert!(
            matches!(err, PdfukeiError::PdfStructure(_)),
            "expected PdfStructure, got {err:?}"
        );
        assert!(
            err.to_string()
                .contains(&format!("limit {} bytes", payload_len - 1)),
            "error must mention limit: {err}"
        );

        let err = strip_text_showing_operators_with_limit(&mut doc, page_id, payload_len - 1)
            .unwrap_err();
        assert!(
            matches!(err, PdfukeiError::PdfStructure(_)),
            "expected PdfStructure, got {err:?}"
        );
        assert!(
            err.to_string()
                .contains(&format!("limit {} bytes", payload_len - 1)),
            "error must mention limit: {err}"
        );

        assert!(
            extract_document_text_with_limit(&doc, payload_len)[0].contains("hi"),
            "at-limit stream must still extract text"
        );
        assert_eq!(
            extract_document_text_with_limit(&doc, payload_len - 1),
            vec![String::new()],
            "over-limit stream must be skipped without expanding"
        );

        let stats =
            strip_text_showing_operators_with_limit(&mut doc, page_id, payload_len).unwrap();
        assert_eq!(stats.ops_removed, 1);
        assert_eq!(stats.streams_rewritten, 1);
    }

    #[test]
    fn limited_decode_skips_oversized_to_unicode_and_preserves_boundary() {
        let cmap = b"1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n\
                     1 beginbfchar\n<0001> <0041>\nendbfchar\n"
            .to_vec();
        let cmap_len = cmap.len();

        let mut doc = Document::with_version("1.7");
        let cmap_id = doc.add_object(compressed_stream(cmap));
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type0",
            "ToUnicode" => cmap_id,
        });
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            b"BT /F1 12 Tf <0001> Tj ET".to_vec(),
        ));
        let pages_id = doc.new_object_id();
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => dictionary! {
                "Font" => dictionary! { "F1" => font_id },
            },
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        assert_eq!(extract_document_text(&doc), vec!["A".to_string()]);
        assert!(
            page_to_unicode_maps_with_limit(&doc, page_id, cmap_len).contains_key(b"F1".as_slice())
        );
        assert_eq!(
            extract_document_text_with_limit(&doc, cmap_len),
            vec!["A".to_string()]
        );

        assert!(page_to_unicode_maps_with_limit(&doc, page_id, cmap_len - 1).is_empty());
        let skipped = extract_document_text_with_limit(&doc, cmap_len - 1);
        assert_eq!(skipped.len(), 1);
        assert_ne!(
            skipped[0], "A",
            "over-limit /ToUnicode must not map through raw bytes"
        );
    }
}
