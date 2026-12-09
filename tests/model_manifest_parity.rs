//! Parity guard: the GUI bundle manifest must match the core constants.
//!
//! `scripts/ocr-models-small.json` is read by `scripts/stage-ocr-models.py`
//! (GUI packaging) while `src/ocr/model_store.rs` drives on-demand downloads.
//! Both must describe the same pinned files, or bundles and cache diverge.

use std::path::PathBuf;

use pdfukei::ocr::model_store::{DEFAULT_MODEL_DOWNLOAD_BASE_URL, OcrModelVariant};

fn manifest_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join("ocr-models-small.json")
}

#[test]
fn bundle_manifest_matches_core_small_assets() {
    let text = std::fs::read_to_string(manifest_path()).expect("read bundle manifest");
    let manifest: serde_json::Value = serde_json::from_str(&text).expect("bundle manifest is JSON");
    assert_eq!(
        manifest["base_url"].as_str(),
        Some(DEFAULT_MODEL_DOWNLOAD_BASE_URL),
        "base URL drift between manifest and model_store.rs"
    );
    assert_eq!(manifest["variant"].as_str(), Some("small"));
    let assets = manifest["assets"]
        .as_array()
        .expect("manifest assets array");
    let core = OcrModelVariant::Small.official_assets();
    assert_eq!(
        assets.len(),
        core.len(),
        "asset count drift between manifest and model_store.rs"
    );
    for (json, asset) in assets.iter().zip(core.iter()) {
        assert_eq!(
            json["repo_dir"].as_str(),
            Some(asset.repo_dir),
            "repo_dir drift"
        );
        assert_eq!(
            json["file_name"].as_str(),
            Some(asset.file_name),
            "file_name drift"
        );
        assert_eq!(
            json["sha256_hex"].as_str(),
            Some(asset.sha256_hex),
            "sha256 drift for {}/{}",
            asset.repo_dir,
            asset.file_name
        );
    }
}
