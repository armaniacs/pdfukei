//! Apache-2.0 clean-room cylindrical surface page dewarping (`--dewarp-mesh` / `--dewarp-depth`).
//!
//! All coordinates use normalized display space of the post-split output page
//! (`top-left origin`, `[0.0, 1.0] x [0.0, 1.0]`).

pub(crate) mod model;
pub(crate) mod resample;

pub use model::CylindricalDewarpModel;
pub use resample::dewarp_rgb_catmull_rom;

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

use crate::{PdfukeiError, Result};

/// Default cylindrical depth perception factor (`--dewarp-depth`).
pub const DEFAULT_DEWARP_DEPTH: f64 = 2.0;
/// Minimum valid cylindrical depth perception factor.
pub const MIN_DEWARP_DEPTH: f64 = 0.5;
/// Maximum valid cylindrical depth perception factor.
pub const MAX_DEWARP_DEPTH: f64 = 5.0;
/// Minimum control points per top/bottom boundary curve.
pub const MIN_DEWARP_CONTROL_POINTS: usize = 2;
/// Maximum control points per top/bottom boundary curve.
pub const MAX_DEWARP_CONTROL_POINTS: usize = 5;

/// Outcome status of page dewarping recorded in telemetry (`--dry-run --format json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DewarpStatus {
    Applied,
    FlatSkipped,
    Skipped,
}

/// Per-page or document-level dewarping policy mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DewarpMode {
    #[default]
    Off,
    Auto,
    Manual,
}

/// Normalized cylindrical + projective page surface mesh in top-left `[0, 1]^2` display space.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DewarpMesh {
    /// Control points along the top page/content boundary, strictly increasing in `x`.
    pub top_pts: Vec<[f64; 2]>,
    /// Control points along the bottom page/content boundary, strictly increasing in `x`.
    pub bottom_pts: Vec<[f64; 2]>,
    /// Relative cylindrical depth perception factor in `[0.5, 5.0]`.
    pub depth_perception: f64,
}

impl DewarpMesh {
    /// Return an identity mesh spanning the full `[0.0, 1.0]^2` upright canvas.
    pub fn identity() -> Self {
        Self {
            top_pts: vec![[0.0, 0.0], [0.5, 0.0], [1.0, 0.0]],
            bottom_pts: vec![[0.0, 1.0], [0.5, 1.0], [1.0, 1.0]],
            depth_perception: DEFAULT_DEWARP_DEPTH,
        }
    }

    /// Validate control point counts, coordinate bounds, strict horizontal monotonicity,
    /// non-crossing top/bottom curves, and non-degenerate perspective corners.
    pub fn validate(&self) -> Result<()> {
        validate_dewarp_depth(self.depth_perception)?;
        validate_curve_points(&self.top_pts, "top")?;
        validate_curve_points(&self.bottom_pts, "bottom")?;
        let _ = CylindricalDewarpModel::new(self, 1000, 1000)?;
        Ok(())
    }

    /// Format this mesh as a CLI `--dewarp-mesh` specification body (without `<page>:` prefix).
    pub fn to_cli_spec_body(&self) -> String {
        let fmt_pts = |pts: &[[f64; 2]]| -> String {
            pts.iter()
                .map(|[x, y]| format!("{},{}", fmt_coord(*x), fmt_coord(*y)))
                .collect::<Vec<_>>()
                .join(",")
        };
        format!(
            "{}|{}|{}",
            fmt_pts(&self.top_pts),
            fmt_pts(&self.bottom_pts),
            fmt_coord(self.depth_perception)
        )
    }
}

/// Output of an automatic surface estimator (`DewarpEstimator`).
#[derive(Debug, Clone, PartialEq)]
pub struct DewarpEstimate {
    pub status: DewarpStatus,
    pub mesh: DewarpMesh,
    pub max_curvature: f64,
    pub max_tilt: f64,
    pub fit_residual: f64,
}

/// Trait boundary for automatic page-surface estimators (geometric tracer today, optional ONNX later).
pub trait DewarpEstimator: Send + Sync {
    /// Estimate a normalized cylindrical/projective mesh from an upright 150 DPI
    /// grayscale page buffer (`width * height` bytes, top-left origin).
    fn estimate(
        &self,
        gray: &[u8],
        width: usize,
        height: usize,
        cancel: Option<&AtomicBool>,
    ) -> Result<DewarpEstimate>;
}

/// Validate `--dewarp-depth` bounds.
pub fn validate_dewarp_depth(depth: f64) -> Result<()> {
    if !depth.is_finite() || !(MIN_DEWARP_DEPTH..=MAX_DEWARP_DEPTH).contains(&depth) {
        return Err(PdfukeiError::InvalidDewarpDepth(depth));
    }
    Ok(())
}

fn validate_curve_points(pts: &[[f64; 2]], side: &str) -> Result<()> {
    if !(MIN_DEWARP_CONTROL_POINTS..=MAX_DEWARP_CONTROL_POINTS).contains(&pts.len()) {
        return Err(PdfukeiError::InvalidDewarpMeshSpec(format!(
            "{side} curve must have {MIN_DEWARP_CONTROL_POINTS}..={MAX_DEWARP_CONTROL_POINTS} points (got {})",
            pts.len()
        )));
    }
    let mut prev_x: Option<f64> = None;
    for &[x, y] in pts {
        if !x.is_finite() || !y.is_finite() {
            return Err(PdfukeiError::InvalidDewarpMeshSpec(format!(
                "non-finite {side} coordinate ({x},{y})"
            )));
        }
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
            return Err(PdfukeiError::InvalidDewarpMeshSpec(format!(
                "{side} coordinate ({x},{y}) outside [0.0, 1.0]"
            )));
        }
        if let Some(px) = prev_x
            && x <= px + 1e-6
        {
            return Err(PdfukeiError::InvalidDewarpMeshSpec(format!(
                "{side} curve x coordinates must be strictly increasing ({px} -> {x})"
            )));
        }
        prev_x = Some(x);
    }
    Ok(())
}

fn fmt_coord(v: f64) -> String {
    let rounded = (v * 1e6).round() / 1e6;
    if rounded.abs() < 1e-9 {
        "0".to_string()
    } else {
        format!("{rounded}")
    }
}

fn parse_point_list(raw: &str, full_token: &str) -> Result<Vec<[f64; 2]>> {
    let nums: Vec<f64> = raw
        .split(',')
        .map(|s| {
            s.trim()
                .parse::<f64>()
                .map_err(|_| PdfukeiError::InvalidDewarpMeshSpec(full_token.to_string()))
        })
        .collect::<Result<Vec<_>>>()?;
    if nums.len() < MIN_DEWARP_CONTROL_POINTS * 2 || !nums.len().is_multiple_of(2) {
        return Err(PdfukeiError::InvalidDewarpMeshSpec(full_token.to_string()));
    }
    let pts: Vec<[f64; 2]> = nums.as_chunks::<2>().0.to_vec();
    Ok(pts)
}

/// Parse `--dewarp-mesh` specifications:
/// `<1-based page>:<top x0,y0,x1,y1,...>|<bot x0,y0,x1,y1,...>[|<depth>]`
/// (multiple specs may be separated by `;` or repeated flags).
pub fn parse_dewarp_meshes(
    raw: &[String],
    default_depth: f64,
) -> Result<BTreeMap<usize, DewarpMesh>> {
    validate_dewarp_depth(default_depth)?;
    let mut map = BTreeMap::new();
    for arg in raw {
        for part in arg.split(';') {
            let token = part.trim();
            if token.is_empty() {
                return Err(PdfukeiError::InvalidDewarpMeshSpec(arg.clone()));
            }
            let Some((page_str, body)) = token.split_once(':') else {
                return Err(PdfukeiError::InvalidDewarpMeshSpec(token.to_string()));
            };
            let page: usize = page_str
                .trim()
                .parse()
                .map_err(|_| PdfukeiError::InvalidDewarpMeshSpec(token.to_string()))?;
            if page == 0 {
                return Err(PdfukeiError::ZeroPageNumber {
                    flag: "--dewarp-mesh",
                });
            }
            let segments: Vec<&str> = body.split('|').collect();
            if segments.len() != 2 && segments.len() != 3 {
                return Err(PdfukeiError::InvalidDewarpMeshSpec(token.to_string()));
            }
            let top_pts = parse_point_list(segments[0], token)?;
            let bottom_pts = parse_point_list(segments[1], token)?;
            let depth_perception = if segments.len() == 3 {
                let d: f64 = segments[2]
                    .trim()
                    .parse()
                    .map_err(|_| PdfukeiError::InvalidDewarpMeshSpec(token.to_string()))?;
                validate_dewarp_depth(d)?;
                d
            } else {
                default_depth
            };
            let mesh = DewarpMesh {
                top_pts,
                bottom_pts,
                depth_perception,
            };
            mesh.validate()?;
            if map.insert(page, mesh).is_some() {
                return Err(PdfukeiError::InvalidDewarpMeshSpec(token.to_string()));
            }
        }
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_dewarp_meshes_round_trips_and_validates() {
        let map = parse_dewarp_meshes(
            &[
                "1:0.0,0.02,0.5,0.0,1.0,0.01|0.0,0.98,0.5,1.0,1.0,0.99".to_string(),
                "3:0.1,0.05,0.9,0.06|0.05,0.95,0.95,0.94|2.5".to_string(),
            ],
            2.0,
        )
        .unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(map[&1].top_pts.len(), 3);
        assert!((map[&1].depth_perception - 2.0).abs() < 1e-9);
        assert_eq!(map[&3].top_pts.len(), 2);
        assert!((map[&3].depth_perception - 2.5).abs() < 1e-9);

        let body = map[&3].to_cli_spec_body();
        let reparsed = parse_dewarp_meshes(&[format!("3:{body}")], 2.0).unwrap();
        assert_eq!(reparsed[&3], map[&3]);
    }

    #[test]
    fn parse_dewarp_meshes_rejects_invalid_inputs() {
        assert!(matches!(
            parse_dewarp_meshes(&["0:0,0,1,0|0,1,1,1".to_string()], 2.0),
            Err(PdfukeiError::ZeroPageNumber {
                flag: "--dewarp-mesh"
            })
        ));
        assert!(matches!(
            parse_dewarp_meshes(&["1:0,0,1,0|0,1,1,1|9.0".to_string()], 2.0),
            Err(PdfukeiError::InvalidDewarpDepth(_))
        ));
        for bad in [
            "1:bad",
            "1:0,0|0,1,1,1",
            "1:0,0,0.5,0,0.3,0|0,1,1,1",
            "1:0,0,1.2,0|0,1,1,1",
            "1:0,0.8,1,0.8|0,0.2,1,0.2",
            "1:0,0,1,0|0,1,1,1;1:0,0,1,0|0,1,1,1",
            "",
        ] {
            assert!(
                matches!(
                    parse_dewarp_meshes(&[bad.to_string()], 2.0),
                    Err(PdfukeiError::InvalidDewarpMeshSpec(_))
                ),
                "expected InvalidDewarpMeshSpec for `{bad}`"
            );
        }
    }
}
