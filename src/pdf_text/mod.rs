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

mod cmap;
pub mod coords;
mod embed;
mod extract;
pub mod font;
#[cfg(test)]
mod tests;

pub use embed::{
    EmbedSummary, OVERLAY_BASE_FONT_NAME, OVERLAY_FONT_RESOURCE_NAME, TextEmbedMode,
    embed_transparent_text_layer,
};
pub use extract::{
    StrippedStats, TextLayerPage, extract_document_text, has_existing_text_operations,
    page_text_presence, strip_text_showing_operators,
};
