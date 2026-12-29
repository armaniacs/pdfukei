//! Core split-option representation for spread detection and splitting.
//!
//! [`SplitOptions`] is the validated core representation produced from the
//! shared CLI/GUI resolved inputs ([`crate::output_policy::SplitSettings`])
//! plus each frontend's own extras (`no_split`, `split_axis`, `vertical_order`,
//! `clean`). It is kept separate from the execution pipeline that lives in the
//! parent [`crate::splitter`] module.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

use crate::clean::CleanOptions;
use crate::detector::{DetectorConfig, DirectionMode, PageOverride, SplitAxisMode, VerticalOrder};
use crate::fingerprint::{digest_bool, digest_f64, digest_str};
use crate::{PdfukeiError, Result};

/// Options controlling PDF spread detection and splitting.
#[derive(Debug, Clone)]
pub struct SplitOptions {
    /// Shorthand to force right-to-left order (`true` overrides `direction_mode` to `Rtl`).
    pub rtl: bool,
    /// Page reading/splitting order (`Auto`, `Ltr`, or `Rtl`).
    pub direction_mode: DirectionMode,
    pub ratio: f64,
    pub overlap: f64,
    pub no_visual: bool,
    /// Disable automatic spread splitting (`--no-split`), keeping pages single unless overridden.
    pub no_split: bool,
    pub gutter_threshold: f64,
    /// Automatically drop nearly-blank pages and nearly-blank halves of spreads.
    pub drop_blank_pages: bool,
    /// Physically remove dropped pages and unreferenced objects from the output PDF.
    pub prune_dropped_pages: bool,
    /// Remove the hidden side's image data on pages kept as left-only/right-only.
    pub redact_hidden: bool,
    /// Per-page manual Split/Keep/LeftOnly/RightOnly/Drop overrides (1-based page number).
    pub page_overrides: BTreeMap<usize, PageOverride>,
    /// Axis automatic detection may split along (`--split-axis`).
    pub split_axis: SplitAxisMode,
    /// Output order of top/bottom split pages (`--vertical-order`).
    pub vertical_order: VerticalOrder,
    /// Scan-cleanup pipeline options (orientation, adaptive gutter, Layer 1/2).
    pub clean: CleanOptions,
}

impl Default for SplitOptions {
    fn default() -> Self {
        Self {
            rtl: false,
            direction_mode: DirectionMode::Auto,
            ratio: 1.2,
            overlap: 0.0,
            no_visual: false,
            no_split: false,
            gutter_threshold: 18.0,
            drop_blank_pages: false,
            prune_dropped_pages: false,
            redact_hidden: false,
            page_overrides: BTreeMap::new(),
            split_axis: SplitAxisMode::Auto,
            vertical_order: VerticalOrder::TopToBottom,
            clean: CleanOptions::default(),
        }
    }
}

fn direction_mode_fingerprint_code(mode: DirectionMode) -> &'static str {
    match mode {
        DirectionMode::Auto => "auto",
        DirectionMode::Ltr => "ltr",
        DirectionMode::Rtl => "rtl",
    }
}

impl SplitOptions {
    /// Feed the canonical fingerprint representation of these options.
    /// Exhaustive destructuring makes a newly added option a compile error
    /// until it participates in speculative cache fingerprints.
    pub(crate) fn fingerprint(&self, h: &mut Sha256) {
        let SplitOptions {
            rtl,
            direction_mode,
            ratio,
            overlap,
            no_visual,
            no_split,
            gutter_threshold,
            drop_blank_pages,
            prune_dropped_pages,
            redact_hidden,
            page_overrides,
            split_axis,
            vertical_order,
            clean,
        } = self;
        digest_str(h, "split-v1");
        digest_str(h, split_axis.as_code());
        digest_str(h, vertical_order.as_code());
        digest_bool(h, *rtl);
        digest_str(h, direction_mode_fingerprint_code(*direction_mode));
        digest_f64(h, *ratio);
        digest_f64(h, *overlap);
        digest_bool(h, *no_visual);
        digest_bool(h, *no_split);
        digest_f64(h, *gutter_threshold);
        digest_bool(h, *drop_blank_pages);
        digest_bool(h, *prune_dropped_pages);
        digest_bool(h, *redact_hidden);
        for (&page, ov) in page_overrides {
            h.update((page as u64).to_le_bytes());
            digest_str(h, ov.as_code());
        }
        digest_str(h, "clean-v1");
        clean.fingerprint(h);
    }

    /// Resolve the requested direction mode (`rtl: true` takes precedence for backward compatibility).
    pub fn resolved_direction_mode(&self) -> DirectionMode {
        if self.rtl {
            DirectionMode::Rtl
        } else {
            self.direction_mode
        }
    }

    /// Validate all numeric bounds and 1-based page override keys.
    ///
    /// ```
    /// use pdfukei::splitter::SplitOptions;
    ///
    /// let mut opts = SplitOptions::default();
    /// assert!(opts.validate().is_ok());
    ///
    /// opts.overlap = 0.5;
    /// assert!(opts.validate().is_err());
    /// ```
    pub fn validate(&self) -> Result<()> {
        if !self.ratio.is_finite() || self.ratio <= 0.0 {
            return Err(PdfukeiError::InvalidRatio(self.ratio));
        }
        if !self.overlap.is_finite() || !(0.0..0.5).contains(&self.overlap) {
            return Err(PdfukeiError::InvalidOverlap(self.overlap));
        }
        if !self.gutter_threshold.is_finite() || self.gutter_threshold < 0.0 {
            return Err(PdfukeiError::InvalidGutterThreshold(self.gutter_threshold));
        }
        if self.page_overrides.contains_key(&0) {
            return Err(PdfukeiError::ZeroPageNumber {
                flag: "page_overrides",
            });
        }
        self.clean.validate()?;
        Ok(())
    }

    /// Convert into [`DetectorConfig`] for document analysis.
    pub fn to_detector_config(&self) -> DetectorConfig {
        DetectorConfig {
            ratio: self.ratio,
            no_visual: self.no_visual,
            no_split: self.no_split,
            gutter_threshold: self.gutter_threshold,
            adaptive_gutter: self.clean.adaptive_gutter,
            direction_mode: self.resolved_direction_mode(),
            drop_blank_pages: self.drop_blank_pages,
            page_overrides: self.page_overrides.clone(),
            split_axis: self.split_axis,
        }
    }
}
