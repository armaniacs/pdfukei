//! PDF `/Info` & XMP (`/Catalog` `/Metadata`) stamping and OS extended file
//! metadata preservation.

use std::path::Path;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::ai::MetadataSuggestion;
use crate::pdf_obj::{
    MAX_DECOMPRESSED_BYTES, decode_pdf_text_string, decode_stream_with_limit, deref_object_opt,
    encode_pdf_text_string,
};

/// Tag identifying this build of `pdfukei` in PDF `/Info` `/Producer`.
pub fn pdfukei_producer_tag() -> String {
    format!("pdfukei {}", env!("CARGO_PKG_VERSION"))
}

/// Ensure the trailer `/Info` entry points to an indirect dictionary and return
/// its `ObjectId`.
fn ensure_info_dict_id(doc: &mut Document) -> ObjectId {
    match doc.trailer.get(b"Info") {
        Ok(Object::Reference(id)) if doc.get_dictionary(*id).is_ok() => *id,
        Ok(Object::Dictionary(dict)) => {
            let id = doc.add_object(Object::Dictionary(dict.clone()));
            doc.trailer.set("Info", Object::Reference(id));
            id
        }
        _ => {
            let id = doc.add_object(Object::Dictionary(Dictionary::new()));
            doc.trailer.set("Info", Object::Reference(id));
            id
        }
    }
}

/// Read and decode one text entry from an `/Info` dictionary.
fn read_info_dict_string(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<String> {
    let value = dict.get(key).ok()?;
    let value_resolved = deref_object_opt(doc, value)?;
    decode_pdf_text_string(value_resolved)
}

/// Read and decode a text string entry from the `/Info` dictionary.
fn read_info_string(doc: &Document, info_id: ObjectId, key: &[u8]) -> Option<String> {
    let dict = doc.get_dictionary(info_id).ok()?;
    read_info_dict_string(doc, dict, key)
}

/// Append `pdfukei <version>` to the PDF trailer `/Info` `/Producer` entry
/// while preserving any existing `/Info` fields (Title, Author, Creator, Producer, etc.).
pub(crate) fn stamp_pdfukei_producer(doc: &mut Document) {
    let tag = pdfukei_producer_tag();
    let info_id = ensure_info_dict_id(doc);
    let existing_producer = read_info_string(doc, info_id, b"Producer");

    let new_producer = match existing_producer {
        Some(prev) if !prev.trim().is_empty() => {
            if prev.contains(&tag) {
                prev
            } else {
                format!("{}; {}", prev.trim(), tag)
            }
        }
        _ => tag,
    };

    if let Ok(info_dict) = doc.get_dictionary_mut(info_id) {
        info_dict.set("Producer", encode_pdf_text_string(&new_producer));
    }
}

/// Embed AI-suggested metadata (`category` and `summary`) into both the PDF
/// XMP `/Catalog` `/Metadata` stream and the legacy trailer `/Info` dictionary.
///
/// - **XMP (`/Catalog` → `/Metadata`, uncompressed UTF-8 per ISO 32000-1 §14.3.2)**:
///   - `dc:subject` (`<rdf:Bag>`): places `category` as the first `<rdf:li>`
///     entry and preserves any pre-existing non-duplicate `<rdf:li>` items.
///   - `dc:description` (`<rdf:Alt><rdf:li xml:lang="x-default">`): written
///     when `summary` is non-empty.
///   - `pdf:Keywords`: kept in sync with `/Info` `/Keywords`.
///   - Unrelated existing XMP namespaces and properties are preserved verbatim.
///   - When `/Catalog /Metadata` already references an indirect stream object,
///     that object is replaced in place so no stale orphan `<?xpacket?>` packet
///     remains in the serialized PDF byte stream.
/// - **Legacy `/Info` dictionary**:
///   - `/Keywords`: places `category` first, preserving existing keywords
///     without duplicates (UTF-16BE BOM when non-ASCII).
///   - `/Subject`: set to `summary` when `summary` is non-empty.
///
/// No-op when both `category` and `summary` are empty after trimming.
pub fn embed_ai_metadata(doc: &mut Document, suggestion: &MetadataSuggestion) {
    embed_document_keywords_and_summary(doc, &suggestion.category, &suggestion.summary);
}

/// Embed a controlled category and optional summary into XMP and `/Info`.
pub fn embed_document_keywords_and_summary(doc: &mut Document, category: &str, summary: &str) {
    let category = category.trim();
    let summary = summary.trim();
    if category.is_empty() && summary.is_empty() {
        return;
    }

    let info_id = ensure_info_dict_id(doc);
    let existing_xmp = read_xmp_metadata(doc);
    let existing_xmp_subjects = existing_xmp
        .as_deref()
        .map(extract_dc_subject_items)
        .unwrap_or_default();
    let existing_info_keywords = read_info_string(doc, info_id, b"Keywords")
        .map(|s| split_keywords(&s))
        .unwrap_or_default();

    let subjects = merge_subject_list(category, &existing_xmp_subjects, &existing_info_keywords);
    let keywords_joined = subjects.join(", ");

    // 1. Sync legacy `/Info` dictionary (`/Keywords` and `/Subject`).
    if let Ok(info_dict) = doc.get_dictionary_mut(info_id) {
        if !keywords_joined.is_empty() {
            info_dict.set("Keywords", encode_pdf_text_string(&keywords_joined));
        }
        if !summary.is_empty() {
            info_dict.set("Subject", encode_pdf_text_string(summary));
        }
    }

    // 2. Sync XMP `/Catalog` `/Metadata` stream (`dc:subject`, `dc:description`, `pdf:Keywords`).
    let producer = read_info_string(doc, info_id, b"Producer");
    let xmp_xml = build_or_merge_xmp(
        existing_xmp.as_deref(),
        &subjects,
        summary,
        &keywords_joined,
        producer.as_deref(),
    );

    let catalog_id = match doc.trailer.get(b"Root") {
        Ok(Object::Reference(id)) => Some(*id),
        _ => None,
    };
    if let Some(catalog_id) = catalog_id {
        let existing_meta_id = doc
            .get_dictionary(catalog_id)
            .ok()
            .and_then(|cat| cat.get(b"Metadata").ok())
            .and_then(|obj| obj.as_reference().ok());

        let mut meta_dict = Dictionary::new();
        meta_dict.set("Type", Object::Name(b"Metadata".to_vec()));
        meta_dict.set("Subtype", Object::Name(b"XML".to_vec()));
        // ISO 32000-1 §14.3.2 recommends leaving `/Metadata` uncompressed so
        // external XMP/Spotlight scanners can read the packet directly.
        let meta_stream = Stream::new(meta_dict, xmp_xml.into_bytes());

        if let Some(meta_id) = existing_meta_id {
            // Replace the existing indirect `/Metadata` object in place so no
            // stale unreferenced `<?xpacket?>` remains in the output bytes.
            doc.objects.insert(meta_id, Object::Stream(meta_stream));
        } else {
            let meta_id = doc.add_object(Object::Stream(meta_stream));
            if let Ok(catalog_dict) = doc.get_dictionary_mut(catalog_id) {
                catalog_dict.set("Metadata", Object::Reference(meta_id));
            }
        }
    }
}

/// Read the UTF-8 XMP packet from `/Catalog` `/Metadata`, if present.
pub fn read_xmp_metadata(doc: &Document) -> Option<String> {
    read_xmp_metadata_with_limit(doc, MAX_DECOMPRESSED_BYTES)
}

fn read_xmp_metadata_with_limit(doc: &Document, max_bytes: usize) -> Option<String> {
    let catalog = doc.catalog().ok()?;
    let meta_obj = catalog.get(b"Metadata").ok()?;
    let resolved = deref_object_opt(doc, meta_obj)?;
    let stream = resolved.as_stream().ok()?;
    let bytes = decode_stream_with_limit(stream, max_bytes).ok()?;
    String::from_utf8(bytes).ok()
}

/// Read a decoded text string from the PDF trailer `/Info` dictionary.
pub fn read_info_metadata_string(doc: &Document, key: &[u8]) -> Option<String> {
    let info_obj = doc.trailer.get(b"Info").ok()?;
    let resolved = deref_object_opt(doc, info_obj)?;
    let dict = resolved.as_dict().ok()?;
    read_info_dict_string(doc, dict, key)
}

fn split_keywords(raw: &str) -> Vec<String> {
    raw.split([',', '、', ';', '；'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn merge_subject_list(
    category: &str,
    existing_xmp: &[String],
    existing_info: &[String],
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push_unique = |item: &str| {
        let trimmed = item.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    };
    push_unique(category);
    for item in existing_xmp {
        push_unique(item);
    }
    for item in existing_info {
        push_unique(item);
    }
    out
}

fn build_or_merge_xmp(
    existing_xmp: Option<&str>,
    subjects: &[String],
    summary: &str,
    keywords_joined: &str,
    producer: Option<&str>,
) -> String {
    if let Some(existing) = existing_xmp
        && let Some(merged) = merge_into_existing_xmp(existing, subjects, summary, keywords_joined)
    {
        return merged;
    }

    let desc = build_pdfukei_rdf_description(subjects, summary, keywords_joined, producer);
    format!(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"pdfukei\">\n\
         \x20 <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
         {desc}\
         \x20 </rdf:RDF>\n\
         </x:xmpmeta>\n\
         <?xpacket end=\"w\"?>\n"
    )
}

fn merge_into_existing_xmp(
    existing: &str,
    subjects: &[String],
    summary: &str,
    keywords_joined: &str,
) -> Option<String> {
    // Only merge into well-formed RDF packets containing `</rdf:RDF>`.
    existing.find("</rdf:RDF>")?;

    let mut cleaned = existing.to_string();
    if !subjects.is_empty() {
        cleaned = strip_xml_element(&cleaned, "dc:subject");
        cleaned = strip_xml_element(&cleaned, "pdf:Keywords");
        cleaned = strip_xml_attribute(&cleaned, "pdf:Keywords");
    }
    if !summary.is_empty() {
        cleaned = strip_xml_element(&cleaned, "dc:description");
    }

    let close_idx = cleaned.find("</rdf:RDF>")?;
    let desc = build_pdfukei_rdf_description(subjects, summary, keywords_joined, None);

    let mut merged = String::with_capacity(cleaned.len() + desc.len() + 64);
    let prefix = &cleaned[..close_idx];
    merged.push_str(prefix);
    if !prefix.ends_with('\n') {
        merged.push('\n');
    }
    merged.push_str(&desc);
    merged.push_str(&cleaned[close_idx..]);

    if !merged.contains("<?xpacket") {
        return Some(format!(
            "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
             {merged}\n\
             <?xpacket end=\"w\"?>\n"
        ));
    }
    Some(merged)
}

fn build_pdfukei_rdf_description(
    subjects: &[String],
    summary: &str,
    keywords_joined: &str,
    producer: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str(
        "    <rdf:Description rdf:about=\"\"\n\
         \x20       xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n\
         \x20       xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\">\n",
    );
    if !subjects.is_empty() {
        out.push_str("      <dc:subject>\n");
        out.push_str("        <rdf:Bag>\n");
        for item in subjects {
            out.push_str("          <rdf:li>");
            out.push_str(&xml_escape(item));
            out.push_str("</rdf:li>\n");
        }
        out.push_str("        </rdf:Bag>\n");
        out.push_str("      </dc:subject>\n");
    }
    if !summary.is_empty() {
        out.push_str("      <dc:description>\n");
        out.push_str("        <rdf:Alt>\n");
        out.push_str("          <rdf:li xml:lang=\"x-default\">");
        out.push_str(&xml_escape(summary));
        out.push_str("</rdf:li>\n");
        out.push_str("        </rdf:Alt>\n");
        out.push_str("      </dc:description>\n");
    }
    if !keywords_joined.is_empty() {
        out.push_str("      <pdf:Keywords>");
        out.push_str(&xml_escape(keywords_joined));
        out.push_str("</pdf:Keywords>\n");
    }
    if let Some(prod) = producer.map(str::trim).filter(|s| !s.is_empty()) {
        out.push_str("      <pdf:Producer>");
        out.push_str(&xml_escape(prod));
        out.push_str("</pdf:Producer>\n");
    }
    out.push_str("    </rdf:Description>\n");
    out
}

/// One complete `<tag ...>` / `<tag .../>` occurrence found by [`find_open_tag`].
struct OpenTag<'a> {
    start: usize,
    /// Byte offset just past the closing `>`.
    end: usize,
    raw: &'a str,
}

impl OpenTag<'_> {
    fn is_self_closing(&self) -> bool {
        self.raw.ends_with("/>")
    }
}

/// Find the next complete `<{tag}` start tag at or after `from`, ensuring the
/// character immediately after `{tag}` is `>`, `/`, or ASCII whitespace.
/// Returns `None` when no matching tag has a closing `>`.
fn find_open_tag<'a>(xml: &'a str, tag: &str, from: usize) -> Option<OpenTag<'a>> {
    let needle = format!("<{tag}");
    let mut cursor = from;
    while let Some(rel) = xml[cursor..].find(&needle) {
        let idx = cursor + rel;
        let after = idx + needle.len();
        if let Some(&next) = xml.as_bytes().get(after)
            && (next == b'>' || next == b'/' || next.is_ascii_whitespace())
        {
            let gt_rel = xml[idx..].find('>')?;
            let end = idx + gt_rel + 1;
            return Some(OpenTag {
                start: idx,
                end,
                raw: &xml[idx..end],
            });
        }
        cursor = after;
    }
    None
}

/// Extract text values of `<rdf:li>` elements inside `<dc:subject>...</dc:subject>`.
fn extract_dc_subject_items(xmp: &str) -> Vec<String> {
    let mut items = Vec::new();
    let Some(subject_open) = find_open_tag(xmp, "dc:subject", 0) else {
        return items;
    };
    if subject_open.is_self_closing() {
        return items;
    }
    let body_start = subject_open.end;
    let Some(close_rel) = xmp[body_start..].find("</dc:subject") else {
        return items;
    };
    let body = &xmp[body_start..body_start + close_rel];

    let mut pos = 0;
    while let Some(li_open) = find_open_tag(body, "rdf:li", pos) {
        if li_open.is_self_closing() {
            pos = li_open.end;
            continue;
        }
        let after_open = li_open.end;
        let Some(li_close_rel) = body[after_open..].find("</rdf:li") else {
            break;
        };
        let raw_val = &body[after_open..after_open + li_close_rel];
        let decoded = xml_unescape(raw_val);
        let trimmed = decoded.trim();
        if !trimmed.is_empty() {
            items.push(trimmed.to_string());
        }
        let after_close_tag = after_open + li_close_rel;
        pos = body[after_close_tag..]
            .find('>')
            .map(|rel| after_close_tag + rel + 1)
            .unwrap_or(body.len());
    }
    items
}

/// Remove all occurrences of `<{tag} ...>...</{tag}>` and `<{tag} .../>`.
fn strip_xml_element(xml: &str, tag: &str) -> String {
    let close_needle = format!("</{tag}");
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0;

    while let Some(open) = find_open_tag(xml, tag, cursor) {
        out.push_str(&xml[cursor..open.start]);
        if open.is_self_closing() {
            cursor = open.end;
            continue;
        }
        let open_end = open.end;
        let Some(close_rel) = xml[open_end..].find(&close_needle) else {
            // Unclosed tag: leave untouched rather than truncating the document.
            out.push_str(&xml[open.start..]);
            return out;
        };
        let close_tag_start = open_end + close_rel;
        let Some(close_gt_rel) = xml[close_tag_start..].find('>') else {
            out.push_str(&xml[open.start..]);
            return out;
        };
        cursor = close_tag_start + close_gt_rel + 1;
    }
    out.push_str(&xml[cursor..]);
    out
}

/// Remove an XML attribute (e.g. `pdf:Keywords="..."`) inside start tags while
/// leaving element text content untouched.
fn strip_xml_attribute(xml: &str, attr_name: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0;

    while let Some(lt_rel) = xml[cursor..].find('<') {
        let lt = cursor + lt_rel;
        out.push_str(&xml[cursor..lt]);
        let Some(gt_rel) = xml[lt..].find('>') else {
            out.push_str(&xml[lt..]);
            return out;
        };
        let tag_end = lt + gt_rel + 1;
        let tag_slice = &xml[lt..tag_end];
        if tag_slice.contains(attr_name) && !tag_slice.starts_with("</") {
            out.push_str(&strip_attr_in_tag(tag_slice, attr_name));
        } else {
            out.push_str(tag_slice);
        }
        cursor = tag_end;
    }
    out.push_str(&xml[cursor..]);
    out
}

/// Byte index of the first non-whitespace byte at or after `i`.
fn skip_ascii_whitespace(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn strip_attr_in_tag(tag: &str, attr_name: &str) -> String {
    let bytes = tag.as_bytes();
    let name_bytes = attr_name.as_bytes();
    let mut out = String::with_capacity(tag.len());
    let mut i = 0;

    while i < bytes.len() {
        // Match `<whitespace><attr_name><ws?>=<ws?>("..."|'...')`
        if bytes[i].is_ascii_whitespace() {
            let ws_start = i;
            let j = skip_ascii_whitespace(bytes, i);
            if j + name_bytes.len() <= bytes.len() && &bytes[j..j + name_bytes.len()] == name_bytes
            {
                let k = skip_ascii_whitespace(bytes, j + name_bytes.len());
                if k < bytes.len() && bytes[k] == b'=' {
                    let k = skip_ascii_whitespace(bytes, k + 1);
                    if k < bytes.len() && (bytes[k] == b'"' || bytes[k] == b'\'') {
                        let quote = bytes[k];
                        let mut value_end = k + 1;
                        while value_end < bytes.len() && bytes[value_end] != quote {
                            value_end += 1;
                        }
                        if value_end < bytes.len() {
                            // Skip the entire attribute including its leading whitespace.
                            i = value_end + 1;
                            continue;
                        }
                    }
                }
            }
            out.push_str(&tag[ws_start..j]);
            i = j;
            continue;
        }
        // Advance by one UTF-8 character.
        let ch = tag[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Escape text for safe inclusion inside XML 1.0 elements, stripping illegal
/// XML 1.0 control characters.
fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // XML 1.0 forbids C0 controls other than TAB, LF, CR, and non-characters U+FFFE/U+FFFF.
            c if (c < '\u{20}' && c != '\t' && c != '\n' && c != '\r')
                || c == '\u{FFFE}'
                || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// Decode standard XML predefined and numeric character references.
fn xml_unescape(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                num if num.starts_with("#x") || num.starts_with("#X") => {
                    u32::from_str_radix(&num[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                num if num.starts_with('#') => {
                    num[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Preserve OS-level file metadata from `input` onto `output` (best-effort; never fails splitting).
///
/// On macOS, copies Spotlight/Finder extended attributes such as
/// `com.apple.metadata:kMDItemWhereFroms` ("入手先" / "Where from"),
/// Finder tags (`_kMDItemUserTags`), and Finder comments (`kMDItemFinderComment`).
pub(crate) fn preserve_file_metadata(input: &Path, output: &Path) {
    #[cfg(target_os = "macos")]
    {
        const PRESERVED_XATTRS: &[&str] = &[
            "com.apple.metadata:kMDItemWhereFroms",
            "com.apple.metadata:_kMDItemUserTags",
            "com.apple.metadata:kMDItemFinderComment",
        ];
        for name in PRESERVED_XATTRS {
            if let Some(value) = macos_xattr::get(input, name) {
                let _ = macos_xattr::set(output, name, &value);
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (input, output);
    }
}

#[cfg(target_os = "macos")]
mod macos_xattr {
    use std::ffi::{CString, c_char, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    // SAFETY: Standard Darwin `<sys/xattr.h>` C ABI declarations linked via libSystem.
    unsafe extern "C" {
        fn getxattr(
            path: *const c_char,
            name: *const c_char,
            value: *mut c_void,
            size: usize,
            position: u32,
            options: i32,
        ) -> isize;

        fn setxattr(
            path: *const c_char,
            name: *const c_char,
            value: *const c_void,
            size: usize,
            position: u32,
            options: i32,
        ) -> i32;
    }

    pub fn get(path: &Path, name: &str) -> Option<Vec<u8>> {
        let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let c_name = CString::new(name).ok()?;

        // SAFETY: `c_path` and `c_name` are valid NUL-terminated strings; passing a NULL buffer
        // with `size == 0` is documented by Darwin `getxattr(2)` to query required byte length.
        let len = unsafe {
            getxattr(
                c_path.as_ptr(),
                c_name.as_ptr(),
                std::ptr::null_mut(),
                0,
                0,
                0,
            )
        };
        if len <= 0 {
            return None;
        }
        let mut buf = vec![0u8; len as usize];

        // SAFETY: `c_path` and `c_name` remain alive and valid NUL-terminated strings, and `buf`
        // points to `buf.len()` writable bytes exclusively owned by this function.
        let read_len = unsafe {
            getxattr(
                c_path.as_ptr(),
                c_name.as_ptr(),
                buf.as_mut_ptr().cast::<c_void>(),
                buf.len(),
                0,
                0,
            )
        };
        if read_len < 0 {
            return None;
        }
        // Clamp to `buf.len()` in case an external writer shrank/grew the attribute concurrently.
        buf.truncate((read_len as usize).min(buf.len()));
        Some(buf)
    }

    pub fn set(path: &Path, name: &str, value: &[u8]) -> bool {
        let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        let Ok(c_name) = CString::new(name) else {
            return false;
        };

        // SAFETY: `c_path` and `c_name` are valid NUL-terminated strings, and `value` points to
        // `value.len()` readable bytes valid for the duration of the synchronous syscall.
        let rc = unsafe {
            setxattr(
                c_path.as_ptr(),
                c_name.as_ptr(),
                value.as_ptr().cast::<c_void>(),
                value.len(),
                0,
                0,
            )
        };
        rc == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    fn minimal_doc() -> Document {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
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
        doc
    }

    #[test]
    fn pdf_text_string_roundtrips_ascii_and_japanese_utf16be() {
        let ascii = encode_pdf_text_string("pdfukei 0.9.0");
        assert_eq!(
            decode_pdf_text_string(&ascii).as_deref(),
            Some("pdfukei 0.9.0")
        );

        let jp = "日本語テスト (pdfukei 0.9.0)";
        let encoded_jp = encode_pdf_text_string(jp);
        assert_eq!(decode_pdf_text_string(&encoded_jp).as_deref(), Some(jp));
    }

    #[test]
    fn embed_ai_metadata_writes_fresh_xmp_and_info_dict() {
        let mut doc = minimal_doc();
        stamp_pdfukei_producer(&mut doc);

        let suggestion = MetadataSuggestion {
            suggested_filename: "2023年度_江戸川学園取手中学校_入学試験問題".into(),
            category: "試験・評価".into(),
            summary: "2023年度の入学試験問題（社会）です。".into(),
            provider_used: "apple".into(),
            fallback_reason: None,
        };
        embed_ai_metadata(&mut doc, &suggestion);

        // Save and reload to verify round-trip serialization.
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("save PDF");
        let reloaded = Document::load_mem(&bytes).expect("reload PDF");

        // Legacy `/Info` checks.
        assert_eq!(
            read_info_metadata_string(&reloaded, b"Keywords").as_deref(),
            Some("試験・評価")
        );
        assert_eq!(
            read_info_metadata_string(&reloaded, b"Subject").as_deref(),
            Some("2023年度の入学試験問題（社会）です。")
        );

        // XMP `/Catalog /Metadata` checks.
        let xmp = read_xmp_metadata(&reloaded).expect("XMP metadata stream must exist");
        assert!(xmp.contains("<?xpacket begin="));
        assert!(xmp.contains("xmlns:dc=\"http://purl.org/dc/elements/1.1/\""));
        assert!(xmp.contains("xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\""));
        assert_eq!(extract_dc_subject_items(&xmp), vec!["試験・評価"]);
        assert!(xmp.contains("<pdf:Keywords>試験・評価</pdf:Keywords>"));
        assert!(xmp.contains(
            "<rdf:li xml:lang=\"x-default\">2023年度の入学試験問題（社会）です。</rdf:li>"
        ));
        assert!(xmp.contains(&format!(
            "<pdf:Producer>{}</pdf:Producer>",
            pdfukei_producer_tag()
        )));
    }

    #[test]
    fn embed_ai_metadata_preserves_existing_xmp_and_merges_subjects_idempotently() {
        let mut doc = minimal_doc();

        // Seed existing XMP (like a Konica Minolta / Adobe Acrobat scan) + existing /Info /Keywords.
        let existing_xmp = "\
<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">
  <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">
    <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" pdf:Keywords=\"既存タグ, 2023\">
      <xmp:CreatorTool>KM_C458</xmp:CreatorTool>
    </rdf:Description>
    <rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">
      <dc:format>application/pdf</dc:format>
      <dc:subject>
        <rdf:Bag>
          <rdf:li>過去問</rdf:li>
          <rdf:li>社会</rdf:li>
        </rdf:Bag>
      </dc:subject>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>
<?xpacket end=\"w\"?>";

        let meta_id = doc.add_object(Stream::new(
            dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
            existing_xmp.as_bytes().to_vec(),
        ));
        let root_id = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
        doc.get_dictionary_mut(root_id)
            .unwrap()
            .set("Metadata", Object::Reference(meta_id));

        let info_id = ensure_info_dict_id(&mut doc);
        doc.get_dictionary_mut(info_id)
            .unwrap()
            .set("Keywords", encode_pdf_text_string("社会, 2023"));

        let suggestion = MetadataSuggestion {
            suggested_filename: "2023年度_社会".into(),
            category: "試験・評価".into(),
            summary: "A & B <テスト>".into(),
            provider_used: "heuristic".into(),
            fallback_reason: None,
        };
        embed_ai_metadata(&mut doc, &suggestion);
        // Second call must be idempotent (no duplicate entries).
        embed_ai_metadata(&mut doc, &suggestion);

        // Serialized PDF bytes must contain exactly ONE `<x:xmpmeta` packet (in-place replacement, no orphan).
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).expect("save PDF");
        let raw_text = String::from_utf8_lossy(&bytes);
        assert_eq!(
            raw_text.matches("<x:xmpmeta").count(),
            1,
            "existing XMP stream must be replaced in place with no stale orphan packet"
        );

        let xmp = read_xmp_metadata(&doc).expect("merged XMP");
        assert!(
            xmp.contains("<xmp:CreatorTool>KM_C458</xmp:CreatorTool>"),
            "unrelated existing XMP properties must be preserved"
        );
        assert!(
            xmp.contains("<dc:format>application/pdf</dc:format>"),
            "unrelated dc:* properties must be preserved"
        );
        assert!(
            !xmp.contains("pdf:Keywords=\"既存タグ"),
            "old attribute-form pdf:Keywords must be stripped"
        );
        assert_eq!(
            extract_dc_subject_items(&xmp),
            vec!["試験・評価", "過去問", "社会", "2023"],
            "master category must be first and existing subjects/keywords preserved without duplicates"
        );
        assert!(
            xmp.contains("A &amp; B &lt;テスト&gt;"),
            "XML special chars must be escaped"
        );
        assert_eq!(
            read_info_metadata_string(&doc, b"Keywords").as_deref(),
            Some("試験・評価, 過去問, 社会, 2023")
        );
        assert_eq!(
            read_info_metadata_string(&doc, b"Subject").as_deref(),
            Some("A & B <テスト>")
        );
    }

    #[test]
    fn xml_escape_strips_illegal_control_chars() {
        let escaped = xml_escape("a&b<c>d\"e'f\x00\x07\n\tok");
        assert_eq!(escaped, "a&amp;b&lt;c&gt;d&quot;e&apos;f\n\tok");
        assert_eq!(xml_unescape(&escaped), "a&b<c>d\"e'f\n\tok");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn preserves_where_froms_xattr_on_macos() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let src = dir.path().join("src.pdf");
        let dst = dir.path().join("dst.pdf");
        std::fs::write(&src, b"dummy").expect("write src");
        std::fs::write(&dst, b"dummy").expect("write dst");

        let attr = "com.apple.metadata:kMDItemWhereFroms";
        let payload = b"bplist00_example_https://example.edu/kokugo.pdf";
        assert!(macos_xattr::set(&src, attr, payload));

        preserve_file_metadata(&src, &dst);

        let copied = macos_xattr::get(&dst, attr).expect("xattr should be preserved on output");
        assert_eq!(copied, payload);
    }

    #[test]
    fn info_string_helpers_agree_for_direct_and_indirect_info_references() {
        let mut doc = minimal_doc();
        let info_id = ensure_info_dict_id(&mut doc);
        doc.get_dictionary_mut(info_id)
            .unwrap()
            .set("Title", encode_pdf_text_string("直接タイトル"));
        assert_eq!(
            read_info_metadata_string(&doc, b"Title").as_deref(),
            Some("直接タイトル")
        );
        assert_eq!(
            read_info_string(&doc, info_id, b"Title").as_deref(),
            Some("直接タイトル")
        );

        // Direct trailer /Info dictionary (not an indirect reference).
        let mut direct = Dictionary::new();
        direct.set("Title", encode_pdf_text_string("ダイレクト"));
        doc.trailer.set("Info", Object::Dictionary(direct));
        assert_eq!(
            read_info_metadata_string(&doc, b"Title").as_deref(),
            Some("ダイレクト")
        );

        // A dangling /Info reference is replaced by a fresh empty dictionary.
        let stale_id = (9999u32, 0u16);
        doc.trailer.set("Info", Object::Reference(stale_id));
        let fresh_id = ensure_info_dict_id(&mut doc);
        assert_ne!(fresh_id, stale_id);
        assert!(doc.get_dictionary(fresh_id).is_ok());
        assert_eq!(
            doc.trailer.get(b"Info").unwrap(),
            &Object::Reference(fresh_id)
        );
    }

    #[test]
    fn dc_subject_extraction_handles_self_closing_attributes_and_multiple_items() {
        let xmp = r#"<x:xmpmeta>
          <dc:subject rdf:parseType="Resource">
            <rdf:Bag>
              <rdf:li rdf:parseType="Resource"/>
              <rdf:li xml:lang="ja"> 過去問 &amp; 対策 </rdf:li>
              <rdf:li></rdf:li>
              <rdf:li>社会</rdf:li>
            </rdf:Bag>
          </dc:subject>
        </x:xmpmeta>"#;
        assert_eq!(
            extract_dc_subject_items(xmp),
            vec!["過去問 & 対策".to_string(), "社会".to_string()]
        );

        // Self-closing dc:subject yields no items.
        assert!(extract_dc_subject_items("<dc:subject/>").is_empty());
        // Tag-name prefixes must not match (`<dc:subjects>`).
        assert!(
            extract_dc_subject_items("<dc:subjects><rdf:li>x</rdf:li></dc:subjects>").is_empty()
        );
        // Unclosed list item stops without panicking and keeps earlier items.
        assert_eq!(
            extract_dc_subject_items("<dc:subject><rdf:li>A</rdf:li><rdf:li>B</dc:subject>"),
            vec!["A".to_string()]
        );
    }

    #[test]
    fn strip_xml_element_and_attribute_handle_boundaries() {
        let xml = r#"<rdf:RDF>
          <dc:subject>old</dc:subject>
          <dc:subject />
          <pdf:Keywords xml:lang="ja" pdf:Keywords = 'remove me' keep="yes">body</pdf:Keywords>
          <other>keep &amp; me</other>
        </rdf:RDF>"#;
        let stripped_subject = strip_xml_element(xml, "dc:subject");
        assert!(!stripped_subject.contains("old"));
        assert!(!stripped_subject.contains("<dc:subject"));
        assert!(stripped_subject.contains("<pdf:Keywords"));
        let stripped_attr = strip_xml_attribute(&stripped_subject, "pdf:Keywords");
        assert!(!stripped_attr.contains("pdf:Keywords ="));
        assert!(stripped_attr.contains("keep=\"yes\""));
        assert!(stripped_attr.contains(">body</pdf:Keywords>"));

        // Unclosed elements are preserved verbatim rather than truncated.
        let unclosed = "<root><dc:subject>open<other>x</other>";
        assert_eq!(strip_xml_element(unclosed, "dc:subject"), unclosed);
        // Attribute stripping must ignore element text content.
        assert_eq!(
            strip_xml_attribute("<a>pdf:Keywords=\"x\"</a>", "pdf:Keywords"),
            "<a>pdf:Keywords=\"x\"</a>"
        );
    }

    #[test]
    fn read_xmp_metadata_rejects_oversized_stream_without_raw_fallback() {
        let xml = format!("<x:xmpmeta>{}</x:xmpmeta>", " ".repeat(200));
        let mut doc = minimal_doc();
        let mut stream = Stream::new(
            dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
            xml.as_bytes().to_vec(),
        );
        stream.compress().unwrap();
        assert!(stream.dict.get(b"Filter").is_ok());
        let meta_id = doc.add_object(stream);
        let root_id = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
        doc.get_dictionary_mut(root_id)
            .unwrap()
            .set("Metadata", Object::Reference(meta_id));

        assert_eq!(
            read_xmp_metadata_with_limit(&doc, xml.len()).as_deref(),
            Some(xml.as_str())
        );
        assert_eq!(read_xmp_metadata_with_limit(&doc, xml.len() - 1), None);
        assert_eq!(read_xmp_metadata(&doc).as_deref(), Some(xml.as_str()));

        // Uncompressed oversized XMP must also be rejected (no raw-clone fallback).
        let raw_xml = format!("<x:xmpmeta>{}</x:xmpmeta>", "y".repeat(200));
        let mut raw_doc = minimal_doc();
        let raw_id = raw_doc.add_object(Stream::new(
            dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
            raw_xml.as_bytes().to_vec(),
        ));
        let root_id = raw_doc
            .trailer
            .get(b"Root")
            .unwrap()
            .as_reference()
            .unwrap();
        raw_doc
            .get_dictionary_mut(root_id)
            .unwrap()
            .set("Metadata", Object::Reference(raw_id));
        assert_eq!(
            read_xmp_metadata_with_limit(&raw_doc, raw_xml.len() - 1),
            None
        );
    }
}
