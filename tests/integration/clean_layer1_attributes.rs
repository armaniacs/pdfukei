//! PBI-21: Layer 1 Form XObject wrapping preserves /Group and skips non-default /UserUnit.

use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::clean::{CleanOptions, CleanSkipReason};
use pdfukei::splitter::{SplitOptions, split_pdf_bytes};

fn page_pdf(extra_page_entry: Option<(&str, Object)>) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content = b"q 0.5 g 20 20 100 100 re f Q\n".to_vec();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content));
    let mut page_dict = dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 300.into(), 400.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {},
    };
    if let Some((key, value)) = extra_page_entry {
        page_dict.set(key, value);
    }
    let page_id = doc.add_object(page_dict);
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
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn clean_opts() -> SplitOptions {
    SplitOptions {
        clean: CleanOptions {
            unify_margins: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn group_is_moved_to_form_xobject_without_double_application() {
    let group = Object::Dictionary(dictionary! {
        "Type" => "Group",
        "S" => "Transparency",
        "CS" => "DeviceRGB",
        "I" => true,
    });
    let input = page_pdf(Some(("Group", group)));
    let (doc, report) = split_pdf_bytes(input, &clean_opts()).unwrap();
    assert_eq!(report.output_pages, 1);
    let page_id = *doc.get_pages().values().next().unwrap();
    let page = doc.get_dictionary(page_id).unwrap();
    assert!(
        !page.has(b"Group"),
        "Group must not be applied twice on the page"
    );
    let resources = page.get(b"Resources").unwrap().as_dict().unwrap();
    let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();
    let form_id = xobjects.get(b"P0").unwrap().as_reference().unwrap();
    let form = doc.get_object(form_id).unwrap().as_stream().unwrap();
    let form_group = form.dict.get(b"Group").unwrap().as_dict().unwrap();
    assert_eq!(
        form_group.get(b"S").unwrap().as_name().unwrap(),
        b"Transparency"
    );
    assert_eq!(
        form_group.get(b"Type").unwrap().as_name().unwrap(),
        b"Group"
    );
}

#[test]
fn non_default_user_unit_page_is_explicitly_skipped_and_keeps_original_size() {
    let input = page_pdf(Some(("UserUnit", Object::Real(2.0))));
    let (doc, report) = split_pdf_bytes(input, &clean_opts()).unwrap();
    let clean = report.clean.expect("clean report");
    assert_eq!(
        clean.summary.pages[0].skipped_reason,
        Some(CleanSkipReason::UserUnit)
    );
    assert!(
        clean.warnings.iter().any(|w| w.contains("/UserUnit")),
        "warning must mention /UserUnit: {:?}",
        clean.warnings
    );
    assert!(
        (report.output_layout[0].crop_box.width() - 300.0).abs() < 0.05
            && (report.output_layout[0].crop_box.height() - 400.0).abs() < 0.05,
        "UserUnit page must not be silently resized: {:?}",
        report.output_layout[0].crop_box
    );
    let page_id = *doc.get_pages().values().next().unwrap();
    let page = doc.get_dictionary(page_id).unwrap();
    assert!(
        page.get(b"Resources")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"XObject")
            .is_err(),
        "skipped page must keep original content, not a Form wrapper"
    );
}
