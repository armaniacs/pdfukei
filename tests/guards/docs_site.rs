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
