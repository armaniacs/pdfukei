//! Scan cleanup configuration, validation, and Step 1 orientation normalization.

pub(crate) mod border;
pub(crate) mod compose;
pub(crate) mod deskew;
pub mod dewarp;
pub(crate) mod encode;
pub(crate) mod enhance;
pub(crate) mod geometry_plan;
pub(crate) mod orientation;
pub(crate) mod plan;
pub mod protect;
pub(crate) mod resample;
pub mod super_res;
pub mod super_res_model_store;

pub use border::detect_content_box;
pub use deskew::detect_skew_deg;
pub use dewarp::{
    DEFAULT_DEWARP_DEPTH, DewarpEstimate, DewarpEstimator, DewarpMesh, DewarpMode, DewarpStatus,
    GeometricDewarpEstimator, mesh_max_curvature, parse_dewarp_meshes, validate_dewarp_depth,
};
pub use protect::{
    FigureProtectionEstimator, FigureProtectionMap, SignalFigureProtectionEstimator,
};

use std::collections::BTreeMap;
use std::str::FromStr;

use sha2::{Digest, Sha256};

use crate::fingerprint::{digest_bool, digest_f64, digest_str};

use crate::geometry::Rotation;
use crate::{PdfukeiError, Result};

/// Page sizing policy for Layer 1 margin unification (`--margin-mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MarginMode {
    /// Keep median post-split page dimensions; center content at 1:1 scale (shrink only on overflow).
    #[default]
    KeepSize,
    /// Trim tightly around detected content with padding.
    Trim,
    /// Place onto A4 portrait canvas (`595 x 842 pt`).
    A4,
    /// Place onto JIS B5 portrait canvas (`516 x 729 pt`).
    B5,
}

impl MarginMode {
    /// Canonical CLI/JSON string code for this margin mode.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::KeepSize => "keep-size",
            Self::Trim => "trim",
            Self::A4 => "a4",
            Self::B5 => "b5",
        }
    }
}

impl FromStr for MarginMode {
    type Err = PdfukeiError;

    fn from_str(s: &str) -> Result<Self> {
        match s {
            "keep-size" => Ok(Self::KeepSize),
            "trim" => Ok(Self::Trim),
            "a4" => Ok(Self::A4),
            "b5" => Ok(Self::B5),
            other => Err(PdfukeiError::InvalidMarginMode(other.to_string())),
        }
    }
}

/// Output color policy for Layer 2 background whitening (`--clean-mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CleanMode {
    /// Preserve detected color pages and encode grayscale pages as 1-channel gray.
    #[default]
    Auto,
    /// Convert output to normalized grayscale JPEG.
    Gray,
    /// Binarize with Sauvola and encode as CCITT Group 4.
    Mono,
}

impl CleanMode {
    /// Canonical CLI/JSON string code for this clean mode.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Gray => "gray",
            Self::Mono => "mono",
        }
    }
}

impl FromStr for CleanMode {
    type Err = PdfukeiError;

    fn from_str(s: &str) -> Result<Self> {
        match s {
            "auto" => Ok(Self::Auto),
            "gray" => Ok(Self::Gray),
            "mono" => Ok(Self::Mono),
            other => Err(PdfukeiError::InvalidCleanMode(other.to_string())),
        }
    }
}

/// Per-output-page override mode for Layer 2 (`--clean-mode-pages`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PageCleanModeOverride {
    Auto,
    Gray,
    Mono,
    Off,
}

impl PageCleanModeOverride {
    /// Canonical CLI/JSON string code for this page mode override.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Gray => "gray",
            Self::Mono => "mono",
            Self::Off => "off",
        }
    }

    /// Return `true` when this page mode override explicitly enables Layer 2.
    pub(crate) fn enables_layer2(self) -> bool {
        matches!(self, Self::Auto | Self::Gray | Self::Mono)
    }

    /// Return `true` when this page mode override explicitly disables Layer 2.
    pub(crate) fn disables_layer2(self) -> bool {
        matches!(self, Self::Off)
    }
}

impl FromStr for PageCleanModeOverride {
    type Err = PdfukeiError;

    fn from_str(s: &str) -> Result<Self> {
        match s {
            "auto" => Ok(Self::Auto),
            "gray" => Ok(Self::Gray),
            "mono" => Ok(Self::Mono),
            "off" => Ok(Self::Off),
            other => Err(PdfukeiError::InvalidCleanModePageSpec(other.to_string())),
        }
    }
}

/// Per-output-page override mode for automatic dewarping (`--dewarp-pages`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PageDewarpOverride {
    Auto,
    Off,
}

impl PageDewarpOverride {
    /// Canonical CLI/JSON string code for this page dewarp override.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "off",
        }
    }
}

impl FromStr for PageDewarpOverride {
    type Err = PdfukeiError;

    fn from_str(s: &str) -> Result<Self> {
        match s {
            "auto" => Ok(Self::Auto),
            "off" => Ok(Self::Off),
            other => Err(PdfukeiError::InvalidDewarpPageSpec(other.to_string())),
        }
    }
}

/// Display-space normalized content rectangle (`top-left origin`, `[0.0, 1.0]`).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NormalizedRect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl NormalizedRect {
    /// Validate finite coordinates inside `[0.0, 1.0]` with `x0 < x1` and `y0 < y1`.
    pub fn validate(self) -> Result<()> {
        let finite = self.x0.is_finite()
            && self.y0.is_finite()
            && self.x1.is_finite()
            && self.y1.is_finite();
        let in_bounds = (0.0..=1.0).contains(&self.x0)
            && (0.0..=1.0).contains(&self.x1)
            && (0.0..=1.0).contains(&self.y0)
            && (0.0..=1.0).contains(&self.y1)
            && self.x0 < self.x1
            && self.y0 < self.y1;
        if !finite || !in_bounds {
            return Err(PdfukeiError::InvalidContentBoxSpec(format!(
                "{},{},{},{}",
                self.x0, self.y0, self.x1, self.y1
            )));
        }
        Ok(())
    }
}

/// Per-output-page scan-cleanup overrides (1-based output page index).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PageCleanOverride {
    pub content_box: Option<NormalizedRect>,
    pub no_clean: bool,
    pub mode: Option<PageCleanModeOverride>,
    pub dewarp_mesh: Option<DewarpMesh>,
    pub dewarp_mode: Option<PageDewarpOverride>,
}

impl PageCleanOverride {
    /// Return `true` when this override disables Layer 2 for the page
    /// (`--no-clean-pages P` or `--clean-mode-pages P:off`).
    pub(crate) fn skips_layer2(&self) -> bool {
        self.no_clean
            || self
                .mode
                .is_some_and(PageCleanModeOverride::disables_layer2)
    }
}

/// Default strength for the opt-in Layer 2 ink darkening (`--ink-strength`).
pub const DEFAULT_INK_STRENGTH: f64 = 0.5;
/// Default strength for the opt-in Layer 2 text readability enhancement (`--enhance-strength`).
pub const DEFAULT_ENHANCE_STRENGTH: f64 = 0.5;

/// Scan-cleanup options attached to [`crate::splitter::SplitOptions`].
#[derive(Debug, Clone, PartialEq)]
pub struct CleanOptions {
    pub auto_rotate: bool,
    pub adaptive_gutter: bool,
    pub deskew: bool,
    pub crop_border: bool,
    pub unify_margins: bool,
    pub margin_mode: MarginMode,
    pub whiten: bool,
    pub whiten_strength: f64,
    pub darken_ink: bool,
    pub ink_strength: f64,
    pub enhance_text: bool,
    pub enhance_strength: f64,
    pub protect_figures: bool,
    pub despeckle: bool,
    pub mode: CleanMode,
    pub dpi: f32,
    pub dewarp: bool,
    pub dewarp_depth: f64,
    pub super_res: bool,
    pub super_res_model_dir: Option<std::path::PathBuf>,
    /// 1-based input page -> additional clockwise `/Rotate` delta (multiple of 90°).
    pub rotate_pages: BTreeMap<usize, Rotation>,
    /// 1-based output page -> scan-cleanup override.
    pub page_overrides: BTreeMap<usize, PageCleanOverride>,
}

impl Default for CleanOptions {
    fn default() -> Self {
        Self {
            auto_rotate: false,
            adaptive_gutter: false,
            deskew: false,
            crop_border: false,
            unify_margins: false,
            margin_mode: MarginMode::default(),
            whiten: false,
            whiten_strength: 0.5,
            darken_ink: false,
            ink_strength: DEFAULT_INK_STRENGTH,
            enhance_text: false,
            enhance_strength: DEFAULT_ENHANCE_STRENGTH,
            protect_figures: true,
            despeckle: false,
            mode: CleanMode::default(),
            dpi: 300.0,
            dewarp: false,
            dewarp_depth: DEFAULT_DEWARP_DEPTH,
            super_res: false,
            super_res_model_dir: None,
            rotate_pages: BTreeMap::new(),
            page_overrides: BTreeMap::new(),
        }
    }
}

/// Document-level Layer 2 feature gate classification derived from
/// [`CleanOptions`]. One field per feature that activates Layer 2 on its own.
/// `protect_figures` and dewarp deliberately never classify here: protection
/// alone must not activate Layer 2, and dewarp gates through
/// [`CleanOptions::is_dewarp_enabled`]. The GUI mirrors this gate minus
/// `despeckle` in `protectFigures.enabledWhen` (gui/dist/settings.js), whose
/// vocabulary is pinned by `gui/tests/option_boundary.test.mjs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Layer2FeatureFlags {
    /// Background whitening; strength does not gate activation.
    whiten: bool,
    /// Ink darkening; strength does not gate activation.
    darken_ink: bool,
    /// Text readability enhancement, active only with `enhance_strength > 0`.
    enhance_text: bool,
    /// Speckle removal.
    despeckle: bool,
    /// Super resolution.
    super_res: bool,
}

impl Layer2FeatureFlags {
    /// Return `true` when any document-level Layer 2 feature is enabled.
    /// Exhaustive destructuring mirrors the classification site so a flag
    /// added there cannot silently skip this gate aggregation.
    fn any_enabled(self) -> bool {
        let Self {
            whiten,
            darken_ink,
            enhance_text,
            despeckle,
            super_res,
        } = self;
        whiten || darken_ink || enhance_text || despeckle || super_res
    }
}

/// Document-level Layer 1 feature gate classification derived from
/// [`CleanOptions`]. Per-page `content_box` overrides gate directly in
/// [`CleanOptions::is_layer1_enabled`] and never classify here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Layer1FeatureFlags {
    /// Skew correction.
    deskew: bool,
    /// Border cropping.
    crop_border: bool,
    /// Margin unification.
    unify_margins: bool,
}

impl Layer1FeatureFlags {
    /// Return `true` when any document-level Layer 1 feature is enabled.
    fn any_enabled(self) -> bool {
        let Self {
            deskew,
            crop_border,
            unify_margins,
        } = self;
        deskew || crop_border || unify_margins
    }
}

impl CleanOptions {
    /// Validate numeric bounds, 1-based keys, normalized content boxes, and dewarp meshes.
    pub fn validate(&self) -> Result<()> {
        if !self.whiten_strength.is_finite() || !(0.0..=1.0).contains(&self.whiten_strength) {
            return Err(PdfukeiError::InvalidWhitenStrength(self.whiten_strength));
        }
        if !self.ink_strength.is_finite() || !(0.0..=1.0).contains(&self.ink_strength) {
            return Err(PdfukeiError::InvalidInkStrength(self.ink_strength));
        }
        if !self.enhance_strength.is_finite() || !(0.0..=1.0).contains(&self.enhance_strength) {
            return Err(PdfukeiError::InvalidEnhanceStrength(self.enhance_strength));
        }
        if !self.dpi.is_finite() || !(72.0..=600.0).contains(&self.dpi) {
            return Err(PdfukeiError::InvalidCleanDpi(self.dpi));
        }
        validate_dewarp_depth(self.dewarp_depth)?;
        if self.rotate_pages.contains_key(&0) {
            return Err(PdfukeiError::ZeroPageNumber {
                flag: "--rotate-pages",
            });
        }
        if self.page_overrides.contains_key(&0) {
            return Err(PdfukeiError::ZeroPageNumber {
                flag: "clean_page_overrides",
            });
        }
        for ov in self.page_overrides.values() {
            if let Some(rect) = ov.content_box {
                rect.validate()?;
            }
            if let Some(mesh) = &ov.dewarp_mesh {
                mesh.validate()?;
            }
        }
        Ok(())
    }

    /// Resolve the effective dewarping mode for 1-based output page `out_num`.
    ///
    /// Precedence: `no_clean` / `clean-mode-pages P:off` > `dewarp-pages P:off` >
    /// manual `--dewarp-mesh P:...` > auto `--dewarp` / `dewarp-pages P:auto`.
    pub fn effective_dewarp_mode(&self, out_num: usize) -> DewarpMode {
        let ov = self.page_overrides.get(&out_num);
        if ov.is_some_and(|o| {
            o.skips_layer2() || matches!(o.dewarp_mode, Some(PageDewarpOverride::Off))
        }) {
            return DewarpMode::Off;
        }
        if ov.is_some_and(|o| o.dewarp_mesh.is_some()) {
            return DewarpMode::Manual;
        }
        if self.dewarp
            || ov.is_some_and(|o| matches!(o.dewarp_mode, Some(PageDewarpOverride::Auto)))
        {
            return DewarpMode::Auto;
        }
        DewarpMode::Off
    }

    /// Return `true` when page `out_num` (1-based) has an active dewarp mode (`Auto` or `Manual`).
    pub fn has_page_dewarp(&self, out_num: usize) -> bool {
        self.effective_dewarp_mode(out_num) != DewarpMode::Off
    }

    /// Return `true` when page `out_num` (1-based) was explicitly targeted by any dewarp option
    /// (`--dewarp`, `--dewarp-mesh P:...`, or `--dewarp-pages P:...`).
    pub fn has_explicit_dewarp_intent(&self, out_num: usize) -> bool {
        self.dewarp
            || self
                .page_overrides
                .get(&out_num)
                .is_some_and(|o| o.dewarp_mesh.is_some() || o.dewarp_mode.is_some())
    }

    /// Return `true` when any document-level or per-page dewarp setting is active.
    pub fn is_dewarp_enabled(&self) -> bool {
        self.dewarp
            || self
                .page_overrides
                .values()
                .any(|ov| ov.dewarp_mesh.is_some() || ov.dewarp_mode.is_some())
    }

    /// Classify every field of these options into the document-level Layer 2
    /// feature gate. Exhaustive destructuring intentionally fails to compile
    /// when a new field is added until its Layer 2 activation role is decided
    /// here (same protection as [`CleanOptions::fingerprint`]).
    fn layer2_feature_flags(&self) -> Layer2FeatureFlags {
        let CleanOptions {
            auto_rotate: _,
            adaptive_gutter: _,
            deskew: _,
            crop_border: _,
            unify_margins: _,
            margin_mode: _,
            whiten,
            whiten_strength: _,
            darken_ink,
            ink_strength: _,
            enhance_text,
            enhance_strength,
            protect_figures: _,
            despeckle,
            mode: _,
            dpi: _,
            dewarp: _,
            dewarp_depth: _,
            super_res,
            super_res_model_dir: _,
            rotate_pages: _,
            page_overrides: _,
        } = self;
        Layer2FeatureFlags {
            whiten: *whiten,
            darken_ink: *darken_ink,
            enhance_text: *enhance_text && *enhance_strength > 0.0,
            despeckle: *despeckle,
            super_res: *super_res,
        }
    }

    /// Return `true` when any document-level non-dewarp Layer 2 feature is enabled.
    fn layer2_document_features_enabled(&self) -> bool {
        self.layer2_feature_flags().any_enabled()
    }

    /// Return `true` when page `out_num` (1-based) requires Layer 2 rasterization regardless of dewarp.
    pub fn page_needs_layer2_without_dewarp(&self, out_num: usize) -> bool {
        let ov = self.page_overrides.get(&out_num);
        if ov.is_some_and(PageCleanOverride::skips_layer2) {
            return false;
        }
        self.layer2_document_features_enabled()
            || ov.is_some_and(|o| o.mode.is_some_and(PageCleanModeOverride::enables_layer2))
    }

    /// Return `true` when page `out_num` (1-based) is guaranteed to be replaced by Layer 2
    /// (excludes auto dewarp, which may fall back losslessly to `FlatSkipped`).
    pub fn page_guaranteed_layer2(&self, out_num: usize) -> bool {
        self.page_needs_layer2_without_dewarp(out_num)
            || matches!(self.effective_dewarp_mode(out_num), DewarpMode::Manual)
    }

    /// Return `true` when page `out_num` (1-based) may require Layer 2 rasterization/re-encoding.
    pub fn page_needs_layer2(&self, out_num: usize) -> bool {
        self.page_guaranteed_layer2(out_num)
            || matches!(self.effective_dewarp_mode(out_num), DewarpMode::Auto)
    }

    /// Classify every field of these options into the document-level Layer 1
    /// feature gate. Exhaustive destructuring intentionally fails to compile
    /// when a new field is added until its Layer 1 activation role is decided
    /// here (same protection as [`CleanOptions::fingerprint`]).
    fn layer1_feature_flags(&self) -> Layer1FeatureFlags {
        let CleanOptions {
            auto_rotate: _,
            adaptive_gutter: _,
            deskew,
            crop_border,
            unify_margins,
            margin_mode: _,
            whiten: _,
            whiten_strength: _,
            darken_ink: _,
            ink_strength: _,
            enhance_text: _,
            enhance_strength: _,
            protect_figures: _,
            despeckle: _,
            mode: _,
            dpi: _,
            dewarp: _,
            dewarp_depth: _,
            super_res: _,
            super_res_model_dir: _,
            rotate_pages: _,
            page_overrides: _,
        } = self;
        Layer1FeatureFlags {
            deskew: *deskew,
            crop_border: *crop_border,
            unify_margins: *unify_margins,
        }
    }

    /// Return `true` when lossless Layer 1 geometry composition is active.
    pub fn is_layer1_enabled(&self) -> bool {
        self.layer1_feature_flags().any_enabled()
            || self
                .page_overrides
                .values()
                .any(|o| o.content_box.is_some())
    }

    /// Return `true` when opt-in Layer 2 background whitening/ink darkening/despeckle/dewarp is active.
    pub fn is_layer2_enabled(&self) -> bool {
        self.layer2_document_features_enabled()
            || self.is_dewarp_enabled()
            || self
                .page_overrides
                .values()
                .any(|o| o.mode.is_some_and(PageCleanModeOverride::enables_layer2))
    }

    /// Return `true` when any clean feature (orientation, gutter, Layer 1, or Layer 2) is enabled.
    pub fn is_any_enabled(&self) -> bool {
        self.auto_rotate
            || self.adaptive_gutter
            || !self.rotate_pages.is_empty()
            || self.is_layer1_enabled()
            || self.is_layer2_enabled()
    }
}

impl CleanOptions {
    /// Feed the canonical split/clean fingerprint representation of these
    /// options. Exhaustive destructuring intentionally fails to compile when a
    /// new field is added until it is included here.
    pub(crate) fn fingerprint(&self, h: &mut Sha256) {
        let CleanOptions {
            auto_rotate,
            adaptive_gutter,
            deskew,
            crop_border,
            unify_margins,
            margin_mode,
            whiten,
            whiten_strength,
            darken_ink,
            ink_strength,
            enhance_text,
            enhance_strength,
            protect_figures,
            despeckle,
            mode,
            dpi,
            dewarp,
            dewarp_depth,
            super_res,
            super_res_model_dir: _,
            rotate_pages,
            page_overrides,
        } = self;
        for flag in [
            *auto_rotate,
            *adaptive_gutter,
            *deskew,
            *crop_border,
            *unify_margins,
            *whiten,
            *darken_ink,
            *enhance_text,
            *protect_figures,
            *despeckle,
            *dewarp,
            *super_res,
        ] {
            digest_bool(h, flag);
        }
        digest_str(h, margin_mode.as_str());
        digest_f64(h, *whiten_strength);
        digest_f64(h, *ink_strength);
        digest_f64(h, *enhance_strength);
        digest_str(h, mode.as_str());
        digest_f64(h, f64::from(*dpi));
        digest_f64(h, *dewarp_depth);
        for (&page, rotation) in rotate_pages {
            h.update((page as u64).to_le_bytes());
            h.update(rotation.degrees().to_le_bytes());
        }
        for (&page, ov) in page_overrides {
            h.update((page as u64).to_le_bytes());
            match ov.content_box {
                Some(rect) => {
                    h.update([1]);
                    for value in [rect.x0, rect.y0, rect.x1, rect.y1] {
                        digest_f64(h, value);
                    }
                }
                None => h.update([0]),
            }
            digest_bool(h, ov.no_clean);
            match ov.mode {
                Some(mode) => {
                    h.update([1]);
                    digest_str(h, mode.as_str());
                }
                None => h.update([0]),
            }
            match &ov.dewarp_mesh {
                Some(mesh) => {
                    h.update([1]);
                    h.update((mesh.top_pts.len() as u64).to_le_bytes());
                    for [x, y] in &mesh.top_pts {
                        digest_f64(h, *x);
                        digest_f64(h, *y);
                    }
                    h.update((mesh.bottom_pts.len() as u64).to_le_bytes());
                    for [x, y] in &mesh.bottom_pts {
                        digest_f64(h, *x);
                        digest_f64(h, *y);
                    }
                    digest_f64(h, mesh.depth_perception);
                }
                None => h.update([0]),
            }
            match ov.dewarp_mode {
                Some(dm) => {
                    h.update([1]);
                    digest_str(h, dm.as_str());
                }
                None => h.update([0]),
            }
        }
    }
}

/// Detected color classification for Layer 2 auto mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorClass {
    Gray,
    Color,
}

/// Reason why clean processing was skipped on a specific output page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanSkipReason {
    Annotations,
    UserOverride,
    UserUnit,
}

/// Per-output-page scan-cleanup telemetry DTO (`camelCase`; CLI converts keys to `snake_case`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanPageDto {
    pub output_page_number: usize,
    pub source_input_page: usize,
    pub skew_deg: f64,
    pub content_box: Option<[f64; 4]>,
    pub detected_color_space: Option<ColorClass>,
    pub effective_clean_mode: Option<CleanMode>,
    pub skipped_reason: Option<CleanSkipReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dewarp_status: Option<DewarpStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dewarp_curvature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dewarp_mesh: Option<DewarpMesh>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink_black_point: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink_applied: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub figure_protected_ratio: Option<f64>,
}

/// Document-level scan-cleanup telemetry DTO (`camelCase`; CLI converts keys to `snake_case`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanSummaryDto {
    pub layer1_enabled: bool,
    pub layer2_enabled: bool,
    pub pages: Vec<CleanPageDto>,
}

impl CleanSummaryDto {
    /// Convert into snake_case JSON matching the CLI `--dry-run --format json` contract.
    pub fn to_json(&self) -> serde_json::Value {
        crate::json_contract::snake_case_keys(
            serde_json::to_value(self).expect("CleanSummaryDto is serializable"),
        )
    }
}

/// Result of running scan-cleanup steps on a split document.
#[derive(Debug, Clone, PartialEq)]
pub struct CleanReport {
    pub summary: CleanSummaryDto,
    pub warnings: Vec<String>,
}

impl CleanPageDto {
    /// Construct a zeroed telemetry DTO for `layout`.
    ///
    /// Intentional-default paths only: pass-through reports, the `merge_clean_reports`
    /// fallback when Layer 1 produced no page DTO, and the Layer 1 empty DTO for
    /// dewarp-applied pages. All telemetry-producing paths build a full struct
    /// literal so adding a field forces an explicit decision there (E0063).
    pub(crate) fn empty(layout: &crate::splitter::OutputPageLayout) -> Self {
        Self {
            output_page_number: layout.output_page_number,
            source_input_page: layout.source_input_page,
            skew_deg: 0.0,
            content_box: None,
            detected_color_space: None,
            effective_clean_mode: None,
            skipped_reason: None,
            dewarp_status: None,
            dewarp_curvature: None,
            dewarp_mesh: None,
            ink_black_point: None,
            ink_applied: None,
            figure_protected_ratio: None,
        }
    }
}

/// Build a summary report when only pre-layer flags (e.g. `--auto-rotate`,
/// `--rotate-pages`, `--adaptive-gutter`) are active without Layer 1/2 composition.
pub(crate) fn build_pass_through_clean_report(
    output_layout: &[crate::splitter::OutputPageLayout],
) -> CleanReport {
    // Intentional defaults: pre-layer flags (auto-rotate / rotate-pages /
    // adaptive-gutter) emit one zeroed telemetry page per output page.
    let pages = output_layout.iter().map(CleanPageDto::empty).collect();
    CleanReport {
        summary: CleanSummaryDto {
            layer1_enabled: false,
            layer2_enabled: false,
            pages,
        },
        warnings: Vec::new(),
    }
}

/// Merge Layer 1 and Layer 2 clean reports into a single output-page report.
///
/// Layer 1 contributes geometry telemetry (`skew_deg`, `content_box`) and Layer 2
/// contributes color/encoding telemetry (`detected_color_space`, `effective_clean_mode`).
pub(crate) fn merge_clean_reports(
    layer1: Option<CleanReport>,
    layer2: Option<CleanReport>,
    output_layout: &[crate::splitter::OutputPageLayout],
) -> Option<CleanReport> {
    if layer1.is_none() && layer2.is_none() {
        return None;
    }
    let l1_pages = layer1.as_ref().map(|r| r.summary.pages.as_slice());
    let l2_pages = layer2.as_ref().map(|r| r.summary.pages.as_slice());
    let page_count = output_layout.len();
    let mut pages = Vec::with_capacity(page_count);
    let mut warnings = Vec::new();
    for report in [layer1.as_ref(), layer2.as_ref()].into_iter().flatten() {
        warnings.extend(report.warnings.iter().cloned());
    }
    for (idx, layout) in output_layout.iter().enumerate() {
        let mut page = l1_pages
            .and_then(|pages| pages.get(idx))
            .cloned()
            // Intentional defaults: no Layer 1 DTO exists for this page.
            .unwrap_or_else(|| CleanPageDto::empty(layout));
        if let Some(l2_page) = l2_pages.and_then(|pages| pages.get(idx))
            && l2_page.output_page_number == page.output_page_number
        {
            // Exhaustive destructuring: adding a CleanPageDto field fails here
            // (E0027) until its merge rule below is decided.
            let CleanPageDto {
                output_page_number: _,
                source_input_page: _,
                skew_deg: l2_skew_deg,
                content_box: l2_content_box,
                detected_color_space: l2_detected_color_space,
                effective_clean_mode: l2_effective_clean_mode,
                skipped_reason: l2_skipped_reason,
                dewarp_status: l2_dewarp_status,
                dewarp_curvature: l2_dewarp_curvature,
                dewarp_mesh: l2_dewarp_mesh,
                ink_black_point: l2_ink_black_point,
                ink_applied: l2_ink_applied,
                figure_protected_ratio: l2_figure_protected_ratio,
            } = l2_page;
            let CleanPageDto {
                output_page_number,
                source_input_page,
                skew_deg,
                content_box,
                // Always overwritten by Layer 2, so the Layer 1 values are unused.
                detected_color_space: _,
                effective_clean_mode: _,
                skipped_reason,
                dewarp_status,
                dewarp_curvature,
                dewarp_mesh,
                ink_black_point,
                ink_applied,
                figure_protected_ratio,
            } = page;
            page = CleanPageDto {
                output_page_number,
                source_input_page,
                // Layer 1 owns page geometry unless Layer 2 actually measured
                // a non-zero skew or explicit content box.
                skew_deg: if *l2_skew_deg != 0.0 {
                    *l2_skew_deg
                } else {
                    skew_deg
                },
                content_box: (*l2_content_box).or(content_box),
                // Layer 2 owns color/encoding telemetry (always overwrites,
                // even with None).
                detected_color_space: *l2_detected_color_space,
                effective_clean_mode: *l2_effective_clean_mode,
                // Skip reason is Layer 1 priority.
                skipped_reason: skipped_reason.or(*l2_skipped_reason),
                // Dewarp, ink, and figure telemetry are Layer 2 priority.
                dewarp_status: (*l2_dewarp_status).or(dewarp_status),
                dewarp_curvature: (*l2_dewarp_curvature).or(dewarp_curvature),
                dewarp_mesh: l2_dewarp_mesh.clone().or(dewarp_mesh),
                ink_black_point: (*l2_ink_black_point).or(ink_black_point),
                ink_applied: (*l2_ink_applied).or(ink_applied),
                figure_protected_ratio: (*l2_figure_protected_ratio).or(figure_protected_ratio),
            };
        }
        pages.push(page);
    }
    Some(CleanReport {
        summary: CleanSummaryDto {
            layer1_enabled: layer1.as_ref().is_some_and(|r| r.summary.layer1_enabled),
            layer2_enabled: layer2.as_ref().is_some_and(|r| r.summary.layer2_enabled),
            pages,
        },
        warnings,
    })
}

/// Parse `--rotate-pages` items (`"<1-based page>:<deg>"` where `deg % 90 == 0`).
pub fn parse_rotate_pages(raw: &[String]) -> Result<BTreeMap<usize, Rotation>> {
    let mut map = BTreeMap::new();
    for entry in raw {
        let invalid = || PdfukeiError::InvalidRotatePageSpec(entry.clone());
        let token = entry.trim();
        let Some((page_str, deg_str)) = token.split_once(':') else {
            return Err(invalid());
        };
        let page: usize = page_str.trim().parse().map_err(|_| invalid())?;
        if page == 0 {
            return Err(PdfukeiError::ZeroPageNumber {
                flag: "--rotate-pages",
            });
        }
        let deg: i64 = deg_str.trim().parse().map_err(|_| invalid())?;
        if deg.rem_euclid(90) != 0 {
            return Err(invalid());
        }
        let rot = Rotation::from_degrees(deg);
        if map.insert(page, rot).is_some() {
            return Err(invalid());
        }
    }
    Ok(map)
}

/// Parse `--content-box` arguments (`"<1-based page>:<x0>,<y0>,<x1>,<y1>"` with `;` separators).
pub fn parse_content_boxes(raw: &[String]) -> Result<BTreeMap<usize, NormalizedRect>> {
    let mut map = BTreeMap::new();
    for arg in raw {
        for part in arg.split(';') {
            let token = part.trim();
            if token.is_empty() {
                return Err(PdfukeiError::InvalidContentBoxSpec(arg.clone()));
            }
            let invalid = || PdfukeiError::InvalidContentBoxSpec(part.to_string());
            let Some((page_str, coords_str)) = token.split_once(':') else {
                return Err(invalid());
            };
            let page: usize = page_str.trim().parse().map_err(|_| invalid())?;
            if page == 0 {
                return Err(PdfukeiError::ZeroPageNumber {
                    flag: "--content-box",
                });
            }
            let coords: Vec<&str> = coords_str.split(',').collect();
            if coords.len() != 4 {
                return Err(invalid());
            }
            let parse_coord = |s: &str| s.trim().parse::<f64>().map_err(|_| invalid());
            let rect = NormalizedRect {
                x0: parse_coord(coords[0])?,
                y0: parse_coord(coords[1])?,
                x1: parse_coord(coords[2])?,
                y1: parse_coord(coords[3])?,
            };
            rect.validate().map_err(|_| invalid())?;
            if map.insert(page, rect).is_some() {
                return Err(invalid());
            }
        }
    }
    Ok(map)
}

/// Shared parser for page-keyed enum overrides (`"<1-based page>:<mode>"` tokens).
fn parse_page_overrides<T: FromStr + PartialEq + Copy>(
    raw: &[String],
    zero_flag: &'static str,
    invalid: fn(String) -> PdfukeiError,
) -> Result<BTreeMap<usize, T>> {
    let mut map = BTreeMap::new();
    for entry in raw {
        for token in entry.split(',') {
            let token = token.trim();
            if token.is_empty() {
                return Err(invalid(entry.clone()));
            }
            let Some((page_str, mode_str)) = token.split_once(':') else {
                return Err(invalid(token.to_string()));
            };
            let page: usize = page_str
                .trim()
                .parse()
                .map_err(|_| invalid(token.to_string()))?;
            if page == 0 {
                return Err(PdfukeiError::ZeroPageNumber { flag: zero_flag });
            }
            let mode = mode_str
                .trim()
                .parse::<T>()
                .map_err(|_| invalid(token.to_string()))?;
            if let Some(prev) = map.insert(page, mode)
                && prev != mode
            {
                return Err(invalid(token.to_string()));
            }
        }
    }
    Ok(map)
}

/// Parse `--clean-mode-pages` items (`"<1-based page>:<auto|gray|mono|off>"`).
///
/// Duplicate entries for the same page are accepted only when they agree;
/// conflicting modes for the same page are rejected.
pub fn parse_clean_mode_pages(raw: &[String]) -> Result<BTreeMap<usize, PageCleanModeOverride>> {
    parse_page_overrides(
        raw,
        "--clean-mode-pages",
        PdfukeiError::InvalidCleanModePageSpec,
    )
}

/// Parse `--dewarp-pages` items (`"<1-based page>:<auto|off>"`).
///
/// Duplicate entries for the same page are accepted only when they agree;
/// conflicting modes for the same page are rejected.
pub fn parse_dewarp_pages(raw: &[String]) -> Result<BTreeMap<usize, PageDewarpOverride>> {
    parse_page_overrides(raw, "--dewarp-pages", PdfukeiError::InvalidDewarpPageSpec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rotate_pages_accepts_valid_multiples_and_negative_angles() {
        let map =
            parse_rotate_pages(&["1:90".to_string(), "3:-90".to_string(), "5:180".to_string()])
                .unwrap();
        assert_eq!(map.get(&1), Some(&Rotation::Deg90));
        assert_eq!(map.get(&3), Some(&Rotation::Deg270));
        assert_eq!(map.get(&5), Some(&Rotation::Deg180));
    }

    #[test]
    fn parse_rotate_pages_rejects_zero_non_multiple_and_duplicates() {
        assert!(matches!(
            parse_rotate_pages(&["0:90".to_string()]),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--rotate-pages"
            })
        ));
        assert!(matches!(
            parse_rotate_pages(&["1:45".to_string()]),
            Err(PdfukeiError::InvalidRotatePageSpec(_))
        ));
        assert!(matches!(
            parse_rotate_pages(&["1:90".to_string(), "1:180".to_string()]),
            Err(PdfukeiError::InvalidRotatePageSpec(_))
        ));
        assert!(matches!(
            parse_rotate_pages(&["1".to_string()]),
            Err(PdfukeiError::InvalidRotatePageSpec(_))
        ));
        assert!(matches!(
            parse_rotate_pages(&["abc:90".to_string()]),
            Err(PdfukeiError::InvalidRotatePageSpec(_))
        ));
    }

    #[test]
    fn clean_options_validation_and_predicates() {
        let opts = CleanOptions::default();
        assert!(opts.validate().is_ok());
        assert!(!opts.is_any_enabled());

        let bad_strength = CleanOptions {
            whiten_strength: 1.1,
            ..Default::default()
        };
        assert!(matches!(
            bad_strength.validate(),
            Err(PdfukeiError::InvalidWhitenStrength(_))
        ));

        let bad_dpi = CleanOptions {
            dpi: 71.0,
            ..Default::default()
        };
        assert!(matches!(
            bad_dpi.validate(),
            Err(PdfukeiError::InvalidCleanDpi(_))
        ));

        let mut zero_rot = CleanOptions::default();
        zero_rot.rotate_pages.insert(0, Rotation::Deg90);
        assert!(matches!(
            zero_rot.validate(),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--rotate-pages"
            })
        ));

        let mut bad_box = CleanOptions::default();
        bad_box.page_overrides.insert(
            1,
            PageCleanOverride {
                content_box: Some(NormalizedRect {
                    x0: 0.6,
                    y0: 0.1,
                    x1: 0.5,
                    y1: 0.9,
                }),
                ..Default::default()
            },
        );
        assert!(matches!(
            bad_box.validate(),
            Err(PdfukeiError::InvalidContentBoxSpec(_))
        ));

        assert_eq!(
            "keep-size".parse::<MarginMode>().unwrap(),
            MarginMode::KeepSize
        );
        assert!("letter".parse::<MarginMode>().is_err());
        assert_eq!("mono".parse::<CleanMode>().unwrap(), CleanMode::Mono);
        assert!("color".parse::<CleanMode>().is_err());
        assert_eq!(
            "off".parse::<PageCleanModeOverride>().unwrap(),
            PageCleanModeOverride::Off
        );
    }

    #[test]
    fn parse_content_boxes_supports_semicolons_and_rejects_invalid_inputs() {
        let map = parse_content_boxes(&[
            "1:0.05,0.05,0.95,0.95;2:0.1,0.2,0.9,0.8".to_string(),
            "4:0.0,0.0,1.0,1.0".to_string(),
        ])
        .unwrap();
        assert_eq!(
            map.get(&1),
            Some(&NormalizedRect {
                x0: 0.05,
                y0: 0.05,
                x1: 0.95,
                y1: 0.95
            })
        );
        assert_eq!(
            map.get(&2),
            Some(&NormalizedRect {
                x0: 0.1,
                y0: 0.2,
                x1: 0.9,
                y1: 0.8
            })
        );
        assert_eq!(map.len(), 3);

        assert!(matches!(
            parse_content_boxes(&["0:0.1,0.1,0.9,0.9".to_string()]),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--content-box"
            })
        ));
        for bad in [
            "1:0.8,0.1,0.2,0.9",
            "1:0.1,0.1,1.2,0.9",
            "1:0.1,0.2,0.9",
            "1:bad",
            "1",
            "",
            "1:0.1,0.1,0.9,0.9;1:0.2,0.2,0.8,0.8",
        ] {
            assert!(
                matches!(
                    parse_content_boxes(&[bad.to_string()]),
                    Err(PdfukeiError::InvalidContentBoxSpec(_))
                ),
                "expected InvalidContentBoxSpec for `{bad}`"
            );
        }
    }

    #[test]
    fn parse_clean_mode_pages_accepts_modes_and_rejects_invalid_specs() {
        let map =
            parse_clean_mode_pages(&["1:mono,2:auto".to_string(), "3:off,4:gray".to_string()])
                .unwrap();
        assert_eq!(map.get(&1), Some(&PageCleanModeOverride::Mono));
        assert_eq!(map.get(&2), Some(&PageCleanModeOverride::Auto));
        assert_eq!(map.get(&3), Some(&PageCleanModeOverride::Off));
        assert_eq!(map.get(&4), Some(&PageCleanModeOverride::Gray));

        // Identical duplicate is allowed; conflicting duplicate is rejected.
        assert!(parse_clean_mode_pages(&["1:mono".to_string(), "1:mono".to_string()]).is_ok());
        assert!(matches!(
            parse_clean_mode_pages(&["1:mono".to_string(), "1:gray".to_string()]),
            Err(PdfukeiError::InvalidCleanModePageSpec(_))
        ));
        assert!(matches!(
            parse_clean_mode_pages(&["0:mono".to_string()]),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--clean-mode-pages"
            })
        ));
        for bad in ["1:invalid", "1", "abc:mono", ""] {
            assert!(
                matches!(
                    parse_clean_mode_pages(&[bad.to_string()]),
                    Err(PdfukeiError::InvalidCleanModePageSpec(_))
                ),
                "expected InvalidCleanModePageSpec for `{bad}`"
            );
        }
    }

    #[test]
    fn empty_clean_page_dto_matches_legacy_literal_and_supports_overrides() {
        let layout = crate::splitter::OutputPageLayout {
            output_page_number: 3,
            source_input_page: 7,
            crop_box: crate::geometry::PdfRect::new(0.0, 0.0, 100.0, 200.0),
            rotation: crate::geometry::Rotation::Deg90,
        };
        let legacy = CleanPageDto {
            output_page_number: 3,
            source_input_page: 7,
            skew_deg: 0.0,
            content_box: None,
            detected_color_space: None,
            effective_clean_mode: None,
            skipped_reason: None,
            dewarp_status: None,
            dewarp_curvature: None,
            dewarp_mesh: None,
            ink_black_point: None,
            ink_applied: None,
            figure_protected_ratio: None,
        };
        let empty = CleanPageDto::empty(&layout);
        assert_eq!(empty, legacy);
        assert_eq!(
            serde_json::to_value(&empty).unwrap(),
            serde_json::to_value(&legacy).unwrap()
        );
        // Optional dewarp/ink keys stay omitted when None.
        let value = serde_json::to_value(&empty).unwrap();
        assert!(value.get("dewarpStatus").is_none());
        assert!(value.get("inkBlackPoint").is_none());

        let mut skipped = CleanPageDto::empty(&layout);
        skipped.skipped_reason = Some(CleanSkipReason::UserOverride);
        assert_eq!(
            serde_json::to_value(&skipped).unwrap(),
            serde_json::to_value(CleanPageDto {
                skipped_reason: Some(CleanSkipReason::UserOverride),
                ..legacy.clone()
            })
            .unwrap()
        );

        let mut processed = CleanPageDto::empty(&layout);
        processed.skew_deg = -1.25;
        processed.content_box = Some([0.1, 0.2, 0.9, 0.8]);
        processed.detected_color_space = Some(ColorClass::Gray);
        processed.effective_clean_mode = Some(CleanMode::Gray);
        processed.ink_black_point = Some(140);
        processed.ink_applied = Some(true);
        processed.figure_protected_ratio = Some(0.0537);
        let json = serde_json::to_value(&processed).unwrap();
        assert_eq!(json["skewDeg"], -1.25);
        assert_eq!(json["detectedColorSpace"], "gray");
        assert_eq!(json["inkApplied"], true);
    }

    #[test]
    fn clean_summary_dto_converts_to_snake_case_json() {
        let dto = CleanSummaryDto {
            layer1_enabled: true,
            layer2_enabled: false,
            pages: vec![CleanPageDto {
                output_page_number: 1,
                source_input_page: 2,
                skew_deg: -1.25,
                content_box: Some([0.05, 0.04, 0.95, 0.96]),
                detected_color_space: Some(ColorClass::Gray),
                effective_clean_mode: None,
                skipped_reason: Some(CleanSkipReason::Annotations),
                dewarp_status: None,
                dewarp_curvature: None,
                dewarp_mesh: None,
                ink_black_point: Some(140),
                ink_applied: Some(true),
                figure_protected_ratio: Some(0.0537),
            }],
        };
        let json = dto.to_json();
        assert_eq!(json["layer1_enabled"], true);
        assert_eq!(json["layer2_enabled"], false);
        assert_eq!(json["pages"][0]["output_page_number"], 1);
        assert_eq!(json["pages"][0]["source_input_page"], 2);
        assert_eq!(json["pages"][0]["skew_deg"], -1.25);
        assert_eq!(json["pages"][0]["detected_color_space"], "gray");
        assert_eq!(json["pages"][0]["skipped_reason"], "annotations");
        assert_eq!(json["pages"][0]["ink_black_point"], 140);
        assert_eq!(json["pages"][0]["ink_applied"], true);
        assert_eq!(json["pages"][0]["figure_protected_ratio"], 0.0537);
    }

    fn merge_test_layout(
        output_page_number: usize,
        source_input_page: usize,
    ) -> crate::splitter::OutputPageLayout {
        crate::splitter::OutputPageLayout {
            output_page_number,
            source_input_page,
            crop_box: crate::geometry::PdfRect::new(0.0, 0.0, 100.0, 200.0),
            rotation: crate::geometry::Rotation::Deg0,
        }
    }

    #[test]
    fn merge_clean_reports_merges_layer1_and_layer2_with_field_priority() {
        let layouts = vec![
            merge_test_layout(1, 10),
            merge_test_layout(2, 20),
            merge_test_layout(3, 30),
        ];
        let mesh = DewarpMesh::identity();

        // Page 1: both layers populate every field -> L2 overrides except
        // skipped_reason (L1 priority) and base page identity (L1 priority).
        let l1_page1 = CleanPageDto {
            output_page_number: 1,
            source_input_page: 10,
            skew_deg: -1.25,
            content_box: Some([0.1, 0.1, 0.9, 0.9]),
            detected_color_space: Some(ColorClass::Gray),
            effective_clean_mode: Some(CleanMode::Gray),
            skipped_reason: Some(CleanSkipReason::UserOverride),
            dewarp_status: Some(DewarpStatus::FlatSkipped),
            dewarp_curvature: Some(0.11),
            dewarp_mesh: Some(mesh.clone()),
            ink_black_point: Some(100),
            ink_applied: Some(false),
            figure_protected_ratio: Some(0.2),
        };
        let l2_page1 = CleanPageDto {
            output_page_number: 1,
            source_input_page: 99,
            skew_deg: 2.5,
            content_box: Some([0.2, 0.2, 0.8, 0.8]),
            detected_color_space: Some(ColorClass::Color),
            effective_clean_mode: Some(CleanMode::Mono),
            skipped_reason: Some(CleanSkipReason::Annotations),
            dewarp_status: Some(DewarpStatus::Applied),
            dewarp_curvature: Some(0.33),
            dewarp_mesh: Some(mesh.clone()),
            ink_black_point: Some(50),
            ink_applied: Some(true),
            figure_protected_ratio: Some(0.4),
        };
        let expected_page1 = CleanPageDto {
            output_page_number: 1,
            source_input_page: 10,
            skew_deg: 2.5,
            content_box: Some([0.2, 0.2, 0.8, 0.8]),
            detected_color_space: Some(ColorClass::Color),
            effective_clean_mode: Some(CleanMode::Mono),
            skipped_reason: Some(CleanSkipReason::UserOverride),
            dewarp_status: Some(DewarpStatus::Applied),
            dewarp_curvature: Some(0.33),
            dewarp_mesh: Some(mesh.clone()),
            ink_black_point: Some(50),
            ink_applied: Some(true),
            figure_protected_ratio: Some(0.4),
        };

        // Page 2: L2 has defaults only -> geometry/skip/dewarp/ink/figure fall
        // back to L1, while L2 color/mode still overwrite with None.
        let l1_page2 = CleanPageDto {
            output_page_number: 2,
            source_input_page: 20,
            skew_deg: 1.5,
            content_box: Some([0.05, 0.05, 0.95, 0.95]),
            detected_color_space: Some(ColorClass::Color),
            effective_clean_mode: Some(CleanMode::Auto),
            skipped_reason: Some(CleanSkipReason::UserUnit),
            dewarp_status: Some(DewarpStatus::Skipped),
            dewarp_curvature: Some(0.44),
            dewarp_mesh: Some(mesh.clone()),
            ink_black_point: Some(90),
            ink_applied: Some(false),
            figure_protected_ratio: Some(0.3),
        };
        let l2_page2 = CleanPageDto {
            output_page_number: 2,
            source_input_page: 77,
            skew_deg: 0.0,
            content_box: None,
            detected_color_space: None,
            effective_clean_mode: None,
            skipped_reason: Some(CleanSkipReason::Annotations),
            dewarp_status: None,
            dewarp_curvature: None,
            dewarp_mesh: None,
            ink_black_point: None,
            ink_applied: None,
            figure_protected_ratio: None,
        };
        let expected_page2 = CleanPageDto {
            output_page_number: 2,
            source_input_page: 20,
            skew_deg: 1.5,
            content_box: Some([0.05, 0.05, 0.95, 0.95]),
            detected_color_space: None,
            effective_clean_mode: None,
            skipped_reason: Some(CleanSkipReason::UserUnit),
            dewarp_status: Some(DewarpStatus::Skipped),
            dewarp_curvature: Some(0.44),
            dewarp_mesh: Some(mesh.clone()),
            ink_black_point: Some(90),
            ink_applied: Some(false),
            figure_protected_ratio: Some(0.3),
        };

        // Page 3: no L1 page -> layout identity defaults merged with L2.
        let l2_page3 = CleanPageDto {
            output_page_number: 3,
            source_input_page: 88,
            skew_deg: 3.0,
            content_box: Some([0.0, 0.0, 1.0, 1.0]),
            detected_color_space: Some(ColorClass::Gray),
            effective_clean_mode: Some(CleanMode::Gray),
            skipped_reason: Some(CleanSkipReason::Annotations),
            dewarp_status: Some(DewarpStatus::FlatSkipped),
            dewarp_curvature: Some(0.55),
            dewarp_mesh: Some(mesh.clone()),
            ink_black_point: Some(70),
            ink_applied: Some(true),
            figure_protected_ratio: Some(0.6),
        };
        let expected_page3 = CleanPageDto {
            output_page_number: 3,
            source_input_page: 30,
            skew_deg: 3.0,
            content_box: Some([0.0, 0.0, 1.0, 1.0]),
            detected_color_space: Some(ColorClass::Gray),
            effective_clean_mode: Some(CleanMode::Gray),
            skipped_reason: Some(CleanSkipReason::Annotations),
            dewarp_status: Some(DewarpStatus::FlatSkipped),
            dewarp_curvature: Some(0.55),
            dewarp_mesh: Some(mesh.clone()),
            ink_black_point: Some(70),
            ink_applied: Some(true),
            figure_protected_ratio: Some(0.6),
        };

        let l1 = CleanReport {
            summary: CleanSummaryDto {
                layer1_enabled: true,
                layer2_enabled: false,
                pages: vec![l1_page1.clone(), l1_page2.clone()],
            },
            warnings: vec!["l1 warning".to_string()],
        };
        let l2 = CleanReport {
            summary: CleanSummaryDto {
                layer1_enabled: false,
                layer2_enabled: true,
                pages: vec![l2_page1, l2_page2, l2_page3],
            },
            warnings: vec!["l2 warning a".to_string(), "l2 warning b".to_string()],
        };

        let merged = merge_clean_reports(Some(l1), Some(l2), &layouts).unwrap();
        assert_eq!(
            merged,
            CleanReport {
                summary: CleanSummaryDto {
                    layer1_enabled: true,
                    layer2_enabled: true,
                    pages: vec![expected_page1, expected_page2, expected_page3],
                },
                warnings: vec![
                    "l1 warning".to_string(),
                    "l2 warning a".to_string(),
                    "l2 warning b".to_string(),
                ],
            }
        );
    }

    #[test]
    fn merge_clean_reports_handles_missing_and_mismatched_layers() {
        let layout = merge_test_layout(1, 4);
        let layouts = [layout];
        assert_eq!(merge_clean_reports(None, None, &layouts), None);

        let l1_page = CleanPageDto {
            output_page_number: 1,
            source_input_page: 4,
            skew_deg: 0.5,
            content_box: Some([0.1, 0.1, 0.9, 0.9]),
            detected_color_space: None,
            effective_clean_mode: None,
            skipped_reason: Some(CleanSkipReason::UserUnit),
            dewarp_status: None,
            dewarp_curvature: None,
            dewarp_mesh: None,
            ink_black_point: None,
            ink_applied: None,
            figure_protected_ratio: None,
        };
        let l1_report = CleanReport {
            summary: CleanSummaryDto {
                layer1_enabled: true,
                layer2_enabled: false,
                pages: vec![l1_page.clone()],
            },
            warnings: vec!["l1".to_string()],
        };

        // L1 only keeps the Layer 1 DTO and flags unchanged.
        let l1_only = merge_clean_reports(Some(l1_report.clone()), None, &layouts).unwrap();
        assert_eq!(l1_only, l1_report);

        // L2 only starts from the layout-default page, then applies L2 rules.
        let l2_page = CleanPageDto {
            output_page_number: 1,
            source_input_page: 9,
            skew_deg: 1.75,
            content_box: Some([0.2, 0.2, 0.8, 0.8]),
            detected_color_space: Some(ColorClass::Color),
            effective_clean_mode: Some(CleanMode::Mono),
            skipped_reason: Some(CleanSkipReason::Annotations),
            dewarp_status: Some(DewarpStatus::Applied),
            dewarp_curvature: Some(0.25),
            dewarp_mesh: Some(DewarpMesh::identity()),
            ink_black_point: Some(140),
            ink_applied: Some(true),
            figure_protected_ratio: Some(0.125),
        };
        let l2_report = CleanReport {
            summary: CleanSummaryDto {
                layer1_enabled: false,
                layer2_enabled: true,
                pages: vec![l2_page.clone()],
            },
            warnings: vec!["l2".to_string()],
        };
        let l2_only = merge_clean_reports(None, Some(l2_report.clone()), &layouts).unwrap();
        assert_eq!(
            l2_only,
            CleanReport {
                summary: CleanSummaryDto {
                    layer1_enabled: false,
                    layer2_enabled: true,
                    pages: vec![CleanPageDto {
                        output_page_number: 1,
                        source_input_page: 4,
                        skew_deg: 1.75,
                        content_box: Some([0.2, 0.2, 0.8, 0.8]),
                        detected_color_space: Some(ColorClass::Color),
                        effective_clean_mode: Some(CleanMode::Mono),
                        skipped_reason: Some(CleanSkipReason::Annotations),
                        dewarp_status: Some(DewarpStatus::Applied),
                        dewarp_curvature: Some(0.25),
                        dewarp_mesh: Some(DewarpMesh::identity()),
                        ink_black_point: Some(140),
                        ink_applied: Some(true),
                        figure_protected_ratio: Some(0.125),
                    }],
                },
                warnings: vec!["l2".to_string()],
            }
        );

        // L2 pages whose output_page_number disagrees are ignored for merging,
        // while report-level warnings are still collected from both layers.
        let mismatched_l2 = CleanReport {
            summary: CleanSummaryDto {
                layer1_enabled: false,
                layer2_enabled: true,
                pages: vec![CleanPageDto {
                    output_page_number: 99,
                    ..l2_page
                }],
            },
            warnings: vec!["l2".to_string()],
        };
        let merged = merge_clean_reports(Some(l1_report), Some(mismatched_l2), &layouts).unwrap();
        assert_eq!(
            merged,
            CleanReport {
                summary: CleanSummaryDto {
                    layer1_enabled: true,
                    layer2_enabled: true,
                    pages: vec![l1_page],
                },
                warnings: vec!["l1".to_string(), "l2".to_string()],
            }
        );
    }

    #[test]
    fn clean_page_dto_json_contract_is_pinned() {
        let full = CleanPageDto {
            output_page_number: 3,
            source_input_page: 7,
            skew_deg: -1.25,
            content_box: Some([0.1, 0.2, 0.9, 0.8]),
            detected_color_space: Some(ColorClass::Gray),
            effective_clean_mode: Some(CleanMode::Gray),
            skipped_reason: Some(CleanSkipReason::UserOverride),
            dewarp_status: Some(DewarpStatus::Applied),
            dewarp_curvature: Some(0.25),
            dewarp_mesh: Some(DewarpMesh::identity()),
            ink_black_point: Some(140),
            ink_applied: Some(true),
            figure_protected_ratio: Some(0.0537),
        };
        // camelCase field-declaration key order (GUI/serde contract).
        assert_eq!(
            serde_json::to_string(&full).unwrap(),
            concat!(
                "{\"outputPageNumber\":3,\"sourceInputPage\":7,\"skewDeg\":-1.25,",
                "\"contentBox\":[0.1,0.2,0.9,0.8],\"detectedColorSpace\":\"gray\",",
                "\"effectiveCleanMode\":\"gray\",\"skippedReason\":\"user_override\",",
                "\"dewarpStatus\":\"applied\",\"dewarpCurvature\":0.25,",
                "\"dewarpMesh\":{\"topPts\":[[0.0,0.0],[0.5,0.0],[1.0,0.0]],",
                "\"bottomPts\":[[0.0,1.0],[0.5,1.0],[1.0,1.0]],\"depthPerception\":2.0},",
                "\"inkBlackPoint\":140,\"inkApplied\":true,",
                "\"figureProtectedRatio\":0.0537}"
            )
        );
        // snake_case sorted-key CLI contract via CleanSummaryDto::to_json().
        let summary = CleanSummaryDto {
            layer1_enabled: true,
            layer2_enabled: true,
            pages: vec![full],
        };
        assert_eq!(
            serde_json::to_string(&summary.to_json()).unwrap(),
            concat!(
                "{\"layer1_enabled\":true,\"layer2_enabled\":true,\"pages\":[{",
                "\"content_box\":[0.1,0.2,0.9,0.8],\"detected_color_space\":\"gray\",",
                "\"dewarp_curvature\":0.25,",
                "\"dewarp_mesh\":{\"bottom_pts\":[[0.0,1.0],[0.5,1.0],[1.0,1.0]],",
                "\"depth_perception\":2.0,",
                "\"top_pts\":[[0.0,0.0],[0.5,0.0],[1.0,0.0]]},",
                "\"dewarp_status\":\"applied\",\"effective_clean_mode\":\"gray\",",
                "\"figure_protected_ratio\":0.0537,\"ink_applied\":true,",
                "\"ink_black_point\":140,\"output_page_number\":3,",
                "\"skew_deg\":-1.25,\"skipped_reason\":\"user_override\",",
                "\"source_input_page\":7}]}"
            )
        );

        let empty = CleanPageDto::empty(&merge_test_layout(1, 2));
        assert_eq!(
            serde_json::to_string(&empty).unwrap(),
            concat!(
                "{\"outputPageNumber\":1,\"sourceInputPage\":2,\"skewDeg\":0.0,",
                "\"contentBox\":null,\"detectedColorSpace\":null,",
                "\"effectiveCleanMode\":null,\"skippedReason\":null}"
            )
        );
        assert_eq!(
            serde_json::to_string(
                &CleanSummaryDto {
                    layer1_enabled: false,
                    layer2_enabled: false,
                    pages: vec![empty],
                }
                .to_json()
            )
            .unwrap(),
            concat!(
                "{\"layer1_enabled\":false,\"layer2_enabled\":false,\"pages\":[{",
                "\"content_box\":null,\"detected_color_space\":null,",
                "\"effective_clean_mode\":null,\"output_page_number\":1,",
                "\"skew_deg\":0.0,\"skipped_reason\":null,\"source_input_page\":2}]}"
            )
        );
    }

    #[test]
    fn protect_figures_defaults_true_without_activating_layer2_and_changes_fingerprint() {
        let defaults = CleanOptions::default();
        assert!(defaults.protect_figures);
        assert!(!defaults.is_layer2_enabled());
        assert!(!defaults.page_needs_layer2_without_dewarp(1));
        assert!(!defaults.is_any_enabled());

        let disabled = CleanOptions {
            protect_figures: false,
            ..Default::default()
        };
        let mut h1 = Sha256::new();
        defaults.fingerprint(&mut h1);
        let mut h2 = Sha256::new();
        disabled.fingerprint(&mut h2);
        assert_ne!(h1.finalize(), h2.finalize());

        let omitted = CleanSummaryDto {
            layer1_enabled: false,
            layer2_enabled: true,
            pages: vec![CleanPageDto {
                output_page_number: 1,
                source_input_page: 1,
                skew_deg: 0.0,
                content_box: None,
                detected_color_space: Some(ColorClass::Gray),
                effective_clean_mode: Some(CleanMode::Gray),
                skipped_reason: None,
                dewarp_status: None,
                dewarp_curvature: None,
                dewarp_mesh: None,
                ink_black_point: None,
                ink_applied: None,
                figure_protected_ratio: None,
            }],
        };
        assert!(
            omitted.to_json()["pages"][0]
                .get("figure_protected_ratio")
                .is_none()
        );
    }

    #[test]
    fn ink_strength_validation_and_layer2_predicates() {
        let opts = CleanOptions::default();
        assert_eq!(opts.ink_strength, DEFAULT_INK_STRENGTH);
        assert!(!opts.darken_ink);
        assert!(!opts.is_layer2_enabled());
        assert!(!opts.page_needs_layer2_without_dewarp(1));

        for ok in [0.0, 0.5, 1.0] {
            let valid = CleanOptions {
                ink_strength: ok,
                ..Default::default()
            };
            assert!(valid.validate().is_ok(), "ink_strength {ok} must be valid");
        }
        for bad in [-0.1, 1.1, f64::NAN, f64::INFINITY] {
            let invalid = CleanOptions {
                ink_strength: bad,
                ..Default::default()
            };
            assert!(
                matches!(invalid.validate(), Err(PdfukeiError::InvalidInkStrength(_))),
                "ink_strength {bad} must be rejected"
            );
        }

        let darken = CleanOptions {
            darken_ink: true,
            ..Default::default()
        };
        assert!(darken.is_layer2_enabled());
        assert!(darken.page_needs_layer2_without_dewarp(1));
        // Page-level skips still win over the document-level flag.
        let mut skipped = darken.clone();
        skipped.page_overrides.entry(1).or_default().no_clean = true;
        assert!(!skipped.page_needs_layer2_without_dewarp(1));
        skipped.page_overrides.entry(2).or_default().mode = Some(PageCleanModeOverride::Off);
        assert!(!skipped.page_needs_layer2_without_dewarp(2));
    }

    #[test]
    fn fingerprint_changes_with_darken_ink_and_ink_strength() {
        let hash_of = |opts: &CleanOptions| -> Vec<u8> {
            let mut h = Sha256::new();
            opts.fingerprint(&mut h);
            h.finalize().to_vec()
        };
        let base = CleanOptions::default();
        let enabled = CleanOptions {
            darken_ink: true,
            ..Default::default()
        };
        let stronger = CleanOptions {
            ink_strength: 0.9,
            ..Default::default()
        };
        assert_ne!(hash_of(&base), hash_of(&enabled));
        assert_ne!(hash_of(&base), hash_of(&stronger));
        assert_ne!(hash_of(&enabled), hash_of(&stronger));
    }

    #[test]
    fn enhance_text_validation_predicates_and_fingerprint() {
        let defaults = CleanOptions::default();
        assert_eq!(defaults.enhance_strength, DEFAULT_ENHANCE_STRENGTH);
        assert!(!defaults.enhance_text);
        assert!(!defaults.is_layer2_enabled());
        assert!(!defaults.page_needs_layer2_without_dewarp(1));

        for ok in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let valid = CleanOptions {
                enhance_text: true,
                enhance_strength: ok,
                ..Default::default()
            };
            assert!(
                valid.validate().is_ok(),
                "enhance_strength {ok} must be valid"
            );
        }
        for bad in [-0.1, 1.1, f64::NAN, f64::INFINITY] {
            let invalid = CleanOptions {
                enhance_text: true,
                enhance_strength: bad,
                ..Default::default()
            };
            assert!(
                matches!(
                    invalid.validate(),
                    Err(PdfukeiError::InvalidEnhanceStrength(_))
                ),
                "enhance_strength {bad} must be rejected"
            );
        }

        // Standalone strength 0.0 must not enable Layer 2 at all (I1 pass-through).
        let zero = CleanOptions {
            enhance_text: true,
            enhance_strength: 0.0,
            ..Default::default()
        };
        assert!(!zero.is_layer2_enabled());
        assert!(!zero.page_needs_layer2_without_dewarp(1));
        assert!(!zero.is_any_enabled());

        let enabled = CleanOptions {
            enhance_text: true,
            enhance_strength: 0.5,
            ..Default::default()
        };
        assert!(enabled.is_layer2_enabled());
        assert!(enabled.page_needs_layer2_without_dewarp(1));
        assert!(enabled.page_guaranteed_layer2(1));
        // Protection alone still never activates Layer 2.
        let protect_only = CleanOptions {
            protect_figures: true,
            ..Default::default()
        };
        assert!(!protect_only.is_layer2_enabled());

        let hash_of = |opts: &CleanOptions| -> Vec<u8> {
            let mut h = Sha256::new();
            opts.fingerprint(&mut h);
            h.finalize().to_vec()
        };
        let stronger = CleanOptions {
            enhance_text: true,
            enhance_strength: 0.9,
            ..Default::default()
        };
        assert_ne!(hash_of(&defaults), hash_of(&enabled));
        assert_ne!(hash_of(&defaults), hash_of(&stronger));
        assert_ne!(hash_of(&enabled), hash_of(&stronger));
        let disabled = CleanOptions {
            enhance_text: false,
            enhance_strength: 0.9,
            ..Default::default()
        };
        assert_ne!(hash_of(&stronger), hash_of(&disabled));
    }

    #[test]
    fn fingerprint_reflects_dewarp_depth_and_mesh_changes() {
        let hash_of = |opts: &CleanOptions| -> Vec<u8> {
            let mut h = Sha256::new();
            opts.fingerprint(&mut h);
            h.finalize().to_vec()
        };

        let base = CleanOptions::default();
        let diff_depth = CleanOptions {
            dewarp_depth: 3.25,
            ..Default::default()
        };
        assert_ne!(hash_of(&base), hash_of(&diff_depth));

        let mut page_overrides = BTreeMap::new();
        page_overrides.insert(
            1,
            PageCleanOverride {
                dewarp_mesh: Some(DewarpMesh::identity()),
                ..Default::default()
            },
        );
        let with_mesh = CleanOptions {
            page_overrides,
            ..Default::default()
        };
        assert_ne!(hash_of(&base), hash_of(&with_mesh));
        assert_ne!(hash_of(&diff_depth), hash_of(&with_mesh));

        let with_auto = CleanOptions {
            dewarp: true,
            ..Default::default()
        };
        assert_ne!(hash_of(&base), hash_of(&with_auto));

        let mut dm_overrides = BTreeMap::new();
        dm_overrides.insert(
            2,
            PageCleanOverride {
                dewarp_mode: Some(PageDewarpOverride::Off),
                ..Default::default()
            },
        );
        let with_page_off = CleanOptions {
            dewarp: true,
            page_overrides: dm_overrides,
            ..Default::default()
        };
        assert_ne!(hash_of(&with_auto), hash_of(&with_page_off));
    }

    #[test]
    fn parse_dewarp_pages_accepts_modes_and_rejects_invalid_specs() {
        let map = parse_dewarp_pages(&["1:auto,2:off".to_string(), "3:off".to_string()]).unwrap();
        assert_eq!(map.get(&1), Some(&PageDewarpOverride::Auto));
        assert_eq!(map.get(&2), Some(&PageDewarpOverride::Off));
        assert_eq!(map.get(&3), Some(&PageDewarpOverride::Off));

        // Agreeing duplicates allowed; conflicting duplicates rejected.
        assert!(parse_dewarp_pages(&["1:auto".to_string(), "1:auto".to_string()]).is_ok());
        assert!(matches!(
            parse_dewarp_pages(&["1:auto".to_string(), "1:off".to_string()]),
            Err(PdfukeiError::InvalidDewarpPageSpec(_))
        ));
        assert!(matches!(
            parse_dewarp_pages(&["0:off".to_string()]),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--dewarp-pages"
            })
        ));
        for bad in ["1:bad", "1", "abc:auto", ""] {
            assert!(
                matches!(
                    parse_dewarp_pages(&[bad.to_string()]),
                    Err(PdfukeiError::InvalidDewarpPageSpec(_))
                ),
                "expected InvalidDewarpPageSpec for `{bad}`"
            );
        }
    }

    #[test]
    fn effective_dewarp_mode_enforces_precedence() {
        let mut opts = CleanOptions {
            dewarp: true,
            ..Default::default()
        };
        assert_eq!(opts.effective_dewarp_mode(1), DewarpMode::Auto);
        assert!(opts.page_needs_layer2(1));
        assert!(!opts.page_guaranteed_layer2(1));

        // Manual mesh overrides auto.
        opts.page_overrides.insert(
            1,
            PageCleanOverride {
                dewarp_mesh: Some(DewarpMesh::identity()),
                dewarp_mode: Some(PageDewarpOverride::Auto),
                ..Default::default()
            },
        );
        assert_eq!(opts.effective_dewarp_mode(1), DewarpMode::Manual);
        assert!(opts.page_guaranteed_layer2(1));

        // dewarp-pages P:off overrides both auto and manual mesh.
        opts.page_overrides.insert(
            2,
            PageCleanOverride {
                dewarp_mesh: Some(DewarpMesh::identity()),
                dewarp_mode: Some(PageDewarpOverride::Off),
                ..Default::default()
            },
        );
        assert_eq!(opts.effective_dewarp_mode(2), DewarpMode::Off);
        assert!(!opts.has_page_dewarp(2));
        assert!(opts.has_explicit_dewarp_intent(2));

        // no_clean / clean-mode-pages P:off override everything.
        opts.page_overrides.insert(
            3,
            PageCleanOverride {
                no_clean: true,
                dewarp_mesh: Some(DewarpMesh::identity()),
                ..Default::default()
            },
        );
        opts.page_overrides.insert(
            4,
            PageCleanOverride {
                mode: Some(PageCleanModeOverride::Off),
                dewarp_mode: Some(PageDewarpOverride::Auto),
                ..Default::default()
            },
        );
        assert_eq!(opts.effective_dewarp_mode(3), DewarpMode::Off);
        assert_eq!(opts.effective_dewarp_mode(4), DewarpMode::Off);
    }

    #[test]
    fn super_res_predicates_and_fingerprint() {
        let hash_of = |opts: &CleanOptions| -> Vec<u8> {
            let mut h = Sha256::new();
            opts.fingerprint(&mut h);
            h.finalize().to_vec()
        };
        let base = CleanOptions::default();
        assert!(!base.super_res);
        assert!(base.super_res_model_dir.is_none());
        assert!(!base.is_layer2_enabled());
        assert!(!base.page_needs_layer2_without_dewarp(1));

        let enabled = CleanOptions {
            super_res: true,
            ..Default::default()
        };
        assert!(enabled.is_layer2_enabled());
        assert!(enabled.page_needs_layer2_without_dewarp(1));
        assert!(enabled.page_guaranteed_layer2(1));
        assert!(enabled.is_any_enabled());
        assert_ne!(hash_of(&base), hash_of(&enabled));

        let mut with_skip = enabled.clone();
        with_skip.page_overrides.insert(
            2,
            PageCleanOverride {
                no_clean: true,
                ..Default::default()
            },
        );
        assert!(with_skip.page_needs_layer2_without_dewarp(1));
        assert!(!with_skip.page_needs_layer2_without_dewarp(2));
    }

    fn legacy_is_layer2_enabled(o: &CleanOptions) -> bool {
        o.whiten
            || o.darken_ink
            || (o.enhance_text && o.enhance_strength > 0.0)
            || o.despeckle
            || o.super_res
            || o.is_dewarp_enabled()
            || o.page_overrides.values().any(|o| {
                matches!(
                    o.mode,
                    Some(
                        PageCleanModeOverride::Auto
                            | PageCleanModeOverride::Gray
                            | PageCleanModeOverride::Mono
                    )
                )
            })
    }

    fn legacy_page_needs_layer2_without_dewarp(o: &CleanOptions, out_num: usize) -> bool {
        let ov = o.page_overrides.get(&out_num);
        if ov.is_some_and(|o| o.no_clean || matches!(o.mode, Some(PageCleanModeOverride::Off))) {
            return false;
        }
        o.whiten
            || o.darken_ink
            || (o.enhance_text && o.enhance_strength > 0.0)
            || o.despeckle
            || o.super_res
            || ov.is_some_and(|o| {
                matches!(
                    o.mode,
                    Some(
                        PageCleanModeOverride::Auto
                            | PageCleanModeOverride::Gray
                            | PageCleanModeOverride::Mono
                    )
                )
            })
    }

    #[test]
    fn layer2_predicates_pin_legacy_behavior_across_option_matrix() {
        let modes = [
            None,
            Some(PageCleanModeOverride::Auto),
            Some(PageCleanModeOverride::Gray),
            Some(PageCleanModeOverride::Mono),
            Some(PageCleanModeOverride::Off),
        ];
        for bits in 0u8..64 {
            let flag = |bit: u8| bits & (1 << bit) != 0;
            for enhance_strength in [0.0, 0.5] {
                for &mode1 in &modes {
                    for &mode2 in &modes {
                        for no_clean1 in [false, true] {
                            for no_clean2 in [false, true] {
                                let mut page_overrides = BTreeMap::new();
                                page_overrides.insert(
                                    1,
                                    PageCleanOverride {
                                        no_clean: no_clean1,
                                        mode: mode1,
                                        ..Default::default()
                                    },
                                );
                                page_overrides.insert(
                                    2,
                                    PageCleanOverride {
                                        no_clean: no_clean2,
                                        mode: mode2,
                                        ..Default::default()
                                    },
                                );
                                let opts = CleanOptions {
                                    whiten: flag(0),
                                    darken_ink: flag(1),
                                    enhance_text: flag(2),
                                    enhance_strength,
                                    despeckle: flag(3),
                                    super_res: flag(4),
                                    dewarp: flag(5),
                                    page_overrides,
                                    ..Default::default()
                                };
                                assert_eq!(
                                    opts.is_layer2_enabled(),
                                    legacy_is_layer2_enabled(&opts),
                                    "is_layer2_enabled mismatch: {opts:?}"
                                );
                                for page in [1, 2, 3] {
                                    assert_eq!(
                                        opts.page_needs_layer2_without_dewarp(page),
                                        legacy_page_needs_layer2_without_dewarp(&opts, page),
                                        "page_needs_layer2_without_dewarp({page}) mismatch: {opts:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn legacy_is_layer1_enabled(o: &CleanOptions) -> bool {
        o.deskew
            || o.crop_border
            || o.unify_margins
            || o.page_overrides.values().any(|o| o.content_box.is_some())
    }

    fn legacy_is_any_enabled(o: &CleanOptions) -> bool {
        o.auto_rotate
            || o.adaptive_gutter
            || !o.rotate_pages.is_empty()
            || legacy_is_layer1_enabled(o)
            || legacy_is_layer2_enabled(o)
    }

    #[test]
    fn layer1_and_any_predicates_pin_legacy_behavior_across_option_matrix() {
        let content_box = NormalizedRect {
            x0: 0.1,
            y0: 0.1,
            x1: 0.9,
            y1: 0.9,
        };
        for bits in 0u16..512 {
            let flag = |bit: u16| bits & (1 << bit) != 0;
            let mut rotate_pages = BTreeMap::new();
            if flag(7) {
                rotate_pages.insert(1, Rotation::Deg90);
            }
            let mut page_overrides = BTreeMap::new();
            for (page, bit) in [(1usize, 3u16), (2usize, 4u16)] {
                page_overrides.insert(
                    page,
                    PageCleanOverride {
                        content_box: if flag(bit) { Some(content_box) } else { None },
                        ..Default::default()
                    },
                );
            }
            let opts = CleanOptions {
                deskew: flag(0),
                crop_border: flag(1),
                unify_margins: flag(2),
                auto_rotate: flag(5),
                adaptive_gutter: flag(6),
                whiten: flag(8),
                rotate_pages,
                page_overrides,
                ..Default::default()
            };
            assert_eq!(
                opts.is_layer1_enabled(),
                legacy_is_layer1_enabled(&opts),
                "is_layer1_enabled mismatch: {opts:?}"
            );
            assert_eq!(
                opts.is_any_enabled(),
                legacy_is_any_enabled(&opts),
                "is_any_enabled mismatch: {opts:?}"
            );
        }
    }

    #[test]
    fn layer2_feature_flags_classify_each_document_field() {
        // Defaults classify into no Layer 2 feature at all.
        assert_eq!(
            CleanOptions::default().layer2_feature_flags(),
            Layer2FeatureFlags::default()
        );

        // Each gate member classifies into its own flag.
        let whiten = CleanOptions {
            whiten: true,
            ..Default::default()
        };
        assert!(whiten.layer2_feature_flags().whiten);
        let darken = CleanOptions {
            darken_ink: true,
            ..Default::default()
        };
        assert!(darken.layer2_feature_flags().darken_ink);
        let despeckle = CleanOptions {
            despeckle: true,
            ..Default::default()
        };
        assert!(despeckle.layer2_feature_flags().despeckle);
        let super_res = CleanOptions {
            super_res: true,
            ..Default::default()
        };
        assert!(super_res.layer2_feature_flags().super_res);
        let enhance = CleanOptions {
            enhance_text: true,
            enhance_strength: 0.25,
            ..Default::default()
        };
        assert!(enhance.layer2_feature_flags().enhance_text);
        // Zero-strength enhancement stays inactive (I1 pass-through).
        let enhance_zero = CleanOptions {
            enhance_text: true,
            enhance_strength: 0.0,
            ..Default::default()
        };
        assert!(!enhance_zero.layer2_feature_flags().enhance_text);

        // Strengths, protection, dewarp, and per-page overrides never
        // classify into the document-level feature gate.
        let non_gating = CleanOptions {
            whiten_strength: 1.0,
            ink_strength: 1.0,
            enhance_strength: 1.0,
            protect_figures: false,
            mode: CleanMode::Mono,
            dpi: 600.0,
            dewarp: true,
            dewarp_depth: 5.0,
            super_res_model_dir: Some("/models".into()),
            rotate_pages: BTreeMap::from([(1, Rotation::Deg90)]),
            page_overrides: BTreeMap::from([(
                1,
                PageCleanOverride {
                    no_clean: true,
                    mode: Some(PageCleanModeOverride::Gray),
                    dewarp_mode: Some(PageDewarpOverride::Auto),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        assert_eq!(
            non_gating.layer2_feature_flags(),
            Layer2FeatureFlags::default()
        );
    }

    #[test]
    fn layer1_feature_flags_classify_each_document_field() {
        assert_eq!(
            CleanOptions::default().layer1_feature_flags(),
            Layer1FeatureFlags::default()
        );

        let deskew = CleanOptions {
            deskew: true,
            ..Default::default()
        };
        assert!(deskew.layer1_feature_flags().deskew);
        let crop = CleanOptions {
            crop_border: true,
            ..Default::default()
        };
        assert!(crop.layer1_feature_flags().crop_border);
        let unify = CleanOptions {
            unify_margins: true,
            margin_mode: MarginMode::Trim,
            ..Default::default()
        };
        assert!(unify.layer1_feature_flags().unify_margins);

        // Orientation toggles, Layer 2 features, and per-page content boxes
        // never classify into the document-level Layer 1 gate (content boxes
        // gate directly in `is_layer1_enabled`).
        let non_layer1 = CleanOptions {
            auto_rotate: true,
            adaptive_gutter: true,
            whiten: true,
            rotate_pages: BTreeMap::from([(1, Rotation::Deg90)]),
            page_overrides: BTreeMap::from([(
                1,
                PageCleanOverride {
                    content_box: Some(NormalizedRect {
                        x0: 0.1,
                        y0: 0.1,
                        x1: 0.9,
                        y1: 0.9,
                    }),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        assert_eq!(
            non_layer1.layer1_feature_flags(),
            Layer1FeatureFlags::default()
        );
    }
}
