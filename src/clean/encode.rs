//! Pure-Rust Layer 2 image encoders (JPEG / CCITT G4) and PDF page replacement.

use image::codecs::jpeg::JpegEncoder;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use crate::pdf_obj::as_i64;
use crate::{PdfukeiError, Result};

use super::compose::fmt_pdf_num;

/// JPEG quality used for Layer 2 grayscale/color re-encoding.
const JPEG_QUALITY: u8 = 85;

/// Encoded replacement page image ready to embed as a single PDF image XObject.
#[derive(Debug, Clone)]
pub(crate) struct EncodedPageImage {
    pub bytes: Vec<u8>,
    pub width_px: u32,
    pub height_px: u32,
    pub color_space: &'static str,
    pub filter: &'static str,
    pub bits_per_component: u8,
    /// Optional extra dictionary entries (e.g. CCITT `/DecodeParms`).
    pub extra_dict: Option<Dictionary>,
}

impl EncodedPageImage {
    fn stream_dictionary(&self) -> Dictionary {
        let mut dict = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => i64::from(self.width_px),
            "Height" => i64::from(self.height_px),
            "ColorSpace" => self.color_space,
            "BitsPerComponent" => i64::from(self.bits_per_component),
            "Filter" => self.filter,
        };
        if let Some(extra) = &self.extra_dict {
            for (key, value) in extra.iter() {
                dict.set(key.clone(), value.clone());
            }
        }
        dict
    }
}

/// Encode an 8-bit RGB buffer as a baseline JPEG (`DeviceRGB`, 3 channels).
pub(crate) fn encode_jpeg_rgb(rgb: &[u8], width: u32, height: u32) -> Result<EncodedPageImage> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| PdfukeiError::CleanEncode("image dimensions overflow".to_string()))?;
    if rgb.len() != expected {
        return Err(PdfukeiError::CleanEncode(format!(
            "RGB buffer length {} does not match {}x{}x3",
            rgb.len(),
            width,
            height
        )));
    }
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode(rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|e| PdfukeiError::CleanEncode(format!("JPEG RGB encode failed: {e}")))?;
    Ok(EncodedPageImage {
        bytes: out,
        width_px: width,
        height_px: height,
        color_space: "DeviceRGB",
        filter: "DCTDecode",
        bits_per_component: 8,
        extra_dict: None,
    })
}

/// Encode an 8-bit grayscale buffer as a baseline JPEG (`DeviceGray`, 1 channel).
pub(crate) fn encode_jpeg_gray(gray: &[u8], width: u32, height: u32) -> Result<EncodedPageImage> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| PdfukeiError::CleanEncode("image dimensions overflow".to_string()))?;
    if gray.len() != expected {
        return Err(PdfukeiError::CleanEncode(format!(
            "grayscale buffer length {} does not match {}x{}",
            gray.len(),
            width,
            height
        )));
    }
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode(gray, width, height, image::ExtendedColorType::L8)
        .map_err(|e| PdfukeiError::CleanEncode(format!("JPEG gray encode failed: {e}")))?;
    Ok(EncodedPageImage {
        bytes: out,
        width_px: width,
        height_px: height,
        color_space: "DeviceGray",
        filter: "DCTDecode",
        bits_per_component: 8,
        extra_dict: None,
    })
}

/// Encode a 1-bit dark-pixel map (`true` = black) as CCITT Group 4 with
/// `/BlackIs1 false` (PDF default 1-bit convention: 0 = black, 1 = white).
pub(crate) fn encode_ccitt_g4(dark: &[bool], width: u32, height: u32) -> Result<EncodedPageImage> {
    if width == 0 || height == 0 {
        return Err(PdfukeiError::CleanEncode(
            "CCITT G4 image dimensions must be positive".to_string(),
        ));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| PdfukeiError::CleanEncode("image dimensions overflow".to_string()))?;
    if dark.len() != expected {
        return Err(PdfukeiError::CleanEncode(format!(
            "1-bit map length {} does not match {}x{}",
            dark.len(),
            width,
            height
        )));
    }
    let mut encoder = fax::encoder::Encoder::new(fax::VecWriter::new());
    for row in dark.chunks(width as usize) {
        let pels = row.iter().map(|&black| {
            if black {
                fax::Color::Black
            } else {
                fax::Color::White
            }
        });
        encoder.encode_line(pels, width).map_err(|_| {
            PdfukeiError::CleanEncode("cannot encode CCITT G4 image data".to_string())
        })?;
    }
    let writer = encoder
        .finish()
        .map_err(|_| PdfukeiError::CleanEncode("cannot finish CCITT G4 encoding".to_string()))?;
    let bytes = writer.finish();
    let extra = dictionary! {
        "DecodeParms" => dictionary! {
            "K" => -1i64,
            "Columns" => i64::from(width),
            "Rows" => i64::from(height),
            "BlackIs1" => Object::Boolean(false),
        },
    };
    Ok(EncodedPageImage {
        bytes,
        width_px: width,
        height_px: height,
        color_space: "DeviceGray",
        filter: "CCITTFaxDecode",
        bits_per_component: 1,
        extra_dict: Some(extra),
    })
}

/// Replace a post-split page with a single full-page image drawn over `[0, 0, w_pt, h_pt]`.
pub(crate) fn replace_page_with_image(
    doc: &mut Document,
    page_id: ObjectId,
    page_w_pt: f64,
    page_h_pt: f64,
    image: &EncodedPageImage,
) -> Result<()> {
    let mut image_stream = Stream::new(image.stream_dictionary(), image.bytes.clone());
    image_stream.allows_compression = false;
    let image_id = doc.add_object(image_stream);

    let content_ops = format!(
        "q {} 0 0 {} 0 0 cm /Im0 Do Q\n",
        fmt_pdf_num(page_w_pt),
        fmt_pdf_num(page_h_pt)
    );
    let content_stream = Stream::new(Dictionary::new(), content_ops.into_bytes());
    let content_id = doc.add_object(content_stream);

    let page_mut = doc.get_dictionary_mut(page_id).map_err(|_| {
        PdfukeiError::PdfStructure(format!("Missing dictionary for page {page_id:?}"))
    })?;
    let out_box = vec![
        Object::Real(0.0),
        Object::Real(0.0),
        Object::Real(page_w_pt),
        Object::Real(page_h_pt),
    ];
    page_mut.set("Contents", Object::Reference(content_id));
    page_mut.set(
        "Resources",
        dictionary! {
            "XObject" => dictionary! {
                "Im0" => Object::Reference(image_id),
            },
        },
    );
    page_mut.set("MediaBox", Object::Array(out_box.clone()));
    page_mut.set("CropBox", Object::Array(out_box));
    page_mut.set("Rotate", Object::Integer(0));
    page_mut.remove(b"Thumb");
    page_mut.remove(b"TrimBox");
    page_mut.remove(b"BleedBox");
    page_mut.remove(b"ArtBox");
    Ok(())
}

/// Read an integer image dimension (`Width` / `Height`) from a stream/dictionary.
pub(crate) fn dict_image_dimension(dict: &Dictionary, key: &[u8]) -> Option<u32> {
    let value = dict.get(key).ok()?;
    let n = as_i64(value)?;
    u32::try_from(n).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::content::Content;

    #[test]
    fn jpeg_encoders_emit_matching_dimensions_and_color_space() {
        let rgb = vec![128u8; 16 * 8 * 3];
        let img = encode_jpeg_rgb(&rgb, 16, 8).unwrap();
        assert_eq!(img.color_space, "DeviceRGB");
        assert_eq!(img.filter, "DCTDecode");
        assert_eq!((img.width_px, img.height_px), (16, 8));
        assert!(img.bytes.starts_with(&[0xFF, 0xD8]));

        let gray = vec![200u8; 16 * 8];
        let img = encode_jpeg_gray(&gray, 16, 8).unwrap();
        assert_eq!(img.color_space, "DeviceGray");
        assert_eq!(img.filter, "DCTDecode");
        assert_eq!((img.width_px, img.height_px), (16, 8));
        assert!(img.bytes.starts_with(&[0xFF, 0xD8]));
    }

    #[test]
    fn jpeg_encoders_reject_mismatched_buffer_length() {
        assert!(matches!(
            encode_jpeg_rgb(&[0u8; 3], 2, 2),
            Err(PdfukeiError::CleanEncode(_))
        ));
        assert!(matches!(
            encode_jpeg_gray(&[0u8; 3], 2, 2),
            Err(PdfukeiError::CleanEncode(_))
        ));
    }

    #[test]
    fn ccitt_g4_roundtrips_dark_mask_bit_exactly() {
        let (w, h) = (37usize, 23usize);
        let mut dark = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                dark[y * w + x] = (x * 7 + y * 5) % 11 < 3;
            }
        }
        let img = encode_ccitt_g4(&dark, w as u32, h as u32).unwrap();
        assert_eq!(img.filter, "CCITTFaxDecode");
        assert_eq!(img.color_space, "DeviceGray");
        assert_eq!(img.bits_per_component, 1);
        let dict = img.stream_dictionary();
        assert_eq!(dict.get(b"BitsPerComponent").unwrap().as_i64().unwrap(), 1);
        let parms = dict.get(b"DecodeParms").unwrap().as_dict().unwrap();
        assert_eq!(parms.get(b"K").unwrap().as_i64().unwrap(), -1);
        assert_eq!(parms.get(b"Columns").unwrap().as_i64().unwrap(), w as i64);
        assert_eq!(parms.get(b"Rows").unwrap().as_i64().unwrap(), h as i64);
        assert_eq!(parms.get(b"BlackIs1").unwrap(), &Object::Boolean(false));

        let mut rows: Vec<Vec<bool>> = Vec::new();
        let ok = fax::decoder::decode_g4(
            img.bytes.iter().copied(),
            w as u32,
            Some(h as u32),
            |transitions| {
                rows.push(
                    fax::decoder::pels(transitions, w as u32)
                        .map(|c| matches!(c, fax::Color::Black))
                        .collect(),
                );
            },
        );
        assert!(ok.is_some());
        assert_eq!(rows.len(), h);
        for y in 0..h {
            assert_eq!(rows[y], dark[y * w..(y + 1) * w], "row {y} mismatch");
        }
    }

    #[test]
    fn ccitt_g4_rejects_mismatched_map_length() {
        assert!(matches!(
            encode_ccitt_g4(&[true; 3], 2, 2),
            Err(PdfukeiError::CleanEncode(_))
        ));
    }

    #[test]
    fn ccitt_g4_rejects_zero_dimensions_without_panicking() {
        assert!(matches!(
            encode_ccitt_g4(&[], 0, 0),
            Err(PdfukeiError::CleanEncode(_))
        ));
        assert!(matches!(
            encode_ccitt_g4(&[], 0, 4),
            Err(PdfukeiError::CleanEncode(_))
        ));
        assert!(matches!(
            encode_ccitt_g4(&[], 4, 0),
            Err(PdfukeiError::CleanEncode(_))
        ));
    }

    #[test]
    fn replace_page_with_image_rewrites_contents_and_boxes() {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let old_content = doc.add_object(Stream::new(Dictionary::new(), b"0 0 1 rg".to_vec()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.0.into(), 100.into(), 200.into()],
            "Contents" => old_content,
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
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);

        let image = encode_jpeg_gray(&[255u8; 10 * 10], 10, 10).unwrap();
        replace_page_with_image(&mut doc, page_id, 100.0, 200.0, &image).unwrap();

        let page = doc.get_dictionary(page_id).unwrap();
        assert_eq!(page.get(b"Rotate").unwrap().as_i64().unwrap(), 0);
        let contents_id = page.get(b"Contents").unwrap().as_reference().unwrap();
        let content_stream = doc.get_object(contents_id).unwrap().as_stream().unwrap();
        let ops = Content::decode(&content_stream.content).unwrap().operations;
        let cm = ops.iter().find(|o| o.operator == "cm").unwrap();
        assert_eq!(cm.operands.len(), 6);
    }
}
