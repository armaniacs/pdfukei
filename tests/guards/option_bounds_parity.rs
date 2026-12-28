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
//! `cliFlag` string parity is intentionally out of scope (revisit trigger:
//! CLI flag mapping changes).

use std::path::PathBuf;

use pdfukei::clean::dewarp::{DEFAULT_DEWARP_DEPTH, MAX_DEWARP_DEPTH, MIN_DEWARP_DEPTH};
use pdfukei::clean::{CleanOptions, DEFAULT_ENHANCE_STRENGTH, DEFAULT_INK_STRENGTH};

/// Tolerance for float comparisons (`dpi` is `f32` in core, `f64` elsewhere).
const EPSILON: f64 = 1e-6;

/// Probe distance outside a bound for rejection checks (e.g. 71.9 for min 72.0).
const OUT_OF_BOUNDS_STEP: f64 = 0.1;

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
fn snapshot_covers_exactly_the_numeric_clean_fields() {
    let json = option_bounds();
    let mut snapshot_keys: Vec<&str> = json["fields"]
        .as_object()
        .expect("snapshot fields object")
        .keys()
        .map(String::as_str)
        .collect();
    let mut expected_keys: Vec<&str> = NUMERIC_FIELDS.iter().map(|field| field.key).collect();
    snapshot_keys.sort_unstable();
    expected_keys.sort_unstable();
    assert_eq!(snapshot_keys, expected_keys, "snapshot field set drift");
}

#[test]
fn snapshot_bounds_are_ordered_and_contain_the_default() {
    let json = option_bounds();
    for field in NUMERIC_FIELDS {
        let snapshot = snapshot_bounds(&json, field.key);
        assert!(
            snapshot.min < snapshot.max,
            "snapshot min/max inverted for {}",
            field.key
        );
        assert!(
            snapshot.min <= snapshot.default && snapshot.default <= snapshot.max,
            "snapshot default outside min/max for {}",
            field.key
        );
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
            "default drift for {} ({}): core={} vs snapshot={}",
            field.key,
            field.rust_field,
            actual,
            snapshot.default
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
        for out_of_bounds in [
            snapshot.min - OUT_OF_BOUNDS_STEP,
            snapshot.max + OUT_OF_BOUNDS_STEP,
        ] {
            let mut options = CleanOptions::default();
            (field.set)(&mut options, out_of_bounds);
            assert!(
                options.validate().is_err(),
                "validate() must reject out-of-bounds {}={} ({})",
                field.key,
                out_of_bounds,
                field.rust_field
            );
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
