fn main() {
    tauri_build::build();
    // Mirror `pdfukei/build.rs` Apple Intelligence linkage for the GUI binary.
    // `cargo:rustc-link-arg` from the `pdfukei` dependency does NOT propagate
    // to this crate's binary, so without these the GUI loses
    // `@rpath/libswift_Concurrency.dylib` and aborts (SIGABRT) on the first
    // non-empty `suggest_metadata` call with provider `auto`/`apple`.
    // Weak-link + rpath are harmless on systems without FoundationModels.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-weak_framework,FoundationModels");
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
}
