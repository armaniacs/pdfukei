use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::detector::{DetectorConfig, PageDetection, PageMetrics, detect_pages};
use crate::geometry::{PdfRect, Rotation};

/// Options controlling PDF spread detection and splitting.
#[derive(Debug, Clone, Copy)]
pub struct SplitOptions {
    pub rtl: bool,
    pub ratio: f64,
    pub overlap: f64,
    pub no_visual: bool,
    pub gutter_threshold: f64,
}

impl Default for SplitOptions {
    fn default() -> Self {
        Self {
            rtl: false,
            ratio: 1.2,
            overlap: 0.0,
            no_visual: false,
            gutter_threshold: 18.0,
        }
    }
}

/// Summary report produced after splitting a PDF.
#[derive(Debug, Clone)]
pub struct SplitReport {
    pub input_pages: usize,
    pub output_pages: usize,
    pub split_count: usize,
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
/// and write the result to `output`.
pub fn split_pdf_file(input: &Path, output: &Path, options: SplitOptions) -> Result<SplitReport> {
    let raw_bytes = std::fs::read(input)
        .with_context(|| format!("Failed to read input PDF: {}", input.display()))?;
    let (mut doc, report) = split_pdf_bytes(raw_bytes, options)?;
    doc.save(output)
        .with_context(|| format!("Failed to save output PDF: {}", output.display()))?;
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
    };
    let detections = detect_pages(pdf_bytes, &metrics, detector_config)?;

    let mut new_kids: Vec<Object> = Vec::with_capacity(page_infos.len() * 2);
    let mut split_count = 0usize;

    for (info, detection) in page_infos.iter().zip(detections.iter()) {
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

        if detection.decision.should_split() {
            split_count += 1;
            let (left_box, right_box) = info
                .effective_box
                .split_visual_left_right(info.rotation, options.overlap);

            let ordered_boxes = if options.rtl {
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
        } else {
            doc.objects
                .insert(info.page_id, Object::Dictionary(base_dict));
            new_kids.push(Object::Reference(info.page_id));
        }
    }

    let output_pages = new_kids.len();
    {
        let pages_dict = doc
            .get_dictionary_mut(pages_root_id)
            .context("Failed to get root /Pages dictionary")?;
        pages_dict.set("Kids", Object::Array(new_kids));
        pages_dict.set("Count", Object::Integer(output_pages as i64));
    }

    let report = SplitReport {
        input_pages: page_infos.len(),
        output_pages,
        split_count,
        detections,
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
