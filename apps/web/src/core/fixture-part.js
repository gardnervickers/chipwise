// FIXTURE. A frozen, fictional demo part built in code: a 120 × 80 × 20 mm bracket with a
// pocket, an unclassified recess, through holes, back counterbores and tapped holes. It stands
// in for a STEP file analysed by specify-core until the browser compute module is integrated.
// Nothing here is derived from a real file, a real machine or a real analysis.
import { circle, roundedRect, stadium, bounds, centroid, ccw, cw } from "./geom2d.js";
import { triangulate } from "./triangulate.js";

export const FIXTURE_ID = "fixture:demo-bracket/v1";

const PART = { w: 120, h: 80, t: 20, r: 6 };
const STOCK = { min: [-2, -2, -1.5], max: [122, 82, 22.5] };

// Setup frames in the project model's form: the work-coordinate origin and axes in model
// coordinates.
export const FRAMES = {
  top: { origin: [0, 0, PART.t], xAxis: [1, 0, 0], yAxis: [0, 1, 0], zAxis: [0, 0, 1] },
  back: { origin: [0, PART.h, 0], xAxis: [1, 0, 0], yAxis: [0, -1, 0], zAxis: [0, 0, -1] },
};

export function toModel(frame, p) {
  const { origin: o, xAxis: x, yAxis: y, zAxis: z } = frame;
  return [0, 1, 2].map((k) => o[k] + p[0] * x[k] + p[1] * y[k] + p[2] * z[k]);
}

export function toSetup(frame, m) {
  const d = [m[0] - frame.origin[0], m[1] - frame.origin[1], m[2] - frame.origin[2]];
  return [frame.xAxis, frame.yAxis, frame.zAxis].map((a) => a[0] * d[0] + a[1] * d[1] + a[2] * d[2]);
}

export const frameSide = (frame) => (frame.zAxis[2] > 0 ? "top" : "back");

// ------------------------------------------------------------------------------------------
// Mesh building: each face has its own vertices, so a face can be coloured and picked alone.
// ------------------------------------------------------------------------------------------

class MeshBuilder {
  constructor() {
    this.positions = []; this.normals = []; this.faceIds = []; this.indices = []; this.edges = [];
    this.faces = [];
  }

  face(info) {
    this.faces.push({ id: this.faces.length, ...info });
    return this.faces.length - 1;
  }

  vertex(face, p, n) {
    this.positions.push(p[0], p[1], p[2]);
    this.normals.push(n[0], n[1], n[2]);
    this.faceIds.push(face);
    return this.positions.length / 3 - 1;
  }

  // A plane face at height z: outer minus holes, normal up or down.
  planar(face, z, outer, holes, up) {
    const { points, triangles } = triangulate(outer, holes);
    const n = [0, 0, up ? 1 : -1];
    const base = this.positions.length / 3;
    for (const p of points) this.vertex(face, [p[0], p[1], z], n);
    for (const [a, b, c] of triangles) this.indices.push(base + a, base + (up ? b : c), base + (up ? c : b));
  }

  // The wall swept by a loop from z0 to z1. Material lies to the left of the loop's direction,
  // so the outward normal is its right-hand perpendicular. Smooth between gentle bends.
  wall(face, loop, z0, z1) {
    const n = loop.length;
    const segNormal = (i) => {
      const a = loop[i], b = loop[(i + 1) % n];
      const dx = b[0] - a[0], dy = b[1] - a[1], len = Math.hypot(dx, dy) || 1;
      return [dy / len, -dx / len, 0];
    };
    for (let i = 0; i < n; i++) {
      const a = loop[i], b = loop[(i + 1) % n];
      const ns = segNormal(i), prev = segNormal((i + n - 1) % n), next = segNormal((i + 1) % n);
      const smooth = (m) => (ns[0] * m[0] + ns[1] * m[1] > 0.85 ? norm([ns[0] + m[0], ns[1] + m[1], 0]) : ns);
      const na = smooth(prev), nb = smooth(next);
      const v0 = this.vertex(face, [a[0], a[1], z0], na), v1 = this.vertex(face, [b[0], b[1], z0], nb);
      const v2 = this.vertex(face, [b[0], b[1], z1], nb), v3 = this.vertex(face, [a[0], a[1], z1], na);
      this.indices.push(v0, v1, v2, v0, v2, v3);
    }
    this.edgeLoop(loop, z0);
    this.edgeLoop(loop, z1);
  }

  edgeLoop(loop, z) {
    for (let i = 0; i < loop.length; i++) {
      const a = loop[i], b = loop[(i + 1) % loop.length];
      this.edges.push(a[0], a[1], z, b[0], b[1], z);
    }
  }

  // Straight vertical edges where a loop has a sharp corner.
  creases(loop, z0, z1) {
    const n = loop.length;
    for (let i = 0; i < n; i++) {
      const a = loop[(i + n - 1) % n], b = loop[i], c = loop[(i + 1) % n];
      const u = norm([b[0] - a[0], b[1] - a[1], 0]), v = norm([c[0] - b[0], c[1] - b[1], 0]);
      if (u[0] * v[0] + u[1] * v[1] < 0.85) this.edges.push(b[0], b[1], z0, b[0], b[1], z1);
    }
  }

  build() {
    return {
      positions: new Float32Array(this.positions),
      normals: new Float32Array(this.normals),
      faceIds: new Float32Array(this.faceIds),
      indices: new Uint32Array(this.indices),
      edges: new Float32Array(this.edges),
      faces: this.faces,
    };
  }
}

function norm(v) {
  const l = Math.hypot(v[0], v[1], v[2]) || 1;
  return [v[0] / l, v[1] / l, v[2] / l];
}

// ------------------------------------------------------------------------------------------
// The part
// ------------------------------------------------------------------------------------------

function buildPart() {
  const T = PART.t;
  const outline = ccw(roundedRect(PART.w / 2, PART.h / 2, PART.w, PART.h, PART.r, 10));
  const pocket = { c: [40, 40], w: 50, h: 30, r: 3, depth: 8 };
  const pocketLoop = roundedRect(pocket.c[0], pocket.c[1], pocket.w, pocket.h, pocket.r, 6);
  const recess = { c: [100, 40], length: 30, width: 8, depth: 5 };
  const recessLoop = stadium(recess.c[0], recess.c[1], recess.length, recess.width, Math.PI / 2, 12);
  const holes = [[10, 10], [110, 10], [10, 70], [110, 70]];
  const holeD = 6.6;
  const cbore = { d: 11, depth: 6.5, at: [1, 3] }; // counterbored from the back, on holes 2 and 4
  const taps = [[80, 22], [80, 58]];
  const tap = { d: 4.2, depth: 12, thread: "M5 × 0.8", pitch: 0.8, threadDepth: 10 };

  const m = new MeshBuilder();
  const features = [];
  const feature = (f) => { features.push(f); return f; };
  const holeLoop = (c, d, n = 32) => circle(c[0], c[1], d / 2, n);

  // Top face: the outline minus every opening in it.
  const topHoles = [pocketLoop, recessLoop, ...holes.map((c) => holeLoop(c, holeD)), ...taps.map((c) => holeLoop(c, tap.d, 24))];
  const top = m.face({ label: "Top face", kind: "plane" });
  m.planar(top, T, outline, topHoles, true);
  feature({ id: "f-top", family: "face", label: "Top face", side: "top", faces: [top], outline,
    zTop: STOCK.max[2], zBottom: T, dims: { stock: STOCK.max[2] - T } });

  const bottomHoles = holes.map((c, i) => holeLoop(c, cbore.at.includes(i) ? cbore.d : holeD));
  const bottom = m.face({ label: "Bottom face", kind: "plane" });
  m.planar(bottom, 0, outline, bottomHoles, false);
  feature({ id: "f-bottom", family: "face", label: "Bottom face", side: "back", faces: [bottom], outline,
    zTop: 0, zBottom: STOCK.min[2], dims: { stock: -STOCK.min[2] } });

  const side = m.face({ label: "Outside wall", kind: "wall" });
  m.wall(side, outline, 0, T);
  feature({ id: "f-profile", family: "profile", label: "Outside profile", side: "top", faces: [side], outline,
    zTop: T, zBottom: 0, dims: { width: PART.w, length: PART.h, cornerRadius: PART.r, depth: T } });

  const pw = m.face({ label: "Pocket wall", kind: "wall" });
  m.wall(pw, cw(pocketLoop), T - pocket.depth, T);
  m.creases(pocketLoop, T - pocket.depth, T);
  const pf = m.face({ label: "Pocket floor", kind: "plane" });
  m.planar(pf, T - pocket.depth, pocketLoop, [], true);
  feature({ id: "f-pocket1", family: "pocket", label: "Pocket 50 × 30", side: "top", faces: [pw, pf], outline: pocketLoop,
    zTop: T, zBottom: T - pocket.depth, dims: { width: pocket.w, length: pocket.h, cornerRadius: pocket.r, depth: pocket.depth, minWidth: pocket.h } });

  const rw = m.face({ label: "Recess wall", kind: "wall" });
  m.wall(rw, cw(recessLoop), T - recess.depth, T);
  const rf = m.face({ label: "Recess floor", kind: "plane" });
  m.planar(rf, T - recess.depth, recessLoop, [], true);
  feature({ id: "f-recess1", family: "unrecognized", label: "Unclassified recess", side: "top", faces: [rw, rf], outline: recessLoop,
    zTop: T, zBottom: T - recess.depth, dims: { width: recess.width, length: recess.length, depth: recess.depth, minWidth: recess.width },
    note: "Detection could not classify these faces (fixture scenario)." });

  holes.forEach((c, i) => {
    const counterbored = cbore.at.includes(i);
    const wall = m.face({ label: `Hole ${i + 1} wall`, kind: "wall" });
    m.wall(wall, cw(holeLoop(c, holeD)), counterbored ? cbore.depth : 0, T);
    feature({ id: `f-hole${i + 1}`, family: "hole", label: `Hole ${i + 1} ⌀${holeD} through`, side: "top", faces: [wall],
      outline: holeLoop(c, holeD), center: c, zTop: T, zBottom: 0, dims: { diameter: holeD, depth: T, through: true } });
    if (!counterbored) return;
    const cw0 = m.face({ label: `Counterbore ${i + 1} wall`, kind: "wall" });
    m.wall(cw0, cw(holeLoop(c, cbore.d)), 0, cbore.depth);
    const step = m.face({ label: `Counterbore ${i + 1} seat`, kind: "plane" });
    m.planar(step, cbore.depth, holeLoop(c, cbore.d), [holeLoop(c, holeD)], false);
    const n = cbore.at.indexOf(i) + 1;
    feature({ id: `f-cbore${n}`, family: "counterbore", label: `Counterbore ${n} ⌀${cbore.d}`, side: "back", faces: [cw0, step],
      outline: holeLoop(c, cbore.d), center: c, zTop: 0, zBottom: cbore.depth, dims: { diameter: cbore.d, depth: cbore.depth } });
  });

  taps.forEach((c, i) => {
    const wall = m.face({ label: `Tapped hole ${i + 1} wall`, kind: "wall" });
    m.wall(wall, cw(holeLoop(c, tap.d, 24)), T - tap.depth, T);
    const floor = m.face({ label: `Tapped hole ${i + 1} bottom`, kind: "plane" });
    m.planar(floor, T - tap.depth, holeLoop(c, tap.d, 24), [], true);
    feature({ id: `f-tap${i + 1}`, family: "tapped-hole", label: `Tapped hole ${i + 1} ${tap.thread}`, side: "top", faces: [wall, floor],
      outline: holeLoop(c, tap.d, 24), center: c, zTop: T, zBottom: T - tap.depth,
      dims: { diameter: tap.d, depth: tap.depth, thread: tap.thread, pitch: tap.pitch, threadDepth: tap.threadDepth } });
  });

  m.creases(outline, 0, T);
  const mesh = m.build();
  for (const f of features) {
    for (const id of f.faces) mesh.faces[id].featureId = f.id;
    const c = f.center || centroid(f.outline);
    f.anchor = [c[0], c[1], f.zTop];
    if (f.family === "face") f.anchor = [PART.w / 2, PART.h / 2, f.side === "back" ? 0 : T];
    if (f.family === "profile") f.anchor = [PART.w, PART.h / 2, T / 2];
  }
  return { mesh, features };
}

// ------------------------------------------------------------------------------------------
// The detection the demo pretends to have made: setups and suggested operations, keyed by
// stable fixture keys. model.js turns these into project-model detection candidates.
// ------------------------------------------------------------------------------------------

export const DETECTION = Object.freeze({
  provenance: "fixture detection (frozen demo data, not specify-core output)",
  setups: [
    { id: "setup-top", name: "Top", frame: "top", note: "X0 Y0 at the part's corner, Z0 on the finished top" },
    { id: "setup-back", name: "Back", frame: "back", note: "Flipped about X. X0 Y0 at the part's corner, Z0 on the finished bottom" },
  ],
  operations: [
    { id: "op-top-face", setup: "setup-top", kind: "facing", features: ["f-top"], auto: { tool: "fm40", strategy: "zigzag" } },
    { id: "op-top-profile", setup: "setup-top", kind: "contour", features: ["f-profile"], auto: { tool: "em12", strategy: "climb" } },
    { id: "op-top-pocket", setup: "setup-top", kind: "pocket", features: ["f-pocket1"], auto: { tool: "em8", strategy: "adaptive" } },
    { id: "op-top-drill", setup: "setup-top", kind: "drill", features: ["f-hole1", "f-hole2", "f-hole3", "f-hole4"], auto: { tool: "drill6.6", strategy: "peck" } },
    { id: "op-top-tapdrill", setup: "setup-top", kind: "drill", features: ["f-tap1", "f-tap2"], auto: { tool: "drill4.2", strategy: "peck" } },
    { id: "op-back-face", setup: "setup-back", kind: "facing", features: ["f-bottom"], auto: { tool: "fm40", strategy: "zigzag" } },
    { id: "op-back-cbore", setup: "setup-back", kind: "bore", features: ["f-cbore1", "f-cbore2"], auto: { tool: "em6", strategy: "helical" } },
  ],
});

let cached = null;
export function fixturePart() {
  if (cached) return cached;
  const { mesh, features } = buildPart();
  const lo = [0, 0, 0], hi = [PART.w, PART.h, PART.t];
  cached = Object.freeze({
    id: FIXTURE_ID,
    filename: "demo-bracket.fixture",
    partId: "part:bracket",
    partName: "Bracket",
    units: "mm",
    fixture: true,
    bbox: [lo, hi],
    stock: STOCK,
    frames: FRAMES,
    mesh,
    features: new Map(features.map((f) => [f.id, f])),
    detection: DETECTION,
  });
  return cached;
}

// A feature's outline in a setup's XY, and its depth range in that setup's Z.
export function featureInSetup(feature, frame) {
  const loop = feature.outline.map(([x, y]) => toSetup(frame, [x, y, feature.zTop]).slice(0, 2));
  const top = toSetup(frame, [0, 0, feature.zTop])[2], bottom = toSetup(frame, [0, 0, feature.zBottom])[2];
  return { loop: ccw(loop), top: Math.max(top, bottom), bottom: Math.min(top, bottom), bounds: bounds(loop) };
}
