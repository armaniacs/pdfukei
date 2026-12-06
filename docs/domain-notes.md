# Domain Notes (pdfukei)

Core product invariants for this repo (each is enforced by an automated test;
read the linked test file as the source of truth, not this prose):

1. Lossless crop splitting: never recompress or re-encode page image streams.
   Duplicate the page dictionary and rewrite only `CropBox` (falling back to
   `MediaBox`), keeping shared indirect references (`tests/architecture_guard.rs`).
2. `/Rotate` correctness: for 0/90/180/270 degrees (normalized, including
   negatives and values above 360), display size, aspect ratio, the visual
   left/right split, and `--rtl` output order must agree (`src/geometry.rs` tests).
3. Pure-Rust rendering via `hayro`; no external system PDF libraries
   (`tests/architecture_guard.rs`).
4. `gui/dist/` stays a bundler-free vanilla HTML/CSS/ES Modules frontend,
   buildable with `cargo build -p pdfukei-gui` alone (`tests/architecture_guard.rs`).
5. All detection, splitting, and preview logic lives in the root `pdfukei`
   crate; `pdfukei-gui` is a thin IPC wrapper (`tests/architecture_guard.rs`).
