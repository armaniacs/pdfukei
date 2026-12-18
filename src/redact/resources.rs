//! Page resource resolution and fail-closed resource inspection.

use std::collections::HashSet;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use super::err;
use crate::Result;

pub(super) fn page_resources(
    doc: &Document,
    page_id: ObjectId,
    page_number: usize,
) -> Result<(Dictionary, Option<ObjectId>)> {
    let page = doc
        .get_dictionary(page_id)
        .map_err(|e| err(page_number, format!("cannot read page dictionary: {e}")))?;
    match page.get(b"Resources") {
        Ok(Object::Dictionary(dict)) => Ok((dict.clone(), None)),
        Ok(Object::Reference(id)) => {
            let dict = doc
                .get_dictionary(*id)
                .map_err(|e| err(page_number, format!("cannot read resources: {e}")))?
                .clone();
            Ok((dict, Some(*id)))
        }
        Ok(_) => Err(err(page_number, "invalid /Resources object")),
        Err(_) => Err(err(page_number, "page has no /Resources dictionary")),
    }
}

pub(super) fn resource_xobjects(
    doc: &Document,
    resources: &Dictionary,
    page_number: usize,
) -> Result<Dictionary> {
    match resources.get(b"XObject") {
        Ok(Object::Dictionary(dict)) => Ok(dict.clone()),
        Ok(Object::Reference(id)) => {
            let dict = doc
                .get_dictionary(*id)
                .map_err(|e| err(page_number, format!("cannot read /XObject dictionary: {e}")))?;
            Ok(dict.clone())
        }
        Ok(_) => Err(err(page_number, "invalid /XObject dictionary")),
        Err(_) => Ok(Dictionary::new()),
    }
}

fn resolve_resource_dict(
    doc: &Document,
    resources: &Dictionary,
    key: &[u8],
    page_number: usize,
) -> Result<Option<Dictionary>> {
    match resources.get(key) {
        Err(_) => Ok(None),
        Ok(Object::Dictionary(dict)) => Ok(Some(dict.clone())),
        Ok(Object::Reference(id)) => {
            let obj = doc.get_object(*id).map_err(|e| {
                err(
                    page_number,
                    format!(
                        "cannot resolve /{} resources: {e}",
                        String::from_utf8_lossy(key)
                    ),
                )
            })?;
            obj.as_dict().map(|dict| Some(dict.clone())).map_err(|_| {
                err(
                    page_number,
                    format!(
                        "/{} resources is not a dictionary",
                        String::from_utf8_lossy(key)
                    ),
                )
            })
        }
        Ok(_) => Err(err(
            page_number,
            format!(
                "/{} resources is not a dictionary",
                String::from_utf8_lossy(key)
            ),
        )),
    }
}

pub(super) fn ensure_no_pattern_or_soft_mask_resources(
    doc: &Document,
    resources: &Dictionary,
    page_number: usize,
) -> Result<()> {
    if let Some(patterns) = resolve_resource_dict(doc, resources, b"Pattern", page_number)?
        && !patterns.is_empty()
    {
        return Err(err(
            page_number,
            "pattern resources are not supported yet for hidden-side redaction",
        ));
    }
    if let Some(states) = resolve_resource_dict(doc, resources, b"ExtGState", page_number)? {
        for (name, value) in states.iter() {
            let resolved = match value {
                Object::Reference(id) => doc.get_object(*id).map_err(|e| {
                    err(
                        page_number,
                        format!(
                            "cannot resolve ExtGState /{}: {e}",
                            String::from_utf8_lossy(name)
                        ),
                    )
                })?,
                other => other,
            };
            if let Ok(dict) = resolved.as_dict()
                && let Ok(smask) = dict.get(b"SMask")
            {
                let disabled = matches!(smask, Object::Name(n) if n.as_slice() == b"None");
                if !disabled {
                    return Err(err(
                        page_number,
                        format!(
                            "ExtGState /{} uses a soft mask; not supported yet for hidden-side redaction",
                            String::from_utf8_lossy(name)
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

pub(super) fn ensure_xobjects_accounted_for(
    doc: &Document,
    xobjects: &Dictionary,
    drawn_names: &HashSet<Vec<u8>>,
    drawn_ids: &HashSet<ObjectId>,
    page_number: usize,
) -> Result<()> {
    for (name, value) in xobjects.iter() {
        if drawn_names.contains(name.as_slice()) {
            continue;
        }
        let same_drawn_image = drawn_ids.iter().any(|id| {
            if matches!(value, Object::Reference(actual) if actual == id) {
                return true;
            }
            let resolved = match value {
                Object::Reference(actual) => doc.get_object(*actual).ok(),
                other => Some(other),
            };
            matches!(resolved, Some(Object::Reference(actual)) if actual == id)
        });
        if same_drawn_image {
            continue;
        }
        return Err(err(
            page_number,
            format!(
                "additional XObject resource /{} is not supported yet for hidden-side redaction",
                String::from_utf8_lossy(name)
            ),
        ));
    }
    Ok(())
}

pub(super) fn lookup_xobject(
    doc: &Document,
    xobjects: &Dictionary,
    name: &[u8],
    page_number: usize,
) -> Result<(Option<ObjectId>, Stream)> {
    let obj = xobjects.get(name).map_err(|_| {
        err(
            page_number,
            format!("resource /{} not found", String::from_utf8_lossy(name)),
        )
    })?;
    match obj {
        Object::Reference(id) => {
            let stream = doc
                .get_object(*id)
                .map_err(|e| err(page_number, format!("XObject missing: {e}")))?
                .as_stream()
                .map_err(|e| err(page_number, format!("XObject is not a stream: {e}")))?
                .clone();
            Ok((Some(*id), stream))
        }
        Object::Stream(stream) => Ok((None, stream.clone())),
        _ => Err(err(
            page_number,
            format!(
                "resource /{} is not a stream",
                String::from_utf8_lossy(name)
            ),
        )),
    }
}
