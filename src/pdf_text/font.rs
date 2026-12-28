//! Minimal glyphless TrueType font and `ToUnicode` CMap for invisible text.
//!
//! Every mapped glyph is blank (zero-outline) with a uniform 1000-unit
//! advance, so the embedded `/FontFile2` stays at a few KB no matter how many
//! distinct characters a document contains. Distinct CIDs per character plus
//! a dynamic `ToUnicode` CMap keep the invisible overlay searchable and
//! copy-pasteable in standard viewers.
//!
//! The builder is intentionally dependency-free (raw table assembly) to honor
//! the pure-Rust invariant (`tests/architecture_guard.rs` I3).

/// Advance width shared by every glyph (1000 units per em).
pub const GLYPH_ADVANCE: u16 = 1000;
/// Units per em of the synthesized font.
pub const UNITS_PER_EM: u16 = 1000;

/// Distinct document characters (sorted) mapped to CIDs `1..=N` (`0` is `.notdef`).
#[derive(Debug, Clone)]
pub struct GlyphlessFont {
    /// Raw TrueType file bytes for `/FontFile2`.
    pub ttf_bytes: Vec<u8>,
    /// Sorted distinct characters; `chars_in_order[cid - 1]` is the character.
    pub chars_in_order: Vec<char>,
}

impl GlyphlessFont {
    /// Number of glyphs including `.notdef`.
    pub fn num_glyphs(&self) -> u32 {
        self.chars_in_order.len() as u32 + 1
    }

    /// CID assigned to `c` (`None` when `c` was not part of the build input).
    ///
    /// This is the single character-to-CID mapping used by overlay embedding
    /// as well as tests.
    pub fn cid_of(&self, c: char) -> Option<u32> {
        self.chars_in_order
            .binary_search(&c)
            .ok()
            .map(|idx| idx as u32 + 1)
    }
}

/// Collect the sorted distinct characters of `text` and assemble the font.
pub fn build_glyphless_font(text: &str) -> GlyphlessFont {
    let mut distinct: Vec<char> = text.chars().collect();
    distinct.sort_unstable();
    distinct.dedup();
    let num_glyphs = distinct.len() as u32 + 1;
    let ttf_bytes = assemble_ttf(&distinct, num_glyphs);
    GlyphlessFont {
        ttf_bytes,
        chars_in_order: distinct,
    }
}

/// Generate a `ToUnicode` CMap mapping each CID to its UTF-16BE character.
///
/// `beginbfchar` blocks hold at most 100 entries each (PDF / Adobe CMap
/// limit); astral characters are encoded as UTF-16BE surrogate pairs.
pub fn to_unicode_cmap(chars_in_order: &[char]) -> Vec<u8> {
    let mut out = String::from(
        "%!PS-Adobe-3.0 Resource-CMap\n\
         %%DocumentNeededResources: ProcSet (CIDInit)\n\
         %%IncludeResource: ProcSet (CIDInit)\n\
         %%BeginResource: CMap (Adobe-Identity-UCS)\n\
         %%Title: (Adobe-Identity-UCS Adobe UCS 0)\n\
         %%Version: 1\n\
         /CIDInit /ProcSet findresource begin\n\
         12 dict begin\n\
         begincmap\n\
         /CIDSystemInfo\n\
         << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n\
         /CMapType 2 def\n\
         1 begincodespacerange\n\
         <0000> <FFFF>\n\
         endcodespacerange\n",
    );
    for (base, chunk) in chars_in_order.chunks(100).enumerate() {
        out.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (offset, c) in chunk.iter().enumerate() {
            let cid = (base * 100 + offset + 1) as u32;
            let mut utf16 = String::new();
            let mut buf = [0u16; 2];
            for unit in c.encode_utf16(&mut buf) {
                utf16.push_str(&format!("{unit:04X}"));
            }
            out.push_str(&format!("<{cid:04X}> <{utf16}>\n"));
        }
        out.push_str("endbfchar\n");
    }
    out.push_str(
        "endcmap\n\
         CMapName currentdict /CMap defineresource pop\n\
         end\n\
         end\n\
         %%EndResource\n\
         %%EOF\n",
    );
    out.into_bytes()
}

// --- Raw TrueType assembly ------------------------------------------------

fn push_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn push_i16(out: &mut Vec<u8>, v: i16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn table_checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let (chunks, rem) = data.as_chunks::<4>();
    for c in chunks {
        sum = sum.wrapping_add(u32::from_be_bytes(*c));
    }
    if !rem.is_empty() {
        let mut last = [0u8; 4];
        last[..rem.len()].copy_from_slice(rem);
        sum = sum.wrapping_add(u32::from_be_bytes(last));
    }
    sum
}

fn build_head() -> Vec<u8> {
    let mut t = Vec::with_capacity(54);
    push_u32(&mut t, 0x0001_0000); // version
    push_u32(&mut t, 0x0001_0000); // fontRevision
    push_u32(&mut t, 0); // checksumAdjustment (patched later)
    push_u32(&mut t, 0x5F0F_3CF5); // magicNumber
    push_u16(&mut t, 0x0003); // flags: baseline y=0, LSB x=0
    push_u16(&mut t, UNITS_PER_EM);
    t.extend_from_slice(&[0u8; 16]); // created + modified
    push_i16(&mut t, 0); // xMin
    push_i16(&mut t, 0); // yMin
    push_i16(&mut t, 0); // xMax (all glyphs are blank)
    push_i16(&mut t, 0); // yMax
    push_u16(&mut t, 0); // macStyle
    push_u16(&mut t, 8); // lowestRecPPEM
    push_i16(&mut t, 2); // fontDirectionHint
    push_i16(&mut t, 0); // indexToLocFormat: short offsets
    push_i16(&mut t, 0); // glyphDataFormat
    t
}

fn build_hhea(num_glyphs: u32) -> Vec<u8> {
    let mut t = Vec::with_capacity(36);
    push_u32(&mut t, 0x0001_0000); // version
    push_i16(&mut t, 800); // Ascender
    push_i16(&mut t, -200); // Descender
    push_i16(&mut t, 0); // LineGap
    push_u16(&mut t, GLYPH_ADVANCE); // advanceWidthMax
    push_i16(&mut t, 0); // minLeftSideBearing
    push_i16(&mut t, 0); // minRightSideBearing
    push_i16(&mut t, 0); // xMaxExtent
    push_i16(&mut t, 1); // caretSlopeRise
    push_i16(&mut t, 0); // caretSlopeRun
    push_i16(&mut t, 0); // caretOffset
    push_i16(&mut t, 0); // reserved
    push_i16(&mut t, 0); // reserved
    push_i16(&mut t, 0); // reserved
    push_i16(&mut t, 0); // reserved
    push_i16(&mut t, 0); // metricDataFormat
    push_u16(&mut t, num_glyphs as u16); // numberOfHMetrics
    t
}

fn build_maxp(num_glyphs: u32) -> Vec<u8> {
    let mut t = Vec::with_capacity(32);
    push_u32(&mut t, 0x0001_0000); // version 1.0
    push_u16(&mut t, num_glyphs as u16);
    t.extend_from_slice(&[0u8; 26]); // all maxima are zero (no outlines)
    t
}

fn build_os2(distinct: &[char]) -> Vec<u8> {
    let mut t = Vec::with_capacity(78);
    push_u16(&mut t, 0); // version
    push_i16(&mut t, GLYPH_ADVANCE as i16); // xAvgCharWidth
    push_u16(&mut t, 400); // usWeightClass: normal
    push_u16(&mut t, 5); // usWidthClass: medium
    push_u16(&mut t, 0); // fsType: installable
    for _ in 0..5 {
        push_i16(&mut t, 0); // subscript/superscript/strikeout metrics
    }
    push_i16(&mut t, 0); // sFamilyClass
    t.extend_from_slice(b"\0\0\0\0\0\0\0\0\0\0"); // PANOSE (no classification)
    t.extend_from_slice(&[0u8; 16]); // ulUnicodeRange (unset)
    t.extend_from_slice(b"PfUk"); // achVendID
    push_u16(&mut t, 0x0040); // fsSelection: regular
    let first = distinct.first().map(|c| *c as u32).unwrap_or(0).min(0xFFFF) as u16;
    let last = distinct.last().map(|c| *c as u32).unwrap_or(0).min(0xFFFF) as u16;
    push_u16(&mut t, first); // usFirstCharIndex
    push_u16(&mut t, last); // usLastCharIndex
    push_i16(&mut t, 800); // sTypoAscender
    push_i16(&mut t, -200); // sTypoDescender
    push_i16(&mut t, 0); // sTypoLineGap
    push_u16(&mut t, 800); // usWinAscent
    push_u16(&mut t, 200); // usWinDescent
    t
}

fn build_hmtx(num_glyphs: u32) -> Vec<u8> {
    let mut t = Vec::with_capacity(num_glyphs as usize * 4);
    for _ in 0..num_glyphs {
        push_u16(&mut t, GLYPH_ADVANCE);
        push_i16(&mut t, 0); // left side bearing
    }
    t
}

fn build_cmap(distinct: &[char]) -> Vec<u8> {
    // Format-12 groups over contiguous codepoint runs (glyph id == CID).
    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    for (idx, c) in distinct.iter().enumerate() {
        let code = *c as u32;
        let gid = idx as u32 + 1;
        if let Some(last) = groups.last_mut()
            && last.1 + 1 == code
            && last.2 + (code - last.0) == gid
        {
            last.1 = code;
            continue;
        }
        groups.push((code, code, gid));
    }
    let mut sub = Vec::new();
    push_u16(&mut sub, 12); // format
    push_u16(&mut sub, 0); // reserved
    push_u32(&mut sub, 16 + groups.len() as u32 * 12); // length
    push_u32(&mut sub, 0); // language
    push_u32(&mut sub, groups.len() as u32); // nGroups
    for (start, end, gid) in &groups {
        push_u32(&mut sub, *start);
        push_u32(&mut sub, *end);
        push_u32(&mut sub, *gid);
    }
    let mut t = Vec::with_capacity(8 + sub.len() * 2);
    push_u16(&mut t, 0); // version
    push_u16(&mut t, 2); // numTables
    let first = (4 + 2 * 8) as u32; // header + 2 records
    for (platform, encoding) in [(0u16, 4u16), (3u16, 10u16)] {
        push_u16(&mut t, platform);
        push_u16(&mut t, encoding);
        push_u32(&mut t, first);
    }
    let base = t.len() as u32;
    debug_assert_eq!(base, first);
    t.extend_from_slice(&sub);
    t.extend_from_slice(&sub);
    t
}

fn build_loca(num_glyphs: u32) -> Vec<u8> {
    // Short format: glyph `i` starts at byte offset `i * 10`, stored halved.
    let mut t = Vec::with_capacity((num_glyphs + 1) as usize * 2);
    for i in 0..=num_glyphs {
        push_u16(&mut t, (i * 5) as u16);
    }
    t
}

fn build_glyf(num_glyphs: u32) -> Vec<u8> {
    // Every glyph is an empty outline (10 zero bytes).
    vec![0u8; num_glyphs as usize * 10]
}

fn build_name() -> Vec<u8> {
    let strings: [(u16, &str); 4] = [
        (1, "PdfukeiOcr"),
        (2, "Regular"),
        (4, "PdfukeiOcr Regular"),
        (6, "PdfukeiOcr-Regular"),
    ];
    let mut records: Vec<(u16, u16, u16, Vec<u8>)> = Vec::new();
    for (id, text) in strings {
        // Windows Unicode BMP.
        records.push((
            3,
            1,
            id,
            text.encode_utf16().flat_map(|u| u.to_be_bytes()).collect(),
        ));
        // Mac Roman (ASCII-safe names only).
        records.push((1, 0, id, text.as_bytes().to_vec()));
    }
    let lang_win = 0x0409u16;
    let lang_mac = 0u16;
    let mut t = Vec::new();
    push_u16(&mut t, 0); // format
    push_u16(&mut t, records.len() as u16);
    push_u16(&mut t, 6 + records.len() as u16 * 12); // stringOffset
    let mut offset = 0usize;
    let mut storage = Vec::new();
    for (platform, encoding, id, bytes) in &records {
        let lang = if *platform == 3 { lang_win } else { lang_mac };
        push_u16(&mut t, *platform);
        push_u16(&mut t, *encoding);
        push_u16(&mut t, lang);
        push_u16(&mut t, *id);
        push_u16(&mut t, bytes.len() as u16);
        push_u16(&mut t, offset as u16);
        offset += bytes.len();
        storage.extend_from_slice(bytes);
    }
    t.extend_from_slice(&storage);
    t
}

fn build_post() -> Vec<u8> {
    let mut t = Vec::with_capacity(32);
    push_u32(&mut t, 0x0003_0000); // format 3.0: no glyph names
    push_u32(&mut t, 0); // italicAngle
    push_i16(&mut t, -100); // underlinePosition
    push_i16(&mut t, 50); // underlineThickness
    push_u32(&mut t, 0); // isFixedPitch
    t.extend_from_slice(&[0u8; 16]); // min/max mem Type42/Type1
    t
}

/// Assemble a complete TrueType file for `distinct` (sorted) characters.
fn assemble_ttf(distinct: &[char], num_glyphs: u32) -> Vec<u8> {
    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"OS/2", build_os2(distinct)),
        (*b"cmap", build_cmap(distinct)),
        (*b"glyf", build_glyf(num_glyphs)),
        (*b"head", build_head()),
        (*b"hhea", build_hhea(num_glyphs)),
        (*b"hmtx", build_hmtx(num_glyphs)),
        (*b"loca", build_loca(num_glyphs)),
        (*b"maxp", build_maxp(num_glyphs)),
        (*b"name", build_name()),
        (*b"post", build_post()),
    ];
    tables.sort_by_key(|(tag, _)| *tag);
    let num_tables = tables.len() as u16;
    let mut pow2 = 1u16;
    while pow2 * 2 <= num_tables {
        pow2 *= 2;
    }
    let mut out = Vec::new();
    push_u32(&mut out, 0x0001_0000); // sfnt version
    push_u16(&mut out, num_tables);
    push_u16(&mut out, 16 * pow2); // searchRange
    push_u16(&mut out, pow2.trailing_zeros() as u16); // entrySelector
    push_u16(&mut out, num_tables * 16 - 16 * pow2); // rangeShift

    let mut offset = 12 + num_tables as usize * 16;
    let mut records: Vec<([u8; 4], u32, u32, u32)> = Vec::new();
    for (tag, data) in &tables {
        let padded = (data.len() + 3) & !3;
        records.push((*tag, table_checksum(data), offset as u32, data.len() as u32));
        offset += padded;
    }
    for (tag, check, off, len) in &records {
        out.extend_from_slice(tag);
        push_u32(&mut out, *check);
        push_u32(&mut out, *off);
        push_u32(&mut out, *len);
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    debug_assert_eq!(out.len(), offset);

    // Patch checksumAdjustment so the whole-file checksum equals the magic target.
    let total = table_checksum(&out);
    let adjustment = 0xB1B0_AFBAu32.wrapping_sub(total);
    let head_record = records
        .iter()
        .find(|(tag, _, _, _)| tag == b"head")
        .expect("head");
    let adj_pos = head_record.2 as usize + 8;
    out[adj_pos..adj_pos + 4].copy_from_slice(&adjustment.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn table_dir(ttf: &[u8]) -> Vec<([u8; 4], u32, u32)> {
        let num = u16::from_be_bytes([ttf[4], ttf[5]]) as usize;
        (0..num)
            .map(|i| {
                let base = 12 + i * 16;
                (
                    [ttf[base], ttf[base + 1], ttf[base + 2], ttf[base + 3]],
                    u32::from_be_bytes([
                        ttf[base + 8],
                        ttf[base + 9],
                        ttf[base + 10],
                        ttf[base + 11],
                    ]),
                    u32::from_be_bytes([
                        ttf[base + 12],
                        ttf[base + 13],
                        ttf[base + 14],
                        ttf[base + 15],
                    ]),
                )
            })
            .collect()
    }

    #[test]
    fn distinct_chars_map_to_sequential_cids() {
        let font = build_glyphless_font("うああいう𠮷う");
        assert_eq!(font.chars_in_order, vec!['あ', 'い', 'う', '𠮷']);
        assert_eq!(font.num_glyphs(), 5);
        assert_eq!(font.cid_of('あ'), Some(1));
        assert_eq!(font.cid_of('𠮷'), Some(4));
        assert_eq!(font.cid_of('ん'), None);
    }

    #[test]
    fn ttf_structure_and_checksum_are_valid() {
        let font = build_glyphless_font("日本語テスト");
        let ttf = &font.ttf_bytes;
        assert_eq!(&ttf[0..4], &[0x00, 0x01, 0x00, 0x00]);
        assert!(ttf.len() < 8 * 1024, "glyphless font must stay tiny");
        // Whole-file checksum must equal the TrueType magic target.
        assert_eq!(table_checksum(ttf), 0xB1B0_AFBA);
        let dir = table_dir(ttf);
        let tags: Vec<[u8; 4]> = dir.iter().map(|(t, _, _)| *t).collect();
        let mut sorted = tags.clone();
        sorted.sort();
        assert_eq!(tags, sorted, "table directory must be sorted");
        let num_glyphs = font.num_glyphs(); // 6 distinct + .notdef
        let loca = dir.iter().find(|(t, _, _)| t == b"loca").unwrap();
        assert_eq!(loca.2 as usize, (num_glyphs + 1) as usize * 2);
        let glyf = dir.iter().find(|(t, _, _)| t == b"glyf").unwrap();
        assert_eq!(glyf.2 as usize, num_glyphs as usize * 10);
    }

    #[test]
    fn cmap_groups_resolve_back_to_cids() {
        let font = build_glyphless_font("あいうABC");
        // Format-12 groups must map each char back to its CID.
        let ttf = &font.ttf_bytes;
        let dir = table_dir(ttf);
        let cmap = dir.iter().find(|(t, _, _)| t == b"cmap").unwrap();
        let base = cmap.1 as usize;
        let num_tables = u16::from_be_bytes([ttf[base + 2], ttf[base + 3]]);
        assert_eq!(num_tables, 2);
        // Both records point at the same subtable; parse the first.
        let sub_off = base
            + u32::from_be_bytes([ttf[base + 8], ttf[base + 9], ttf[base + 10], ttf[base + 11]])
                as usize;
        assert_eq!(u16::from_be_bytes([ttf[sub_off], ttf[sub_off + 1]]), 12);
        let n_groups = u32::from_be_bytes([
            ttf[sub_off + 12],
            ttf[sub_off + 13],
            ttf[sub_off + 14],
            ttf[sub_off + 15],
        ]) as usize;
        let mut resolved = BTreeMap::new();
        for g in 0..n_groups {
            let b = sub_off + 16 + g * 12;
            let start = u32::from_be_bytes([ttf[b], ttf[b + 1], ttf[b + 2], ttf[b + 3]]);
            let end = u32::from_be_bytes([ttf[b + 4], ttf[b + 5], ttf[b + 6], ttf[b + 7]]);
            let gid = u32::from_be_bytes([ttf[b + 8], ttf[b + 9], ttf[b + 10], ttf[b + 11]]);
            for (i, code) in (start..=end).enumerate() {
                resolved.insert(code, gid + i as u32);
            }
        }
        for c in "あいうABC".chars() {
            assert_eq!(resolved.get(&(c as u32)), font.cid_of(c).as_ref());
        }
    }

    #[test]
    fn cmap_chunks_at_100_entries_and_encodes_surrogate_pairs() {
        let chars: String = (0..250)
            .map(|i| char::from_u32(0x4E00 + i).unwrap())
            .collect();
        let chars = format!("{chars}𠮷");
        let font = build_glyphless_font(&chars);
        let cmap = String::from_utf8(to_unicode_cmap(&font.chars_in_order)).unwrap();
        let blocks: Vec<&str> = cmap
            .match_indices("beginbfchar")
            .map(|(i, _)| &cmap[i..])
            .collect();
        assert_eq!(
            blocks.len(),
            3,
            "251 chars must split into 100/100/51 blocks"
        );
        assert!(
            cmap.contains("<D842DFB7>"),
            "astral char must use UTF-16BE surrogate pair"
        );
        // Every "N beginbfchar" count line must be <= 100.
        for line in cmap.lines() {
            if line.ends_with("beginbfchar") {
                let n: usize = line.split_whitespace().next().unwrap().parse().unwrap();
                assert!(n <= 100, "no block may exceed 100 entries");
            }
        }
    }
}
