//! PDF `/Info` `/Producer` stamping and OS extended file metadata preservation.

use std::path::Path;

use lopdf::{Dictionary, Document, Object};

/// Tag identifying this build of `pdfukei` in PDF `/Info` `/Producer`.
pub fn pdfukei_producer_tag() -> String {
    format!("pdfukei {}", env!("CARGO_PKG_VERSION"))
}

/// Append `pdfukei <version>` to the PDF trailer `/Info` `/Producer` entry
/// while preserving any existing `/Info` fields (Title, Author, Creator, Producer, etc.).
pub(crate) fn stamp_pdfukei_producer(doc: &mut Document) {
    let tag = pdfukei_producer_tag();

    let info_id = match doc.trailer.get(b"Info") {
        Ok(Object::Reference(id)) => Some(*id),
        Ok(Object::Dictionary(dict)) => {
            let cloned = dict.clone();
            let id = doc.add_object(Object::Dictionary(cloned));
            doc.trailer.set("Info", Object::Reference(id));
            Some(id)
        }
        _ => None,
    };

    let info_id = match info_id {
        Some(id) if doc.get_dictionary(id).is_ok() => id,
        _ => {
            let id = doc.add_object(Object::Dictionary(Dictionary::new()));
            doc.trailer.set("Info", Object::Reference(id));
            id
        }
    };

    let existing_producer = doc
        .get_dictionary(info_id)
        .ok()
        .and_then(|d| d.get(b"Producer").ok())
        .and_then(|obj| deref_object(doc, obj).ok())
        .and_then(decode_pdf_text_string);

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

fn deref_object<'a>(doc: &'a Document, obj: &'a Object) -> std::result::Result<&'a Object, ()> {
    match obj {
        Object::Reference(id) => doc.get_object(*id).map_err(|_| ()),
        other => Ok(other),
    }
}

/// Decode a PDF string object (UTF-16BE with BOM or ASCII/Latin-1/UTF-8).
fn decode_pdf_text_string(obj: &Object) -> Option<String> {
    let bytes = match obj {
        Object::String(b, _) => b.as_slice(),
        _ => return None,
    };
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_be_bytes(pair))
            .collect();
        return Some(String::from_utf16_lossy(&u16s));
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Some(s.to_string());
    }
    Some(bytes.iter().map(|&b| b as char).collect())
}

/// Encode a string into a PDF string object (ASCII literal if pure ASCII, UTF-16BE with BOM otherwise).
fn encode_pdf_text_string(text: &str) -> Object {
    if text.is_ascii() {
        Object::string_literal(text.as_bytes())
    } else {
        let mut bytes = Vec::with_capacity(2 + text.len() * 2);
        bytes.extend_from_slice(&[0xFE, 0xFF]);
        for code_unit in text.encode_utf16() {
            bytes.extend_from_slice(&code_unit.to_be_bytes());
        }
        Object::string_literal(bytes)
    }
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
}
