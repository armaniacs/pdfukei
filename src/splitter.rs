use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::detector::{
    DetectedDirection, DetectorConfig, DirectionMode, PageDetection, PageMetrics, PageOverride,
    SplitDecision, analyze_document,
};
use crate::geometry::{PdfRect, Rotation};

/// Options controlling PDF spread detection and splitting.
#[derive(Debug, Clone)]
pub struct SplitOptions {
    /// Shorthand to force right-to-left order (`true` overrides `direction_mode` to `Rtl`).
    pub rtl: bool,
    /// Page reading/splitting order (`Auto`, `Ltr`, or `Rtl`).
    pub direction_mode: DirectionMode,
    pub ratio: f64,
    pub overlap: f64,
    pub no_visual: bool,
    pub gutter_threshold: f64,
    /// Automatically drop nearly-blank pages and nearly-blank halves of spreads.
    pub drop_blank_pages: bool,
    /// Per-page manual Split/Keep/LeftOnly/RightOnly/Drop overrides (1-based page number).
    pub page_overrides: BTreeMap<usize, PageOverride>,
}

impl Default for SplitOptions {
    fn default() -> Self {
        Self {
            rtl: false,
            direction_mode: DirectionMode::Auto,
            ratio: 1.2,
            overlap: 0.0,
            no_visual: false,
            gutter_threshold: 18.0,
            drop_blank_pages: false,
            page_overrides: BTreeMap::new(),
        }
    }
}

impl SplitOptions {
    /// Resolve the requested direction mode (`rtl: true` takes precedence for backward compatibility).
    pub fn resolved_direction_mode(&self) -> DirectionMode {
        if self.rtl {
            DirectionMode::Rtl
        } else {
            self.direction_mode
        }
    }
}

/// Summary report produced after splitting a PDF.
#[derive(Debug, Clone)]
pub struct SplitReport {
    pub input_pages: usize,
    pub output_pages: usize,
    pub split_count: usize,
    pub dropped_count: usize,
    pub detected_direction: DetectedDirection,
    pub effective_rtl: bool,
    pub direction_reason: String,
    pub detections: Vec<PageDetection>,
}

/// Resolved inheritable attributes for a single PDF page.
#[derive(Debug, Clone)]
struct ResolvedPageInfo {
    page_number: usize,
    page_id: ObjectId,
    /// Effective visible box (`CropBox` if present, otherwise `MediaBox`).
    effective_box: PdfRect,
    /// Normalized `/Rotate` value.
    rotation: Rotation,
    /// Inherited `/MediaBox` object (copied onto the page if it was inherited from an ancestor).
    inherited_media_box: Option<Object>,
    /// Inherited `/Resources` object (copied onto the page if it was inherited from an ancestor).
    inherited_resources: Option<Object>,
    /// Inherited `/Rotate` object (copied onto the page if it was inherited from an ancestor).
    inherited_rotate: Option<Object>,
}

/// Read `input` PDF, detect spreads, split them losslessly by rewriting `CropBox`,
/// stamp `pdfukei` version into PDF `/Info` `/Producer`, write to `output`,
/// and preserve macOS extended metadata (`kMDItemWhereFroms` etc.).
pub fn split_pdf_file(input: &Path, output: &Path, options: SplitOptions) -> Result<SplitReport> {
    let raw_bytes = std::fs::read(input)
        .with_context(|| format!("Failed to read input PDF: {}", input.display()))?;
    let (mut doc, report) = split_pdf_bytes(raw_bytes, options)?;
    doc.save(output)
        .with_context(|| format!("Failed to save output PDF: {}", output.display()))?;
    preserve_file_metadata(input, output);
    Ok(report)
}

/// In-memory PDF splitting entry point (convenient for tests and library callers).
pub fn split_pdf_bytes(
    raw_bytes: Vec<u8>,
    options: SplitOptions,
) -> Result<(Document, SplitReport)> {
    let pdf_bytes = Arc::new(raw_bytes);
    let mut doc = Document::load_mem(&pdf_bytes).context("Failed to parse input PDF with lopdf")?;

    let pages_root_id = find_pages_root_id(&doc)?;
    let page_map = doc.get_pages();
    if page_map.is_empty() {
        bail!("Input PDF contains no pages");
    }

    let mut page_infos = Vec::with_capacity(page_map.len());
    let mut metrics = Vec::with_capacity(page_map.len());

    for (page_num, page_id) in page_map {
        let info = resolve_page_info(&doc, page_num as usize, page_id)?;
        let (display_width, display_height) = info.effective_box.display_size(info.rotation);
        metrics.push(PageMetrics {
            page_number: info.page_number,
            display_width,
            display_height,
        });
        page_infos.push(info);
    }

    let detector_config = DetectorConfig {
        ratio: options.ratio,
        no_visual: options.no_visual,
        gutter_threshold: options.gutter_threshold,
        direction_mode: options.resolved_direction_mode(),
        drop_blank_pages: options.drop_blank_pages,
        page_overrides: options.page_overrides.clone(),
    };
    let analysis = analyze_document(&doc, pdf_bytes, &metrics, &detector_config)?;
    let effective_rtl = analysis.effective_rtl;

    let mut new_kids: Vec<Object> = Vec::with_capacity(page_infos.len() * 2);
    let mut split_count = 0usize;
    let mut dropped_count = 0usize;

    for (info, detection) in page_infos.iter().zip(analysis.detections.iter()) {
        if matches!(detection.decision, SplitDecision::DropPage(_)) {
            dropped_count += 1;
            continue;
        }

        // Materialize any inherited attributes onto the page dictionary before flattening `/Pages`.
        let mut base_dict = doc
            .get_dictionary(info.page_id)
            .with_context(|| format!("Missing page dictionary for page {}", info.page_number))?
            .clone();

        if !base_dict.has(b"MediaBox")
            && let Some(mb) = &info.inherited_media_box
        {
            base_dict.set("MediaBox", mb.clone());
        }
        if !base_dict.has(b"Resources")
            && let Some(res) = &info.inherited_resources
        {
            base_dict.set("Resources", res.clone());
        }
        if !base_dict.has(b"Rotate")
            && let Some(rot) = &info.inherited_rotate
        {
            base_dict.set("Rotate", rot.clone());
        }
        base_dict.set("Parent", Object::Reference(pages_root_id));

        match detection.decision {
            SplitDecision::SplitSpread(_) => {
                split_count += 1;
                let (left_box, right_box) = info
                    .effective_box
                    .split_visual_left_right(info.rotation, options.overlap);

                let ordered_boxes = if effective_rtl {
                    [right_box, left_box]
                } else {
                    [left_box, right_box]
                };

                // Reuse the original ObjectId for the first half, and add a new object for the second half.
                let mut first_dict = base_dict.clone();
                first_dict.set("CropBox", rect_to_pdf_array(ordered_boxes[0]));
                doc.objects
                    .insert(info.page_id, Object::Dictionary(first_dict));
                new_kids.push(Object::Reference(info.page_id));

                let mut second_dict = base_dict;
                second_dict.set("CropBox", rect_to_pdf_array(ordered_boxes[1]));
                let second_id = doc.add_object(Object::Dictionary(second_dict));
                new_kids.push(Object::Reference(second_id));
            }
            SplitDecision::KeepLeftOnly(_) => {
                dropped_count += 1;
                let (left_box, _right_box) = info
                    .effective_box
                    .split_visual_left_right(info.rotation, options.overlap);
                base_dict.set("CropBox", rect_to_pdf_array(left_box));
                doc.objects
                    .insert(info.page_id, Object::Dictionary(base_dict));
                new_kids.push(Object::Reference(info.page_id));
            }
            SplitDecision::KeepRightOnly(_) => {
                dropped_count += 1;
                let (_left_box, right_box) = info
                    .effective_box
                    .split_visual_left_right(info.rotation, options.overlap);
                base_dict.set("CropBox", rect_to_pdf_array(right_box));
                doc.objects
                    .insert(info.page_id, Object::Dictionary(base_dict));
                new_kids.push(Object::Reference(info.page_id));
            }
            SplitDecision::KeepSingle(_) => {
                doc.objects
                    .insert(info.page_id, Object::Dictionary(base_dict));
                new_kids.push(Object::Reference(info.page_id));
            }
            SplitDecision::DropPage(_) => unreachable!(),
        }
    }

    if new_kids.is_empty() {
        bail!("All pages were dropped; output PDF would contain 0 pages");
    }

    let output_pages = new_kids.len();
    {
        let pages_dict = doc
            .get_dictionary_mut(pages_root_id)
            .context("Failed to get root /Pages dictionary")?;
        pages_dict.set("Kids", Object::Array(new_kids));
        pages_dict.set("Count", Object::Integer(output_pages as i64));
    }

    stamp_pdfukei_producer(&mut doc);

    let report = SplitReport {
        input_pages: page_infos.len(),
        output_pages,
        split_count,
        dropped_count,
        detected_direction: analysis.detected_direction,
        effective_rtl,
        direction_reason: analysis.direction_reason,
        detections: analysis.detections,
    };

    Ok((doc, report))
}

/// Read the effective `CropBox` (or fallback `MediaBox`) of a page from a `lopdf::Document`.
pub fn read_page_effective_box(doc: &Document, page_id: ObjectId) -> Result<PdfRect> {
    if let Some(obj) = get_inheritable_attr(doc, page_id, b"CropBox") {
        return parse_pdf_rect(doc, &obj);
    }
    if let Some(obj) = get_inheritable_attr(doc, page_id, b"MediaBox") {
        return parse_pdf_rect(doc, &obj);
    }
    bail!("Page {page_id:?} has neither CropBox nor MediaBox")
}

/// Read the normalized `/Rotate` of a page from a `lopdf::Document`.
pub fn read_page_rotation(doc: &Document, page_id: ObjectId) -> Result<Rotation> {
    if let Some(obj) = get_inheritable_attr(doc, page_id, b"Rotate") {
        let resolved = deref_object(doc, &obj)?;
        let deg = match resolved {
            Object::Integer(i) => *i,
            Object::Real(f) => *f as i64,
            other => bail!("Invalid /Rotate value on page {page_id:?}: {other:?}"),
        };
        return Ok(Rotation::from_degrees(deg));
    }
    Ok(Rotation::Deg0)
}

fn resolve_page_info(
    doc: &Document,
    page_number: usize,
    page_id: ObjectId,
) -> Result<ResolvedPageInfo> {
    let effective_box = read_page_effective_box(doc, page_id)
        .with_context(|| format!("Failed to read page box on page {page_number}"))?;
    let rotation = read_page_rotation(doc, page_id)
        .with_context(|| format!("Failed to read /Rotate on page {page_number}"))?;

    let page_dict = doc
        .get_dictionary(page_id)
        .with_context(|| format!("Missing dictionary for page {page_number}"))?;

    let inherited_media_box = if page_dict.has(b"MediaBox") {
        None
    } else {
        get_inheritable_attr(doc, page_id, b"MediaBox")
    };
    let inherited_resources = if page_dict.has(b"Resources") {
        None
    } else {
        get_inheritable_attr(doc, page_id, b"Resources")
    };
    let inherited_rotate = if page_dict.has(b"Rotate") {
        None
    } else {
        get_inheritable_attr(doc, page_id, b"Rotate")
    };

    Ok(ResolvedPageInfo {
        page_number,
        page_id,
        effective_box,
        rotation,
        inherited_media_box,
        inherited_resources,
        inherited_rotate,
    })
}

fn find_pages_root_id(doc: &Document) -> Result<ObjectId> {
    let catalog = doc
        .catalog()
        .context("PDF is missing a Catalog dictionary")?;
    let pages_ref = catalog
        .get(b"Pages")
        .context("PDF Catalog is missing /Pages entry")?;
    pages_ref
        .as_reference()
        .context("PDF Catalog /Pages entry is not an indirect reference")
}

/// Walk up `/Parent` pointers to look up an inheritable PDF page attribute.
fn get_inheritable_attr(doc: &Document, start_id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut current_id = Some(start_id);
    // Guard against malformed cyclic parent references.
    for _ in 0..64 {
        let id = current_id?;
        let dict: &Dictionary = doc.get_dictionary(id).ok()?;
        if let Ok(val) = dict.get(key) {
            return Some(val.clone());
        }
        current_id = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
    None
}

fn deref_object<'a>(doc: &'a Document, obj: &'a Object) -> Result<&'a Object> {
    match obj {
        Object::Reference(id) => doc
            .get_object(*id)
            .map_err(|e| anyhow!("Failed to dereference {id:?}: {e}")),
        other => Ok(other),
    }
}

fn parse_pdf_rect(doc: &Document, obj: &Object) -> Result<PdfRect> {
    let resolved = deref_object(doc, obj)?;
    let arr = resolved.as_array().context("PDF box is not an array")?;
    if arr.len() != 4 {
        bail!("PDF box array must have 4 elements, got {}", arr.len());
    }
    let coords: Vec<f64> = arr
        .iter()
        .map(|item| {
            let v = deref_object(doc, item)?;
            match v {
                Object::Integer(i) => Ok(*i as f64),
                Object::Real(f) => Ok(*f as f64),
                other => bail!("Non-numeric coordinate in PDF box: {other:?}"),
            }
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(PdfRect::new(coords[0], coords[1], coords[2], coords[3]))
}

fn rect_to_pdf_array(r: PdfRect) -> Object {
    Object::Array(vec![
        Object::Real(r.x0 as f32),
        Object::Real(r.y0 as f32),
        Object::Real(r.x1 as f32),
        Object::Real(r.y1 as f32),
    ])
}

/// Tag identifying this build of `pdfukei` in PDF `/Info` `/Producer`.
pub fn pdfukei_producer_tag() -> String {
    format!("pdfukei {}", env!("CARGO_PKG_VERSION"))
}

/// Append `pdfukei <version>` to the PDF trailer `/Info` `/Producer` entry
/// while preserving any existing `/Info` fields (Title, Author, Creator, Producer, etc.).
fn stamp_pdfukei_producer(doc: &mut Document) {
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
fn preserve_file_metadata(input: &Path, output: &Path) {
    #[cfg(target_os = "macos")]
    {
        const PRESERVED_XATTRS: &[&str] = &[
            "com.apple.metadata:kMDItemWhereFroms",
            "com.apple.metadata:_kMDItemUserTags",
            "com.apple.metadata:kMDItemFinderComment",
        ];
        for name in PRESERVED_XATTRS {
            if let Some(value) = macos_get_xattr(input, name) {
                let _ = macos_set_xattr(output, name, &value);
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
        // First query required buffer length.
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
        buf.truncate(read_len as usize);
        Some(buf)
    }

    pub fn set(path: &Path, name: &str, value: &[u8]) -> bool {
        let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        let Ok(c_name) = CString::new(name) else {
            return false;
        };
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

#[cfg(target_os = "macos")]
fn macos_get_xattr(path: &Path, name: &str) -> Option<Vec<u8>> {
    macos_xattr::get(path, name)
}

#[cfg(target_os = "macos")]
fn macos_set_xattr(path: &Path, name: &str, value: &[u8]) -> bool {
    macos_xattr::set(path, name, value)
}

#[cfg(all(test, target_os = "macos"))]
mod macos_xattr_tests {
    use super::*;

    #[test]
    fn preserves_where_froms_xattr_on_macos() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.pdf");
        let dst = dir.path().join("dst.pdf");
        std::fs::write(&src, b"dummy").unwrap();
        std::fs::write(&dst, b"dummy").unwrap();

        let attr = "com.apple.metadata:kMDItemWhereFroms";
        let payload = b"bplist00_example_https://example.edu/kokugo.pdf";
        assert!(macos_set_xattr(&src, attr, payload));

        preserve_file_metadata(&src, &dst);

        let copied = macos_get_xattr(&dst, attr).expect("xattr should be preserved on output");
        assert_eq!(copied, payload);
    }
}
