//! Key-case conversion shared by CLI JSON contracts.
//!
//! GUI DTOs serialize with camelCase keys via serde. CLI JSON keeps the
//! documented snake_case contract by converting the same serialized struct,
//! so each contract has a single field definition.

fn camel_to_snake_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    for ch in key.chars() {
        if ch.is_ascii_uppercase() {
            out.push('_');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// Recursively rewrite object keys from camelCase to snake_case.
pub(crate) fn snake_case_keys(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => map
            .into_iter()
            .map(|(key, value)| (camel_to_snake_key(&key), snake_case_keys(value)))
            .collect(),
        serde_json::Value::Array(items) => items.into_iter().map(snake_case_keys).collect(),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camel_to_snake_converts_nested_keys_and_keeps_values() {
        let value = serde_json::json!({
            "pagesWithText": 1,
            "outputPageNumber": 2,
            "nestedList": [{ "hasTextLayer": true }],
            "already_snake": "keep",
        });
        let converted = snake_case_keys(value);
        assert_eq!(converted["pages_with_text"], 1);
        assert_eq!(converted["output_page_number"], 2);
        assert_eq!(converted["nested_list"][0]["has_text_layer"], true);
        assert_eq!(converted["already_snake"], "keep");
    }
}
