//! PDF trailer `/Info` dictionary stamping with the pdfukei `/Producer` tag.

use lopdf::Document;

use super::{ensure_info_dict_id, read_info_string};
use crate::pdf_obj::encode_pdf_text_string;

/// Tag identifying this build of `pdfukei` in PDF `/Info` `/Producer`.
pub fn pdfukei_producer_tag() -> String {
    format!("pdfukei {}", env!("CARGO_PKG_VERSION"))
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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::metadata::read_info_metadata_string;
    use crate::pdf_obj::decode_pdf_text_string;
    use crate::test_support::{PageSpec, single_page_document};
    use lopdf::{Dictionary, Object};

    fn minimal_doc() -> Document {
        single_page_document("1.7", PageSpec::new(600, 800)).0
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
}
