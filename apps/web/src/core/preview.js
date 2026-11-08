// ILLUSTRATIVE. Sketches of what an operation's toolpath might look like, drawn from its
// geometry and cutting data so that edits visibly change something. They are not toolpaths:
// no engagement, gouge or collision computation, no linking, not posted, not for a machine.
import { keyOf, opKind, param, regionDef, regionMode, regionName, setupSide } from "./model.js";
import { featureInSetup, toModel } from "./fixture-part.js";
import { pointInPolygon, scanIntervals, subtractIntervals, selfIntersections, signedArea, ccw, bounds, inscribedDiameter } from "./geom2d.js";
import { stockInSetup } from "./checks.js";

const CLEAR = 5; // mm above the setup's Z0 for links
const INPUTS = ["tool", "strategy", "spindleRpm", "feed", "plunge", "stepdown", "stepover", "peck", "pitch", "stockToLeave"];

// What one operation's preview depends on. Keys of different operations are independent, so
// editing one leaves another's preview valid.
export function previewInputKey(ctx, op) {
  const setup = ctx.setups.get(op.setupId);
  const params = Object.fromEntries(INPUTS.map((key) => [key, param(ctx, op, key).value ?? null]));
  const regions = op.regionIds.map((id) => {
    const r = ctx.regions.get(id);
    return r ? { def: regionDef(r), mode: regionMode(r) } : { missing: id };
  });
  const features = op.featureIds.map((id) => ctx.feature(id)?.fixtureId ?? `missing:${id}`);
  const tool = ctx.tool(params.tool);
  return keyOf({ part: ctx.part.id, frame: setup?.frame ?? null, kind: opKind(op), features, regions, params, tool });
}

export function illustrativePreview(ctx, op) {
  const setup = ctx.setups.get(op.setupId);
  if (!setup) return fail("the operation's setup is missing.");
  const p = (key) => param(ctx, op, key).value;
  const tool = ctx.tool(p("tool"));
  if (!tool) return fail("no tool is selected.");
  const kind = opKind(op);
  const strategy = p("strategy");
  const r = tool.diameter / 2;
  const notes = [];
  const features = [];
  for (const id of op.featureIds) {
    const f = ctx.feature(id);
    if (!f || f.missing) notes.push(`${f?.label || id}: geometry unresolved, not sketched.`);
    else if (f.side !== setupSide(setup)) notes.push(`${f.label}: on the ${f.side} of the part, not sketched from this setup.`);
    else features.push(f);
  }
  const regions = op.regionIds.map((id) => ctx.regions.get(id)).filter(Boolean).map((g) => ({ ...regionDef(g), name: regionName(g), mode: regionMode(g), boundary: regionDef(g).points }));
  const machineRegions = regions.filter((g) => g.mode === "machine");
  const avoid = regions.filter((g) => g.mode === "avoid" && g.boundary.length >= 3).map((g) => ccw(g.boundary));
  const paths = [];
  const add = (kind, pts) => { if (pts.length > 1) paths.push({ kind, points: pts }); };

  for (const g of regions) {
    if (g.boundary.length < 3 || selfIntersections(g.boundary).length) return fail(`${g.name} has an invalid boundary.`);
    if (!(g.floor < g.top)) return fail(`${g.name} floor is not below its top.`);
  }
  if (!features.length && !machineRegions.length) return fail(notes.length ? notes.join(" ") : "no geometry is assigned.");

  const levels = (top, bottom, step) => {
    const out = [];
    const s = Math.max(step || 1, 0.05);
    for (let z = top - s; z > bottom + 1e-6; z -= s) out.push(z);
    out.push(bottom);
    return out.slice(-24);
  };

  if (kind === "facing") {
    const stock = stockInSetup(setup, ctx);
    for (const f of features) {
      const g = featureInSetup(f, setup.frame);
      const so = Math.max(p("stepover") || tool.diameter * 0.7, 0.2);
      for (const z of levels(g.top, g.bottom, p("stepdown"))) {
        const pts = [];
        let dir = 1;
        for (let y = stock.min[1]; y <= stock.max[1] + so * 0.5; y += so) {
          const x0 = stock.min[0] - r, x1 = stock.max[0] + r;
          const row = dir > 0 ? [[x0, y], [x1, y]] : [[x1, y], [x0, y]];
          if (strategy === "oneway") { add("cut", row.map(([x, yy]) => [x, yy, z])); add("link", [[row[1][0], y, CLEAR], [row[0][0], y + so, CLEAR]]); }
          else pts.push(...row.map(([x, yy]) => [x, yy, z]));
          dir = -dir;
        }
        add("cut", pts);
      }
    }
  }

  if (kind === "contour") {
    const leave = p("stockToLeave") || 0;
    for (const f of features) {
      const g = featureInSetup(f, setup.frame);
      let loop = offsetLoop(g.loop, r + leave);
      if (strategy === "conventional") loop = [...loop].reverse();
      const zs = levels(g.top, g.bottom, p("stepdown"));
      let last = null;
      for (const z of zs) {
        const pts = clipOut(loop.map(([x, y]) => [x, y, z]), avoid);
        for (const run of pts) add("cut", run);
        if (last) add("link", [[last[0], last[1], last[2]], [loop[0][0], loop[0][1], z]]);
        last = [loop[0][0], loop[0][1], z];
      }
    }
  }

  if (kind === "pocket") {
    const leave = p("stockToLeave") || 0;
    const so = Math.max(p("stepover") || r, 0.1);
    const areas = [
      ...features.map((f) => { const g = featureInSetup(f, setup.frame); return { loop: g.loop, top: g.top, bottom: g.bottom, name: f.label, hand: false }; }),
      ...machineRegions.map((g) => ({ loop: ccw(g.boundary), top: g.top, bottom: g.floor, name: g.name, hand: true })),
    ];
    for (const area of areas) {
      let inset = insetLoop(area.loop, r + leave);
      if (!validInset(area.loop, inset)) {
        // A hand-drawn concave boundary can tangle the simple offset even where the tool fits.
        if (!area.hand || inscribedDiameter(area.loop) <= tool.diameter) return fail(`the sketch's simple offset found no room for the ${tool.label} inside ${area.name}. This is not a fit check; the engine decides that.`);
        notes.push(`${area.name}: boundary too irregular for the sketch's offset; raster drawn to the boundary itself.`);
        inset = area.loop;
      }
      const zs = levels(area.top, area.bottom, p("stepdown"));
      for (const z of zs) {
        if (strategy === "zigzag" || area.hand) {
          for (const run of raster(inset, so, avoid)) add("cut", run.map(([x, y]) => [x, y, z]));
          for (const run of clipOut(inset.map(([x, y]) => [x, y, z]), avoid)) add("cut", run);
        } else {
          let ring = inset;
          for (let k = 0; k < 60 && validInset(area.loop, ring); k++) {
            for (const run of clipOut(ring.map(([x, y]) => [x, y, z]), avoid)) add("cut", run);
            ring = insetLoop(ring, so);
          }
        }
      }
      if (area.hand) notes.push(`${area.name}: raster sketch inside a hand-drawn boundary.`);
    }
  }

  if (kind === "drill") {
    const peck = p("peck");
    let prev = null;
    for (const f of features) {
      const g = featureInSetup(f, setup.frame);
      const c = g.loop.reduce((s, q) => [s[0] + q[0] / g.loop.length, s[1] + q[1] / g.loop.length], [0, 0]);
      if (avoid.some((loop) => pointInPolygon(c, loop))) { notes.push(`${f.label} is inside an avoid region: skipped.`); continue; }
      const tip = tool.diameter * 0.3;
      const bottom = g.bottom - (f.dims?.through ? 1 + tip : 0);
      if (prev) add("link", [[prev[0], prev[1], CLEAR], [c[0], c[1], CLEAR]]);
      add("link", [[c[0], c[1], CLEAR], [c[0], c[1], g.top + 1]]);
      add("cut", [[c[0], c[1], g.top + 1], [c[0], c[1], bottom]]);
      if (peck) for (let z = g.top - peck; z > bottom; z -= peck) add("cut", [[c[0] - r, c[1], z], [c[0] + r, c[1], z]]);
      add("link", [[c[0], c[1], bottom], [c[0], c[1], CLEAR]]);
      prev = c;
    }
  }

  if (kind === "bore" || kind === "thread") {
    const thread = kind === "thread";
    let prev = null;
    for (const f of features) {
      const g = featureInSetup(f, setup.frame);
      const c = g.loop.reduce((s, q) => [s[0] + q[0] / g.loop.length, s[1] + q[1] / g.loop.length], [0, 0]);
      const dims = f.dims || {};
      const major = thread ? Number(/M(\d+(?:\.\d+)?)/.exec(dims.thread || "")?.[1] || dims.diameter) : dims.diameter;
      if (!major) continue;
      const rad = Math.max(major / 2 - r, 0.05);
      const pitch = Math.max(thread ? dims.pitch || 1 : p("pitch") || 0.5, 0.05);
      const top = thread ? g.top - 0.2 : g.top;
      const bottom = thread ? g.top - (dims.threadDepth || g.top - g.bottom) : g.bottom;
      if (prev) add("link", [[prev[0], prev[1], CLEAR], [c[0], c[1], CLEAR]]);
      const pts = [];
      const turns = Math.min((top - bottom) / pitch, 80);
      const n = Math.ceil(turns * 24);
      for (let i = 0; i <= n; i++) {
        const t = i / n, a = t * turns * Math.PI * 2;
        const z = thread ? bottom + (top - bottom) * t : top - (top - bottom) * t;
        pts.push([c[0] + rad * Math.cos(a), c[1] + rad * Math.sin(a), z]);
      }
      add("cut", pts);
      prev = c;
    }
  }

  if (!paths.length) return fail("avoid regions cover everything assigned.");
  const model = paths.map((path) => ({ kind: path.kind, points: path.points.map((q) => toModel(setup.frame, q)) }));
  let cutLength = 0;
  for (const path of model) if (path.kind === "cut") for (let i = 1; i < path.points.length; i++) cutLength += dist(path.points[i - 1], path.points[i]);
  return { ok: true, illustrative: true, polylines: model, notes, stats: { cutLength, segments: model.reduce((s, q) => s + q.points.length - 1, 0) } };
}

// A sketch that cannot be drawn says so; it is never a verdict on the operation itself.
function fail(reason) {
  return { ok: false, illustrative: true, polylines: [], notes: [], error: `Sketch unavailable: ${reason}` };
}

const dist = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);

// Moves each vertex of a counter-clockwise loop outward by d (inward if negative), along the
// bisector of its edges' normals. Good for the smooth outlines here; not a general offset.
export function offsetLoop(loop, d) {
  const n = loop.length;
  const out = [];
  for (let i = 0; i < n; i++) {
    const a = loop[(i + n - 1) % n], b = loop[i], c = loop[(i + 1) % n];
    const n1 = unitNormal(a, b), n2 = unitNormal(b, c);
    let mx = n1[0] + n2[0], my = n1[1] + n2[1];
    const ml = Math.hypot(mx, my) || 1;
    mx /= ml; my /= ml;
    const cos = Math.max(mx * n1[0] + my * n1[1], 0.25);
    out.push([b[0] + (mx * d) / cos, b[1] + (my * d) / cos]);
  }
  return out;
}

// An inward offset by d: the vertex offset, with the inverted lobes it forms where d exceeds a
// corner's radius cut away (each arc vertex otherwise passes its arc's centre and crosses its
// neighbours). What remains is the offset of the outline, with sharp corners there.
export function insetLoop(loop, d) {
  let pts = offsetLoop(loop, -d);
  for (let guard = 0; guard < 4 * loop.length; guard++) {
    const crossing = selfIntersections(pts)[0];
    if (!crossing) return pts;
    const [i, j] = crossing;
    const n = pts.length;
    const p = lineIntersection(pts[i], pts[i + 1], pts[j], pts[(j + 1) % n]);
    const lobe = [p, ...pts.slice(i + 1, j + 1)];
    const rest = [...pts.slice(0, i + 1), p, ...pts.slice(j + 1)];
    const a = signedArea(lobe), b = signedArea(rest);
    // Keep the counter-clockwise piece; inverted (clockwise) lobes are offset artefacts.
    pts = a > 0 && (b <= 0 || a > b) ? lobe : rest;
  }
  return pts;
}

function lineIntersection(a, b, c, d) {
  const den = (a[0] - b[0]) * (c[1] - d[1]) - (a[1] - b[1]) * (c[0] - d[0]);
  if (Math.abs(den) < 1e-12) return [(b[0] + c[0]) / 2, (b[1] + c[1]) / 2];
  const t = ((a[0] - c[0]) * (c[1] - d[1]) - (a[1] - c[1]) * (c[0] - d[0])) / den;
  return [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
}

function unitNormal(a, b) {
  const dx = b[0] - a[0], dy = b[1] - a[1], l = Math.hypot(dx, dy) || 1;
  return [dy / l, -dx / l];
}

// An inset is usable if it kept its orientation, did not tangle and stayed inside.
function validInset(original, inset) {
  if (inset.length < 3 || signedArea(inset) <= 0.05) return false;
  if (selfIntersections(inset).length) return false;
  return inset.every((q) => pointInPolygon(q, original));
}

function raster(loop, step, avoid) {
  const { min, max } = bounds(loop);
  const runs = [];
  let dir = 1, current = [];
  for (let y = min[1] + step / 2; y < max[1]; y += step) {
    let spans = scanIntervals([loop], y);
    for (const a of avoid) spans = subtractIntervals(spans, scanIntervals([a], y));
    if (spans.length !== 1) {
      if (current.length) runs.push(current);
      current = [];
      for (const [x0, x1] of spans) runs.push([[x0, y], [x1, y]]);
      continue;
    }
    const [x0, x1] = spans[0];
    current.push(...(dir > 0 ? [[x0, y], [x1, y]] : [[x1, y], [x0, y]]));
    dir = -dir;
  }
  if (current.length) runs.push(current);
  return runs;
}

// Splits a closed path into the runs that lie outside every avoid loop.
function clipOut(points, avoid) {
  const closed = [...points, points[0]];
  if (!avoid.length) return [closed];
  const runs = [];
  let run = [];
  for (const q of closed) {
    if (avoid.some((loop) => pointInPolygon(q, loop))) {
      if (run.length > 1) runs.push(run);
      run = [];
    } else run.push(q);
  }
  if (run.length > 1) runs.push(run);
  return runs;
}
