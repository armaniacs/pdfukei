//! Metadata public-API ledger guard (PBI 2026-12-28-32).
//!
//! `src/metadata/mod.rs` keeps every submodule private (`mod info;` etc.) and
//! re-exports the public API by hand. That re-export list is the authoritative
//! public API ledger of `pdfukei::metadata`. Adding a `pub fn` /
//! `pub(crate) fn` to a submodule without a matching re-export makes the item
//! silently unreachable from outside `metadata` — and, while it is used only
//! inside `metadata`, the compiler emits no dead_code warning either.
//!
//! This guard parses the sources and fails as soon as the ledger and the
//! submodule reality diverge (in either direction) or when the ledger stops
//! being an explicit list (glob re-exports).

use std::path::PathBuf;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Effective visibility of a top-level item / ledger entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Visibility {
    /// `pub` — reachable as `pdfukei::metadata::<name>`.
    Pub,
    /// `pub(crate)` — crate-internal only; must stay `pub(crate) use` so the
    /// ledger does not widen visibility (house rule from PBI archive 19).
    PubCrate,
}

/// One top-level `pub fn` / `pub(crate) fn` found in a submodule file.
#[derive(Debug, PartialEq, Eq)]
struct PublicItem {
    visibility: Visibility,
    name: String,
}

/// One entry parsed from the `pub use` / `pub(crate) use` ledger in `mod.rs`.
#[derive(Debug, PartialEq, Eq)]
struct LedgerEntry {
    module: String,
    name: String,
    visibility: Visibility,
}

/// Collect the top-level `pub fn` / `pub(crate) fn` items of one submodule
/// source.
///
/// Only lines starting at column 0 count: rustfmt indents items nested in
/// `mod` blocks (e.g. the macOS-only `macos_xattr` helpers), so they are not
/// part of the module's re-export surface. Everything from the first
/// `#[cfg(test)]` onwards is ignored.
fn parse_public_items(source: &str) -> Vec<PublicItem> {
    let mut items = Vec::new();
    for line in source.lines() {
        if line.trim_start().starts_with("#[cfg(test)]") {
            break;
        }
        if !line.starts_with("pub") {
            continue;
        }
        let (visibility, rest) = if let Some(rest) = line.strip_prefix("pub(crate) ") {
            (Visibility::PubCrate, rest)
        } else if let Some(rest) = line.strip_prefix("pub ") {
            (Visibility::Pub, rest)
        } else {
            continue;
        };
        if let Some(name) = rest
            .strip_prefix("fn ")
            .and_then(|s| s.split(|c: char| !(c.is_alphanumeric() || c == '_')).next())
            && !name.is_empty()
        {
            items.push(PublicItem {
                visibility,
                name: name.to_string(),
            });
        }
    }
    items
}

/// Parse the re-export ledger from `mod.rs`.
///
/// Returns an error when a glob re-export (`pub use x::*;`) is found: a glob
/// is not a ledger because it cannot name (or fail on) missing items.
fn parse_ledger(mod_rs: &str) -> Result<Vec<LedgerEntry>, String> {
    let mut entries = Vec::new();
    let mut lines = mod_rs.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        let (visibility, rest) = if let Some(rest) = trimmed.strip_prefix("pub(crate) use ") {
            (Visibility::PubCrate, rest)
        } else if let Some(rest) = trimmed.strip_prefix("pub use ") {
            (Visibility::Pub, rest)
        } else {
            continue;
        };

        // Accumulate the whole statement (single-line and multi-line brace form).
        let mut statement = rest.to_string();
        while !statement.contains(';') {
            let Some(next) = lines.next() else {
                return Err(format!("unterminated `use` statement: {statement}"));
            };
            statement.push(' ');
            statement.push_str(next.trim());
        }
        let body = statement.trim().trim_end_matches(';').trim();

        if let Some(open) = body.find('{') {
            let Some(close_rel) = body[open..].find('}') else {
                return Err(format!("unbalanced braces in `use {body};`"));
            };
            let module = body[..open].trim().trim_end_matches("::");
            for entry in body[open + 1..open + close_rel].split(',') {
                let entry = entry.trim();
                if entry.is_empty() {
                    continue;
                }
                if entry == "*" {
                    return Err(format!(
                        "glob re-export `pub use {module}::*;` is not a public API ledger; \
                         list every item explicitly"
                    ));
                }
                let name = entry
                    .split_once(" as ")
                    .map(|(_, alias)| alias.trim())
                    .unwrap_or(entry);
                entries.push(LedgerEntry {
                    module: module.to_string(),
                    name: name.to_string(),
                    visibility,
                });
            }
        } else {
            let Some((module, name)) = body.rsplit_once("::") else {
                continue;
            };
            if name == "*" {
                return Err(format!(
                    "glob re-export `pub use {body};` is not a public API ledger; \
                     list every item explicitly"
                ));
            }
            entries.push(LedgerEntry {
                module: module.to_string(),
                name: name.to_string(),
                visibility,
            });
        }
    }
    Ok(entries)
}

/// The main invariant: every top-level public item of every `src/metadata`
/// submodule is listed in the `mod.rs` re-export ledger with the exact same
/// effective visibility — and every ledger entry points at a real item.
#[test]
fn metadata_submodule_public_items_are_fully_listed_in_reexport_ledger() {
    let root = manifest_dir();
    let mod_rs = std::fs::read_to_string(root.join("src/metadata/mod.rs"))
        .expect("read src/metadata/mod.rs");
    let ledger = parse_ledger(&mod_rs).expect("mod.rs re-export ledger must not use globs");

    let mut checked_modules = Vec::new();
    for line in mod_rs.lines() {
        let Some(name) = line
            .strip_prefix("mod ")
            .and_then(|rest| rest.strip_suffix(';'))
            .map(str::trim)
        else {
            continue;
        };
        let file = root.join("src/metadata").join(format!("{name}.rs"));
        let source =
            std::fs::read_to_string(&file).unwrap_or_else(|_| panic!("read {}", file.display()));
        let items = parse_public_items(&source);

        for item in &items {
            assert!(
                ledger.iter().any(|entry| {
                    entry.module == name
                        && entry.name == item.name
                        && entry.visibility == item.visibility
                }),
                "`{name}::{}` ({}] is missing from the src/metadata/mod.rs re-export ledger; \
                 the item is unreachable as `pdfukei::metadata::{}` and — used only inside \
                 `metadata` — triggers no dead_code warning either. Add a matching \
                 `pub use` / `pub(crate) use` line to mod.rs (the public API ledger).",
                item.name,
                match item.visibility {
                    Visibility::Pub => "pub",
                    Visibility::PubCrate => "pub(crate)",
                },
                item.name
            );
        }
        for entry in ledger.iter().filter(|entry| entry.module == name) {
            assert!(
                items
                    .iter()
                    .any(|item| { item.name == entry.name && item.visibility == entry.visibility }),
                "ledger entry `{}` ({} use) does not match any top-level [pub(crate)] fn in \
                 src/metadata/{name}.rs; the ledger must list real items with exact visibility",
                entry.name,
                match entry.visibility {
                    Visibility::Pub => "pub",
                    Visibility::PubCrate => "pub(crate)",
                }
            );
        }
        checked_modules.push(name.to_string());
    }
    assert!(
        !checked_modules.is_empty(),
        "no `mod <name>;` declarations found in src/metadata/mod.rs; \
         the guard must parse the submodule list from the source"
    );
}

/// Parser self-test: glob re-exports are rejected instead of silently passing.
#[test]
fn ledger_parser_rejects_glob_reexports() {
    let glob = "mod info;\npub use info::*;\n";
    assert!(parse_ledger(glob).is_err(), "glob must be rejected");
    let brace_glob = "mod info;\npub use info::{ a, * };\n";
    assert!(
        parse_ledger(brace_glob).is_err(),
        "brace glob must be rejected"
    );
    let explicit = "mod info;\npub use info::alpha;\npub(crate) use info::beta;\n";
    assert_eq!(
        parse_ledger(explicit).unwrap(),
        vec![
            LedgerEntry {
                module: "info".to_string(),
                name: "alpha".to_string(),
                visibility: Visibility::Pub,
            },
            LedgerEntry {
                module: "info".to_string(),
                name: "beta".to_string(),
                visibility: Visibility::PubCrate,
            },
        ]
    );
}

/// Parser self-test: multi-line brace re-exports parse with exact visibility,
/// and items nested in `mod` blocks / after `#[cfg(test)]` are not collected.
#[test]
fn parsers_match_house_source_layout() {
    let mod_rs = "mod xmp;\npub use xmp::{\n    alpha,\n    beta,\n};\n";
    assert_eq!(
        parse_ledger(mod_rs).unwrap(),
        vec![
            LedgerEntry {
                module: "xmp".to_string(),
                name: "alpha".to_string(),
                visibility: Visibility::Pub,
            },
            LedgerEntry {
                module: "xmp".to_string(),
                name: "beta".to_string(),
                visibility: Visibility::Pub,
            },
        ]
    );

    let source = "\
//! module doc mentioning `pub fn decoy` must not match.
pub fn top_level() {}
pub(crate) fn crate_level() {}
#[cfg(target_os = \"macos\")]
mod inner {
    pub fn nested() {}
}
#[cfg(test)]
mod tests {
    pub fn test_only() {}
}
";
    assert_eq!(
        parse_public_items(source),
        vec![
            PublicItem {
                visibility: Visibility::Pub,
                name: "top_level".to_string(),
            },
            PublicItem {
                visibility: Visibility::PubCrate,
                name: "crate_level".to_string(),
            },
        ]
    );
}
