// The real scene's binding: the part mesh the page draws (model coordinates), the stock and
// vise solids (setup coordinates, drawn through the setup frame once) and the posted paths
// (decoded into model coordinates from the accepted result's own plan frame) must share one
// setup frame. This compares exact values the page draws and the engine ran with, and reports
// any mismatch; it never corrects one. It is not a fixture, clearance or machining check: the
// engine's fixture verification is the only clearance authority shown.
//
// sampleDiagnostics() adds heuristics over the NC text (extents, hole plunges). They are sample
// diagnostics only, never a gate or a proof of whole-program alignment: a bored, excluded or
// partly generated hole may legitimately have no plunge.
import { toSetup } from "../core/fixture-part.js";
import { stockInSetupOf } from "../core/model.js";
import { canonicalJson } from "../../project/index.js";

const EPS = 1e-6;
const r1 = (v) => Math.round(v * 10) / 10;
const span = (b, k) => `${r1(b.min[k])}…${r1(b.max[k])}`;
const boxText = (b) => `X ${span(b, 0)} Y ${span(b, 1)} Z ${span(b, 2)}`;
const vec = (v) => `[${v.map((x) => r1(x)).join(", ")}]`;
const near = (a, b) => a.length === b.length && a.every((v, i) => Math.abs(v - b[i]) < 1e-9);

function boxOf(points) {
  return { min: [0, 1, 2].map((k) => Math.min(...points.map((p) => p[k]))), max: [0, 1, 2].map((k) => Math.max(...points.map((p) => p[k]))) };
}
const cornersOf = (b) => [b.min[0], b.max[0]].flatMap((x) => [b.min[1], b.max[1]].flatMap((y) => [b.min[2], b.max[2]].map((z) => [x, y, z])));
const inside = (inner, outer, tol = EPS) => [0, 1, 2].every((k) => inner.min[k] >= outer.min[k] - tol && inner.max[k] <= outer.max[k] + tol);

// A fixture box in setup coordinates: shape.size full XYZ about its frame origin.
function fixtureBox(fx) {
  const { origin: o, xAxis: x, yAxis: y, zAxis: z } = fx.frame;
  const h = fx.shape.size.map((s) => s / 2);
  const local = cornersOf({ min: h.map((v) => -v), max: h });
  return boxOf(local.map((p) => [0, 1, 2].map((k) => o[k] + p[0] * x[k] + p[1] * y[k] + p[2] * z[k])));
}

// The extents of an NC program's programmed end points in its work coordinates: all of them,
// and the feed moves (G1/G2/G3 and drilling cycles) that end below topZ, i.e. in the stock.
// Modal motion and words are tracked; comments are skipped. Arcs are taken by end point only.
export function ncExtents(nc, topZ = 0) {
  const pos = [null, null, null];
  let motion = null;
  const all = [], cutting = [], plunges = [];
  for (const raw of nc.split("\n")) {
    const line = raw.replace(/\([^)]*\)/g, "").replace(/;.*/, "").toUpperCase();
    if (/G(10|28|30|43|53|92)(?!\d)/.test(line)) continue;
    for (const g of line.matchAll(/G0*(\d+)(?:\.\d)?(?!\d)/g)) {
      const n = Number(g[1]);
      if (n <= 3) motion = n;
      else if (n >= 81 && n <= 89) motion = 81;
      else if (n === 80) motion = null;
    }
    if (!/[XYZ]\s*-?[\d.]/.test(line)) continue;
    for (const [k, axis] of ["X", "Y", "Z"].entries()) {
      const m = line.match(new RegExp(`${axis}\\s*(-?\\d*\\.?\\d+)`));
      if (m) pos[k] = Number(m[1]);
    }
    if (!pos.every((v) => v != null)) continue;
    const prev = all.at(-1);
    all.push([...pos]);
    if (motion != null && motion !== 0 && pos[2] < topZ - EPS) {
      cutting.push([...pos]);
      // A straight plunge: only Z changes, downward, into the stock.
      if (prev && Math.abs(prev[0] - pos[0]) < EPS && Math.abs(prev[1] - pos[1]) < EPS && pos[2] < prev[2]) plunges.push([pos[0], pos[1]]);
    }
  }
  return all.length ? { all: boxOf(all), cutting: cutting.length ? boxOf(cutting) : null, plunges } : null;
}

// Exact identity checks: [{ id, ok, text }]. bbox is the drawn mesh's [min, max] in model
// coordinates; pathFrames the frames captured with the current posted paths (setupId,
// rotation rows, originModel), or none when no current paths exist.
export function sceneBinding({ doc, sample, bbox, pathFrames = [] }) {
  const checks = [];
  const add = (id, ok, text) => checks.push({ id, ok: Boolean(ok), text });
  const setup = doc.setups[0];
  const s = sample.setup;
  const f = setup?.frame;
  add("frame", f && near(f.origin, s.origin_model) && near(f.xAxis, s.rotation[0]) && near(f.yAxis, s.rotation[1]) && near(f.zAxis, s.rotation[2]),
    f ? `Setup origin ${vec(f.origin)} in model coordinates, axes ${vec(f.xAxis)} ${vec(f.yAxis)} ${vec(f.zAxis)}; the sample says ${vec(s.origin_model)}.` : "The project has no setup.");
  if (!f) return { ok: false, checks };

  const [lo, hi] = bbox;
  const part = boxOf(cornersOf({ min: lo, max: hi }).map((p) => toSetup(f, p)));
  const stock = stockInSetupOf(doc, setup);
  add("part-in-stock", stock && inside(part, stock), `Part ${boxText(part)} inside stock ${stock ? boxText(stock) : "(none)"} (setup mm).`);

  const fixtures = setup.fixtures || [];
  add("fixtures", canonicalJson(fixtures) === canonicalJson(s.fixtures), canonicalJson(fixtures) === canonicalJson(s.fixtures)
    ? `${fixtures.length} vise solids, exactly the sample's.` : `${fixtures.length} vise solids, not the sample's ${s.fixtures.length}: edited or another project.`);
  if (stock) {
    const jaws = fixtures.filter((fx) => fx.role === "jaw").map((fx) => ({ fx, box: fixtureBox(fx) }));
    const below = jaws.some(({ box }) => Math.abs(box.max[1] - stock.min[1]) < EPS), above = jaws.some(({ box }) => Math.abs(box.min[1] - stock.max[1]) < EPS);
    add("jaws", below && above, `Jaws ${jaws.map(({ fx, box }) => `${fx.id} Y ${span(box, 1)}`).join(", ") || "none"} against stock Y ${span(stock, 1)}.`);
  }

  // The posted paths were placed with the accepted plan's frame; it must be this setup's frame.
  for (const pf of pathFrames) {
    const ds = doc.setups.find((x) => x.id === pf.setupId);
    const same = ds && near(pf.originModel, ds.frame.origin) && near(pf.rotation[0], ds.frame.xAxis) && near(pf.rotation[1], ds.frame.yAxis) && near(pf.rotation[2], ds.frame.zAxis);
    add(`path-frame|${pf.setupId}`, same, `Posted paths placed with the accepted frame origin ${vec(pf.originModel)} for setup ${pf.setupId}${same ? ", the same as the drawn setup" : ds ? ", NOT the drawn setup's frame" : ", which is not in the project"}.`);
  }
  return { ok: checks.every((c) => c.ok), part, stock, checks };
}

// Optional heuristics over a current program's NC text: [{ id, text }], no pass/fail.
export function sampleDiagnostics({ doc, holes = [], programs = [] }) {
  const setup = doc.setups[0], stock = setup && stockInSetupOf(doc, setup);
  const out = [];
  for (const p of programs) {
    const ext = stock && ncExtents(p.nc, stock.max[2]);
    if (!ext?.cutting) { out.push({ id: `nc|${p.setup}`, text: "No feed moves below the stock top found in the NC text." }); continue; }
    const centres = holes.map((h) => toSetup(setup.frame, [h.center[0], h.center[1], h.zTop]).slice(0, 2));
    const found = centres.filter(([x, y]) => ext.plunges.some(([px, py]) => Math.hypot(px - x, py - y) < 0.01)).length;
    out.push({ id: `plunges|${p.setup}`, text: `${found} of ${centres.length} detected hole centres have a straight plunge at their setup X/Y.`, found, total: centres.length });
    out.push({ id: `extents|${p.setup}`, text: `Feed moves below the stock top span ${boxText(ext.cutting)}; all programmed positions ${boxText(ext.all)}.` });
  }
  return out;
}
