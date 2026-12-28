//! ToUnicode CMap tokenization, parsing, and text decoding helpers.

use std::collections::BTreeMap;

use lopdf::{Document, Object, ObjectId};

use crate::pdf_obj::{decode_stream_with_limit, deref_dict};

#[derive(Debug, Default)]
pub(super) struct ToUnicodeMap {
    map_1byte: BTreeMap<u8, String>,
    map_2byte: BTreeMap<u16, String>,
    prefer_two_byte: bool,
}

impl ToUnicodeMap {
    pub(super) fn insert(&mut self, len: usize, code: u16, text: String) {
        if len == 1 {
            self.map_1byte.insert(code as u8, text);
        } else {
            self.map_2byte.insert(code, text);
            self.prefer_two_byte = true;
        }
    }

    pub(super) fn decode(&self, bytes: &[u8]) -> Option<String> {
        if self.map_1byte.is_empty() && self.map_2byte.is_empty() {
            return None;
        }
        let mut out = String::new();
        let mut i = 0;
        let mut matched_any = false;
        while i < bytes.len() {
            let two_byte_code =
                (i + 1 < bytes.len()).then(|| u16::from_be_bytes([bytes[i], bytes[i + 1]]));
            let prefer_two = self.prefer_two_byte && two_byte_code.is_some();
            // When two-byte decoding is preferred, try the two-byte map first
            // and advance by two even on a miss; otherwise try one byte first.
            let one_byte_match = self.map_1byte.get(&bytes[i]);
            let two_byte_match = two_byte_code.and_then(|code| self.map_2byte.get(&code));
            let (advance, decoded) = if prefer_two {
                match two_byte_match {
                    Some(s) => (2, Some(s)),
                    None => match one_byte_match {
                        Some(s) => (1, Some(s)),
                        None => (2, None),
                    },
                }
            } else {
                match one_byte_match {
                    Some(s) => (1, Some(s)),
                    None => match two_byte_match {
                        Some(s) => (2, Some(s)),
                        None => (1, None),
                    },
                }
            };
            if let Some(s) = decoded {
                out.push_str(s);
                matched_any = true;
            }
            i += advance;
        }
        matched_any.then_some(out)
    }
}

pub(super) fn page_to_unicode_maps_with_limit(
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
pub(super) enum CmapToken {
    Hex(Vec<u8>),
    LBracket,
    RBracket,
    Word(String),
}

pub(super) fn tokenize_cmap(data: &[u8]) -> Vec<CmapToken> {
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

pub(super) fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(super) fn decode_utf16be_hex(bytes: &[u8]) -> Option<String> {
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

/// Scan tokens inside a `begin*`/`end*` directive block, calling `step` with
/// the current index; `step` returns the next index. Returns the index just
/// past the matching end word (or the end of `tokens` when unclosed).
fn scan_cmap_block(
    tokens: &[CmapToken],
    start: usize,
    end_word: &str,
    map: &mut ToUnicodeMap,
    mut step: impl FnMut(&[CmapToken], usize, &mut ToUnicodeMap) -> usize,
) -> usize {
    let mut i = start;
    while i < tokens.len() {
        if matches!(&tokens[i], CmapToken::Word(end) if end == end_word) {
            return i + 1;
        }
        i = step(tokens, i, map);
    }
    tokens.len()
}

pub(super) fn parse_to_unicode_cmap(data: &[u8]) -> ToUnicodeMap {
    let tokens = tokenize_cmap(data);
    let mut map = ToUnicodeMap::default();
    let mut i = 0;
    let n = tokens.len();

    while i < n {
        match &tokens[i] {
            CmapToken::Word(w) if w == "begincodespacerange" => {
                i = scan_cmap_block(
                    &tokens,
                    i + 1,
                    "endcodespacerange",
                    &mut map,
                    |tokens, i, map| {
                        if let (Some(CmapToken::Hex(lo)), Some(CmapToken::Hex(hi))) =
                            (tokens.get(i), tokens.get(i + 1))
                        {
                            if lo.len() == 2 && hi.len() == 2 {
                                map.prefer_two_byte = true;
                            }
                            i + 2
                        } else {
                            i + 1
                        }
                    },
                );
            }
            CmapToken::Word(w) if w == "beginbfchar" => {
                i = scan_cmap_block(&tokens, i + 1, "endbfchar", &mut map, |tokens, i, map| {
                    if let (Some(CmapToken::Hex(src)), Some(CmapToken::Hex(dst))) =
                        (tokens.get(i), tokens.get(i + 1))
                    {
                        if let (Some((len, code)), Some(text)) =
                            (bytes_to_code(src), decode_utf16be_hex(dst))
                        {
                            map.insert(len, code, text);
                        }
                        i + 2
                    } else {
                        i + 1
                    }
                });
            }
            CmapToken::Word(w) if w == "beginbfrange" => {
                i = scan_cmap_block(&tokens, i + 1, "endbfrange", &mut map, |tokens, i, map| {
                    let (Some(CmapToken::Hex(lo_b)), Some(CmapToken::Hex(hi_b))) =
                        (tokens.get(i), tokens.get(i + 1))
                    else {
                        return i + 1;
                    };
                    let (Some((len, lo)), Some((hi_len, hi))) =
                        (bytes_to_code(lo_b), bytes_to_code(hi_b))
                    else {
                        return i + 2;
                    };
                    if len != hi_len || lo > hi {
                        return i + 2;
                    }
                    match tokens.get(i + 2) {
                        Some(CmapToken::Hex(dst_start)) => {
                            let span = usize::from(hi - lo);
                            if span <= 4096 && !dst_start.is_empty() {
                                let mut dst = dst_start.clone();
                                for offset in 0..=span {
                                    let code = lo + offset as u16;
                                    if let Some(text) = decode_utf16be_hex(&dst) {
                                        map.insert(len, code, text);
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
                            i + 3
                        }
                        Some(CmapToken::LBracket) => {
                            let mut j = i + 3;
                            let mut offset = 0u16;
                            while j < tokens.len() {
                                match &tokens[j] {
                                    CmapToken::RBracket => {
                                        j += 1;
                                        break;
                                    }
                                    CmapToken::Hex(dst) => {
                                        if let Some(code) = lo.checked_add(offset)
                                            && code <= hi
                                            && let Some(text) = decode_utf16be_hex(dst)
                                        {
                                            map.insert(len, code, text);
                                        }
                                        offset = offset.saturating_add(1);
                                        j += 1;
                                    }
                                    _ => j += 1,
                                }
                            }
                            j
                        }
                        _ => i + 2,
                    }
                });
            }
            _ => i += 1,
        }
    }

    map
}

pub(super) fn decode_text_with_cmap(bytes: &[u8], cmap: Option<&ToUnicodeMap>) -> String {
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
