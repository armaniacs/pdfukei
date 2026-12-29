//! Parity guard: numeric clean-option defaults and bounds must match the
//! checked-in snapshot `tests/fixtures/option_bounds.json`.
//!
//! The JSON is a fixed expected-value snapshot, not a live single source of
//! truth: `src/clean/mod.rs` (`CleanOptions::default` / `validate`) stays the
//! authority, and `validate()` bounds are pinned through acceptance/rejection
//! probes instead of copied constants. When a core default or bound changes on
//! purpose, update the snapshot in the same commit so the drift shows up in
//! review; the JS guard `gui/tests/option_boundary.test.mjs` then asserts the
//! GUI value table (`CLEAN_OPTION_FIELDS` / `DEFAULT_OPTIONS`) against the
//! same file, which is what keeps core, GUI DTO, and GUI value table aligned.
//!
//! # Probe roles: tightening vs loosening
//!
//! The two probe directions divide the detection work:
//!
//! - Acceptance probes (`validate_accepts_snapshot_min_and_max_bounds`) pin
//!   the core bounds from the inside: if the core *tightens* a bound below
//!   the snapshot min/max, the snapshot value stops validating and this
//!   guard fails (tightening detection).
//! - Rejection probes (`validate_rejects_values_outside_snapshot_bounds`)
//!   pin the core bounds from the outside: if the core *loosens* a bound
//!   beyond the snapshot, an out-of-bounds probe starts validating and this
//!   guard fails (loosening detection). Their density decides how small a
//!   loosening is still caught — see `OUT_OF_BOUNDS_OFFSETS`.
//!
//! # Probe density and the precision floor
//!
//! Rejection probes walk a coarse-to-fine offset ladder on both sides of
//! every field (`OUT_OF_BOUNDS_OFFSETS` = 0.1 / 0.05 / 0.01), so any core
//! bound widening of 0.01 or more fails this guard. The old single-point
//! probe at ±0.1 let a one-slider-step widening such as strength max
//! 1.0 -> 1.05 (verified against HEAD 58839e1: all guards stayed green) or
//! `cleanDpi` max 600.0 -> 600.05 through. Each rung mirrors a GUI
//! granularity from `gui/dist/index.html` / `gui/dist/settings.js`:
//!
//! - 0.1: the historical probe distance (e.g. 71.9 for min 72.0), equal to
//!   the `dewarpDepth` slider step.
//! - 0.05: the strength sliders' step, so a single GUI tick of boundary
//!   movement is never missed.
//! - 0.01: the strength outputs' display resolution (`outputDecimals: 2`)
//!   and this guard's precision floor — widenings below 0.01 are invisible
//!   in the GUI and pass by design. 0.01 is also ~160x the f32 ULP at the
//!   `cleanDpi` maximum (600.0, ULP 2^-14), so the `f64 -> f32` cast in the
//!   `cleanDpi` setter cannot swallow the offset.
//!
//! # Named-constant double protection
//!
//! Fields whose core bounds are exported as named constants get a second,
//! exact comparison in `snapshot_matches_named_core_constants` (currently
//! only `dewarpDepth` via `MIN_/MAX_DEWARP_DEPTH` in `src/clean/dewarp`):
//! the constants pin the snapshot itself, and the probes above pin
//! `validate()`. Fields with inline literals in `validate()` (strengths,
//! `cleanDpi`) are protected by probe density alone. If a field grows
//! exported MIN/MAX constants, extend that test to pin them too.
//!
//! `cliFlag` string parity is intentionally out of scope (revisit trigger:
//! CLI flag mapping changes).
//!
//! # Split numeric fields: GUI bounds inside wider core bounds
//!
//! `SPLIT_NUMERIC_FIELDS` extends the same snapshot to the split options
//! `ratio` / `overlap` / `gutterThreshold`. Their snapshot `min`/`max` are the
//! *GUI slider bounds* (settings.js `SPLIT_OPTION_FIELDS`, index.html range
//! inputs), which sit strictly inside the wider core bounds enforced by
//! `SplitOptions::validate` (src/splitter/options.rs) — e.g. the core accepts
//! any finite ratio > 0.0 while the GUI slider starts at 1.0. The probe
//! strategy is therefore mirrored, not copied:
//!
//! - Acceptance probes (`split_validate_accepts_snapshot_min_and_max_bounds`)
//!   pin the core bound from the inside at the snapshot min/max: the whole
//!   GUI slider range must keep validating (tightening detection).
//! - Rejection probes (`split_validate_rejects_values_outside_core_bounds`)
//!   pin the core bound from the outside at the *core* boundary via each
//!   field's `out_of_core` values (ratio 0.0, overlap 0.5, gutter threshold
//!   below 0) plus NaN (loosening detection at the core boundary).
//!
//! Values between the GUI bound and the core bound are GUI narrowing by
//! design; they are pinned on the JS side
//! (gui/tests/option_boundary.test.mjs) against the same snapshot instead of
//! here.

use std::path::PathBuf;

use pdfukei::clean::dewarp::{DEFAULT_DEWARP_DEPTH, MAX_DEWARP_DEPTH, MIN_DEWARP_DEPTH};
use pdfukei::clean::{CleanOptions, DEFAULT_ENHANCE_STRENGTH, DEFAULT_INK_STRENGTH};
use pdfukei::splitter::SplitOptions;

/// Tolerance for float comparisons (`dpi` is `f32` in core, `f64` elsewhere).
const EPSILON: f64 = 1e-6;

/// Out-of-bounds rejection probe offsets, coarse to fine. Any core bound
/// widened past the snapshot by one of these offsets (or more) starts
/// accepting the matching probe and fails the guard; see the module docs
/// ("Probe density and the precision floor") for why these three rungs.
const OUT_OF_BOUNDS_OFFSETS: [f64; 3] = [0.1, 0.05, 0.01];

type FieldGetter = fn(&CleanOptions) -> f64;
type FieldSetter = fn(&mut CleanOptions, f64);

/// Maps a snapshot key (camelCase, shared with the GUI `CLEAN_OPTION_FIELDS`
/// table) to the snake_case `CleanOptions` field it mirrors.
struct NumericField {
    key: &'static str,
    rust_field: &'static str,
    get: FieldGetter,
    set: FieldSetter,
}

const NUMERIC_FIELDS: [NumericField; 5] = [
    NumericField {
        key: "whitenStrength",
        rust_field: "whiten_strength",
        get: |options: &CleanOptions| options.whiten_strength,
        set: |options: &mut CleanOptions, value: f64| options.whiten_strength = value,
    },
    NumericField {
        key: "inkStrength",
        rust_field: "ink_strength",
        get: |options: &CleanOptions| options.ink_strength,
        set: |options: &mut CleanOptions, value: f64| options.ink_strength = value,
    },
    NumericField {
        key: "enhanceStrength",
        rust_field: "enhance_strength",
        get: |options: &CleanOptions| options.enhance_strength,
        set: |options: &mut CleanOptions, value: f64| options.enhance_strength = value,
    },
    NumericField {
        key: "cleanDpi",
        rust_field: "dpi",
        get: |options: &CleanOptions| options.dpi as f64,
        set: |options: &mut CleanOptions, value: f64| options.dpi = value as f32,
    },
    NumericField {
        key: "dewarpDepth",
        rust_field: "dewarp_depth",
        get: |options: &CleanOptions| options.dewarp_depth,
        set: |options: &mut CleanOptions, value: f64| options.dewarp_depth = value,
    },
];

type SplitFieldGetter = fn(&SplitOptions) -> f64;
type SplitFieldSetter = fn(&mut SplitOptions, f64);

/// Maps a snapshot key (camelCase, shared with the GUI `SPLIT_OPTION_FIELDS`
/// table) to the snake_case `SplitOptions` field it mirrors.
///
/// Unlike the clean fields, the snapshot min/max for these keys are the
/// narrower GUI slider bounds, so `out_of_core` carries the per-field probe
/// values that sit outside the *core* bound and must keep being rejected by
/// `SplitOptions::validate` (see the module docs).
struct SplitNumericField {
    key: &'static str,
    rust_field: &'static str,
    get: SplitFieldGetter,
    set: SplitFieldSetter,
    /// Core-boundary rejection probes: values `validate()` must reject.
    out_of_core: &'static [f64],
}

const SPLIT_NUMERIC_FIELDS: [SplitNumericField; 3] = [
    SplitNumericField {
        key: "ratio",
        rust_field: "ratio",
        get: |options: &SplitOptions| options.ratio,
        set: |options: &mut SplitOptions, value: f64| options.ratio = value,
        // Core requires a finite ratio > 0.0; the GUI slider narrows to 1.0..=2.0.
        out_of_core: &[0.0, -1.0],
    },
    SplitNumericField {
        key: "overlap",
        rust_field: "overlap",
        get: |options: &SplitOptions| options.overlap,
        set: |options: &mut SplitOptions, value: f64| options.overlap = value,
        // Core requires 0.0 <= overlap < 0.5; the GUI slider narrows to 0.0..=0.15.
        out_of_core: &[0.5, -0.25],
    },
    SplitNumericField {
        key: "gutterThreshold",
        rust_field: "gutter_threshold",
        get: |options: &SplitOptions| options.gutter_threshold,
        set: |options: &mut SplitOptions, value: f64| options.gutter_threshold = value,
        // Core requires >= 0.0; the GUI slider narrows to 5.0..=40.0.
        out_of_core: &[-0.1],
    },
];

struct Bounds {
    default: f64,
    min: f64,
    max: f64,
}

fn option_bounds() -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("option_bounds.json");
    let text = std::fs::read_to_string(path).expect("read option bounds snapshot");
    serde_json::from_str(&text).expect("option bounds snapshot is JSON")
}

fn snapshot_bounds(json: &serde_json::Value, key: &str) -> Bounds {
    let entry = &json["fields"][key];
    Bounds {
        default: entry["default"]
            .as_f64()
            .unwrap_or_else(|| panic!("snapshot {key}.default must be a number")),
        min: entry["min"]
            .as_f64()
            .unwrap_or_else(|| panic!("snapshot {key}.min must be a number")),
        max: entry["max"]
            .as_f64()
            .unwrap_or_else(|| panic!("snapshot {key}.max must be a number")),
    }
}

#[test]
fn snapshot_covers_exactly_the_numeric_clean_and_split_fields() {
    let json = option_bounds();
    let mut snapshot_keys: Vec<&str> = json["fields"]
        .as_object()
        .expect("snapshot fields object")
        .keys()
        .map(String::as_str)
        .collect();
    let mut expected_keys: Vec<&str> = NUMERIC_FIELDS.iter().map(|field| field.key).collect();
    expected_keys.extend(SPLIT_NUMERIC_FIELDS.iter().map(|field| field.key));
    snapshot_keys.sort_unstable();
    expected_keys.sort_unstable();
    assert_eq!(
        snapshot_keys, expected_keys,
        "snapshot field set drift: the keys of tests/fixtures/option_bounds.json and this \
         guard's NUMERIC_FIELDS + SPLIT_NUMERIC_FIELDS tables differ (both key lists are \
         printed below). Fix both in lockstep: add/remove the key in the snapshot JSON AND \
         the paired entry (get/set closures, plus out_of_core probes for split fields) in \
         this file. Then, in the SAME commit, sync gui/dist/settings.js (the split keys feed \
         SPLIT_OPTION_FIELDS / DEFAULT_OPTIONS; the clean keys feed CLEAN_OPTION_FIELDS) or \
         the JS guard gui/tests/option_boundary.test.mjs fails with \"missing snapshot \
         entry\" — editing the JSON alone only bounces the failure there."
    );
}

#[test]
fn snapshot_bounds_are_ordered_and_contain_the_default() {
    let json = option_bounds();
    let check = |key: &str| {
        let snapshot = snapshot_bounds(&json, key);
        assert!(
            snapshot.min < snapshot.max,
            "snapshot min/max inverted for {key}"
        );
        assert!(
            snapshot.min <= snapshot.default && snapshot.default <= snapshot.max,
            "snapshot default outside min/max for {key}"
        );
    };
    for field in &NUMERIC_FIELDS {
        check(field.key);
    }
    for field in &SPLIT_NUMERIC_FIELDS {
        check(field.key);
    }
}

#[test]
fn clean_option_defaults_match_snapshot() {
    let json = option_bounds();
    let options = CleanOptions::default();
    for field in NUMERIC_FIELDS {
        let snapshot = snapshot_bounds(&json, field.key);
        let actual = (field.get)(&options);
        assert!(
            (actual - snapshot.default).abs() <= EPSILON,
            "default drift for {} ({}): core={} vs snapshot={} — if intentional, update \
             tests/fixtures/option_bounds.json and gui/dist/settings.js in the same commit",
            field.key,
            field.rust_field,
            actual,
            snapshot.default
        );
    }
}

#[test]
fn split_option_defaults_match_snapshot() {
    let json = option_bounds();
    let options = SplitOptions::default();
    for field in &SPLIT_NUMERIC_FIELDS {
        let snapshot = snapshot_bounds(&json, field.key);
        let actual = (field.get)(&options);
        assert!(
            (actual - snapshot.default).abs() <= EPSILON,
            "default drift for {} ({}): core={} vs snapshot={} — if intentional, update \
             tests/fixtures/option_bounds.json and gui/dist/settings.js \
             (SPLIT_OPTION_FIELDS) in the same commit",
            field.key,
            field.rust_field,
            actual,
            snapshot.default
        );
    }
}

#[test]
fn split_validate_accepts_snapshot_min_and_max_bounds() {
    let json = option_bounds();
    for field in &SPLIT_NUMERIC_FIELDS {
        let snapshot = snapshot_bounds(&json, field.key);
        // Probe the endpoints plus interior samples (quarters): a core
        // `validate` that tightens an interior sub-range while still
        // accepting min/max would otherwise pass unnoticed.
        let span = snapshot.max - snapshot.min;
        for sample in [
            snapshot.min,
            snapshot.min + span * 0.25,
            snapshot.min + span * 0.5,
            snapshot.min + span * 0.75,
            snapshot.max,
        ] {
            let mut options = SplitOptions::default();
            (field.set)(&mut options, sample);
            assert!(
                options.validate().is_ok(),
                "validate() must accept GUI range sample {}={} ({}): the GUI slider range \
                 pinned by the snapshot must stay inside the core bound; a failure means the \
                 core tightened a bound into the GUI range",
                field.key,
                sample,
                field.rust_field
            );
        }
    }
    assert!(
        SplitOptions::default().validate().is_ok(),
        "the split defaults themselves must validate"
    );
}

#[test]
fn split_validate_rejects_values_outside_core_bounds() {
    // The snapshot min/max are the narrower GUI bounds, so unlike the clean
    // fields the core *accepts* values between them and the core bound. The
    // core boundary itself is pinned from the outside by each field's
    // `out_of_core` probes; if a core bound intentionally moved, update
    // `out_of_core` here and the snapshot / GUI bounds together.
    let json = option_bounds();
    for field in &SPLIT_NUMERIC_FIELDS {
        let snapshot = snapshot_bounds(&json, field.key);
        for out_of_core in field.out_of_core {
            assert!(
                *out_of_core < snapshot.min || *out_of_core > snapshot.max,
                "out_of_core probe {}={} ({}) must sit outside the GUI snapshot range \
                 [{}..{}]",
                field.key,
                out_of_core,
                field.rust_field,
                snapshot.min,
                snapshot.max
            );
            let mut options = SplitOptions::default();
            (field.set)(&mut options, *out_of_core);
            assert!(
                options.validate().is_err(),
                "validate() must reject out-of-core {}={} ({}): this probe pins the core \
                 bound from the outside, so an accepted probe means the core bound was \
                 widened",
                field.key,
                out_of_core,
                field.rust_field
            );
        }
        let mut options = SplitOptions::default();
        (field.set)(&mut options, f64::NAN);
        assert!(
            options.validate().is_err(),
            "validate() must reject non-finite {} (NaN)",
            field.key
        );
    }
}

#[test]
fn validate_accepts_snapshot_min_and_max_bounds() {
    let json = option_bounds();
    for field in NUMERIC_FIELDS {
        let snapshot = snapshot_bounds(&json, field.key);
        for bound in [snapshot.min, snapshot.max] {
            let mut options = CleanOptions::default();
            (field.set)(&mut options, bound);
            assert!(
                options.validate().is_ok(),
                "validate() must accept inclusive boundary {}={} ({})",
                field.key,
                bound,
                field.rust_field
            );
        }
    }
    assert!(
        CleanOptions::default().validate().is_ok(),
        "the defaults themselves must validate"
    );
}

#[test]
fn validate_rejects_values_outside_snapshot_bounds() {
    let json = option_bounds();
    for field in NUMERIC_FIELDS {
        let snapshot = snapshot_bounds(&json, field.key);
        // Coarse to fine: the first failure reports the widest value the
        // core still accepts, so the message doubles as a widening ruler
        // (accepted max+0.1 -> loosened by >= 0.1; accepted max+0.01 ->
        // loosened by 0.01..0.05, and so on).
        for offset in OUT_OF_BOUNDS_OFFSETS {
            for out_of_bounds in [snapshot.min - offset, snapshot.max + offset] {
                let mut options = CleanOptions::default();
                (field.set)(&mut options, out_of_bounds);
                assert!(
                    options.validate().is_err(),
                    "validate() must reject out-of-bounds {}={} ({}; snapshot min={}, max={}, \
                     probe {} outside it). An accepted probe means the core bound was widened \
                     past the snapshot: if that widening is intentional, update \
                     tests/fixtures/option_bounds.json — and gui/dist/settings.js \
                     (CLEAN_OPTION_FIELDS) — in the same commit as the core change.",
                    field.key,
                    out_of_bounds,
                    field.rust_field,
                    snapshot.min,
                    snapshot.max,
                    if out_of_bounds < snapshot.min {
                        "below min"
                    } else {
                        "above max"
                    }
                );
            }
        }
        let mut options = CleanOptions::default();
        (field.set)(&mut options, f64::NAN);
        assert!(
            options.validate().is_err(),
            "validate() must reject non-finite {} (NaN)",
            field.key
        );
    }
}

#[test]
fn snapshot_matches_named_core_constants() {
    let json = option_bounds();
    let ink = snapshot_bounds(&json, "inkStrength");
    assert!(
        (DEFAULT_INK_STRENGTH - ink.default).abs() <= EPSILON,
        "DEFAULT_INK_STRENGTH drift vs snapshot"
    );
    let enhance = snapshot_bounds(&json, "enhanceStrength");
    assert!(
        (DEFAULT_ENHANCE_STRENGTH - enhance.default).abs() <= EPSILON,
        "DEFAULT_ENHANCE_STRENGTH drift vs snapshot"
    );
    let dewarp = snapshot_bounds(&json, "dewarpDepth");
    assert!(
        (DEFAULT_DEWARP_DEPTH - dewarp.default).abs() <= EPSILON,
        "DEFAULT_DEWARP_DEPTH drift vs snapshot"
    );
    assert!(
        (MIN_DEWARP_DEPTH - dewarp.min).abs() <= EPSILON,
        "MIN_DEWARP_DEPTH drift vs snapshot"
    );
    assert!(
        (MAX_DEWARP_DEPTH - dewarp.max).abs() <= EPSILON,
        "MAX_DEWARP_DEPTH drift vs snapshot"
    );
}
