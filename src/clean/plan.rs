//! Pure per-output-page cleanup decision plan shared by Layer 1, Layer 2,
//! dewarp resolution, splitting, and preview text-layer summaries.
//!
//! Page dictionary facts (`/Annots`, non-default `/UserUnit`) are read once
//! through [`read_page_facts`]; every policy decision is derived from those
//! facts and [`CleanOptions`] by the pure [`decide_page`] function.

use lopdf::{Document, Object, ObjectId};

use crate::pdf_obj::deref_object;
use crate::{PdfukeiError, Result};

use super::{CleanOptions, CleanSkipReason, DewarpMode, PageCleanOverride};

/// Facts read from a PDF page dictionary that influence cleanup decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PageFacts {
    pub has_non_empty_annots: bool,
    pub has_non_default_user_unit: bool,
}

/// Pure cleanup decision for one output page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageCleanDecision {
    /// Skip reason for Layer 1 and the shared base decision:
    /// `no_clean` override > `/Annots` > non-default `/UserUnit`.
    pub skip: Option<CleanSkipReason>,
    /// Skip reason for Layer 2: also treats `clean-mode-pages P:off` as a
    /// `UserOverride` skip (Layer 1 geometry may still run on that page).
    pub layer2_skip: Option<CleanSkipReason>,
    /// Effective dewarping mode for the page.
    pub dewarp_mode: DewarpMode,
    /// Whether Layer 1 geometry composition applies to this page.
    pub layer1_applied: bool,
    /// Whether Layer 2 has rasterization work for this page when enabled.
    pub layer2_applied: bool,
    /// Whether Layer 2 is guaranteed to physically replace this page, so Step 2
    /// `--redact-hidden` may omit the page from its redaction targets.
    pub layer2_replaces_page: bool,
}

/// Resolve the per-output-page cleanup decision from pure inputs.
pub(crate) fn decide_page(
    clean: &CleanOptions,
    out_num: usize,
    facts: PageFacts,
) -> PageCleanDecision {
    let ov = clean.page_overrides.get(&out_num);

    let override_skip = ov.is_some_and(|o| o.no_clean);
    let skip = if override_skip {
        Some(CleanSkipReason::UserOverride)
    } else if facts.has_non_empty_annots {
        Some(CleanSkipReason::Annotations)
    } else if facts.has_non_default_user_unit {
        Some(CleanSkipReason::UserUnit)
    } else {
        None
    };

    let layer2_override_skip = ov.is_some_and(PageCleanOverride::skips_layer2);
    let layer2_skip = if layer2_override_skip {
        Some(CleanSkipReason::UserOverride)
    } else if facts.has_non_empty_annots {
        Some(CleanSkipReason::Annotations)
    } else if facts.has_non_default_user_unit {
        Some(CleanSkipReason::UserUnit)
    } else {
        None
    };

    let dewarp_mode = clean.effective_dewarp_mode(out_num);
    let layer1_applied = clean.is_layer1_enabled() && skip.is_none();
    let layer2_applied = layer2_skip.is_none() && clean.page_needs_layer2(out_num);
    let layer2_replaces_page = layer2_skip.is_none() && clean.page_guaranteed_layer2(out_num);

    PageCleanDecision {
        skip,
        layer2_skip,
        dewarp_mode,
        layer1_applied,
        layer2_applied,
        layer2_replaces_page,
    }
}

/// Resolve the per-output-page decision for a PDF page, reading page facts
/// only when they can affect a decision used by the enabled layers.
pub(crate) fn decide_page_for_doc(
    doc: &Document,
    page_id: ObjectId,
    clean: &CleanOptions,
    out_num: usize,
) -> Result<PageCleanDecision> {
    let ov = clean.page_overrides.get(&out_num);
    let layer1 = clean.is_layer1_enabled();
    let layer2 = clean.is_layer2_enabled();
    let override_skips_all = ov.is_some_and(|o| o.no_clean);
    let layer2_override_skip = ov.is_some_and(PageCleanOverride::skips_layer2);
    let override_skips_layer2_only = !override_skips_all && layer2_override_skip && !layer1;
    let facts_needed = !override_skips_all && (layer1 || layer2) && !override_skips_layer2_only;
    let facts = if facts_needed {
        read_page_facts(doc, page_id)?
    } else {
        PageFacts::default()
    };
    Ok(decide_page(clean, out_num, facts))
}

/// Read page facts with the same short-circuit order as the skip priority
/// (`/Annots` before `/UserUnit`) so deeper checks are not performed when a
/// page is already skipped for an earlier reason.
pub(crate) fn read_page_facts(doc: &Document, page_id: ObjectId) -> Result<PageFacts> {
    let has_non_empty_annots = page_has_non_empty_annots(doc, page_id)?;
    let has_non_default_user_unit = if has_non_empty_annots {
        false
    } else {
        page_has_non_default_user_unit(doc, page_id)?
    };
    Ok(PageFacts {
        has_non_empty_annots,
        has_non_default_user_unit,
    })
}

/// True when the page carries a `/UserUnit` that changes physical sizing
/// (any non-default value or malformed value). A value of exactly 1 is treated
/// as equivalent to the PDF default.
pub(crate) fn page_has_non_default_user_unit(doc: &Document, page_id: ObjectId) -> Result<bool> {
    let dict = doc.get_dictionary(page_id).map_err(|_| {
        PdfukeiError::PdfStructure(format!("Missing dictionary for page {page_id:?}"))
    })?;
    let Ok(value) = dict.get(b"UserUnit") else {
        return Ok(false);
    };
    let resolved = deref_object(doc, value)?;
    let unit = match resolved {
        Object::Integer(i) => *i as f64,
        Object::Real(r) => *r,
        _ => return Ok(true),
    };
    Ok(!(unit.is_finite() && (unit - 1.0).abs() < 1e-9))
}

/// True when the page has a non-empty `/Annots` array (direct or indirect).
pub(crate) fn page_has_non_empty_annots(doc: &Document, page_id: ObjectId) -> Result<bool> {
    let dict = doc.get_dictionary(page_id).map_err(|_| {
        PdfukeiError::PdfStructure(format!("Missing dictionary for page {page_id:?}"))
    })?;
    let Ok(annots) = dict.get(b"Annots") else {
        return Ok(false);
    };
    match deref_object(doc, annots)? {
        Object::Array(items) => Ok(!items.is_empty()),
        Object::Null => Ok(false),
        _ => Ok(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clean::{DewarpMesh, PageCleanModeOverride, PageCleanOverride, PageDewarpOverride};
    use lopdf::dictionary;

    fn opts_with_layer1_and_layer2() -> CleanOptions {
        CleanOptions {
            deskew: true,
            whiten: true,
            ..Default::default()
        }
    }

    #[test]
    fn clean_page_has_no_skips_when_layer2_replaces_it() {
        let clean = opts_with_layer1_and_layer2();
        let decision = decide_page(&clean, 1, PageFacts::default());
        assert_eq!(decision.skip, None);
        assert_eq!(decision.layer2_skip, None);
        assert_eq!(decision.dewarp_mode, DewarpMode::Off);
        assert!(decision.layer1_applied);
        assert!(decision.layer2_applied);
        assert!(decision.layer2_replaces_page);
    }

    #[test]
    fn skip_priority_is_override_annots_then_user_unit() {
        let clean = opts_with_layer1_and_layer2();
        let all_facts = PageFacts {
            has_non_empty_annots: true,
            has_non_default_user_unit: true,
        };
        let annots = decide_page(&clean, 1, all_facts);
        assert_eq!(annots.skip, Some(CleanSkipReason::Annotations));
        assert_eq!(annots.layer2_skip, Some(CleanSkipReason::Annotations));
        assert!(!annots.layer1_applied);
        assert!(!annots.layer2_applied);
        assert!(!annots.layer2_replaces_page);

        let user_unit = decide_page(
            &clean,
            1,
            PageFacts {
                has_non_empty_annots: false,
                has_non_default_user_unit: true,
            },
        );
        assert_eq!(user_unit.skip, Some(CleanSkipReason::UserUnit));
        assert_eq!(user_unit.layer2_skip, Some(CleanSkipReason::UserUnit));
        assert!(!user_unit.layer1_applied);
        assert!(!user_unit.layer2_applied);
        assert!(!user_unit.layer2_replaces_page);

        let mut no_clean = clean.clone();
        no_clean.page_overrides.insert(
            1,
            PageCleanOverride {
                no_clean: true,
                ..Default::default()
            },
        );
        let override_decision = decide_page(&no_clean, 1, all_facts);
        assert_eq!(override_decision.skip, Some(CleanSkipReason::UserOverride));
        assert_eq!(
            override_decision.layer2_skip,
            Some(CleanSkipReason::UserOverride)
        );
        assert!(!override_decision.layer1_applied);
        assert!(!override_decision.layer2_applied);
        assert!(!override_decision.layer2_replaces_page);
    }

    #[test]
    fn mode_off_skips_layer2_but_keeps_layer1_geometry() {
        let mut clean = opts_with_layer1_and_layer2();
        clean.page_overrides.insert(
            1,
            PageCleanOverride {
                mode: Some(PageCleanModeOverride::Off),
                ..Default::default()
            },
        );
        let decision = decide_page(&clean, 1, PageFacts::default());
        assert_eq!(decision.skip, None);
        assert_eq!(decision.layer2_skip, Some(CleanSkipReason::UserOverride));
        assert!(decision.layer1_applied);
        assert!(!decision.layer2_applied);
        assert!(!decision.layer2_replaces_page);
    }

    #[test]
    fn mode_off_page_still_reports_annotation_and_user_unit_for_layer1() {
        let mut clean = opts_with_layer1_and_layer2();
        clean.page_overrides.insert(
            1,
            PageCleanOverride {
                mode: Some(PageCleanModeOverride::Off),
                ..Default::default()
            },
        );
        let annots = decide_page(
            &clean,
            1,
            PageFacts {
                has_non_empty_annots: true,
                has_non_default_user_unit: false,
            },
        );
        assert_eq!(annots.skip, Some(CleanSkipReason::Annotations));
        assert_eq!(annots.layer2_skip, Some(CleanSkipReason::UserOverride));

        let user_unit = decide_page(
            &clean,
            1,
            PageFacts {
                has_non_empty_annots: false,
                has_non_default_user_unit: true,
            },
        );
        assert_eq!(user_unit.skip, Some(CleanSkipReason::UserUnit));
        assert_eq!(user_unit.layer2_skip, Some(CleanSkipReason::UserOverride));
    }

    #[test]
    fn auto_dewarp_needs_layer2_but_is_not_a_guaranteed_replacement() {
        let clean = CleanOptions {
            dewarp: true,
            ..Default::default()
        };
        let decision = decide_page(&clean, 1, PageFacts::default());
        assert_eq!(decision.dewarp_mode, DewarpMode::Auto);
        assert!(decision.layer2_applied);
        assert!(!decision.layer2_replaces_page);
    }

    #[test]
    fn manual_dewarp_is_a_guaranteed_layer2_replacement() {
        let mut clean = CleanOptions::default();
        clean.page_overrides.insert(
            1,
            PageCleanOverride {
                dewarp_mesh: Some(DewarpMesh::identity()),
                ..Default::default()
            },
        );
        let decision = decide_page(&clean, 1, PageFacts::default());
        assert_eq!(decision.dewarp_mode, DewarpMode::Manual);
        assert!(decision.layer2_applied);
        assert!(decision.layer2_replaces_page);
    }

    #[test]
    fn dewarp_page_off_override_disables_dewarp_without_blocking_layer1() {
        let mut clean = CleanOptions {
            deskew: true,
            dewarp: true,
            whiten: true,
            ..Default::default()
        };
        clean.page_overrides.insert(
            1,
            PageCleanOverride {
                dewarp_mode: Some(PageDewarpOverride::Off),
                ..Default::default()
            },
        );
        let decision = decide_page(&clean, 1, PageFacts::default());
        assert_eq!(decision.dewarp_mode, DewarpMode::Off);
        assert_eq!(decision.layer2_skip, None);
        assert!(decision.layer1_applied);
        assert!(decision.layer2_applied);
        assert!(decision.layer2_replaces_page);
    }

    #[test]
    fn default_options_apply_no_layer() {
        let clean = CleanOptions::default();
        let decision = decide_page(&clean, 1, PageFacts::default());
        assert!(!decision.layer1_applied);
        assert!(!decision.layer2_applied);
        assert!(!decision.layer2_replaces_page);
    }

    #[test]
    fn decision_is_deterministic_and_does_not_mutate_inputs() {
        let clean = opts_with_layer1_and_layer2();
        let before = clean.clone();
        let facts = PageFacts {
            has_non_empty_annots: false,
            has_non_default_user_unit: false,
        };
        let first = decide_page(&clean, 1, facts);
        let second = decide_page(&clean, 1, facts);
        assert_eq!(first, second);
        assert_eq!(clean, before);
    }

    #[test]
    fn page_has_non_empty_annots_detects_direct_and_indirect_arrays() {
        let mut doc = Document::with_version("1.5");
        let empty_id = doc.add_object(Object::Array(vec![]));
        let annot_id = doc.add_object(dictionary! { "Subtype" => "Highlight" });
        let nonempty_id = doc.add_object(Object::Array(vec![Object::Reference(annot_id)]));

        let p_none = doc.add_object(dictionary! { "Type" => "Page" });
        let p_empty_dir =
            doc.add_object(dictionary! { "Type" => "Page", "Annots" => Vec::<Object>::new() });
        let p_empty_ref = doc.add_object(dictionary! { "Type" => "Page", "Annots" => empty_id });
        let p_nonempty_ref =
            doc.add_object(dictionary! { "Type" => "Page", "Annots" => nonempty_id });

        assert!(!page_has_non_empty_annots(&doc, p_none).unwrap());
        assert!(!page_has_non_empty_annots(&doc, p_empty_dir).unwrap());
        assert!(!page_has_non_empty_annots(&doc, p_empty_ref).unwrap());
        assert!(page_has_non_empty_annots(&doc, p_nonempty_ref).unwrap());
    }

    #[test]
    fn page_has_non_default_user_unit_distinguishes_default_and_non_default() {
        let mut doc = Document::with_version("1.5");
        let p_none = doc.add_object(dictionary! { "Type" => "Page" });
        let p_default = doc.add_object(dictionary! { "Type" => "Page", "UserUnit" => 1.0 });
        let p_non_default = doc.add_object(dictionary! { "Type" => "Page", "UserUnit" => 2.0 });

        assert!(!page_has_non_default_user_unit(&doc, p_none).unwrap());
        assert!(!page_has_non_default_user_unit(&doc, p_default).unwrap());
        assert!(page_has_non_default_user_unit(&doc, p_non_default).unwrap());
    }

    #[test]
    fn read_page_facts_short_circuits_user_unit_when_annots_present() {
        let mut doc = Document::with_version("1.5");
        let annot_id = doc.add_object(dictionary! { "Subtype" => "Highlight" });
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Annots" => vec![Object::Reference(annot_id)],
            "UserUnit" => 2.0
        });
        let facts = read_page_facts(&doc, page_id).unwrap();
        assert!(facts.has_non_empty_annots);
        assert!(!facts.has_non_default_user_unit);
    }

    #[test]
    fn layer2_override_precedence_matches_effective_dewarp_mode_matrix() {
        let modes = [
            None,
            Some(PageCleanModeOverride::Auto),
            Some(PageCleanModeOverride::Gray),
            Some(PageCleanModeOverride::Mono),
            Some(PageCleanModeOverride::Off),
        ];
        let dewarp_modes = [
            None,
            Some(PageDewarpOverride::Auto),
            Some(PageDewarpOverride::Off),
        ];
        for no_clean in [false, true] {
            for mode in modes {
                for dewarp in [false, true] {
                    for dewarp_mode in dewarp_modes {
                        for has_mesh in [false, true] {
                            let mut clean = CleanOptions {
                                deskew: true,
                                whiten: true,
                                dewarp,
                                ..Default::default()
                            };
                            clean.page_overrides.insert(
                                1,
                                PageCleanOverride {
                                    no_clean,
                                    mode,
                                    dewarp_mesh: has_mesh.then(DewarpMesh::identity),
                                    dewarp_mode,
                                    ..Default::default()
                                },
                            );
                            let decision = decide_page(&clean, 1, PageFacts::default());
                            let skipped =
                                no_clean || matches!(mode, Some(PageCleanModeOverride::Off));
                            assert_eq!(
                                decision.dewarp_mode,
                                clean.effective_dewarp_mode(1),
                                "dewarp mode mismatch for {clean:?}"
                            );
                            if skipped {
                                assert_eq!(decision.dewarp_mode, DewarpMode::Off);
                            }
                            assert_eq!(
                                decision.layer2_skip,
                                skipped.then_some(CleanSkipReason::UserOverride)
                            );
                            assert_eq!(decision.layer2_applied, !skipped);
                            assert_eq!(
                                decision.layer2_replaces_page,
                                !skipped && clean.page_guaranteed_layer2(1)
                            );
                        }
                    }
                }
            }
        }
    }
}
