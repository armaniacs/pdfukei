//! Parity guard: the GUI bundle manifest must match the core constants.
//!
//! `scripts/ocr-models-orono-tiny.json` is read by `scripts/stage-ocr-models.py`
//! (GUI packaging) while `src/ocr/orono_model_store.rs` drives on-demand downloads.
//! Both must describe the same pinned files, or bundles and cache diverge.

use std::path::PathBuf;

use pdfukei::ocr::orono_model_store::{
    DEFAULT_ORONO_DOWNLOAD_BASE_URL, ORONO_ASSETS, ORONO_HF_REVISION, ORONO_SUBDIR,
};

fn manifest() -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join("ocr-models-orono-tiny.json");
    let text = std::fs::read_to_string(path).expect("read bundle manifest");
    serde_json::from_str(&text).expect("bundle manifest is JSON")
}

#[test]
fn bundle_manifest_matches_core_orono_constants() {
    let manifest = manifest();
    assert_eq!(
        manifest["base_url"].as_str(),
        Some(DEFAULT_ORONO_DOWNLOAD_BASE_URL),
        "base URL drift between manifest and orono_model_store.rs"
    );
    assert_eq!(
        manifest["revision"].as_str(),
        Some(ORONO_HF_REVISION),
        "revision drift"
    );
    assert_eq!(
        manifest["target_subdir"].as_str(),
        Some(ORONO_SUBDIR),
        "staged directory must be the one the core resolver searches"
    );
}

#[test]
fn bundle_manifest_base_url_is_pinned_to_its_revision() {
    let manifest = manifest();
    let base = manifest["base_url"].as_str().unwrap();
    let revision = manifest["revision"].as_str().unwrap();
    assert!(
        base.ends_with(&format!("/{revision}")),
        "base_url must resolve a pinned commit, not a moving branch: {base}"
    );
}

#[test]
fn bundle_manifest_assets_match_core_assets() {
    let manifest = manifest();
    let assets = manifest["assets"]
        .as_array()
        .expect("manifest assets array");
    assert_eq!(
        assets.len(),
        ORONO_ASSETS.len(),
        "asset count drift between manifest and orono_model_store.rs"
    );
    for (json, asset) in assets.iter().zip(ORONO_ASSETS.iter()) {
        assert_eq!(
            json["file_name"].as_str(),
            Some(asset.file_name),
            "file_name drift"
        );
        assert_eq!(
            json["sha256_hex"].as_str(),
            Some(asset.sha256_hex),
            "sha256 drift for {}",
            asset.file_name
        );
    }
}
