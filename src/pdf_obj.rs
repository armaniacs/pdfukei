//! Shared low-level PDF object helpers: reference resolution, dictionary
//! access, numeric/rectangle parsing, and PDF text string encode/decode.
//!
//! Reference resolution has two explicit flavors so call sites cannot fall
//! back implicitly:
//!
//! - [`deref_object`]: strict; an unresolved reference is a
//!   [`PdfukeiError::PdfStructure`] error that callers must propagate.
//! - [`deref_object_opt`]: best-effort; an unresolved reference yields `None`
//!   for callers that intentionally treat missing objects as absent.

use lopdf::{Dictionary, Document, Object, Stream};

use crate::error::{PdfukeiError, Result};
use crate::geometry::PdfRect;

/// Upper bound for decoded PDF stream content (about 512 MiB).
///
/// Shared by text extraction, metadata readers, and redaction; matches the
/// crate-wide decompression cap.
pub(crate) const MAX_DECOMPRESSED_BYTES: usize = 512 * 1024 * 1024;

/// Failure from [`decode_stream_with_limit_detailed`].
///
/// Retains the underlying lopdf error and whether the rejection came from an
/// unfiltered stream exceeding the limit, so callers can keep their existing
/// error wording while sharing the single bounded decode implementation.
#[derive(Debug)]
pub(crate) struct StreamDecodeError {
    limit: usize,
    unfiltered_over_limit: bool,
    source: lopdf::Error,
}

impl StreamDecodeError {
    pub(crate) fn limit(&self) -> usize {
        self.limit
    }

    /// True when the stream had no `/Filter` and was rejected because its raw
    /// content exceeded the limit.
    pub(crate) fn is_unfiltered_over_limit(&self) -> bool {
        self.unfiltered_over_limit
    }
}

impl std::fmt::Display for StreamDecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.source.fmt(f)
    }
}

/// Decode a PDF stream with an explicit maximum output size, keeping the
/// underlying error details for caller-specific mapping.
///
/// Both filtered (including decompression bombs) and unfiltered streams are
/// bounded here through lopdf's `decompressed_content_with_limit`.
pub(crate) fn decode_stream_with_limit_detailed(
    stream: &Stream,
    max_bytes: usize,
) -> std::result::Result<Vec<u8>, StreamDecodeError> {
    let unfiltered = !stream.dict.has(b"Filter");
    stream
        .decompressed_content_with_limit(max_bytes)
        .map_err(|source| {
            let limit_exceeded = matches!(
                &source,
                lopdf::Error::Decompress(lopdf::DecompressError::MemoryLimitExceeded { .. })
            );
            StreamDecodeError {
                limit: max_bytes,
                unfiltered_over_limit: unfiltered && limit_exceeded,
                source,
            }
        })
}

/// Decode a PDF stream with an explicit maximum output size.
///
/// Both filtered (including decompression bombs) and unfiltered streams are
/// rejected with a structured [`PdfukeiError::PdfStructure`] whose message
/// names the limit when the decoded output would exceed `max_bytes`.
pub(crate) fn decode_stream_with_limit(stream: &Stream, max_bytes: usize) -> Result<Vec<u8>> {
    decode_stream_with_limit_detailed(stream, max_bytes).map_err(|e| {
        PdfukeiError::PdfStructure(format!(
            "Failed to decode PDF stream (limit {max_bytes} bytes): {e}"
        ))
    })
}

/// Strictly resolve a possibly-indirect object reference.
///
/// A direct object is returned as-is; a reference to a missing object fails
/// with [`PdfukeiError::PdfStructure`].
pub(crate) fn deref_object<'a>(doc: &'a Document, obj: &'a Object) -> Result<&'a Object> {
    match obj {
        Object::Reference(id) => doc
            .get_object(*id)
            .map_err(|e| PdfukeiError::PdfStructure(format!("Failed to dereference {id:?}: {e}"))),
        other => Ok(other),
    }
}

/// Best-effort resolve of a possibly-indirect object reference.
///
/// Returns `None` when a reference points to a missing object. Use this only
/// when absence is an expected, non-fatal condition (e.g. optional metadata).
pub(crate) fn deref_object_opt<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Object> {
    match obj {
        Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    }
}

/// Resolve a possibly-indirect dictionary object to an owned copy.
pub(crate) fn deref_dict(doc: &Document, obj: &Object) -> Result<Dictionary> {
    match obj {
        Object::Reference(id) => doc
            .get_object(*id)
            .map_err(|_| PdfukeiError::PdfStructure(format!("Failed to dereference {id:?}")))?
            .as_dict()
            .cloned()
            .map_err(|_| PdfukeiError::PdfStructure(format!("Object {id:?} is not a dictionary"))),
        Object::Dictionary(d) => Ok(d.clone()),
        other => Err(PdfukeiError::PdfStructure(format!(
            "Expected dictionary or reference, got {other:?}"
        ))),
    }
}

/// Read a PDF numeric object as `f64` (`Integer` or `Real`).
pub(crate) fn as_f64(obj: &Object) -> Option<f64> {
    match obj {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(f) => Some(*f),
        _ => None,
    }
}

/// Read a PDF numeric object as `i64` (`Integer` directly, `Real` truncated).
pub(crate) fn as_i64(obj: &Object) -> Option<i64> {
    match obj {
        Object::Integer(i) => Some(*i),
        Object::Real(f) => Some(*f as i64),
        _ => None,
    }
}

/// Parse a PDF rectangle array (`[x0 y0 x1 y1]`), dereferencing the array and
/// each coordinate element strictly. Error messages are part of the public
/// behavior (surface through page-box errors), so keep them stable.
pub(crate) fn parse_pdf_rect(doc: &Document, obj: &Object) -> Result<PdfRect> {
    let resolved = deref_object(doc, obj)?;
    let arr = resolved
        .as_array()
        .map_err(|_| PdfukeiError::PdfStructure("PDF box is not an array".to_string()))?;
    if arr.len() != 4 {
        return Err(PdfukeiError::PdfStructure(format!(
            "PDF box array must have 4 elements, got {}",
            arr.len()
        )));
    }
    let mut coords = [0.0f64; 4];
    for (dst, item) in coords.iter_mut().zip(arr.iter()) {
        let v = deref_object(doc, item)?;
        *dst = as_f64(v).ok_or_else(|| {
            PdfukeiError::PdfStructure(format!("Non-numeric coordinate in PDF box: {v:?}"))
        })?;
    }
    Ok(PdfRect::new(coords[0], coords[1], coords[2], coords[3]))
}

/// Decode a PDF string object (UTF-16BE with BOM or ASCII/Latin-1/UTF-8).
pub(crate) fn decode_pdf_text_string(obj: &Object) -> Option<String> {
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
pub(crate) fn encode_pdf_text_string(text: &str) -> Object {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::PdfRect;
    use lopdf::{Dictionary, Document, Object, ObjectId};

    fn doc_with_object(obj: Object) -> (Document, ObjectId) {
        let mut builder = crate::test_support::PdfBuilder::new("1.7");
        let id = builder.add_object(obj);
        (builder.finish(), id)
    }

    #[test]
    fn strict_and_best_effort_differ_on_missing_reference() {
        let doc = crate::test_support::empty_document("1.7");
        let missing_id = (99, 0);
        let reference = Object::Reference(missing_id);

        // Strict path surfaces a PdfStructure error naming the missing id.
        let err = deref_object(&doc, &reference).unwrap_err();
        let msg = format!("{err}");
        assert!(
            matches!(err, PdfukeiError::PdfStructure(_)),
            "expected PdfStructure, got {err:?}"
        );
        assert!(
            msg.contains("Failed to dereference"),
            "unexpected msg: {msg}"
        );
        assert!(
            msg.contains(&format!("{missing_id:?}")),
            "unexpected msg: {msg}"
        );

        // Best-effort path explicitly yields None.
        assert!(deref_object_opt(&doc, &reference).is_none());
    }

    #[test]
    fn resolution_returns_direct_and_indirect_objects() {
        let (doc, id) = doc_with_object(Object::Integer(42));
        let reference = Object::Reference(id);

        assert_eq!(
            deref_object(&doc, &Object::Integer(7)).unwrap(),
            &Object::Integer(7)
        );
        assert_eq!(
            deref_object(&doc, &reference).unwrap(),
            &Object::Integer(42)
        );
        assert_eq!(
            deref_object_opt(&doc, &reference),
            Some(&Object::Integer(42))
        );
    }

    #[test]
    fn deref_dict_resolves_indirect_direct_and_rejects_broken() {
        let (mut doc, dict_id) = doc_with_object(Object::Dictionary(Dictionary::new()));
        doc.get_object_mut(dict_id)
            .unwrap()
            .as_dict_mut()
            .unwrap()
            .set("Key", Object::Integer(1));

        let indirect = deref_dict(&doc, &Object::Reference(dict_id)).unwrap();
        assert_eq!(indirect.get(b"Key").unwrap(), &Object::Integer(1));

        let mut direct_dict = Dictionary::new();
        direct_dict.set("Direct", Object::Integer(2));
        let direct = deref_dict(&doc, &Object::Dictionary(direct_dict)).unwrap();
        assert_eq!(direct.get(b"Direct").unwrap(), &Object::Integer(2));

        // Missing indirect reference -> PdfStructure error.
        let err = deref_dict(&doc, &Object::Reference((999, 0))).unwrap_err();
        assert!(matches!(err, PdfukeiError::PdfStructure(_)));
        assert!(format!("{err}").contains("Failed to dereference"));

        // Reference to a non-dictionary -> PdfStructure error.
        let (doc_non_dict, int_id) = doc_with_object(Object::Integer(5));
        let err = deref_dict(&doc_non_dict, &Object::Reference(int_id)).unwrap_err();
        assert!(format!("{err}").contains("is not a dictionary"));

        // Direct non-dictionary value -> PdfStructure error.
        let err = deref_dict(&doc, &Object::Integer(5)).unwrap_err();
        assert!(format!("{err}").contains("Expected dictionary or reference"));
    }

    #[test]
    fn parse_pdf_rect_handles_direct_and_indirect_arrays() {
        let (doc, arr_id) = doc_with_object(Object::Array(vec![
            Object::Integer(10),
            Object::Real(20.5),
            Object::Integer(300),
            Object::Real(400.25),
        ]));

        let direct = Object::Array(vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(100),
            Object::Integer(200),
        ]);
        assert_eq!(
            parse_pdf_rect(&doc, &direct).unwrap(),
            PdfRect::new(0.0, 0.0, 100.0, 200.0)
        );
        assert_eq!(
            parse_pdf_rect(&doc, &Object::Reference(arr_id)).unwrap(),
            PdfRect::new(10.0, 20.5, 300.0, 400.25)
        );

        // Wrong length.
        let bad_len = Object::Array(vec![Object::Integer(1), Object::Integer(2)]);
        let err = parse_pdf_rect(&doc, &bad_len).unwrap_err();
        assert!(format!("{err}").contains("must have 4 elements"));

        // Non-array.
        let err = parse_pdf_rect(&doc, &Object::Integer(1)).unwrap_err();
        assert!(format!("{err}").contains("not an array"));

        // Non-numeric coordinate.
        let bad_coord = Object::Array(vec![
            Object::Integer(0),
            Object::Name(b"x".to_vec()),
            Object::Integer(1),
            Object::Integer(1),
        ]);
        let err = parse_pdf_rect(&doc, &bad_coord).unwrap_err();
        assert!(format!("{err}").contains("Non-numeric coordinate"));

        // Broken element reference inside an array.
        let broken_elem = Object::Array(vec![
            Object::Integer(0),
            Object::Reference((12345, 0)),
            Object::Integer(1),
            Object::Integer(1),
        ]);
        let err = parse_pdf_rect(&doc, &broken_elem).unwrap_err();
        assert!(format!("{err}").contains("Failed to dereference"));
    }

    #[test]
    fn pdf_text_string_roundtrips_ascii_and_japanese_utf16be() {
        let ascii = encode_pdf_text_string("pdfukei 0.9.0");
        match &ascii {
            Object::String(bytes, _) => assert_eq!(bytes, b"pdfukei 0.9.0"),
            other => panic!("expected string object, got {other:?}"),
        }
        assert_eq!(
            decode_pdf_text_string(&ascii).as_deref(),
            Some("pdfukei 0.9.0")
        );

        let jp = "日本語テスト (pdfukei 0.9.0)";
        let encoded_jp = encode_pdf_text_string(jp);
        match &encoded_jp {
            Object::String(bytes, _) => {
                assert_eq!(&bytes[..2], &[0xFE, 0xFF], "UTF-16BE BOM expected");
            }
            other => panic!("expected string object, got {other:?}"),
        }
        assert_eq!(decode_pdf_text_string(&encoded_jp).as_deref(), Some(jp));

        // Non-string objects decode to None.
        assert_eq!(decode_pdf_text_string(&Object::Integer(1)), None);
    }

    fn zlib_stream(data: &[u8]) -> Stream {
        use std::io::Write;
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(data).unwrap();
        let compressed = enc.finish().unwrap();
        let mut stream = Stream::new(Dictionary::new(), compressed);
        stream.dict.set("Filter", "FlateDecode");
        stream
    }

    #[test]
    fn decode_stream_with_limit_enforces_boundary_and_reports_limit() {
        let compressed = zlib_stream(&vec![0u8; 1024]);
        assert!(
            compressed.content.len() < 64,
            "fixture must be a tiny compressed input"
        );

        assert_eq!(
            decode_stream_with_limit(&compressed, 1024).unwrap().len(),
            1024
        );
        let err = decode_stream_with_limit(&compressed, 1023).unwrap_err();
        assert!(matches!(err, PdfukeiError::PdfStructure(_)));
        let msg = err.to_string();
        assert!(msg.contains("limit 1023 bytes"), "unexpected msg: {msg}");

        // Decompression-bomb shape: tiny input rejects well before full expansion.
        let err = decode_stream_with_limit(&compressed, 128).unwrap_err();
        assert!(err.to_string().contains("limit 128 bytes"));

        // Unfiltered oversized raw streams are bounded too.
        let raw = Stream::new(Dictionary::new(), vec![7u8; 32]);
        assert!(decode_stream_with_limit(&raw, 31).is_err());
        assert_eq!(decode_stream_with_limit(&raw, 32).unwrap().len(), 32);

        // Default helper uses the shared 512 MiB cap and leaves normal streams intact.
        assert_eq!(MAX_DECOMPRESSED_BYTES, 512 * 1024 * 1024);
        assert_eq!(
            decode_stream_with_limit(&raw, MAX_DECOMPRESSED_BYTES)
                .unwrap()
                .len(),
            32
        );
    }
}
