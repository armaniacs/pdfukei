//! Detector configuration constants, option enums, and string conversions.

use std::collections::BTreeMap;
use std::str::FromStr;

use crate::{PdfukeiError, Result};

/// Blank-page overall luminance standard-deviation threshold.
pub const BLANK_PAGE_STDDEV_THRESHOLD: f64 = 10.0;

/// User-specified page reading/splitting order mode.
///
/// ```
/// use pdfukei::detector::DirectionMode;
///
/// assert_eq!("auto".parse::<DirectionMode>().unwrap(), DirectionMode::Auto);
/// assert_eq!("rtl".parse::<DirectionMode>().unwrap(), DirectionMode::Rtl);
/// assert!("invalid".parse::<DirectionMode>().is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DirectionMode {
    /// Automatically detect whether the PDF is vertical (RTL) or horizontal (LTR).
    #[default]
    Auto,
    /// Force left-to-right (horizontal text: left page -> right page).
    Ltr,
    /// Force right-to-left (vertical Japanese text / manga: right page -> left page).
    Rtl,
}

impl FromStr for DirectionMode {
    type Err = PdfukeiError;

    fn from_str(s: &str) -> Result<Self> {
        match s {
            "auto" => Ok(Self::Auto),
            "ltr" => Ok(Self::Ltr),
            "rtl" => Ok(Self::Rtl),
            other => Err(PdfukeiError::InvalidDirectionMode(other.to_string())),
        }
    }
}

/// Automatically detected writing direction of the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedDirection {
    VerticalRtl,
    HorizontalLtr,
    Unknown,
}

impl DetectedDirection {
    /// Return `true` when the detected direction is right-to-left.
    pub fn is_rtl(self) -> bool {
        matches!(self, Self::VerticalRtl)
    }

    /// Stable machine-readable identifier used in GUI IPC responses.
    pub fn code(self) -> &'static str {
        match self {
            Self::VerticalRtl => "vertical_rtl",
            Self::HorizontalLtr => "horizontal_ltr",
            Self::Unknown => "unknown",
        }
    }
}

/// Per-page manual override chosen by the user.
///
/// ```
/// use pdfukei::detector::PageOverride;
///
/// let ov: PageOverride = "keep".parse().unwrap();
/// assert_eq!(ov, PageOverride::ForceKeep);
/// assert_eq!(ov.as_code(), "keep");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageOverride {
    ForceSplit,
    ForceKeep,
    ForceLeftOnly,
    ForceRightOnly,
    ForceDrop,
    ForceSplitTopBottom,
    ForceTopOnly,
    ForceBottomOnly,
}

impl PageOverride {
    /// Return the stable action string (`"split"`, `"keep"`, `"left"`, `"right"`, `"drop"`,
    /// `"split_tb"`, `"top"`, or `"bottom"`).
    pub fn as_code(self) -> &'static str {
        match self {
            Self::ForceSplit => "split",
            Self::ForceKeep => "keep",
            Self::ForceLeftOnly => "left",
            Self::ForceRightOnly => "right",
            Self::ForceDrop => "drop",
            Self::ForceSplitTopBottom => "split_tb",
            Self::ForceTopOnly => "top",
            Self::ForceBottomOnly => "bottom",
        }
    }

    /// Whether this override cuts the page along a horizontal line.
    pub fn is_top_bottom(self) -> bool {
        matches!(
            self,
            Self::ForceSplitTopBottom | Self::ForceTopOnly | Self::ForceBottomOnly
        )
    }
}

impl FromStr for PageOverride {
    type Err = ();

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s {
            "split" => Ok(Self::ForceSplit),
            "keep" => Ok(Self::ForceKeep),
            "left" => Ok(Self::ForceLeftOnly),
            "right" => Ok(Self::ForceRightOnly),
            "drop" => Ok(Self::ForceDrop),
            "split_tb" => Ok(Self::ForceSplitTopBottom),
            "top" => Ok(Self::ForceTopOnly),
            "bottom" => Ok(Self::ForceBottomOnly),
            _ => Err(()),
        }
    }
}

/// Which axis automatic detection may split along (`--split-axis`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplitAxisMode {
    /// Left/right for wide pages, top/bottom for qualifying tall pages.
    #[default]
    Auto,
    LeftRight,
    TopBottom,
}

impl SplitAxisMode {
    pub fn as_code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::LeftRight => "lr",
            Self::TopBottom => "tb",
        }
    }
}

impl FromStr for SplitAxisMode {
    type Err = ();

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s {
            "auto" => Ok(Self::Auto),
            "lr" => Ok(Self::LeftRight),
            "tb" => Ok(Self::TopBottom),
            _ => Err(()),
        }
    }
}

/// Output order of the two pages of a top/bottom split (`--vertical-order`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VerticalOrder {
    #[default]
    TopToBottom,
    BottomToTop,
}

impl VerticalOrder {
    pub fn as_code(self) -> &'static str {
        match self {
            Self::TopToBottom => "ttb",
            Self::BottomToTop => "btt",
        }
    }
}

impl FromStr for VerticalOrder {
    type Err = ();

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s {
            "ttb" => Ok(Self::TopToBottom),
            "btt" => Ok(Self::BottomToTop),
            _ => Err(()),
        }
    }
}

/// Configuration for the spread and document-layout detector.
#[derive(Debug, Clone)]
pub struct DetectorConfig {
    pub ratio: f64,
    pub no_visual: bool,
    /// Disable automatic spread splitting (`--no-split`), keeping pages single unless overridden.
    pub no_split: bool,
    pub gutter_threshold: f64,
    pub adaptive_gutter: bool,
    pub direction_mode: DirectionMode,
    /// Automatically drop nearly-blank pages and nearly-blank halves of spreads.
    pub drop_blank_pages: bool,
    pub page_overrides: BTreeMap<usize, PageOverride>,
    /// Axis automatic detection may split along.
    pub split_axis: SplitAxisMode,
}

impl Default for DetectorConfig {
    fn default() -> Self {
        Self {
            ratio: 1.2,
            no_visual: false,
            no_split: false,
            gutter_threshold: 18.0,
            adaptive_gutter: false,
            direction_mode: DirectionMode::Auto,
            drop_blank_pages: false,
            page_overrides: BTreeMap::new(),
            split_axis: SplitAxisMode::Auto,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direction_mode_parses_valid_values_and_rejects_invalid() {
        assert_eq!(
            "auto".parse::<DirectionMode>().unwrap(),
            DirectionMode::Auto
        );
        assert_eq!("ltr".parse::<DirectionMode>().unwrap(), DirectionMode::Ltr);
        assert_eq!("rtl".parse::<DirectionMode>().unwrap(), DirectionMode::Rtl);
        assert!(matches!(
            "invalid".parse::<DirectionMode>().unwrap_err(),
            PdfukeiError::InvalidDirectionMode(val) if val == "invalid"
        ));
    }

    #[test]
    fn detected_direction_codes_and_rtl_flag_match() {
        assert!(DetectedDirection::VerticalRtl.is_rtl());
        assert_eq!(DetectedDirection::VerticalRtl.code(), "vertical_rtl");
        assert!(!DetectedDirection::HorizontalLtr.is_rtl());
        assert_eq!(DetectedDirection::HorizontalLtr.code(), "horizontal_ltr");
        assert!(!DetectedDirection::Unknown.is_rtl());
        assert_eq!(DetectedDirection::Unknown.code(), "unknown");
    }

    #[test]
    fn page_override_roundtrips_and_flags_top_bottom_variants() {
        for (code, expected, top_bottom) in [
            ("split", PageOverride::ForceSplit, false),
            ("keep", PageOverride::ForceKeep, false),
            ("left", PageOverride::ForceLeftOnly, false),
            ("right", PageOverride::ForceRightOnly, false),
            ("drop", PageOverride::ForceDrop, false),
            ("split_tb", PageOverride::ForceSplitTopBottom, true),
            ("top", PageOverride::ForceTopOnly, true),
            ("bottom", PageOverride::ForceBottomOnly, true),
        ] {
            let parsed: PageOverride = code.parse().unwrap();
            assert_eq!(parsed, expected);
            assert_eq!(parsed.as_code(), code);
            assert_eq!(parsed.is_top_bottom(), top_bottom);
        }
        assert!("unknown".parse::<PageOverride>().is_err());
    }

    #[test]
    fn split_axis_mode_and_vertical_order_roundtrip() {
        for (code, expected) in [
            ("auto", SplitAxisMode::Auto),
            ("lr", SplitAxisMode::LeftRight),
            ("tb", SplitAxisMode::TopBottom),
        ] {
            let parsed: SplitAxisMode = code.parse().unwrap();
            assert_eq!(parsed, expected);
            assert_eq!(parsed.as_code(), code);
        }
        assert!("diag".parse::<SplitAxisMode>().is_err());

        for (code, expected) in [
            ("ttb", VerticalOrder::TopToBottom),
            ("btt", VerticalOrder::BottomToTop),
        ] {
            let parsed: VerticalOrder = code.parse().unwrap();
            assert_eq!(parsed, expected);
            assert_eq!(parsed.as_code(), code);
        }
        assert!("rtl".parse::<VerticalOrder>().is_err());
    }
}
