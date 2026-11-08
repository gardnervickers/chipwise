// The shared browser sample: plate.step's frozen specify-core analysis and mesh, placed in the
// vise of samples/vise-plate.json. Read as served by the build (./samples/vise-plate.json,
// ./plate.analysis.json, ./plate.mesh.json); nothing is computed here.
//
// The sample's setup maps the raw mesh to work coordinates with p_setup = rotation · (p_model −
// origin_model); its stock and fixture boxes (shape.size full XYZ, frame origin at the centre)
// are already in that setup frame. Fixture boxes are drawn from those transforms; no planner
// fixture check has been run on them.
import { circle } from "./geom2d.js";

export async function loadPlateSample(base) {
  const get = async (path) => {
    const response = await fetch(new URL(path, base));
    if (!response.ok) throw new Error(`${path}: HTTP ${response.status}`);
    return response.json();
  };
  const [sample, analysis, mesh] = await Promise.all([get("samples/vise-plate.json"), get("plate.analysis.json"), get("plate.mesh.json")]);
  return buildPlatePart(sample, analysis, mesh);
}

export function buildPlatePart(sample, analysis, mesh) {
  if (sample.format !== "chipwise-browser-sample") throw new Error("samples/vise-plate.json is not a chipwise-browser-sample");
  const R = sample.setup.rotation, o = sample.setup.origin_model;
  const frame = { origin: [...o], xAxis: [...R[0]], yAxis: [...R[1]], zAxis: [...R[2]] };
  const [lo, hi] = mesh.bbox;

  // Stock: given in setup coordinates; its corners in model coordinates.
  const toModel = (p) => [0, 1, 2].map((k) => o[k] + p[0] * R[0][k] + p[1] * R[1][k] + p[2] * R[2][k]);
  const corners = [];
  const s = sample.setup.stock;
  for (const x of [s.min[0], s.max[0]]) for (const y of [s.min[1], s.max[1]]) for (const z of [s.min[2], s.max[2]]) corners.push(toModel([x, y, z]));
  const stock = { min: [0, 1, 2].map((k) => Math.min(...corners.map((c) => c[k]))), max: [0, 1, 2].map((k) => Math.max(...corners.map((c) => c[k]))) };

  // Faces: triangle ranges; which face each triangle belongs to.
  const faceOfTri = new Int32Array(mesh.indices.length / 3).fill(-1);
  mesh.faces.forEach(([start, count], face) => { for (let t = start; t < start + count; t++) faceOfTri[t] = face; });
  const faceNormalZ = mesh.faces.map(([start, count]) => {
    let nz = 0, area = 0, zSum = 0;
    for (let t = start; t < start + count; t++) {
      const [a, b, c] = [0, 1, 2].map((k) => mesh.indices[3 * t + k]).map((i) => mesh.positions.slice(3 * i, 3 * i + 3));
      const u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]], v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
      const n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
      const len = Math.hypot(...n);
      nz += n[2]; area += len; zSum += (a[2] + b[2] + c[2]) / 3 * len;
    }
    return { nz: area ? nz / area : 0, z: area ? zSum / area : 0 };
  });

  const features = new Map();
  const faces = mesh.faces.map((_, id) => ({ id, label: `Face ${id}`, featureId: null }));
  const top = faceNormalZ.findIndex((f) => f.nz > 0.99 && Math.abs(f.z - hi[2]) < 1e-3);
  if (top >= 0) {
    features.set("f-top", {
      id: "f-top", family: "face", label: "Top face", side: "top", faces: [top],
      outline: [[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]],
      zTop: stock.max[2], zBottom: hi[2], dims: { stock: stock.max[2] - hi[2] },
      anchor: [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, hi[2]],
    });
    faces[top].label = "Top face";
  }
  // Holes are numbered in the analysis' order and labelled with their centre in setup X/Y, so
  // that holes of one size can be told apart in lists and matched to the view.
  const toSetup = (p) => R.map((row) => row[0] * (p[0] - o[0]) + row[1] * (p[1] - o[1]) + row[2] * (p[2] - o[2]));
  const mm = (v) => String(Math.round(v * 10) / 10);
  const holes = analysis.features.filter((f) => f.family === "holes" && f.record?.location);
  holes.forEach((f, n) => {
    const r = f.record, [x, y, z] = r.location;
    const through = r.bottom === "through";
    const [sx, sy] = toSetup(r.location);
    features.set(f.id, {
      id: f.id, family: "hole", label: `Hole ${n + 1} ⌀${r.diameter} ${through ? "through" : r.bottom} · X${mm(sx)} Y${mm(sy)}`, side: r.axis[2] < 0 ? "top" : "back",
      faces: [...f.faces], outline: circle(x, y, r.diameter / 2, 32), center: [x, y],
      zTop: z, zBottom: z - r.depth, dims: { diameter: r.diameter, depth: r.depth, through },
      anchor: [x, y, z], index: n + 1,
    });
    for (const face of f.faces) faces[face].label = `Hole ⌀${r.diameter} wall`;
  });
  for (const f of features.values()) for (const face of f.faces) faces[face].featureId = f.id;

  const byDiameter = (d) => holes.filter((f) => f.record.diameter === d).map((f) => f.id);
  const detection = {
    provenance: "Demo operation suggestions over the frozen plate analysis (not a planner run)",
    setups: [{ id: "setup-top", name: "Top · in vise", frame: "top", note: "X0 Y0 at the stock corner, Z0 on the stock top (sample setup)", fixtures: structuredClone(sample.setup.fixtures) }],
    operations: [
      { id: "op-face", setup: "setup-top", kind: "facing", features: ["f-top"], auto: { tool: "fm40", strategy: "zigzag" } },
      { id: "op-drill-6.6", setup: "setup-top", kind: "drill", features: byDiameter(6.6), auto: { tool: "drill6.6", strategy: "peck" } },
      { id: "op-bore-8", setup: "setup-top", kind: "bore", features: byDiameter(8), auto: { tool: "em6", strategy: "helical" } },
    ],
  };

  return Object.freeze({
    id: `sha256:${sample.source.sha256}`,
    filename: sample.source.name,
    partId: `part:${mesh.binding?.part ?? 0}`,
    partName: "Plate",
    projectName: sample.name,
    units: "mm",
    fixture: true,
    sample,
    bbox: [lo, hi],
    stock,
    frames: { top: frame },
    mesh: { positions: mesh.positions, indices: mesh.indices, edges: mesh.edges || [], faces, faceOfTri },
    features,
    detection,
  });
}
