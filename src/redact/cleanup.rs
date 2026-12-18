//! Reachability analysis used to remove old objects replaced by redaction.

use std::collections::HashSet;

use lopdf::{Document, Object, ObjectId};

/// Maximum nesting depth when following references for cleanup.
const MAX_OBJECT_NESTING_DEPTH: usize = 256;

fn collect_refs(obj: &Object, doc: &Document, seen: &mut HashSet<ObjectId>, depth: usize) {
    if depth > MAX_OBJECT_NESTING_DEPTH {
        return;
    }
    match obj {
        Object::Reference(id) => {
            if seen.insert(*id)
                && let Some(child) = doc.objects.get(id)
            {
                collect_refs(child, doc, seen, depth + 1);
            }
        }
        Object::Array(items) => {
            for item in items {
                collect_refs(item, doc, seen, depth + 1);
            }
        }
        Object::Dictionary(dict) => {
            for (_, value) in dict.iter() {
                collect_refs(value, doc, seen, depth + 1);
            }
        }
        Object::Stream(stream) => {
            for (_, value) in stream.dict.iter() {
                collect_refs(value, doc, seen, depth + 1);
            }
        }
        _ => {}
    }
}

pub(crate) fn reachable_objects(doc: &Document) -> HashSet<ObjectId> {
    let mut seen = HashSet::new();
    for (_, value) in doc.trailer.iter() {
        collect_refs(value, doc, &mut seen, 0);
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_refs_stops_at_depth_limit_without_panicking() {
        let doc = Document::new();
        let mut nested = Object::Integer(1);
        for _ in 0..(MAX_OBJECT_NESTING_DEPTH + 50) {
            nested = Object::Array(vec![nested]);
        }
        let mut seen = HashSet::new();
        collect_refs(&nested, &doc, &mut seen, 0);
        assert!(seen.is_empty());
    }
}
