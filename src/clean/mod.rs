//! Scan cleanup configuration, validation, and Step 1 orientation normalization.

pub(crate) mod orientation;

use std::collections::BTreeMap;
use std::str::FromStr;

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
}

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
    pub despeckle: bool,
    pub mode: CleanMode,
    pub dpi: f32,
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
            despeckle: false,
            mode: CleanMode::default(),
            dpi: 300.0,
            rotate_pages: BTreeMap::new(),
            page_overrides: BTreeMap::new(),
        }
    }
}

impl CleanOptions {
    /// Validate numeric bounds, 1-based keys, and normalized content boxes.
    pub fn validate(&self) -> Result<()> {
        if !self.whiten_strength.is_finite() || !(0.0..=1.0).contains(&self.whiten_strength) {
            return Err(PdfukeiError::InvalidWhitenStrength(self.whiten_strength));
        }
        if !self.dpi.is_finite() || !(72.0..=600.0).contains(&self.dpi) {
            return Err(PdfukeiError::InvalidCleanDpi(self.dpi));
        }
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
        }
        Ok(())
    }

    /// Return `true` when lossless Layer 1 geometry composition is active.
    pub fn is_layer1_enabled(&self) -> bool {
        self.deskew
            || self.crop_border
            || self.unify_margins
            || self
                .page_overrides
                .values()
                .any(|o| o.content_box.is_some())
    }

    /// Return `true` when opt-in Layer 2 background whitening/despeckle is active.
    pub fn is_layer2_enabled(&self) -> bool {
        self.whiten
            || self.despeckle
            || self.page_overrides.values().any(|o| {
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

    /// Return `true` when any clean feature (orientation, gutter, Layer 1, or Layer 2) is enabled.
    pub fn is_any_enabled(&self) -> bool {
        self.auto_rotate
            || self.adaptive_gutter
            || !self.rotate_pages.is_empty()
            || self.is_layer1_enabled()
            || self.is_layer2_enabled()
    }
}

/// Parse `--rotate-pages` items (`"<1-based page>:<deg>"` where `deg % 90 == 0`).
pub fn parse_rotate_pages(raw: &[String]) -> Result<BTreeMap<usize, Rotation>> {
    let mut map = BTreeMap::new();
    for entry in raw {
        let token = entry.trim();
        let Some((page_str, deg_str)) = token.split_once(':') else {
            return Err(PdfukeiError::InvalidRotatePageSpec(entry.clone()));
        };
        let page: usize = page_str
            .trim()
            .parse()
            .map_err(|_| PdfukeiError::InvalidRotatePageSpec(entry.clone()))?;
        if page == 0 {
            return Err(PdfukeiError::ZeroPageNumber {
                flag: "--rotate-pages",
            });
        }
        let deg: i64 = deg_str
            .trim()
            .parse()
            .map_err(|_| PdfukeiError::InvalidRotatePageSpec(entry.clone()))?;
        if deg.rem_euclid(90) != 0 {
            return Err(PdfukeiError::InvalidRotatePageSpec(entry.clone()));
        }
        let rot = Rotation::from_degrees(deg);
        if map.insert(page, rot).is_some() {
            return Err(PdfukeiError::InvalidRotatePageSpec(entry.clone()));
        }
    }
    Ok(map)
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
}
