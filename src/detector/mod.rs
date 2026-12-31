//! Two-stage spread detection, writing-direction detection, and blank-page analysis.

mod analyze;
mod decision;
mod direction;
mod grid;
mod image;
mod options;

pub(crate) use analyze::MAX_ANALYSIS_DIM_PX;
pub use analyze::{
    DocumentAnalysis, OrientationVote, PageMetrics, RegionBlankness, analyze_document,
    analyze_document_with_cancel, is_portrait_split_candidate,
};
pub use decision::{
    DecisionCounts, DropReason, HalfKeepReason, KeepReason, PageDetection, SplitDecision,
    SplitReason,
};
pub use direction::analyze_writing_direction_vote;
pub(crate) use image::luma_rgb;
pub use image::{
    analyze_grayscale_gutter, analyze_region_blankness, analyze_spread_halves_blankness,
    find_adaptive_gutter_split, rgba_premul_to_grayscale_on_white, transpose_grayscale,
};
pub use options::{
    BLANK_PAGE_STDDEV_THRESHOLD, DetectedDirection, DetectorConfig, DirectionMode, PageOverride,
    SplitAxisMode, VerticalOrder,
};
