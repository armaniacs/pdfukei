//! GitHub Pages guard: JA/EN parity, internal links, and CLI option parity.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use clap::CommandFactory;
use pdfukei::cli::Cli;

const PAGES: [&str; 5] = [
    "index.html",
    "guide.html",
    "cli.html",
    "updates.html",
    "ocr-performance.html",
];

fn docs() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// Values of every ` name="..."` attribute.
fn attrs(html: &str, name: &str) -> Vec<String> {
    let needle = format!(" {name}=\"");
    html.split(&needle)
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_string)
        .collect()
}

/// Command block contents without comment lines, which are translated.
fn commands(html: &str) -> Vec<String> {
    html.split("<pre class=\"cmd-block\"><code>")
        .skip(1)
        .filter_map(|rest| rest.split("</code></pre>").next())
        .map(|block| {
            block
                .lines()
                .filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect()
}

#[test]
fn japanese_and_english_pages_match() {
    for page in PAGES {
        let ja = read(&docs().join(page));
        let en = read(&docs().join("en").join(page));
        assert!(ja.contains("<html lang=\"ja\">"), "{page}: lang=ja");
        assert!(en.contains("<html lang=\"en\">"), "en/{page}: lang=en");
        for html in [&ja, &en] {
            assert!(
                attrs(html, "data-en").is_empty(),
                "{page}: untranslated markup"
            );
        }
        assert_eq!(attrs(&ja, "id"), attrs(&en, "id"), "{page}: ids differ");
        assert_eq!(commands(&ja), commands(&en), "{page}: commands differ");
    }
}

#[test]
fn internal_links_and_assets_resolve() {
    let mut broken = Vec::new();
    for dir in [docs(), docs().join("en")] {
        for page in PAGES {
            let path = dir.join(page);
            let html = read(&path);
            for link in attrs(&html, "href").into_iter().chain(attrs(&html, "src")) {
                if link.contains("://") || link.starts_with("mailto:") {
                    continue;
                }
                let (file, anchor) = link.split_once('#').unwrap_or((&link, ""));
                let mut target = if file.is_empty() {
                    path.clone()
                } else {
                    dir.join(file)
                };
                if target.is_dir() {
                    target = target.join("index.html");
                }
                let ok = target.is_file()
                    && (anchor.is_empty()
                        || attrs(&read(&target), "id").iter().any(|i| i == anchor));
                if !ok {
                    broken.push(format!("{}: {link}", path.display()));
                }
            }
        }
    }
    assert!(broken.is_empty(), "broken links: {broken:#?}");
}

#[test]
fn cli_page_option_table_matches_cli() {
    let expected: BTreeSet<String> = Cli::command()
        .get_arguments()
        .filter_map(|a| a.get_long().map(|l| format!("--{l}")))
        .collect();
    for page in [docs().join("cli.html"), docs().join("en/cli.html")] {
        let html = read(&page);
        let table = html
            .split("id=\"options\"")
            .nth(1)
            .and_then(|s| s.split("</table>").next())
            .unwrap_or_else(|| panic!("{}: missing options table", page.display()));
        let documented: BTreeSet<String> = table
            .split("--")
            .skip(1)
            .map(|s| {
                let name: String = s
                    .chars()
                    .take_while(|c| c.is_ascii_lowercase() || *c == '-')
                    .collect();
                format!("--{name}")
            })
            .filter(|f| f.len() > 2)
            .collect();
        assert_eq!(documented, expected, "{}", page.display());
    }
}

// ---------------------------------------------------------------------------
// #json-output key contract (PBI 34).
//
// The SSOT is the golden JSON in tests/e2e/e2e_cli.rs, not any doc comment:
// this guard extracts the `GOLDEN_*_JSON` raw-string constants from the e2e
// source with include_str!, so the key sets checked against the docs are
// exactly the bytes the golden tests pin. report.rs only points at the docs;
// it is never a second source of truth.
// ---------------------------------------------------------------------------

const E2E_GOLDEN_SRC: &str = include_str!("../e2e/e2e_cli.rs");

/// Keys the goldens cannot verify because no golden fixture produces them:
/// `panicked` / `panic_location` only appear in outputs containing a
/// contained panic, and `clean` (plus its summary keys) requires cleanup
/// options. The docs must keep documenting them, so the guard only checks
/// their presence, never their absence from a golden.
const CONDITIONAL_JSON_KEYS: [&str; 5] = [
    "panicked",
    "panic_location",
    "clean",
    "layer1_enabled",
    "layer2_enabled",
];

/// Parse a `GOLDEN_*_JSON` constant out of the e2e source and restore it as
/// JSON. Panics when the constant is missing or invalid: both mean the SSOT
/// itself drifted.
fn golden_json(name: &str) -> serde_json::Value {
    let marker = format!("const {name}: &str = r#\"");
    let raw = E2E_GOLDEN_SRC
        .split(&marker)
        .nth(1)
        .unwrap_or_else(|| panic!("e2e_cli.rs: missing golden constant {name}"))
        .split("\"#;")
        .next()
        .expect("terminated raw string");
    serde_json::from_str(raw).unwrap_or_else(|e| panic!("golden {name} is not valid JSON: {e}"))
}

/// `<code>` contents of an HTML fragment: the docs enumerate JSON keys in
/// code spans. `results[]` style suffixes normalize to the key name, and
/// `key: value` prose tokens normalize to the key so the golden's plain key
/// names compare against the docs' `ok: true` phrasing.
fn code_tokens(html: &str) -> BTreeSet<String> {
    html.split("<code>")
        .skip(1)
        .filter_map(|rest| rest.split("</code>").next())
        .map(|t| {
            t.trim()
                .trim_end_matches("[]")
                .split(": ")
                .next()
                .unwrap_or("")
                .to_string()
        })
        .filter(|t| !t.is_empty() && !t.starts_with("--"))
        .collect()
}

#[test]
fn json_output_docs_match_golden_keys() {
    let single_dry = golden_json("GOLDEN_SINGLE_DRY_RUN_JSON");
    let single_run = golden_json("GOLDEN_SINGLE_RUN_JSON");
    let batch_success = golden_json("GOLDEN_BATCH_SUCCESS_JSON");
    let batch_mixed = golden_json("GOLDEN_BATCH_MIXED_JSON");
    let batch_dry = golden_json("GOLDEN_BATCH_DRY_RUN_JSON");

    let page_keys: BTreeSet<String> = single_dry["pages"].as_array().unwrap()[0]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let single_keys: BTreeSet<String> = single_dry.as_object().unwrap().keys().cloned().collect();
    let text_layer_keys: BTreeSet<String> = single_dry["text_layer"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    // Union of the batch shapes the goldens pin: summary keys, real-run
    // entry keys, failure entry keys, and dry-run entry keys.
    let mut batch_keys = single_run
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<BTreeSet<_>>();
    for value in [
        batch_success.as_object().unwrap(),
        batch_mixed.as_object().unwrap(),
        batch_dry.as_object().unwrap(),
    ] {
        batch_keys.extend(value.keys().cloned());
        for entry in value["results"].as_array().unwrap() {
            batch_keys.extend(entry.as_object().unwrap().keys().cloned());
        }
    }
    // The docs promise the batch dry-run `inspection` has the single shape.
    let inspection_keys: BTreeSet<String> =
        batch_dry["results"].as_array().unwrap()[0]["inspection"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
    assert_eq!(inspection_keys, single_keys, "inspection vs single shape");

    for page in [docs().join("cli.html"), docs().join("en/cli.html")] {
        let html = read(&page);
        let section = html
            .split("id=\"json-output\"")
            .nth(1)
            .and_then(|s| s.split("</section>").next())
            .unwrap_or_else(|| panic!("{}: missing #json-output section", page.display()));

        // 1. The pages[] paragraph must enumerate exactly the golden keys:
        //    nothing missing (the historical drift this guard exists for),
        //    nothing invented.
        let para = section
            .split("<p>")
            .nth(1)
            .and_then(|p| p.split("</p>").next())
            .filter(|p| p.contains("pages[]"))
            .unwrap_or_else(|| panic!("{}: missing pages[] paragraph", page.display()));
        let mut documented = code_tokens(para);
        // The `pages[]` container mention itself normalizes to "pages"; it
        // is the array being described, not one of its keys.
        documented.remove("pages");
        documented.remove("null");
        assert_eq!(
            documented,
            page_keys,
            "{}: pages[] key list",
            page.display()
        );

        // 2. The single dry-run item must enumerate exactly the golden
        //    top-level keys (text_layer included).
        let item = section
            .split("<li>")
            .skip(1)
            .find(|li| li.contains("dropped_count"))
            .unwrap_or_else(|| panic!("{}: missing single dry-run item", page.display()));
        let mut documented = code_tokens(item);
        documented.remove("pages[]");
        assert_eq!(
            documented,
            single_keys,
            "{}: single dry-run key list",
            page.display()
        );

        // 3. Every key the batch goldens pin must be documented somewhere in
        //    the section, and the conditional keys must not be dropped.
        let section_tokens = code_tokens(section);
        for key in &batch_keys {
            assert!(
                section_tokens.contains(key),
                "{}: batch key {key} not documented",
                page.display()
            );
        }
        for key in CONDITIONAL_JSON_KEYS {
            assert!(
                section_tokens.contains(key),
                "{}: conditional key {key} not documented",
                page.display()
            );
        }

        // 4. text_layer sub-keys come straight from the golden object.
        for key in &text_layer_keys {
            assert!(
                section_tokens.contains(key),
                "{}: text_layer key {key} not documented",
                page.display()
            );
        }
    }
}
