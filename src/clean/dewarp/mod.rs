//! Apache-2.0 clean-room cylindrical surface page dewarping
//! (`--dewarp` / `--dewarp-pages` / `--dewarp-mesh` / `--dewarp-depth`).
//!
//! All coordinates use normalized display space of the post-split output page
//! (`top-left origin`, `[0.0, 1.0] x [0.0, 1.0]`).

pub(crate) mod model;
pub(crate) mod resample;
pub(crate) mod trace;

pub use model::CylindricalDewarpModel;
pub use resample::dewarp_rgb_catmull_rom;
pub use trace::{GeometricDewarpEstimator, mesh_max_curvature};

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::{Document, ObjectId};

use crate::cancel::check_cancel;
use crate::detector::rgba_premul_to_grayscale_on_white;
use crate::splitter::OutputPageLayout;
use crate::{PdfukeiError, Result};

use super::CleanOptions;
use super::compose::{ANALYSIS_DPI, analysis_render_scale};
use super::plan::decide_page_for_doc;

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

/// Pre-resolved per-output-page dewarp decision shared between Layer 1 and Layer 2
/// so automatic 150 DPI estimation runs at most once per page.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedPageDewarp {
    pub status: DewarpStatus,
    pub mesh: Option<DewarpMesh>,
    pub curvature: Option<f64>,
}

impl ResolvedPageDewarp {
    /// Skipped/unrequested dewarp with no mesh or curvature.
    /// Matches the historical `Some(Skipped)` telemetry carried into Layer 2 DTOs.
    pub(crate) fn skipped() -> Self {
        Self {
            status: DewarpStatus::Skipped,
            mesh: None,
            curvature: None,
        }
    }

    /// Successful manual dewarp applied with a resolved mesh and rounded curvature.
    pub(crate) fn applied(mesh: DewarpMesh, curvature: f64) -> Self {
        Self::with_mesh(DewarpStatus::Applied, mesh, curvature)
    }

    /// Resolved estimate carrying estimator status, mesh, and rounded curvature.
    pub(crate) fn with_mesh(status: DewarpStatus, mesh: DewarpMesh, curvature: f64) -> Self {
        Self {
            status,
            mesh: Some(mesh),
            curvature: Some(curvature),
        }
    }

    /// Compose/preview predicate: any `Applied` status counts, even without a mesh.
    pub(crate) fn is_applied(&self) -> bool {
        self.status == DewarpStatus::Applied
    }

    /// Layer 2 raster predicate: unrolling requires `Applied` status *and* a mesh.
    pub(crate) fn has_applied_mesh(&self) -> bool {
        self.is_applied() && self.mesh.is_some()
    }
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

/// Resolve dewarp status and mesh for `indices` (0-based indices into `output_layout`).
///
/// Keyed by 1-based `output_page_number`. Pages with no dewarp intent are omitted so
/// telemetry stays unchanged (`dewarp_status: None`) when dewarp is off or selective.
pub(crate) fn resolve_dewarp_for_pages(
    doc: &mut Document,
    output_layout: &[OutputPageLayout],
    indices: &[usize],
    clean: &CleanOptions,
    cancel: Option<&AtomicBool>,
) -> Result<BTreeMap<usize, ResolvedPageDewarp>> {
    let mut resolved = BTreeMap::new();
    if !clean.is_dewarp_enabled() {
        return Ok(resolved);
    }
    check_cancel(cancel)?;

    let ordered_page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if ordered_page_ids.len() != output_layout.len() {
        return Err(PdfukeiError::PdfStructure(format!(
            "Dewarp resolution page count mismatch (doc={}, layout={})",
            ordered_page_ids.len(),
            output_layout.len()
        )));
    }

    let mut auto_indices = Vec::new();
    for &idx in indices {
        check_cancel(cancel)?;
        let out_num = output_layout[idx].output_page_number;
        if !clean.has_explicit_dewarp_intent(out_num) {
            continue;
        }
        let ov = clean.page_overrides.get(&out_num);
        let page_id = ordered_page_ids[idx];
        let decision = decide_page_for_doc(doc, page_id, clean, out_num)?;
        let skipped = decision.layer2_skip.is_some() || decision.dewarp_mode == DewarpMode::Off;
        if skipped {
            resolved.insert(out_num, ResolvedPageDewarp::skipped());
            continue;
        }

        match decision.dewarp_mode {
            DewarpMode::Off => {
                resolved.insert(out_num, ResolvedPageDewarp::skipped());
            }
            DewarpMode::Manual => {
                if let Some(mesh) = ov.and_then(|o| o.dewarp_mesh.clone()) {
                    let curvature = round4(mesh_max_curvature(&mesh));
                    resolved.insert(out_num, ResolvedPageDewarp::applied(mesh, curvature));
                }
            }
            DewarpMode::Auto => {
                auto_indices.push(idx);
            }
        }
    }

    if auto_indices.is_empty() {
        return Ok(resolved);
    }

    let mut pdf_bytes = Vec::new();
    doc.save_to(&mut pdf_bytes).map_err(|e| {
        PdfukeiError::VisualRender(format!(
            "Failed to serialize split PDF for automatic dewarp estimation: {e}"
        ))
    })?;
    let pdf = Pdf::new(Arc::new(pdf_bytes)).map_err(|e| {
        PdfukeiError::VisualRender(format!(
            "Failed to parse split PDF with hayro for automatic dewarp estimation: {e:?}"
        ))
    })?;
    let pages = pdf.pages();
    let cache = RenderCache::new();
    let interpreter = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    let estimator = GeometricDewarpEstimator::with_depth(clean.dewarp_depth);
    let base_scale = ANALYSIS_DPI / 72.0;

    for idx in auto_indices {
        check_cancel(cancel)?;
        let out_num = output_layout[idx].output_page_number;
        let page = pages.get(idx).ok_or(PdfukeiError::PageOutOfRange {
            page: idx + 1,
            total: pages.len(),
        })?;
        let (disp_w, disp_h) = page.render_dimensions();
        let scale = analysis_render_scale(disp_w.max(disp_h), base_scale);
        let pixmap = render(
            page,
            &cache,
            &interpreter,
            &render_settings,
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                ..Default::default()
            },
        );
        let w = pixmap.width() as usize;
        let h = pixmap.height() as usize;
        let gray_u8: Vec<u8> = rgba_premul_to_grayscale_on_white(pixmap.data_as_u8_slice())
            .into_iter()
            .map(|v| v.round().clamp(0.0, 255.0) as u8)
            .collect();
        drop(pixmap);

        let est = estimator.estimate(&gray_u8, w, h, cancel)?;
        resolved.insert(
            out_num,
            ResolvedPageDewarp::with_mesh(est.status, est.mesh, round4(est.max_curvature)),
        );
    }

    Ok(resolved)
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
    fn resolved_dewarp_helpers_preserve_compose_and_enhance_predicate_gap() {
        let skipped = ResolvedPageDewarp::skipped();
        assert_eq!(skipped.status, DewarpStatus::Skipped);
        assert!(skipped.mesh.is_none() && skipped.curvature.is_none());
        assert!(!skipped.is_applied());
        assert!(!skipped.has_applied_mesh());

        let applied = ResolvedPageDewarp::applied(DewarpMesh::identity(), 0.125);
        assert_eq!(applied.status, DewarpStatus::Applied);
        assert!(applied.mesh.is_some());
        assert_eq!(applied.curvature, Some(0.125));
        assert!(applied.is_applied());
        assert!(applied.has_applied_mesh());

        // FlatSkipped estimates still carry a mesh into telemetry but are not applied.
        let flat =
            ResolvedPageDewarp::with_mesh(DewarpStatus::FlatSkipped, DewarpMesh::identity(), 0.0);
        assert!(!flat.is_applied());
        assert!(!flat.has_applied_mesh());
        assert!(flat.mesh.is_some());

        // Applied without a mesh: compose treats it as applied, Layer 2 does not rasterize.
        let meshless = ResolvedPageDewarp {
            status: DewarpStatus::Applied,
            mesh: None,
            curvature: None,
        };
        assert!(meshless.is_applied());
        assert!(!meshless.has_applied_mesh());
    }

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
