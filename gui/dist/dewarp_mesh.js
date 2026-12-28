// Pure (DOM-free) dewarp mesh geometry for the GUI blue-grid editor.
//
// Mesh shape (normalized display space of one output page, top-left origin):
//   { top: [[x, y], ...], bottom: [[x, y], ...], depth: number }
// - 2..5 control points per curve, strictly increasing x inside [0, 1]
// - the top curve always stays at least MIN_CURVE_GAP above the bottom curve
// - depth (cylindrical depth perception) stays inside [MIN_DEPTH, MAX_DEPTH]
//
// This module mirrors the core `DewarpMesh` contract
// (`src/clean/dewarp/mod.rs`) without duplicating the Rust geometry: it only
// produces the editable control points, the SVG grid preview, and the
// `--dewarp-mesh` serialization the backend re-validates.

export const MIN_CONTROL_POINTS = 2;
export const MAX_CONTROL_POINTS = 5;
export const MIN_DEPTH = 0.5;
export const MAX_DEPTH = 5.0;
export const DEFAULT_DEPTH = 2.0;
export const MIN_CURVE_GAP = 0.02;

const X_EPSILON = 1e-3;

function isFiniteNumber(value) {
  return typeof value === "number" && Number.isFinite(value);
}

export function clamp01(value, fallback = 0) {
  if (!isFiniteNumber(value)) return fallback;
  return Math.min(1, Math.max(0, value));
}

export function round6(value) {
  return Math.round(value * 1e6) / 1e6;
}

/** Clamp a depth perception factor into the core `[0.5, 5.0]` range. */
export function sanitizeDepth(value) {
  if (!isFiniteNumber(value)) return DEFAULT_DEPTH;
  return Math.min(MAX_DEPTH, Math.max(MIN_DEPTH, value));
}

/** Deep copy of a mesh (safe against caller mutation). */
export function cloneDewarpMesh(mesh) {
  const src = mesh ?? {};
  const copyCurve = (curve, fallback) =>
    Array.isArray(curve)
      ? curve.map((pt) => [Number(pt?.[0]) || 0, Number(pt?.[1]) || 0])
      : fallback.map((pt) => [...pt]);
  return {
    top: copyCurve(src.top, [[0, 0], [0.5, 0], [1, 0]]),
    bottom: copyCurve(src.bottom, [[0, 1], [0.5, 1], [1, 1]]),
    depth: sanitizeDepth(src.depth),
  };
}

/** Identity mesh spanning the full upright `[0, 1]^2` canvas. */
export function createDewarpMesh(depth = DEFAULT_DEPTH) {
  return {
    top: [
      [0, 0],
      [0.5, 0],
      [1, 0],
    ],
    bottom: [
      [0, 1],
      [0.5, 1],
      [1, 1],
    ],
    depth: sanitizeDepth(depth),
  };
}

/**
 * Normalize one curve: drop malformed points, clamp to `[0, 1]^2`, sort by x,
 * enforce strict x monotonicity, and cap the point count. Returns `null` when
 * fewer than two usable points remain.
 */
function sanitizeCurve(raw) {
  if (!Array.isArray(raw)) return null;
  const pts = [];
  for (const entry of raw) {
    if (!Array.isArray(entry) || entry.length < 2) continue;
    const x = entry[0];
    const y = entry[1];
    if (!isFiniteNumber(x) || !isFiniteNumber(y)) continue;
    pts.push([clamp01(x), clamp01(y)]);
  }
  if (pts.length < MIN_CONTROL_POINTS) return null;
  pts.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const capped = pts.slice(0, MAX_CONTROL_POINTS);
  const out = [];
  for (let i = 0; i < capped.length; i += 1) {
    const remaining = capped.length - 1 - i;
    const minX = out.length === 0 ? 0 : out[out.length - 1][0] + X_EPSILON;
    const maxX = 1 - remaining * X_EPSILON;
    if (minX > maxX) return null;
    const x = Math.min(maxX, Math.max(minX, capped[i][0]));
    out.push([round6(x), round6(capped[i][1])]);
  }
  return out;
}

/**
 * Monotone cubic Hermite (PCHIP) tangents through `points` (sorted by x).
 * Shape-preserving: the interpolant never overshoots the local data range,
 * unlike a plain natural cubic spline with near-duplicate x values.
 */
function pchipTangents(points) {
  const n = points.length;
  const m = new Array(n).fill(0);
  if (n === 2) {
    const d = (points[1][1] - points[0][1]) / (points[1][0] - points[0][0]);
    return [d, d];
  }
  const h = [];
  const delta = [];
  for (let i = 0; i < n - 1; i += 1) {
    h[i] = points[i + 1][0] - points[i][0];
    delta[i] = (points[i + 1][1] - points[i][1]) / h[i];
  }
  m[0] = delta[0];
  m[n - 1] = delta[n - 2];
  for (let i = 1; i < n - 1; i += 1) {
    if (delta[i - 1] * delta[i] <= 0) {
      m[i] = 0;
    } else {
      const w1 = 2 * h[i] + h[i - 1];
      const w2 = h[i] + 2 * h[i - 1];
      m[i] = (w1 + w2) / (w1 / delta[i - 1] + w2 / delta[i]);
    }
  }
  return m;
}

/** Cubic (monotone Hermite) y at `x` for a curve sorted by x (clamped outside). */
export function sampleCurveY(points, x) {
  if (!Array.isArray(points) || points.length === 0) return 0;
  if (points.length === 1) return points[0][1];
  const px = isFiniteNumber(x) ? x : 0;
  if (px <= points[0][0]) return points[0][1];
  const last = points[points.length - 1];
  if (px >= last[0]) return last[1];
  const m = pchipTangents(points);
  let i = 0;
  while (i < points.length - 2 && px > points[i + 1][0]) i += 1;
  const [x0, y0] = points[i];
  const [x1, y1] = points[i + 1];
  const h = x1 - x0;
  if (h <= 0) return y1;
  const t = (px - x0) / h;
  const t2 = t * t;
  const t3 = t2 * t;
  return (
    (2 * t3 - 3 * t2 + 1) * y0 +
    (t3 - 2 * t2 + t) * h * m[i] +
    (-2 * t3 + 3 * t2) * y1 +
    (t3 - t2) * h * m[i + 1]
  );
}

/** Sample a curve into `count` evenly spaced `[x, y]` points across x 0..1. */
export function sampleCurve(points, count = 32) {
  const n = Number.isInteger(count) && count >= 2 ? count : 32;
  const out = [];
  for (let i = 0; i < n; i += 1) {
    const x = i / (n - 1);
    out.push([x, Math.min(1, Math.max(0, sampleCurveY(points, x)))]);
  }
  return out;
}

/**
 * Generate the blue grid overlay: horizontal polylines (rows) and vertical
 * segments (columns) blending between the top and bottom curves.
 */
export function meshGridLines(mesh, { columns = 8, rows = 5 } = {}) {
  const safe = sanitizeDewarpMesh(mesh) ?? createDewarpMesh();
  const cols = Math.max(1, Math.min(32, Math.floor(columns) || 8));
  const rowCount = Math.max(1, Math.min(32, Math.floor(rows) || 5));
  const top = sampleCurve(safe.top, cols + 1);
  const bottom = sampleCurve(safe.bottom, cols + 1);
  const horizontals = [];
  for (let r = 0; r <= rowCount; r += 1) {
    const t = r / rowCount;
    horizontals.push(
      top.map(([x, ty], i) => [x, ty + (bottom[i][1] - ty) * t])
    );
  }
  const verticals = [];
  for (let c = 0; c <= cols; c += 1) {
    verticals.push([
      [top[c][0], top[c][1]],
      [bottom[c][0], bottom[c][1]],
    ]);
  }
  return { horizontals, verticals, top, bottom };
}

function curvesCross(mesh) {
  for (let i = 0; i <= 32; i += 1) {
    const x = i / 32;
    if (sampleCurveY(mesh.top, x) > sampleCurveY(mesh.bottom, x) - MIN_CURVE_GAP + 1e-9) {
      return true;
    }
  }
  return false;
}

/**
 * Drag one control point with boundary clamping: x stays between its
 * neighbors (strict order), y stays in `[0, 1]`, and the two curves never
 * cross. Invalid targets return an unchanged copy.
 */
export function dragMeshPoint(mesh, target, point) {
  const next = cloneDewarpMesh(mesh);
  const curve = target?.curve === "bottom" ? "bottom" : "top";
  const index = Math.trunc(Number(target?.index));
  const pts = next[curve];
  if (!Number.isInteger(index) || index < 0 || index >= pts.length) return next;
  if (!point || !isFiniteNumber(point.x) || !isFiniteNumber(point.y)) return next;

  const other = next[curve === "top" ? "bottom" : "top"];
  const lo = index === 0 ? 0 : pts[index - 1][0] + X_EPSILON;
  const hi = index === pts.length - 1 ? 1 : pts[index + 1][0] - X_EPSILON;
  if (lo > hi) return next;
  const x = Math.min(hi, Math.max(lo, clamp01(point.x)));
  const otherY = sampleCurveY(other, x);
  const wanted = clamp01(point.y);
  const y = curve === "top"
    ? Math.min(wanted, otherY - MIN_CURVE_GAP)
    : Math.max(wanted, otherY + MIN_CURVE_GAP);

  const previous = pts[index];
  pts[index] = [round6(x), round6(Math.min(1, Math.max(0, y)))];
  if (curvesCross(next)) {
    pts[index] = previous;
  }
  return next;
}

/** Normalize a mesh; returns `null` when either curve is unusable. */
export function sanitizeDewarpMesh(raw) {
  const src = raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
  const top = sanitizeCurve(src.top);
  const bottom = sanitizeCurve(src.bottom);
  if (!top || !bottom) return null;
  const mesh = { top, bottom, depth: sanitizeDepth(src.depth) };
  // Crossing curves cannot be repaired without guessing intent: reject so
  // callers fall back to a valid default mesh.
  if (curvesCross(mesh)) return null;
  return mesh;
}

/** Structural equality of two meshes (after sanitizing). */
export function meshEquals(a, b) {
  return JSON.stringify(sanitizeDewarpMesh(a)) === JSON.stringify(sanitizeDewarpMesh(b));
}

/** Convert to the Tauri backend DTO (`topPts` / `bottomPts` / `depthPerception`). */
export function toBackendMesh(mesh) {
  const safe = sanitizeDewarpMesh(mesh) ?? createDewarpMesh();
  return {
    topPts: safe.top.map(([x, y]) => [x, y]),
    bottomPts: safe.bottom.map(([x, y]) => [x, y]),
    depthPerception: safe.depth,
  };
}

/** Parse a Tauri backend DTO back into a local mesh. */
export function fromBackendMesh(raw) {
  if (!raw || typeof raw !== "object") return null;
  return sanitizeDewarpMesh({
    top: raw.topPts ?? raw.top_pts ?? raw.top,
    bottom: raw.bottomPts ?? raw.bottom_pts ?? raw.bottom,
    depth: raw.depthPerception ?? raw.depth_perception ?? raw.depth,
  });
}

function formatCoord(value) {
  return String(round6(value));
}

/**
 * Serialize as a CLI `--dewarp-mesh` specification:
 * `<1-based page>:<top x,y,...>|<bottom x,y,...>|<depth>`.
 */
export function toCliMeshSpec(mesh, pageNumber = 1) {
  const page = Math.trunc(Number(pageNumber));
  if (!Number.isInteger(page) || page < 1) {
    throw new RangeError("pageNumber must be a positive integer");
  }
  const safe = sanitizeDewarpMesh(mesh) ?? createDewarpMesh();
  const fmt = (curve) => curve.map(([x, y]) => `${formatCoord(x)},${formatCoord(y)}`).join(",");
  return `${page}:${fmt(safe.top)}|${fmt(safe.bottom)}|${formatCoord(safe.depth)}`;
}

/**
 * Overlay rectangle (fractions of the preview image) for one output half.
 * `left`/`right` split halves cover half of the input page in Before view;
 * single/whole pages cover the full image.
 */
export function halfOverlayRect(half) {
  if (half === "left") return { left: 0, top: 0, width: 0.5, height: 1 };
  if (half === "right") return { left: 0.5, top: 0, width: 0.5, height: 1 };
  return { left: 0, top: 0, width: 1, height: 1 };
}
