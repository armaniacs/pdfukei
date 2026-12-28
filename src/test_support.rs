//! Shared unit-test fixtures for building minimal PDF documents.
//!
//! Integration and E2E tests use `tests/common/` instead; this module is only
//! compiled for the crate's own unit tests (`#[cfg(test)]`).

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

/// Page content stream source for [`PageSpec`].
enum PageContent {
    /// Omit `/Contents`.
    None,
    /// Add an empty stream object.
    Empty,
    /// Add a stream object with the given bytes.
    Bytes(Vec<u8>),
    /// Add the given stream object.
    Stream(Stream),
    /// Reference an object already added to the document.
    Existing(ObjectId),
}

/// Page `/Resources` source for [`PageSpec`].
enum PageResources {
    /// Omit `/Resources`.
    None,
    /// Inline empty dictionary.
    Empty,
    /// Inline dictionary.
    Inline(Dictionary),
    /// Direct object (e.g. reference or malformed integer).
    Object(Object),
}

/// Description of one test page used with [`PdfBuilder`].
pub(crate) struct PageSpec {
    media_box: Option<Vec<Object>>,
    content: PageContent,
    resources: PageResources,
    parent: bool,
    extras: Dictionary,
}

impl PageSpec {
    /// Page with integer `/MediaBox [0 0 width height]`, no contents/resources.
    pub(crate) fn new(width: i64, height: i64) -> Self {
        Self {
            media_box: Some(vec![0.into(), 0.into(), width.into(), height.into()]),
            content: PageContent::None,
            resources: PageResources::None,
            parent: true,
            extras: Dictionary::new(),
        }
    }

    /// Page with real-valued `/MediaBox [0 0 width height]`, no contents/resources.
    pub(crate) fn real_size(width: f64, height: f64) -> Self {
        Self {
            media_box: Some(vec![
                0.into(),
                0.into(),
                Object::Real(width),
                Object::Real(height),
            ]),
            content: PageContent::None,
            resources: PageResources::None,
            parent: true,
            extras: Dictionary::new(),
        }
    }

    /// Page without `/MediaBox`.
    pub(crate) fn without_media_box() -> Self {
        Self {
            media_box: None,
            content: PageContent::None,
            resources: PageResources::None,
            parent: true,
            extras: Dictionary::new(),
        }
    }

    /// Override `/MediaBox` with an explicit array.
    pub(crate) fn media_box(mut self, media_box: Vec<Object>) -> Self {
        self.media_box = Some(media_box);
        self
    }

    /// Add a content stream with the given bytes.
    pub(crate) fn content(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.content = PageContent::Bytes(bytes.into());
        self
    }

    /// Add an empty content stream.
    pub(crate) fn empty_content(mut self) -> Self {
        self.content = PageContent::Empty;
        self
    }

    /// Add the given content stream object.
    pub(crate) fn content_stream(mut self, stream: Stream) -> Self {
        self.content = PageContent::Stream(stream);
        self
    }

    /// Reference an existing content stream object.
    pub(crate) fn content_id(mut self, id: ObjectId) -> Self {
        self.content = PageContent::Existing(id);
        self
    }

    /// Add an inline `/Resources` dictionary.
    pub(crate) fn resources(mut self, resources: Dictionary) -> Self {
        self.resources = PageResources::Inline(resources);
        self
    }

    /// Add an empty inline `/Resources` dictionary.
    pub(crate) fn empty_resources(mut self) -> Self {
        self.resources = PageResources::Empty;
        self
    }

    /// Add `/Resources` as a direct object (reference, malformed integer, ...).
    pub(crate) fn resources_object(mut self, object: impl Into<Object>) -> Self {
        self.resources = PageResources::Object(object.into());
        self
    }

    /// Omit `/Parent`.
    pub(crate) fn without_parent(mut self) -> Self {
        self.parent = false;
        self
    }

    /// Set an extra page dictionary entry.
    pub(crate) fn extra(mut self, key: &str, value: impl Into<Object>) -> Self {
        self.extras.set(key, value);
        self
    }
}

/// Incremental builder that wires `Catalog -> Pages -> Page` references.
pub(crate) struct PdfBuilder {
    doc: Document,
    pages_id: ObjectId,
    kids: Vec<ObjectId>,
}

impl PdfBuilder {
    pub(crate) fn new(version: &str) -> Self {
        let mut doc = Document::with_version(version);
        let pages_id = doc.new_object_id();
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => Vec::<Object>::new(),
                "Count" => 0,
            }),
        );
        Self {
            doc,
            pages_id,
            kids: Vec::new(),
        }
    }

    pub(crate) fn pages_id(&self) -> ObjectId {
        self.pages_id
    }

    pub(crate) fn add_object(&mut self, object: impl Into<Object>) -> ObjectId {
        self.doc.add_object(object)
    }

    /// Add a page object and list it in `/Pages /Kids`.
    pub(crate) fn add_page(&mut self, spec: PageSpec) -> ObjectId {
        let id = self.add_page_object(spec);
        self.kids.push(id);
        id
    }

    /// Add a page object without listing it in `/Pages /Kids`.
    pub(crate) fn add_page_object(&mut self, spec: PageSpec) -> ObjectId {
        let mut page = dictionary! { "Type" => "Page" };
        if spec.parent {
            page.set("Parent", self.pages_id);
        }
        if let Some(media_box) = spec.media_box {
            page.set("MediaBox", media_box);
        }
        match spec.content {
            PageContent::None => {}
            PageContent::Empty => {
                let id = self.doc.add_object(Stream::new(dictionary! {}, Vec::new()));
                page.set("Contents", id);
            }
            PageContent::Bytes(bytes) => {
                let id = self.doc.add_object(Stream::new(dictionary! {}, bytes));
                page.set("Contents", id);
            }
            PageContent::Stream(stream) => {
                let id = self.doc.add_object(stream);
                page.set("Contents", id);
            }
            PageContent::Existing(id) => page.set("Contents", id),
        }
        match spec.resources {
            PageResources::None => {}
            PageResources::Empty => page.set("Resources", dictionary! {}),
            PageResources::Inline(dict) => page.set("Resources", dict),
            PageResources::Object(object) => page.set("Resources", object),
        }
        for (key, value) in spec.extras.iter() {
            page.set(key.clone(), value.clone());
        }
        self.doc.add_object(page)
    }

    /// List an existing (or intentionally missing) page object id in `/Kids`.
    pub(crate) fn add_page_reference(&mut self, page_id: ObjectId) {
        self.kids.push(page_id);
    }

    fn finalize(&mut self) {
        let kids: Vec<Object> = self.kids.iter().copied().map(Object::Reference).collect();
        let count = kids.len() as i64;
        let pages = self.doc.get_dictionary_mut(self.pages_id).unwrap();
        pages.set("Kids", kids);
        pages.set("Count", count);
        let catalog_id = self.doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => self.pages_id,
        });
        self.doc.trailer.set("Root", catalog_id);
    }

    pub(crate) fn finish(mut self) -> Document {
        self.finalize();
        self.doc
    }

    pub(crate) fn finish_with_ids(mut self) -> (Document, Vec<ObjectId>) {
        self.finalize();
        (self.doc, self.kids)
    }
}

/// Build a document with the given pages wired under Catalog -> Pages.
pub(crate) fn document_with_pages(version: &str, pages: Vec<PageSpec>) -> Document {
    let mut builder = PdfBuilder::new(version);
    for page in pages {
        builder.add_page(page);
    }
    builder.finish()
}

/// Build a single-page document and return the page object id.
pub(crate) fn single_page_document(version: &str, page: PageSpec) -> (Document, ObjectId) {
    let mut builder = PdfBuilder::new(version);
    let page_id = builder.add_page(page);
    let (doc, ids) = builder.finish_with_ids();
    debug_assert_eq!(ids, vec![page_id]);
    (doc, page_id)
}

/// Serialize a document to PDF bytes.
pub(crate) fn document_bytes(doc: &Document) -> Vec<u8> {
    let mut doc = doc.clone();
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// Build and serialize a single-page document.
pub(crate) fn single_page_document_bytes(version: &str, page: PageSpec) -> Vec<u8> {
    document_bytes(&single_page_document(version, page).0)
}

/// Minimal single-page (600x800, PDF 1.7) document shared by the metadata
/// unit tests (formerly duplicated in `metadata::info` and `metadata::xmp`).
pub(crate) fn minimal_doc() -> Document {
    single_page_document("1.7", PageSpec::new(600, 800)).0
}

/// Build a document with an empty Pages tree.
pub(crate) fn empty_document(version: &str) -> Document {
    PdfBuilder::new(version).finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_page_document_wires_catalog_pages_and_page() {
        let doc = document_with_pages(
            "1.7",
            vec![
                PageSpec::new(600, 800)
                    .content(b"q Q".to_vec())
                    .empty_resources(),
            ],
        );

        let root_id = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
        let catalog = doc.get_dictionary(root_id).unwrap();
        assert_eq!(catalog.get(b"Type").unwrap().as_name().unwrap(), b"Catalog");
        let pages_id = catalog.get(b"Pages").unwrap().as_reference().unwrap();
        let pages = doc.get_dictionary(pages_id).unwrap();
        assert_eq!(pages.get(b"Type").unwrap().as_name().unwrap(), b"Pages");
        assert_eq!(pages.get(b"Count").unwrap().as_i64().unwrap(), 1);
        let kids = pages.get(b"Kids").unwrap().as_array().unwrap();
        assert_eq!(kids.len(), 1);
        let page_id = kids[0].as_reference().unwrap();
        let page = doc.get_dictionary(page_id).unwrap();
        assert_eq!(page.get(b"Type").unwrap().as_name().unwrap(), b"Page");
        assert_eq!(
            page.get(b"Parent").unwrap().as_reference().unwrap(),
            pages_id
        );
        let media_box = page.get(b"MediaBox").unwrap().as_array().unwrap();
        assert_eq!(media_box.len(), 4);
        assert_eq!(media_box[2].as_i64().unwrap(), 600);
        assert_eq!(media_box[3].as_i64().unwrap(), 800);
        let content_id = page.get(b"Contents").unwrap().as_reference().unwrap();
        let content = doc.get_object(content_id).unwrap().as_stream().unwrap();
        assert_eq!(content.content, b"q Q");
        let resources = page.get(b"Resources").unwrap().as_dict().unwrap();
        assert!(resources.is_empty());
    }

    #[test]
    fn multiple_pages_keep_per_page_content_and_resource_presence() {
        let doc = document_with_pages(
            "1.5",
            vec![
                PageSpec::new(100, 200),
                PageSpec::new(300, 400)
                    .content(b"0 0 1 rg".to_vec())
                    .empty_resources(),
            ],
        );

        let pages = doc.get_pages();
        assert_eq!(pages.len(), 2);
        let page1 = doc.get_dictionary(pages[&1]).unwrap();
        assert!(!page1.has(b"Contents"));
        assert!(!page1.has(b"Resources"));
        let page2 = doc.get_dictionary(pages[&2]).unwrap();
        assert!(page2.has(b"Contents"));
        assert!(page2.has(b"Resources"));
        let content_id = page2.get(b"Contents").unwrap().as_reference().unwrap();
        let content = doc.get_object(content_id).unwrap().as_stream().unwrap();
        assert_eq!(content.content, b"0 0 1 rg");
    }

    #[test]
    fn single_page_document_bytes_roundtrips_through_save_and_load() {
        let bytes = single_page_document_bytes(
            "1.5",
            PageSpec::new(200, 300).empty_content().empty_resources(),
        );
        let reloaded = Document::load_mem(&bytes).unwrap();
        let pages = reloaded.get_pages();
        assert_eq!(pages.len(), 1);
        let page = reloaded.get_dictionary(pages[&1]).unwrap();
        let media_box = page.get(b"MediaBox").unwrap().as_array().unwrap();
        assert_eq!(media_box[2].as_i64().unwrap(), 200);
        assert_eq!(media_box[3].as_i64().unwrap(), 300);
        let content_id = page.get(b"Contents").unwrap().as_reference().unwrap();
        let content = reloaded
            .get_object(content_id)
            .unwrap()
            .as_stream()
            .unwrap();
        assert!(content.content.is_empty());
        assert!(page.has(b"Resources"));
    }
}
