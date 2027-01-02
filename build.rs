//! Build script: optionally enable the Apple Intelligence (`FoundationModels`)
//! metadata backend.
//!
//! The `pdfukei_apple_intelligence` cfg is set **only** when all of these hold:
//! - target is `aarch64-apple-macos` (Apple Silicon Mac),
//! - `xcrun` finds a macOS SDK containing `FoundationModels.framework`,
//! - `src/ai/apple_bridge.swift` compiles with the system `swiftc`.
//!
//! Every other configuration (Intel Mac, Linux, Windows, `crates.io`,
//! old Xcode, missing Swift file) builds cleanly with a stub backend that
//! reports "unavailable" so `--ai-provider auto` falls back to the heuristic.
//! This script never fails the build: detection or compilation problems
//! degrade to a `cargo:warning` + stub.

use std::path::PathBuf;
use std::process::Command;

include!("src/ai/apple_sdk_flags.rs");

fn collect_foundation_models_flags(framework_dir: &std::path::Path) -> Vec<&'static str> {
    let candidates = [
        framework_dir.join("Versions/A/Modules/FoundationModels.swiftmodule"),
        framework_dir.join("Modules/FoundationModels.swiftmodule"),
    ];
    let mut flags = Vec::new();
    for dir in candidates {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("swiftinterface") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for flag in detect_foundation_models_flags(&text) {
                if !flags.contains(&flag) {
                    flags.push(flag);
                }
            }
        }
        if !flags.is_empty() {
            break;
        }
    }
    flags
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/ai/apple_bridge.swift");
    println!("cargo:rerun-if-changed=src/ai/apple_sdk_flags.rs");
    println!("cargo:rerun-if-env-changed=PDFUKEI_REQUIRE_APPLE_INTELLIGENCE");
    println!("cargo::rustc-check-cfg=cfg(pdfukei_apple_intelligence)");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos")
        || std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("aarch64")
    {
        return;
    }

    let require_apple = std::env::var("PDFUKEI_REQUIRE_APPLE_INTELLIGENCE").as_deref() == Ok("1");
    match try_enable_apple_intelligence() {
        Ok(()) => {}
        Err(reason) if require_apple => {
            panic!(
                "pdfukei: Apple Intelligence backend required (PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1) but failed: {reason}"
            );
        }
        Err(reason) => {
            println!("cargo:warning=pdfukei: Apple Intelligence backend disabled ({reason})");
        }
    }
}

fn try_enable_apple_intelligence() -> Result<(), String> {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").map_err(|e| e.to_string())?);
    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?);
    let bridge = manifest_dir.join("src/ai/apple_bridge.swift");
    if !bridge.is_file() {
        return Err("src/ai/apple_bridge.swift not packaged".to_string());
    }

    let sdk = Command::new("xcrun")
        .args(["--sdk", "macosx", "--show-sdk-path"])
        .output()
        .map_err(|e| format!("xcrun failed: {e}"))?;
    if !sdk.status.success() {
        return Err("xcrun could not locate the macOS SDK".to_string());
    }
    let sdk_path = String::from_utf8_lossy(&sdk.stdout).trim().to_string();
    let framework =
        PathBuf::from(&sdk_path).join("System/Library/Frameworks/FoundationModels.framework");
    if !framework.is_dir() {
        return Err(format!("{sdk_path} has no FoundationModels.framework"));
    }

    let object = out_dir.join("apple_bridge.o");
    let archive = out_dir.join("libpdfukei_apple_bridge.a");
    let sdk_flags = collect_foundation_models_flags(&framework);
    let mut swiftc_args = vec![
        "-c".to_string(),
        "-O".to_string(),
        "-parse-as-library".to_string(),
        "-target".to_string(),
        "arm64-apple-macosx11.0".to_string(),
        "-sdk".to_string(),
        sdk_path.clone(),
    ];
    for flag in &sdk_flags {
        swiftc_args.push("-D".to_string());
        swiftc_args.push((*flag).to_string());
    }
    swiftc_args.push(bridge.to_str().ok_or("non-UTF8 bridge path")?.to_string());
    swiftc_args.push("-o".to_string());
    swiftc_args.push(object.to_str().ok_or("non-UTF8 OUT_DIR")?.to_string());

    let compile = Command::new("swiftc")
        .args(&swiftc_args)
        .output()
        .map_err(|e| format!("failed to spawn swiftc: {e}"))?;
    if !compile.status.success() {
        return Err(format!(
            "swiftc failed: {}",
            String::from_utf8_lossy(&compile.stderr).trim()
        ));
    }

    let archive_status = Command::new("ar")
        .args([
            "crus",
            archive.to_str().ok_or("non-UTF8 OUT_DIR")?,
            object.to_str().ok_or("non-UTF8 OUT_DIR")?,
        ])
        .status()
        .map_err(|e| format!("failed to spawn ar: {e}"))?;
    if !archive_status.success() {
        return Err("ar could not archive the Swift object".to_string());
    }

    // Swift compatibility / back-deploy libraries for the linked object.
    let swift_bin = Command::new("xcrun")
        .args(["--find", "swift"])
        .output()
        .map_err(|e| format!("xcrun --find swift failed: {e}"))?;
    if !swift_bin.status.success() {
        return Err("xcrun could not locate swift".to_string());
    }
    let swift_path = String::from_utf8_lossy(&swift_bin.stdout)
        .trim()
        .to_string();
    let swift_lib_dir = PathBuf::from(&swift_path)
        .parent()
        .and_then(|usr_bin| usr_bin.parent())
        .map(|toolchain| toolchain.join("lib/swift/macosx"))
        .ok_or("cannot derive Swift library dir")?;
    if !swift_lib_dir.is_dir() {
        return Err(format!("{} is not a directory", swift_lib_dir.display()));
    }

    println!("cargo:rustc-cfg=pdfukei_apple_intelligence");
    println!(
        "cargo:rustc-link-search=native={}",
        out_dir.to_str().ok_or("non-UTF8 OUT_DIR")?
    );
    println!("cargo:rustc-link-lib=static=pdfukei_apple_bridge");
    println!(
        "cargo:rustc-link-search=native={}",
        swift_lib_dir.to_str().ok_or("non-UTF8 swift lib dir")?
    );
    // Weak-link so binaries still launch on macOS without the framework
    // (< 26); the bridge itself is additionally guarded by `@available`.
    // NOTE: `cargo:rustc-link-arg` does NOT propagate to downstream crates,
    // so every binary crate depending on `pdfukei` (currently
    // `gui/src-tauri`) must emit the same two flags from its own build.rs,
    // otherwise the GUI aborts (SIGABRT) inside FoundationModels type
    // resolution on the first non-empty `suggest_metadata` call.
    println!("cargo:rustc-link-arg=-Wl,-weak_framework,FoundationModels");
    // The Swift 6 object references the concurrency back-deploy library via
    // `@rpath`; without this the loader aborts at the first bridge call.
    // (Effective launch floor for bridge-linked binaries: macOS 12+, which
    // ships libswift_Concurrency in /usr/lib/swift. Older deployment targets
    // degrade to the stub because the SDK check fails there first.)
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    Ok(())
}
