import assert from "node:assert/strict";
import test from "node:test";

import {
  DEFAULT_DEPTH,
  MAX_CONTROL_POINTS,
  MAX_DEPTH,
  MIN_CONTROL_POINTS,
  MIN_CURVE_GAP,
  MIN_DEPTH,
  clamp01,
  cloneDewarpMesh,
  createDewarpMesh,
  dragMeshPoint,
  fromBackendMesh,
  halfOverlayRect,
  meshEquals,
  meshGridLines,
  round6,
  sampleCurve,
  sampleCurveY,
  sanitizeDewarpMesh,
  sanitizeDepth,
  toBackendMesh,
  toCliMeshSpec,
} from "../dist/dewarp_mesh.js";

test("default mesh spans the full canvas with a valid depth", () => {
  const mesh = createDewarpMesh();
  assert.equal(mesh.depth, DEFAULT_DEPTH);
  assert.deepEqual(mesh.top, [[0, 0], [0.5, 0], [1, 0]]);
  assert.deepEqual(mesh.bottom, [[0, 1], [0.5, 1], [1, 1]]);
  assert.deepEqual(sanitizeDewarpMesh(mesh), mesh);
  assert.equal(sanitizeDepth(0.1), MIN_DEPTH);
  assert.equal(sanitizeDepth(9), MAX_DEPTH);
  assert.equal(sanitizeDepth(Number.NaN), DEFAULT_DEPTH);
});

test("sanitize clamps coordinates, sorts by x, and enforces strict x order", () => {
  const mesh = sanitizeDewarpMesh({
    top: [[0.5, -1], [0.5, 0.2], [0.2, 0.3], [0.9, 0.1]],
    bottom: [[0, 1], [1, 1]],
    depth: 3.5,
  });
  assert.ok(mesh);
  assert.equal(mesh.depth, 3.5);
  assert.ok(mesh.top.length >= MIN_CONTROL_POINTS && mesh.top.length <= MAX_CONTROL_POINTS);
  for (const [x, y] of mesh.top) {
    assert.ok(x >= 0 && x <= 1, `x in range: ${x}`);
    assert.ok(y >= 0 && y <= 1, `y in range: ${y}`);
  }
  for (let i = 1; i < mesh.top.length; i += 1) {
    assert.ok(mesh.top[i][0] > mesh.top[i - 1][0], "top x strictly increasing");
  }
  // Too many points are capped.
  const capped = sanitizeDewarpMesh({
    top: [[0, 0], [0.2, 0], [0.4, 0], [0.6, 0], [0.8, 0], [1, 0]],
    bottom: [[0, 1], [1, 1]],
  });
  assert.equal(capped.top.length, MAX_CONTROL_POINTS);
  // Fewer than two usable points is rejected.
  assert.equal(sanitizeDewarpMesh({ top: [[0, 0]], bottom: [[0, 1], [1, 1]] }), null);
});

test("crossing top/bottom curves are rejected instead of guessed", () => {
  assert.equal(
    sanitizeDewarpMesh({
      top: [[0, 0.8], [1, 0.8]],
      bottom: [[0, 0.2], [1, 0.2]],
    }),
    null
  );
});

test("cubic spline interpolation passes through control points and stays bounded", () => {
  const curve = [[0, 0.1], [0.4, 0.05], [0.7, 0.2], [1, 0.12]];
  for (const [x, y] of curve) {
    assert.ok(Math.abs(sampleCurveY(curve, x) - y) < 1e-9, `passes through ${x}`);
  }
  const samples = sampleCurve(curve, 17);
  assert.equal(samples.length, 17);
  assert.equal(samples[0][0], 0);
  assert.equal(samples[16][0], 1);
  for (const [, y] of samples) assert.ok(y >= 0 && y <= 1);
  // Clamped outside the control span.
  assert.equal(sampleCurveY(curve, -1), curve[0][1]);
  assert.equal(sampleCurveY(curve, 2), curve[curve.length - 1][1]);
});

test("grid lines interpolate between the top and bottom curves", () => {
  const mesh = createDewarpMesh();
  const grid = meshGridLines(mesh, { columns: 4, rows: 3 });
  assert.equal(grid.verticals.length, 5);
  assert.equal(grid.horizontals.length, 4);
  assert.deepEqual(grid.horizontals[0], grid.top);
  assert.deepEqual(grid.horizontals[3], grid.bottom);
  // Every vertical starts on the top curve and ends on the bottom curve.
  for (const [start, end] of grid.verticals) {
    assert.equal(start[1], 0);
    assert.equal(end[1], 1);
  }
});

test("dragging clamps to canvas bounds, neighbor order, and non-crossing", () => {
  const mesh = createDewarpMesh();
  // Out-of-range coordinates clamp to [0, 1].
  let moved = dragMeshPoint(mesh, { curve: "top", index: 0 }, { x: -5, y: -5 });
  assert.deepEqual(moved.top[0], [0, 0]);
  moved = dragMeshPoint(mesh, { curve: "bottom", index: 2 }, { x: 5, y: 5 });
  assert.deepEqual(moved.bottom[2], [1, 1]);
  // Middle point cannot pass its neighbors.
  moved = dragMeshPoint(mesh, { curve: "top", index: 1 }, { x: 0, y: 0 });
  assert.ok(moved.top[1][0] > moved.top[0][0]);
  moved = dragMeshPoint(mesh, { curve: "top", index: 1 }, { x: 1, y: 0 });
  assert.ok(moved.top[1][0] < moved.top[2][0]);
  // Top cannot cross the bottom curve.
  moved = dragMeshPoint(mesh, { curve: "top", index: 1 }, { x: 0.5, y: 0.99 });
  assert.ok(sampleCurveY(moved.top, 0.5) <= sampleCurveY(moved.bottom, 0.5) - MIN_CURVE_GAP + 1e-9);
  // Invalid target/index leaves the mesh unchanged.
  assert.deepEqual(dragMeshPoint(mesh, { curve: "top", index: 99 }, { x: 0.5, y: 0.5 }), mesh);
  assert.deepEqual(dragMeshPoint(mesh, { curve: "top", index: 1 }, { x: Number.NaN, y: 0 }), mesh);
  // Source mesh is never mutated.
  assert.deepEqual(mesh, createDewarpMesh());
});

test("backend DTO conversion roundtrips and CLI spec matches the core grammar", () => {
  const mesh = sanitizeDewarpMesh({
    top: [[0, 0.02], [0.5, 0], [1, 0.01]],
    bottom: [[0, 0.98], [0.5, 1], [1, 0.99]],
    depth: 2.5,
  });
  const dto = toBackendMesh(mesh);
  assert.deepEqual(dto.topPts, mesh.top);
  assert.deepEqual(dto.bottomPts, mesh.bottom);
  assert.equal(dto.depthPerception, 2.5);
  assert.ok(meshEquals(fromBackendMesh(dto), mesh));
  assert.equal(fromBackendMesh(null), null);

  const spec = toCliMeshSpec(mesh, 3);
  assert.match(spec, /^3:0,0\.02,0\.5,0,1,0\.01\|0,0\.98,0\.5,1,1,0\.99\|2\.5$/);
  assert.throws(() => toCliMeshSpec(mesh, 0), RangeError);
  // 2-point curves keep the compact core format.
  assert.equal(
    toCliMeshSpec({ top: [[0, 0], [1, 0]], bottom: [[0, 1], [1, 1]], depth: 2 }, 1),
    "1:0,0,1,0|0,1,1,1|2"
  );
});

test("half overlay rects map split halves onto the input page", () => {
  assert.deepEqual(halfOverlayRect("left"), { left: 0, top: 0, width: 0.5, height: 1 });
  assert.deepEqual(halfOverlayRect("right"), { left: 0.5, top: 0, width: 0.5, height: 1 });
  assert.deepEqual(halfOverlayRect("single"), { left: 0, top: 0, width: 1, height: 1 });
  assert.deepEqual(halfOverlayRect(undefined), { left: 0, top: 0, width: 1, height: 1 });
});

test("cloneDewarpMesh is a deep, mutation-safe copy", () => {
  const mesh = createDewarpMesh();
  const copy = cloneDewarpMesh(mesh);
  copy.top[1][1] = 0.5;
  assert.equal(mesh.top[1][1], 0);
});

test("clamp01 and round6 clamp defaults and round to six decimals", () => {
  assert.equal(clamp01(0.25), 0.25);
  assert.equal(clamp01(-1), 0);
  assert.equal(clamp01(2), 1);
  assert.equal(clamp01("0.5"), 0);
  assert.equal(clamp01(Number.NaN, 0.25), 0.25);
  assert.equal(clamp01(undefined, 1), 1);
  assert.equal(round6(1 / 3), 0.333333);
  assert.equal(round6(0.1234567), 0.123457);
  assert.equal(round6(0), 0);
});
