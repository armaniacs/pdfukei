use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::download::checked_download_total;
use super::manifest::{has_windows_drive_prefix, resolve_manifest_relative_path};
use super::test_support::{
    assert_no_part_or_target, serve_bodies, serve_without_content_length, sha_hex,
};
use super::*;
use crate::PdfukeiError;
use crate::net::build_http_agent;

fn populate_official_layout(
    root: &Path,
    variant: OcrModelVariant,
    tag: &[u8],
) -> BTreeMap<String, String> {
    let mut hashes = BTreeMap::new();
    for asset in variant.official_assets() {
        let dir = root.join(asset.repo_dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut payload = Vec::from(tag);
        payload.extend_from_slice(asset.repo_dir.as_bytes());
        payload.extend_from_slice(asset.file_name.as_bytes());
        let path = dir.join(asset.file_name);
        std::fs::write(&path, &payload).unwrap();
        let hex = compute_file_sha256_hex(&path).unwrap();
        hashes.insert(format!("{}/{}", asset.repo_dir, asset.file_name), hex);
    }
    hashes
}

/// Assert that local availability is the exact truth value of offline resolution.
fn assert_pp_ocr_availability_matches_resolver(
    variant: OcrModelVariant,
    ctx: &ModelStoreContext,
) -> bool {
    let available = is_pp_ocr_model_available_locally(variant, ctx);
    let resolved = resolve_model_paths(variant, ctx);
    assert_eq!(
        available,
        resolved.is_ok(),
        "availability ({available}) must match resolver result ({:?})",
        resolved.err().map(|e| e.to_string())
    );
    available
}

#[test]
fn model_store_priority_explicit_over_bundled_over_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let explicit = tmp.path().join("explicit");
    let bundled = tmp.path().join("bundled");
    let cache = tmp.path().join("cache");

    populate_official_layout(&explicit, OcrModelVariant::Small, b"explicit");
    populate_official_layout(&bundled, OcrModelVariant::Small, b"bundled");
    let cache_hashes = populate_official_layout(&cache, OcrModelVariant::Small, b"cache");

    // 1. Explicit wins over bundled and cache
    let ctx1 = ModelStoreContext {
        explicit_dir: Some(explicit.clone()),
        env_dir: None,
        bundled_dirs: vec![bundled.clone()],
        cache_dir: Some(cache.clone()),
        download_base_url: "http://127.0.0.1:9".to_string(),
        allow_download: false,
        expected_hashes_override: Some(cache_hashes.clone()),
    };
    let r1 = resolve_model_paths(OcrModelVariant::Small, &ctx1).unwrap();
    assert_eq!(r1.source, OcrModelSource::ExplicitDir);
    assert!(r1.det_dir.starts_with(&explicit));

    // 2. Bundled wins over cache when explicit/env are unset
    let ctx2 = ModelStoreContext {
        explicit_dir: None,
        env_dir: None,
        bundled_dirs: vec![bundled.clone()],
        cache_dir: Some(cache.clone()),
        download_base_url: "http://127.0.0.1:9".to_string(),
        allow_download: false,
        expected_hashes_override: Some(cache_hashes.clone()),
    };
    let r2 = resolve_model_paths(OcrModelVariant::Small, &ctx2).unwrap();
    assert_eq!(r2.source, OcrModelSource::Bundled);
    assert!(r2.det_dir.starts_with(&bundled));

    // 3. Cache is used when bundled does not have the requested variant
    let ctx3 = ModelStoreContext {
        explicit_dir: None,
        env_dir: None,
        bundled_dirs: vec![tmp.path().join("no_bundled")],
        cache_dir: Some(cache.clone()),
        download_base_url: "http://127.0.0.1:9".to_string(),
        allow_download: false,
        expected_hashes_override: Some(cache_hashes),
    };
    let r3 = resolve_model_paths(OcrModelVariant::Small, &ctx3).unwrap();
    assert_eq!(r3.source, OcrModelSource::Cache);
    assert!(r3.det_dir.starts_with(&cache));
}

#[test]
fn pp_ocr_local_availability_keeps_explicit_and_env_strict_and_rejects_empty_files() {
    let tmp = tempfile::tempdir().unwrap();
    let explicit = tmp.path().join("explicit");
    let bundled = tmp.path().join("bundled");
    let cache = tmp.path().join("cache");
    populate_official_layout(&explicit, OcrModelVariant::Small, b"explicit");
    populate_official_layout(&bundled, OcrModelVariant::Small, b"bundled");
    let cache_hashes = populate_official_layout(&cache, OcrModelVariant::Small, b"cache");

    let mut ctx = ModelStoreContext {
        explicit_dir: Some(explicit),
        env_dir: None,
        bundled_dirs: vec![bundled.clone()],
        cache_dir: Some(cache.clone()),
        download_base_url: "http://127.0.0.1:9".to_string(),
        allow_download: false,
        expected_hashes_override: Some(cache_hashes),
    };
    assert!(is_pp_ocr_model_available_locally(
        OcrModelVariant::Small,
        &ctx
    ));

    let broken_explicit = tmp.path().join("broken_explicit");
    std::fs::create_dir_all(broken_explicit.join("det")).unwrap();
    ctx.explicit_dir = Some(broken_explicit);
    assert!(!is_pp_ocr_model_available_locally(
        OcrModelVariant::Small,
        &ctx
    ));
    assert!(resolve_model_paths(OcrModelVariant::Small, &ctx).is_err());

    let broken_env = tmp.path().join("broken_env");
    std::fs::create_dir_all(&broken_env).unwrap();
    ctx.explicit_dir = None;
    ctx.env_dir = Some(broken_env);
    assert!(!is_pp_ocr_model_available_locally(
        OcrModelVariant::Small,
        &ctx
    ));
    assert!(resolve_model_paths(OcrModelVariant::Small, &ctx).is_err());

    ctx.env_dir = None;
    let cache_dir = ctx.cache_dir.take();
    assert!(is_pp_ocr_model_available_locally(
        OcrModelVariant::Small,
        &ctx
    ));
    let empty_file = bundled
        .join("PP-OCRv6_small_det_onnx")
        .join("inference.onnx");
    let original = std::fs::read(&empty_file).unwrap();
    std::fs::write(&empty_file, b"").unwrap();
    assert!(!is_pp_ocr_model_available_locally(
        OcrModelVariant::Small,
        &ctx
    ));
    std::fs::write(&empty_file, original).unwrap();
    assert!(is_pp_ocr_model_available_locally(
        OcrModelVariant::Small,
        &ctx
    ));

    ctx.cache_dir = cache_dir;
    ctx.bundled_dirs = vec![tmp.path().join("no_bundled")];
    assert!(is_pp_ocr_model_available_locally(
        OcrModelVariant::Small,
        &ctx
    ));
    let cached_file = cache.join("PP-OCRv6_small_det_onnx").join("inference.onnx");
    let cached = std::fs::read(&cached_file).unwrap();
    std::fs::write(&cached_file, b"").unwrap();
    assert!(!is_pp_ocr_model_available_locally(
        OcrModelVariant::Small,
        &ctx
    ));
    std::fs::write(&cached_file, cached).unwrap();
    assert!(is_pp_ocr_model_available_locally(
        OcrModelVariant::Small,
        &ctx
    ));
}

#[test]
fn pp_ocr_v6_availability_matches_resolver_for_valid_explicit_env_bundled_and_cache() {
    for variant in [OcrModelVariant::Small, OcrModelVariant::Medium] {
        let tmp = tempfile::tempdir().unwrap();
        let explicit = tmp.path().join("explicit");
        let env = tmp.path().join("env");
        let bundled = tmp.path().join("bundled");
        let cache = tmp.path().join("cache");
        populate_official_layout(&explicit, variant, b"explicit");
        populate_official_layout(&env, variant, b"env");
        populate_official_layout(&bundled, variant, b"bundled");
        let cache_hashes = populate_official_layout(&cache, variant, b"cache");

        let mut ctx = ModelStoreContext {
            explicit_dir: Some(explicit.clone()),
            env_dir: Some(env.clone()),
            bundled_dirs: vec![bundled.clone()],
            cache_dir: Some(cache.clone()),
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: Some(cache_hashes),
        };

        let r = resolve_model_paths(variant, &ctx).unwrap();
        assert_eq!(r.source, OcrModelSource::ExplicitDir);
        assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

        ctx.explicit_dir = None;
        let r = resolve_model_paths(variant, &ctx).unwrap();
        assert_eq!(r.source, OcrModelSource::EnvDir);
        assert_eq!(r.det_dir, env.join(variant.official_det_dir_name()));
        assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

        ctx.env_dir = None;
        let r = resolve_model_paths(variant, &ctx).unwrap();
        assert_eq!(r.source, OcrModelSource::Bundled);
        assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

        ctx.bundled_dirs = vec![tmp.path().join("no_bundled")];
        let r = resolve_model_paths(variant, &ctx).unwrap();
        assert_eq!(r.source, OcrModelSource::Cache);
        assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));
    }
}

#[test]
fn pp_ocr_v6_availability_rejects_empty_file_bad_manifest_and_tampered_cache() {
    let variant = OcrModelVariant::Small;
    let tmp = tempfile::tempdir().unwrap();
    let explicit = tmp.path().join("explicit");
    populate_official_layout(&explicit, variant, b"payload");
    let bundled = tmp.path().join("bundled");
    populate_official_layout(&bundled, variant, b"bundled");
    let env = tmp.path().join("env");
    populate_official_layout(&env, variant, b"env");
    let cache = tmp.path().join("cache");
    let cache_hashes = populate_official_layout(&cache, variant, b"cache");

    let mut ctx = ModelStoreContext {
        explicit_dir: Some(explicit.clone()),
        env_dir: Some(env.clone()),
        bundled_dirs: vec![bundled.clone()],
        cache_dir: Some(cache.clone()),
        download_base_url: "http://127.0.0.1:9".to_string(),
        allow_download: false,
        expected_hashes_override: Some(cache_hashes),
    };
    assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

    // Empty explicit file: strict (no fallback to valid env/bundled/cache).
    let det_onnx = explicit
        .join(variant.official_det_dir_name())
        .join("inference.onnx");
    let original = std::fs::read(&det_onnx).unwrap();
    std::fs::write(&det_onnx, b"").unwrap();
    assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
    std::fs::write(&det_onnx, &original).unwrap();

    // Bad explicit manifest: digest mismatch and malformed line are both rejected.
    let manifest = explicit.join("SHA256SUMS");
    std::fs::write(
        &manifest,
        format!(
            "{}  {}/inference.onnx\n",
            "0".repeat(64),
            variant.official_det_dir_name()
        ),
    )
    .unwrap();
    assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
    let err = resolve_model_paths(variant, &ctx).unwrap_err();
    assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");
    std::fs::write(&manifest, "not-a-valid-manifest-line\n").unwrap();
    assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
    let err = resolve_model_paths(variant, &ctx).unwrap_err();
    assert!(err.to_string().contains("Malformed line"), "{err}");
    std::fs::remove_file(&manifest).unwrap();
    assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

    // Empty or bad-manifest bundled candidates are skipped when no valid cache exists.
    ctx.explicit_dir = None;
    ctx.env_dir = None;
    ctx.cache_dir = Some(tmp.path().join("empty_cache"));
    let bundled_onnx = bundled
        .join(variant.official_det_dir_name())
        .join("inference.onnx");
    let original_bundled = std::fs::read(&bundled_onnx).unwrap();
    std::fs::write(&bundled_onnx, b"").unwrap();
    assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
    std::fs::write(&bundled_onnx, &original_bundled).unwrap();
    let bundled_manifest = bundled.join("SHA256SUMS");
    std::fs::write(
        &bundled_manifest,
        format!(
            "{}  {}/inference.onnx\n",
            "0".repeat(64),
            variant.official_det_dir_name()
        ),
    )
    .unwrap();
    assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
    std::fs::remove_file(&bundled_manifest).unwrap();
    assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

    // Tampered non-empty cache file: offline resolver errors and availability is false.
    ctx.bundled_dirs = vec![tmp.path().join("no_bundled")];
    ctx.cache_dir = Some(cache.clone());
    assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));
    let cached_file = cache
        .join(variant.official_det_dir_name())
        .join("inference.onnx");
    let cached = std::fs::read(&cached_file).unwrap();
    std::fs::write(&cached_file, b"tampered-nonempty").unwrap();
    assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
    let err = resolve_model_paths(variant, &ctx).unwrap_err();
    assert!(err.to_string().contains("offline mode is active"), "{err}");
    std::fs::write(&cached_file, cached).unwrap();
    assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));
}

#[test]
fn pp_ocr_v6_invalid_explicit_or_env_never_falls_back_to_bundled_or_cache() {
    let variant = OcrModelVariant::Small;
    let tmp = tempfile::tempdir().unwrap();
    let bundled = tmp.path().join("bundled");
    populate_official_layout(&bundled, variant, b"bundled");
    let cache = tmp.path().join("cache");
    let cache_hashes = populate_official_layout(&cache, variant, b"cache");
    let valid_env = tmp.path().join("env");
    populate_official_layout(&valid_env, variant, b"env");

    let mut ctx = ModelStoreContext {
        explicit_dir: None,
        env_dir: Some(valid_env),
        bundled_dirs: vec![bundled],
        cache_dir: Some(cache),
        download_base_url: "http://127.0.0.1:9".to_string(),
        allow_download: false,
        expected_hashes_override: Some(cache_hashes),
    };
    assert!(assert_pp_ocr_availability_matches_resolver(variant, &ctx));

    // Invalid explicit (missing layout) is strict: no fallback to env, bundled or cache.
    let broken_explicit = tmp.path().join("broken_explicit");
    std::fs::create_dir_all(broken_explicit.join("det")).unwrap();
    ctx.explicit_dir = Some(broken_explicit);
    assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
    assert!(resolve_model_paths(variant, &ctx).is_err());

    // Invalid explicit with a bad manifest is also strict.
    let bad_manifest_explicit = tmp.path().join("bad_manifest_explicit");
    populate_official_layout(&bad_manifest_explicit, variant, b"explicit");
    std::fs::write(
        bad_manifest_explicit.join("SHA256SUMS"),
        "not-a-valid-manifest-line\n",
    )
    .unwrap();
    ctx.explicit_dir = Some(bad_manifest_explicit);
    assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));

    // Invalid env (bad manifest) is strict too: no fallback to bundled or cache.
    ctx.explicit_dir = None;
    let broken_env = tmp.path().join("broken_env");
    populate_official_layout(&broken_env, variant, b"env-broken");
    std::fs::write(
        broken_env.join("SHA256SUMS"),
        format!(
            "{}  {}/inference.onnx\n",
            "0".repeat(64),
            variant.official_det_dir_name()
        ),
    )
    .unwrap();
    ctx.env_dir = Some(broken_env);
    assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
    assert!(resolve_model_paths(variant, &ctx).is_err());

    // Missing env directory is strict as well.
    ctx.env_dir = Some(tmp.path().join("no_such_env"));
    assert!(!assert_pp_ocr_availability_matches_resolver(variant, &ctx));
}

#[test]
fn explicit_dir_failure_never_falls_back_to_bundled_or_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let broken_explicit = tmp.path().join("broken_explicit");
    std::fs::create_dir_all(broken_explicit.join("det")).unwrap();
    // Missing inference.onnx / rec dir!
    let bundled = tmp.path().join("bundled");
    populate_official_layout(&bundled, OcrModelVariant::Small, b"bundled");

    let ctx = ModelStoreContext {
        explicit_dir: Some(broken_explicit),
        env_dir: None,
        bundled_dirs: vec![bundled],
        cache_dir: Some(tmp.path().join("cache")),
        download_base_url: "http://127.0.0.1:9".to_string(),
        allow_download: false,
        expected_hashes_override: None,
    };
    let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
    assert!(matches!(err, PdfukeiError::OcrModel(_)));
    assert!(err.to_string().contains("--ocr-model-dir"));
}

#[test]
fn explicit_dir_sha256_manifest_mismatch_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let explicit = tmp.path().join("explicit_bad_sha");
    populate_official_layout(&explicit, OcrModelVariant::Small, b"payload");
    std::fs::write(
        explicit.join("SHA256SUMS"),
        "0000000000000000000000000000000000000000000000000000000000000000  PP-OCRv6_small_det_onnx/inference.onnx\n",
    )
    .unwrap();

    let ctx = ModelStoreContext {
        explicit_dir: Some(explicit),
        env_dir: None,
        bundled_dirs: Vec::new(),
        cache_dir: None,
        download_base_url: "http://127.0.0.1:9".to_string(),
        allow_download: false,
        expected_hashes_override: None,
    };
    let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
    assert!(err.to_string().contains("SHA-256 mismatch"));
}

#[test]
fn mismatch_error_does_not_leak_computed_file_hash() {
    let tmp = tempfile::tempdir().unwrap();
    let explicit = tmp.path().join("explicit_hash_leak");
    populate_official_layout(&explicit, OcrModelVariant::Small, b"secret-payload");
    let target = explicit.join("PP-OCRv6_small_det_onnx/inference.onnx");
    let actual_hex = compute_file_sha256_hex(&target).unwrap();
    std::fs::write(
        explicit.join("SHA256SUMS"),
        format!(
            "{}  PP-OCRv6_small_det_onnx/inference.onnx\n",
            "0".repeat(64)
        ),
    )
    .unwrap();

    let ctx = ModelStoreContext {
        explicit_dir: Some(explicit),
        env_dir: None,
        bundled_dirs: Vec::new(),
        cache_dir: None,
        download_base_url: "http://127.0.0.1:9".to_string(),
        allow_download: false,
        expected_hashes_override: None,
    };
    let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("SHA-256 mismatch"), "{msg}");
    assert!(
        !msg.to_ascii_lowercase().contains(&actual_hex),
        "actual hash leaked in error: {msg}"
    );
}

#[test]
fn manifest_rejects_parent_dir_and_never_hashes_outside_file() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside.txt");
    std::fs::write(&outside, b"outside-secret").unwrap();
    let outside_hex = compute_file_sha256_hex(&outside).unwrap();

    for manifest_name in ["SHA256SUMS", "SHA256SUMS.txt"] {
        let explicit = tmp.path().join(format!("explicit_{manifest_name}"));
        populate_official_layout(&explicit, OcrModelVariant::Small, b"payload");
        // Listing the real outside hash must not become a hash oracle, and a
        // missing outside path must not reach the hashing code path either.
        std::fs::write(
            explicit.join(manifest_name),
            format!("{outside_hex}  ../outside.txt\n"),
        )
        .unwrap();

        let ctx = ModelStoreContext {
            explicit_dir: Some(explicit.clone()),
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: None,
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: None,
        };
        let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Invalid path"), "{msg}");
        assert!(
            !msg.to_ascii_lowercase().contains(&outside_hex),
            "outside hash leaked: {msg}"
        );

        std::fs::write(
            explicit.join(manifest_name),
            format!("{}  ../does_not_exist.txt\n", "0".repeat(64)),
        )
        .unwrap();
        let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Invalid path"), "{msg}");
        assert!(!msg.contains("Failed to open"), "{msg}");
    }
}

#[test]
fn manifest_rejects_absolute_paths_and_windows_forms() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("absolute_outside.txt");
    std::fs::write(&outside, b"absolute-secret").unwrap();
    let outside_hex = compute_file_sha256_hex(&outside).unwrap();

    let absolute = outside.display().to_string();
    let traversal_forms = [
        absolute.clone(),
        "/etc/passwd".to_string(),
        r"C:\Windows\System32\drivers\etc\hosts".to_string(),
        "C:/Windows/System32/drivers/etc/hosts".to_string(),
        r"..\outside.txt".to_string(),
        "*../outside.txt".to_string(),
    ];
    for (idx, listed) in traversal_forms.iter().enumerate() {
        let explicit = tmp.path().join(format!("explicit_abs_{idx}"));
        populate_official_layout(&explicit, OcrModelVariant::Small, b"payload");
        std::fs::write(
            explicit.join("SHA256SUMS"),
            format!("{}  {listed}\n", "0".repeat(64)),
        )
        .unwrap();
        let ctx = ModelStoreContext {
            explicit_dir: Some(explicit),
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: None,
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: None,
        };
        let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Invalid path"), "{listed}: {msg}");
        assert!(
            !msg.to_ascii_lowercase().contains(&outside_hex),
            "{listed}: outside hash leaked: {msg}"
        );
    }
}

#[cfg(unix)]
#[test]
fn manifest_rejects_symlink_escaping_model_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("symlink_outside.txt");
    std::fs::write(&outside, b"symlink-secret").unwrap();
    let outside_hex = compute_file_sha256_hex(&outside).unwrap();

    let explicit = tmp.path().join("explicit_symlink");
    populate_official_layout(&explicit, OcrModelVariant::Small, b"payload");
    let link = explicit.join("escape.txt");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    std::fs::write(
        explicit.join("SHA256SUMS"),
        format!("{outside_hex}  escape.txt\n"),
    )
    .unwrap();

    let ctx = ModelStoreContext {
        explicit_dir: Some(explicit),
        env_dir: None,
        bundled_dirs: Vec::new(),
        cache_dir: None,
        download_base_url: "http://127.0.0.1:9".to_string(),
        allow_download: false,
        expected_hashes_override: None,
    };
    let err = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("Invalid path"), "{msg}");
    assert!(
        !msg.to_ascii_lowercase().contains(&outside_hex),
        "outside hash leaked: {msg}"
    );
}

#[test]
fn manifest_accepts_valid_relative_paths_for_both_manifest_names() {
    for manifest_name in ["SHA256SUMS", "SHA256SUMS.txt"] {
        let tmp = tempfile::tempdir().unwrap();
        let explicit = tmp.path().join("explicit_valid");
        let hashes = populate_official_layout(&explicit, OcrModelVariant::Small, b"payload");
        let mut manifest = String::new();
        for (rel, hex) in &hashes {
            manifest.push_str(&format!("{hex}  {rel}\n"));
        }
        std::fs::write(explicit.join(manifest_name), manifest).unwrap();

        let ctx = ModelStoreContext {
            explicit_dir: Some(explicit.clone()),
            env_dir: None,
            bundled_dirs: Vec::new(),
            cache_dir: None,
            download_base_url: "http://127.0.0.1:9".to_string(),
            allow_download: false,
            expected_hashes_override: None,
        };
        let resolved = resolve_model_paths(OcrModelVariant::Small, &ctx).unwrap();
        assert_eq!(resolved.source, OcrModelSource::ExplicitDir);
        assert!(resolved.det_dir.starts_with(&explicit));
    }
}

#[test]
fn manifest_helpers_validate_paths_and_checksums_standalone() {
    assert!(has_windows_drive_prefix("C:/models/a.onnx"));
    assert!(has_windows_drive_prefix("z:relative.onnx"));
    assert!(!has_windows_drive_prefix("a/b.onnx"));
    assert!(!has_windows_drive_prefix("1:/invalid"));
    assert!(!has_windows_drive_prefix(""));

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");
    let nested = root.join("sub");
    std::fs::create_dir_all(&nested).unwrap();
    let file = nested.join("weights.onnx");
    std::fs::write(&file, b"weights").unwrap();
    let hex = compute_file_sha256_hex(&file).unwrap();
    let manifest_path = root.join("SHA256SUMS");

    let resolved =
        resolve_manifest_relative_path(&root, &manifest_path, 1, "sub/weights.onnx").unwrap();
    assert_eq!(resolved, std::fs::canonicalize(&file).unwrap());
    for bad in [
        "",
        "./sub/weights.onnx",
        "../weights.onnx",
        "sub\\weights.onnx",
        "C:a",
    ] {
        assert!(
            resolve_manifest_relative_path(&root, &manifest_path, 1, bad).is_err(),
            "expected rejection for `{bad}`"
        );
    }

    std::fs::write(&manifest_path, format!("{hex}  sub/weights.onnx\n")).unwrap();
    verify_optional_sha256_manifest(&root).unwrap();

    std::fs::write(
        &manifest_path,
        format!("{}  sub/weights.onnx\n", "0".repeat(64)),
    )
    .unwrap();
    let err = verify_optional_sha256_manifest(&root).unwrap_err();
    assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");
}

#[test]
fn context_bundled_candidate_dirs_for_exe_handles_macos_bundle_and_rootless_path() {
    assert!(bundled_candidate_dirs_for_exe_in(Path::new(""), "ocr-models").is_empty());

    let exe = Path::new("/Applications/pdfukei.app/Contents/MacOS/pdfukei-gui");
    assert_eq!(
        bundled_candidate_dirs_for_exe(exe),
        vec![
            PathBuf::from("/Applications/pdfukei.app/Contents/MacOS/ocr-models"),
            PathBuf::from("/Applications/pdfukei.app/Contents/MacOS/resources/ocr-models"),
            PathBuf::from("/Applications/pdfukei.app/Contents/Resources/ocr-models"),
            PathBuf::from("/Applications/pdfukei.app/Contents/Resources/resources/ocr-models"),
        ]
    );
    assert_eq!(
        bundled_candidate_dirs_for_exe_in(exe, "restoration-models")[2],
        PathBuf::from("/Applications/pdfukei.app/Contents/Resources/restoration-models")
    );
}

#[test]
fn context_resolve_tiered_source_labeled_enforces_strict_tiers_and_skips_invalid_bundled() {
    let explicit = Path::new("/explicit");
    let env = Path::new("/env");
    let bundled = [
        PathBuf::from("/bad-bundled"),
        PathBuf::from("/good-bundled"),
    ];

    let err = resolve_tiered_source_labeled(
        Some(explicit),
        Some(env),
        &bundled,
        Some(Path::new("/cache")),
        "--custom-dir",
        "CUSTOM_DIR",
        |_p, label| Err(PdfukeiError::OcrModel(format!("bad {label}"))),
        |p| (p == Path::new("/good-bundled")).then_some("bundled"),
        |_| Ok("cache"),
        || PdfukeiError::OcrModel("no cache".to_string()),
    )
    .unwrap_err();
    assert_eq!(err.to_string(), "OCR model error: bad --custom-dir");

    let (val, src) = resolve_tiered_source_labeled(
        None,
        None,
        &bundled,
        Some(Path::new("/cache")),
        "--custom-dir",
        "CUSTOM_DIR",
        |_, _| unreachable!(),
        |p| (p == Path::new("/good-bundled")).then_some("bundled"),
        |_| unreachable!(),
        || PdfukeiError::OcrModel("no cache".to_string()),
    )
    .unwrap();
    assert_eq!((val, src), ("bundled", OcrModelSource::Bundled));

    let err = resolve_tiered_source_labeled::<&str>(
        None,
        None,
        &bundled[..1],
        None,
        "--custom-dir",
        "CUSTOM_DIR",
        |_, _| unreachable!(),
        |_| None,
        |_| unreachable!(),
        || PdfukeiError::OcrModel("missing cache dir".to_string()),
    )
    .unwrap_err();
    assert_eq!(err.to_string(), "OCR model error: missing cache dir");
}

#[test]
fn on_demand_download_verifies_sha256_and_cleans_up_part_file_on_mismatch() {
    let tmp = tempfile::tempdir().unwrap();
    let server_files = tmp.path().join("server");
    let valid_hashes = populate_official_layout(&server_files, OcrModelVariant::Small, b"srv");

    let mut bodies = BTreeMap::new();
    for asset in OcrModelVariant::Small.official_assets() {
        bodies.insert(
            format!("{}/resolve/main/{}", asset.repo_dir, asset.file_name),
            std::fs::read(server_files.join(asset.repo_dir).join(asset.file_name)).unwrap(),
        );
    }
    // Serves up to 5 requests: case A fails on the first asset, case B downloads 4.
    let (addr, handle) = serve_bodies(bodies, 5);

    // Case A: Wrong expected hash -> download must fail AND remove `.part` file
    let bad_cache = tmp.path().join("bad_cache");
    let mut wrong_hashes = valid_hashes.clone();
    wrong_hashes.insert(
        "PP-OCRv6_small_det_onnx/inference.onnx".to_string(),
        "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff".to_string(),
    );
    let bad_ctx = ModelStoreContext {
        explicit_dir: None,
        env_dir: None,
        bundled_dirs: Vec::new(),
        cache_dir: Some(bad_cache.clone()),
        download_base_url: format!("http://{addr}"),
        allow_download: true,
        expected_hashes_override: Some(wrong_hashes),
    };
    let err = resolve_model_paths(OcrModelVariant::Small, &bad_ctx).unwrap_err();
    assert!(err.to_string().contains("SHA-256 verification failed"));
    let det_cache_dir = bad_cache.join("PP-OCRv6_small_det_onnx");
    if det_cache_dir.exists() {
        let leftover: Vec<_> = std::fs::read_dir(&det_cache_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert!(
            leftover.is_empty(),
            "corrupted .part or final file must be purged on SHA-256 mismatch: {leftover:?}"
        );
    }

    // Case B: Valid expected hashes -> all 4 files download and verify cleanly
    let good_cache = tmp.path().join("good_cache");
    let good_ctx = ModelStoreContext {
        explicit_dir: None,
        env_dir: None,
        bundled_dirs: Vec::new(),
        cache_dir: Some(good_cache.clone()),
        download_base_url: format!("http://{addr}"),
        allow_download: true,
        expected_hashes_override: Some(valid_hashes),
    };
    let resolved = resolve_model_paths(OcrModelVariant::Small, &good_ctx).unwrap();
    assert_eq!(resolved.source, OcrModelSource::Cache);
    assert!(resolved.det_dir.join("inference.onnx").is_file());
    assert!(resolved.rec_dir.join("inference.yml").is_file());

    let _ = handle.join();
}

#[cfg(unix)]
#[test]
fn download_creates_private_part_and_ignores_part_symlink() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let body = vec![9u8; 8 * 1024];
    let mut files = BTreeMap::new();
    files.insert("secure.bin".to_string(), body.clone());
    let (addr, handle) = serve_bodies(files, 1);
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("secure.bin");
    let victim = tmp.path().join("victim.txt");
    std::fs::write(&victim, b"untouched").unwrap();
    // Predictable part-style symlink in the cache directory.
    let part_symlink = tmp
        .path()
        .join(format!(".secure.bin.part.{}", std::process::id()));
    symlink(&victim, &part_symlink).unwrap();
    let agent = build_http_agent(Duration::from_secs(10), true);

    let seen_modes = std::cell::RefCell::new(Vec::new());
    let hook = |_done: u64, _total: Option<u64>| {
        for entry in std::fs::read_dir(tmp.path()).unwrap().flatten() {
            let entry_path = entry.path();
            if entry_path == part_symlink {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.contains(".part") {
                let meta = std::fs::symlink_metadata(&entry_path).unwrap();
                seen_modes
                    .borrow_mut()
                    .push(meta.permissions().mode() & 0o777);
            }
        }
    };
    download_and_verify_atomic(
        &agent,
        &format!("http://{addr}/secure.bin"),
        &target,
        &sha_hex(&body),
        body.len() as u64,
        Some(&hook),
    )
    .unwrap();
    handle.join().unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), body);
    assert_eq!(
        std::fs::read(&victim).unwrap(),
        b"untouched",
        "download must not follow a pre-existing .part symlink"
    );
    let modes = seen_modes.into_inner();
    assert!(!modes.is_empty(), "expected to observe a .part file");
    assert!(
        modes.iter().all(|m| *m == 0o600),
        ".part temp file must be created with 0600: {modes:?}"
    );
}

#[test]
fn download_rejects_oversized_content_length_before_writing() {
    let body = vec![3u8; 4096];
    let mut files = BTreeMap::new();
    files.insert("oversized.bin".to_string(), body.clone());
    let (addr, handle) = serve_bodies(files, 1);
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("oversized.bin");
    let agent = build_http_agent(Duration::from_secs(10), true);

    let err = download_and_verify_atomic(
        &agent,
        &format!("http://{addr}/oversized.bin"),
        &target,
        &sha_hex(&body),
        1024,
        None,
    )
    .unwrap_err();
    handle.join().unwrap();

    let msg = err.to_string();
    assert!(msg.contains("exceeds maximum"), "{msg}");
    assert!(msg.contains("1024"), "{msg}");
    assert!(msg.contains("http://"), "URL should be included: {msg}");
    assert_no_part_or_target(tmp.path(), &target);
}

#[test]
fn download_rejects_stream_without_content_length_when_limit_exceeded() {
    let body = vec![5u8; 256 * 1024];
    let (addr, handle) = serve_without_content_length(body.clone(), 1);
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("stream.bin");
    let agent = build_http_agent(Duration::from_secs(10), true);

    let limit = 16 * 1024u64;
    let err = download_and_verify_atomic(
        &agent,
        &format!("http://{addr}/stream.bin"),
        &target,
        &sha_hex(&body),
        limit,
        None,
    )
    .unwrap_err();
    handle.join().unwrap();

    let msg = err.to_string();
    assert!(msg.contains("exceeds maximum"), "{msg}");
    assert!(msg.contains(&limit.to_string()), "{msg}");
    assert_no_part_or_target(tmp.path(), &target);
}

#[test]
fn download_without_content_length_within_limit_succeeds() {
    let body = vec![6u8; 3 * 1024];
    let (addr, handle) = serve_without_content_length(body.clone(), 1);
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("stream_ok.bin");
    let agent = build_http_agent(Duration::from_secs(10), true);

    download_and_verify_atomic(
        &agent,
        &format!("http://{addr}/stream_ok.bin"),
        &target,
        &sha_hex(&body),
        body.len() as u64,
        None,
    )
    .unwrap();
    handle.join().unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), body);
}

#[test]
fn download_limit_boundary_allows_exact_limit_and_rejects_one_over() {
    let body = vec![8u8; 1024];
    let expected_hex = sha_hex(&body);

    let mut files = BTreeMap::new();
    files.insert("exact.bin".to_string(), body.clone());
    let (addr, handle) = serve_bodies(files, 1);
    let tmp = tempfile::tempdir().unwrap();
    let ok_target = tmp.path().join("exact.bin");
    let agent = build_http_agent(Duration::from_secs(10), true);
    download_and_verify_atomic(
        &agent,
        &format!("http://{addr}/exact.bin"),
        &ok_target,
        &expected_hex,
        body.len() as u64,
        None,
    )
    .unwrap();
    handle.join().unwrap();
    assert_eq!(std::fs::read(&ok_target).unwrap(), body);

    let mut files = BTreeMap::new();
    files.insert("too_big.bin".to_string(), body.clone());
    let (addr, handle) = serve_bodies(files, 1);
    let bad_dir = tmp.path().join("bad");
    std::fs::create_dir_all(&bad_dir).unwrap();
    let bad_target = bad_dir.join("too_big.bin");
    let err = download_and_verify_atomic(
        &agent,
        &format!("http://{addr}/too_big.bin"),
        &bad_target,
        &expected_hex,
        body.len() as u64 - 1,
        None,
    )
    .unwrap_err();
    handle.join().unwrap();
    assert!(err.to_string().contains("exceeds maximum"), "{err}");
    assert_no_part_or_target(&bad_dir, &bad_target);
}

#[test]
fn checked_download_total_enforces_limit_boundaries() {
    assert_eq!(checked_download_total(0, 0, 1024), Some(0));
    assert_eq!(checked_download_total(1023, 1, 1024), Some(1024));
    assert_eq!(checked_download_total(1024, 0, 1024), Some(1024));
    assert_eq!(checked_download_total(1024, 1, 1024), None);
    assert_eq!(checked_download_total(0, 1025, 1024), None);
    assert_eq!(checked_download_total(u64::MAX, 1, u64::MAX), None);
}

#[test]
fn download_reports_throttled_monotonic_progress_ending_at_total() {
    let body = vec![7u8; 700 * 1024];
    let mut files = BTreeMap::new();
    files.insert("big.bin".to_string(), body.clone());
    let (addr, handle) = serve_bodies(files, 1);
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("big.bin");
    let agent = build_http_agent(Duration::from_secs(10), true);

    let events = std::cell::RefCell::new(Vec::new());
    let hook = |done: u64, total: Option<u64>| events.borrow_mut().push((done, total));
    download_and_verify_atomic(
        &agent,
        &format!("http://{addr}/big.bin"),
        &target,
        &sha_hex(&body),
        MAX_MODEL_DOWNLOAD_BYTES,
        Some(&hook),
    )
    .unwrap();
    handle.join().unwrap();

    let events = events.into_inner();
    let total = body.len() as u64;
    assert_eq!(events.first(), Some(&(0, Some(total))));
    assert_eq!(events.last(), Some(&(total, Some(total))));
    assert!(
        events.len() >= 3,
        "expected intermediate events: {events:?}"
    );
    assert!(events.windows(2).all(|w| w[0].0 < w[1].0), "{events:?}");
    assert!(
        events
            .windows(2)
            .all(|w| w[1].0 - w[0].0 >= PROGRESS_STEP_BYTES || w[1].0 == total),
        "{events:?}"
    );
}

#[test]
fn resolve_with_progress_reports_per_file_and_cache_hit_is_silent() {
    let tmp = tempfile::tempdir().unwrap();
    let server_files = tmp.path().join("server");
    let hashes = populate_official_layout(&server_files, OcrModelVariant::Small, b"srv");
    let mut bodies = BTreeMap::new();
    for asset in OcrModelVariant::Small.official_assets() {
        bodies.insert(
            format!("{}/resolve/main/{}", asset.repo_dir, asset.file_name),
            std::fs::read(server_files.join(asset.repo_dir).join(asset.file_name)).unwrap(),
        );
    }
    let (addr, handle) = serve_bodies(bodies, 4);

    let cache = tmp.path().join("cache");
    let ctx = ModelStoreContext {
        explicit_dir: None,
        env_dir: None,
        bundled_dirs: Vec::new(),
        cache_dir: Some(cache),
        download_base_url: format!("http://{addr}"),
        allow_download: true,
        expected_hashes_override: Some(hashes),
    };

    let events = std::cell::RefCell::new(Vec::<ModelDownloadProgress>::new());
    let cb = |p: &ModelDownloadProgress| events.borrow_mut().push(p.clone());
    resolve_model_paths_with_progress(OcrModelVariant::Small, &ctx, Some(&cb)).unwrap();
    handle.join().unwrap();

    let got = events.borrow().clone();
    assert!(!got.is_empty());
    for idx in 0..4usize {
        let per_file: Vec<_> = got.iter().filter(|p| p.file_index == idx).collect();
        assert!(per_file.len() >= 2, "file {idx}: {per_file:?}");
        assert!(per_file.iter().all(|p| p.file_count == 4));
        assert_eq!(per_file.first().unwrap().bytes_done, 0);
        let last = per_file.last().unwrap();
        assert_eq!(Some(last.bytes_done), last.bytes_total);
        assert!(
            per_file
                .windows(2)
                .all(|w| w[0].bytes_done <= w[1].bytes_done)
        );
    }
    assert!(got.windows(2).all(|w| w[0].file_index <= w[1].file_index));
    assert_eq!(got[0].file_name, "inference.onnx");

    // Everything is cached and verified now: no server, no notifications.
    events.borrow_mut().clear();
    let offline = ModelStoreContext {
        download_base_url: "http://127.0.0.1:9".to_string(),
        ..ctx
    };
    resolve_model_paths_with_progress(OcrModelVariant::Small, &offline, Some(&cb)).unwrap();
    assert!(events.borrow().is_empty());
}

#[test]
fn validate_nonempty_files_rejects_missing_empty_and_non_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();

    let err = validate_nonempty_files(dir, ["inference.onnx"], "det").unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("Missing required det model file"), "{msg}");
    assert!(msg.contains("inference.onnx"), "{msg}");

    std::fs::write(dir.join("inference.onnx"), b"").unwrap();
    let err = validate_nonempty_files(dir, ["inference.onnx"], "det").unwrap_err();
    assert!(
        err.to_string().contains("empty or not a regular file"),
        "{err}"
    );

    std::fs::create_dir_all(dir.join("dir_as_file")).unwrap();
    let err = validate_nonempty_files(dir, ["dir_as_file"], "orono-tiny").unwrap_err();
    assert!(
        err.to_string().contains("empty or not a regular file"),
        "{err}"
    );

    std::fs::write(dir.join("ok.onnx"), b"payload").unwrap();
    validate_nonempty_files(dir, ["ok.onnx"], "det").unwrap();
}

#[test]
fn model_asset_descriptor_resolves_relative_paths_and_overrides() {
    let nested = ModelAsset {
        repo_dir: "repo",
        file_name: "inference.onnx",
        sha256_hex: "aa",
    };
    let flat = ModelAsset {
        repo_dir: "",
        file_name: "vocab.json",
        sha256_hex: "bb",
    };
    assert_eq!(nested.relative_path(), "repo/inference.onnx");
    assert_eq!(flat.relative_path(), "vocab.json");
    assert_eq!(
        nested.target_path(Path::new("/root")),
        PathBuf::from("/root/repo/inference.onnx")
    );
    assert_eq!(
        flat.target_path(Path::new("/root")),
        PathBuf::from("/root/vocab.json")
    );
    let mut overrides = BTreeMap::new();
    overrides.insert("repo/inference.onnx".to_string(), "cc".to_string());
    assert_eq!(nested.expected_sha256(Some(&overrides)), "cc");
    assert_eq!(flat.expected_sha256(Some(&overrides)), "bb");
}

#[test]
fn ensure_cached_assets_reuses_verified_and_rejects_unverified_offline() {
    let body = b"hello";
    let sha: &'static str = Box::leak(sha_hex(body).into_boxed_str());
    let assets = [ModelAsset {
        repo_dir: "eng",
        file_name: "weights.bin",
        sha256_hex: sha,
    }];
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    let target = cache.join("eng").join("weights.bin");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, body).unwrap();

    ensure_cached_assets(
        &cache,
        "http://127.0.0.1:9",
        &assets,
        false,
        None,
        None,
        |base_url, asset| format!("{base_url}/{}", asset.relative_path()),
    )
    .unwrap();

    std::fs::write(&target, b"tampered").unwrap();
    let err = ensure_cached_assets(
        &cache,
        "http://127.0.0.1:9",
        &assets,
        false,
        None,
        None,
        |base_url, asset| format!("{base_url}/{}", asset.relative_path()),
    )
    .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("offline mode is active"), "{msg}");
    assert!(msg.contains("weights.bin"), "{msg}");
}

#[test]
fn ensure_cached_assets_reports_progress_and_rejects_sha_mismatch() {
    let body_a = vec![1u8; 1024];
    let body_b = vec![2u8; 2048];
    let sha_a: &'static str = Box::leak(sha_hex(&body_a).into_boxed_str());
    let sha_b: &'static str = Box::leak(sha_hex(&body_b).into_boxed_str());
    let assets = [
        ModelAsset {
            repo_dir: "eng",
            file_name: "a.bin",
            sha256_hex: sha_a,
        },
        ModelAsset {
            repo_dir: "",
            file_name: "b.bin",
            sha256_hex: sha_b,
        },
    ];
    let mut files = BTreeMap::new();
    files.insert("eng/a.bin".to_string(), body_a.clone());
    files.insert("b.bin".to_string(), body_b.clone());
    let (addr, handle) = serve_bodies(files, 2);
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    let events = std::cell::RefCell::new(Vec::<ModelDownloadProgress>::new());
    let cb = |p: &ModelDownloadProgress| events.borrow_mut().push(p.clone());
    ensure_cached_assets(
        &cache,
        &format!("http://{addr}"),
        &assets,
        true,
        None,
        Some(&cb),
        |base_url, asset| format!("{base_url}/{}", asset.relative_path()),
    )
    .unwrap();
    handle.join().unwrap();

    assert_eq!(std::fs::read(cache.join("eng/a.bin")).unwrap(), body_a);
    assert_eq!(std::fs::read(cache.join("b.bin")).unwrap(), body_b);
    let got = events.borrow().clone();
    for (idx, name) in [(0, "a.bin"), (1, "b.bin")] {
        let per_file: Vec<_> = got.iter().filter(|p| p.file_index == idx).collect();
        assert!(!per_file.is_empty(), "{name}: {per_file:?}");
        assert!(
            per_file
                .iter()
                .all(|p| p.file_count == 2 && p.file_name == name)
        );
        assert_eq!(per_file.first().unwrap().bytes_done, 0);
        let last = per_file.last().unwrap();
        assert_eq!(Some(last.bytes_done), last.bytes_total);
        assert!(
            per_file
                .windows(2)
                .all(|w| w[0].bytes_done <= w[1].bytes_done)
        );
    }

    let mut mismatch_files = BTreeMap::new();
    mismatch_files.insert("eng/a.bin".to_string(), body_a.clone());
    let (addr, handle) = serve_bodies(mismatch_files, 1);
    let bad_cache = tmp.path().join("bad_cache");
    let mut overrides = BTreeMap::new();
    overrides.insert("eng/a.bin".to_string(), "f".repeat(64));
    let err = ensure_cached_assets(
        &bad_cache,
        &format!("http://{addr}"),
        &assets[..1],
        true,
        Some(&overrides),
        None,
        |base_url, asset| format!("{base_url}/{}", asset.relative_path()),
    )
    .unwrap_err();
    handle.join().unwrap();
    assert!(
        err.to_string().contains("SHA-256 verification failed"),
        "{err}"
    );
    assert_no_part_or_target(&bad_cache.join("eng"), &bad_cache.join("eng/a.bin"));
}
