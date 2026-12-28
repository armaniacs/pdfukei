//! PDF `/Info` & XMP (`/Catalog` `/Metadata`) stamping and OS extended file
//! metadata preservation.
//!
//! # Public API ledger
//!
//! Every submodule here is private (`mod info;` …), so the `pub use` /
//! `pub(crate) use` list below is the authoritative public API ledger of
//! `pdfukei::metadata`, enforced by `tests/guards/metadata_api_ledger.rs`.
//! When adding a `pub fn` / `pub(crate) fn` to a submodule, a matching
//! re-export line **must** be added here, with the same effective visibility
//! (`pub(crate)` items stay `pub(crate) use`). The compiler will not remind
//! you: an item used only within `metadata` stays warning-free yet is
//! silently unreachable as `pdfukei::metadata::<name>` until it is listed.
//!
//! The shared `/Info` helpers below live in this file — not in `info.rs` —
//! because both responsibilities call them: `/Producer` stamping (`info`) and
//! XMP↔`/Info` syncing (`xmp`). Keeping them private here lets the two
//! submodules share them without widening visibility.
//!
//! macOS-only helpers must carry `#[cfg(target_os = "macos")]`; see the cfg
//! discipline note in `os_attrs.rs` (ubuntu/windows `clippy -D warnings`
//! enforces it).

mod info;
mod os_attrs;
mod xmp;

pub use info::pdfukei_producer_tag;
pub(crate) use info::stamp_pdfukei_producer;
pub(crate) use os_attrs::preserve_file_metadata;
pub use xmp::{
    embed_ai_metadata, embed_document_keywords_and_summary, read_info_metadata_string,
    read_xmp_metadata,
};

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::pdf_obj::{decode_pdf_text_string, deref_object_opt};

/// Ensure the trailer `/Info` entry points to an indirect dictionary and return
/// its `ObjectId`.
///
/// Placed here (the common part of this module), not in `info.rs`, because
/// both `info` (`/Producer` stamping) and `xmp` (`/Info` keyword/subject
/// syncing) call it; staying private to `metadata` keeps visibility narrow.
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
///
/// Shared by `info` and `xmp` (both read `/Info` strings), hence placed here
/// and kept private to `metadata`.
fn read_info_dict_string(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<String> {
    let value = dict.get(key).ok()?;
    let value_resolved = deref_object_opt(doc, value)?;
    decode_pdf_text_string(value_resolved)
}

/// Read and decode a text string entry from the `/Info` dictionary.
///
/// Shared by `info` and `xmp` (both read `/Info` strings), hence placed here
/// and kept private to `metadata`.
fn read_info_string(doc: &Document, info_id: ObjectId, key: &[u8]) -> Option<String> {
    let dict = doc.get_dictionary(info_id).ok()?;
    read_info_dict_string(doc, dict, key)
}
