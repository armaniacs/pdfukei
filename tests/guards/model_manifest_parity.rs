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

fn restoration_manifest() -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join("restoration-models-doc-restoration.json");
    let text = std::fs::read_to_string(path).expect("read restoration bundle manifest");
    serde_json::from_str(&text).expect("restoration bundle manifest is JSON")
}

#[test]
fn restoration_bundle_manifest_matches_core_and_official_crate_manifest() {
    use pdfukei::clean::super_res_model_store::{
        DEFAULT_SUPER_RES_DOWNLOAD_BASE_URL, SUPER_RES_ASSETS, SUPER_RES_MODEL_ID,
        SUPER_RES_RELEASE_TAG, SUPER_RES_ROOT_SUBDIR, SUPER_RES_SUBDIR,
    };

    let json = restoration_manifest();
    assert_eq!(
        json["base_url"].as_str(),
        Some(DEFAULT_SUPER_RES_DOWNLOAD_BASE_URL),
        "base_url drift between bundle manifest and super_res_model_store.rs"
    );
    assert_eq!(
        json["revision"].as_str(),
        Some(SUPER_RES_RELEASE_TAG),
        "revision drift"
    );
    assert_eq!(
        json["root_subdir"].as_str(),
        Some(SUPER_RES_ROOT_SUBDIR),
        "root_subdir must match core bundled search path"
    );
    assert_eq!(
        json["target_subdir"].as_str(),
        Some(SUPER_RES_SUBDIR),
        "target_subdir must match core bundled search path"
    );

    let assets = json["assets"].as_array().expect("assets array");
    assert_eq!(assets.len(), SUPER_RES_ASSETS.len());
    assert_eq!(
        assets[0]["file_name"].as_str(),
        Some(SUPER_RES_ASSETS[0].file_name)
    );
    assert_eq!(
        assets[0]["sha256_hex"].as_str(),
        Some(SUPER_RES_ASSETS[0].sha256_hex)
    );

    let official = doc_restoration::ModelManifest::official().expect("official manifest");
    let entry = official
        .get(SUPER_RES_MODEL_ID)
        .expect("official 2x t128 model entry");
    assert_eq!(official.release_tag, SUPER_RES_RELEASE_TAG);
    assert_eq!(
        assets[0]["file_name"].as_str(),
        Some(entry.filename.as_str())
    );
    assert_eq!(
        assets[0]["sha256_hex"].as_str(),
        Some(entry.sha256.as_str())
    );
    assert_eq!(
        format!(
            "{}/{}",
            json["base_url"].as_str().unwrap(),
            assets[0]["file_name"].as_str().unwrap()
        ),
        entry.url
    );
}
