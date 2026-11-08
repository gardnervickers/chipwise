// Focused tests for src/ui/accepted-toolpaths.js. Run: nix develop -c node --test apps/web/tests/accepted-toolpaths.test.mjs
//
// The geometry below is HAND-BUILT in the output shape of buildAcceptedToolpathGeometry
// (packages/browser-compute/toolpath-geometry.js); it is not decoded from real NC or computed.
import test from "node:test";
import assert from "node:assert/strict";
import { createAcceptedToolpathLayer, validateAcceptedToolpathGeometry, MOVE_LABELS, UNKNOWN_INDEX } from "../src/ui/accepted-toolpaths.js";

// ---- NONVISUAL TEST DOUBLE, NOT three.js --------------------------------------------------------
// Models only the members the layer touches so the resource and lifecycle contract can be checked
// without WebGL. It renders nothing and proves nothing about drawing, colour or performance.
const identity = () => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
class Color { constructor(hex = 0) { this.hex = hex; } setHex(h) { this.hex = h; return this; } }
class BufferAttribute { constructor(array, itemSize) { this.array = array; this.itemSize = itemSize; this.count = array.length / itemSize; } }
class BufferGeometry {
  constructor() { this.attributes = {}; this.drawRange = { start: 0, count: Infinity }; this.disposed = 0; }
  setAttribute(name, attr) { this.attributes[name] = attr; return this; }
  getAttribute(name) { return this.attributes[name]; }
  setDrawRange(start, count) { this.drawRange = { start, count }; }
  dispose() { this.disposed++; }
}
class LineBasicMaterial {
  constructor({ color, ...rest } = {}) { Object.assign(this, rest); this.color = new Color(color); this.disposed = 0; }
  dispose() { this.disposed++; }
}
class LineDashedMaterial extends LineBasicMaterial {}
class Object3D {
  constructor() { this.children = []; this.parent = null; this.visible = true; this.renderOrder = 0; this.userData = {}; this.matrixWorld = { elements: identity() }; }
  add(...objects) { for (const o of objects) { o.parent = this; this.children.push(o); } return this; }
  remove(o) { const i = this.children.indexOf(o); if (i >= 0) { this.children.splice(i, 1); o.parent = null; } return this; }
  updateWorldMatrix() {}
}
class Group extends Object3D {}
class LineSegments extends Object3D { constructor(geometry, material) { super(); this.geometry = geometry; this.material = material; } }
const THREE = { BufferGeometry, BufferAttribute, LineSegments, LineBasicMaterial, LineDashedMaterial, Group };

// ---- hand-built geometry in the decoder's output shape ------------------------------------------

const EXPLICIT = "explicit-source-ranges-one-block-per-motion";
const LOWERED = "unavailable-post-lowering";

function fixture({ status = "complete", eligible = true } = {}) {
  const stamp = { requestId: "req-1", generationId: "gen-1", projectId: "doc", projectRevision: 12, projectFingerprint: "fp", sourceHash: "src" };
  const operations = [{ id: "op-rough", setupId: "top", kind: "roughing", featureIds: ["face"] }, { id: "op-side", setupId: "side", kind: "contour", featureIds: [] }];
  const motions = [], segs = [];
  // pts[0] is the previous position; a single point means no known start pose, so no segment.
  const add = (programIndex, setupId, ncLine, postedMotionIndex, code, operationId, pts) => {
    const start = segs.length;
    for (let i = 1; i < pts.length; i++) segs.push({ from: pts[i - 1], to: pts[i], code: Number(code[1]), motion: motions.length, op: operationId ? operations.findIndex((o) => o.id === operationId) : UNKNOWN_INDEX });
    motions.push({ id: `${setupId}:nc-line-${ncLine}`, programIndex, ncLine, postedMotionIndex, sourceMotionId: operationId ? String(postedMotionIndex + 1) : null,
      operationId, toolId: "em6", code, sourceMoveKind: null, segmentStart: start, segmentCount: segs.length - start });
  };
  add(0, "top", 20, 0, "G0", "op-rough", [[11, 20, 32]]);
  add(0, "top", 21, 1, "G1", "op-rough", [[11, 20, 32], [11, 20, 30]]);
  add(0, "top", 22, 2, "G3", "op-rough", [[11, 20, 30], [10.7, 20.7, 30], [10, 21, 30]]);
  add(0, "top", 23, 3, "G0", "op-rough", [[10, 21, 30], [10, 21, 35]]);
  add(0, "top", 24, 4, "G2", "op-rough", [[10, 21, 35], [10.5, 21.5, 35], [11, 21, 35]]);
  add(1, "side", 20, 0, "G0", null, [[5, 5, 5]]);
  add(1, "side", 21, 1, "G0", null, [[5, 5, 5], [5, 5, 1]]);
  add(1, "side", 22, 2, "G1", null, [[5, 5, 1], [8, 5, 1]]);
  const positions = new Float32Array(segs.flatMap((s) => [...s.from, ...s.to]));
  const min = [Infinity, Infinity, Infinity], max = [-Infinity, -Infinity, -Infinity];
  positions.forEach((v, i) => { min[i % 3] = Math.min(min[i % 3], v); max[i % 3] = Math.max(max[i % 3], v); });
  return {
    basis: "accepted-restricted-linuxcnc-nc", coordinateSpace: "model-mm", stamp, source: { contentHash: "sha256:src", selectedPart: "0" },
    generationStatus: status, exportEligible: eligible, diagnosticOnly: status !== "complete" || !eligible,
    positions, operationIndices: new Uint32Array(segs.map((s) => s.op)), toolIndices: new Uint32Array(segs.length),
    motionIndices: new Uint32Array(segs.map((s) => s.motion)), moveCodes: new Uint8Array(segs.map((s) => s.code)),
    operations, tools: [{ id: "em6", number: 3, name: "em6" }], motions,
    programs: [
      { setupId: "top", stamp, taskFingerprint: "tf-top", postedMotionCount: 5, sourceMotionCount: 5, operationAttribution: EXPLICIT, segmentStart: 0, segmentCount: 6 },
      { setupId: "side", stamp, taskFingerprint: "tf-side", postedMotionCount: 3, sourceMotionCount: 2, operationAttribution: LOWERED, segmentStart: 6, segmentCount: 2 },
    ],
    frames: [{ setupId: "top", rotation: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], originModel: [10, 20, 30] },
      { setupId: "side", rotation: [[1, 0, 0], [0, 0, 1], [0, -1, 0]], originModel: [0, 0, 0] }],
    bounds: { min, max }, maxSampleChordErrorMm: 0.04, maxAnalyticEndpointGapMm: 0, maxEndpointRoundingMm: 0,
    omissions: [{ setupId: "top", ncLine: 20, reason: "Tool-change/initial start pose is not encoded in NC; no connecting segment was invented" },
      { setupId: "side", ncLine: 20, reason: "Tool-change/initial start pose is not encoded in NC; no connecting segment was invented" }],
    sourceMoveKindsAvailable: false,
    limitations: ["Posted G0 is rapid; posted feed lines/arcs do not reveal source cut/link/plunge intent.",
      "Unencoded initial/tool-change start poses are omitted; controller ATC trajectories are not displayed.",
      "This is path display data, not remaining-stock simulation or an additional machining-safety check."],
  };
}

// ---- helpers -------------------------------------------------------------------------------

function setup() {
  const group = new Group();
  const own = new LineSegments(new BufferGeometry(), new LineBasicMaterial({ color: 0x123456 }));
  group.add(own);
  let changes = 0;
  const layer = createAcceptedToolpathLayer({ THREE, group, onChange: () => changes++ });
  return { group, own, layer, changes: () => changes };
}
const owned = (group) => group.children.filter((c) => c.userData.acceptedToolpaths);
const byName = (group, name) => group.children.find((c) => c.name === `accepted-toolpaths:${name}`);
const drawn = (obj) => {
  const a = obj.geometry.getAttribute("position").array, { start, count } = obj.geometry.drawRange;
  const end = Math.min(a.length / 3, start + count), out = [];
  for (let v = start; v + 1 < end; v += 2) out.push([...a.subarray(3 * v, 3 * v + 6)]);
  return out;
};
const inputSegment = (g, i) => [...g.positions.subarray(6 * i, 6 * i + 6)];

// ---- tests -------------------------------------------------------------------------------------

test("draws each posted segment once, independently, at the exact model-mm coordinates given", () => {
  const { group, own, layer } = setup();
  const g = fixture();
  const result = layer.install(g);
  assert.equal(result.ok, true, result.reasons?.join("; "));
  assert.equal(group.children[0], own);
  assert.deepEqual(owned(group).map((c) => c.name).sort(), ["accepted-toolpaths:feed", "accepted-toolpaths:feed-highlight", "accepted-toolpaths:rapid", "accepted-toolpaths:rapid-highlight"]);
  // Rapids are posted segments 3 and 6, feeds the rest, each in posted order and bit-identical.
  assert.deepEqual(drawn(byName(group, "rapid")), [3, 6].map((i) => inputSegment(g, i)));
  assert.deepEqual(drawn(byName(group, "feed")), [0, 1, 2, 4, 5, 7].map((i) => inputSegment(g, i)));
  // No bridge across the second program's unencoded start pose.
  const all = [...drawn(byName(group, "rapid")), ...drawn(byName(group, "feed"))];
  assert.equal(all.length, 8);
  assert.ok(!all.some((s) => s.join() === [11, 21, 35, 5, 5, 5].join()));
  // Dashes restart per segment: rapids are not joined into a polyline either.
  assert.deepEqual([...byName(group, "rapid").geometry.getAttribute("lineDistance").array], [0, 5, 0, 4]);
  assert.ok(owned(group).every((c) => c.matrixAutoUpdate === false));
});

test("refuses to draw into a group that would transform model-mm coordinates again", () => {
  const { group, layer } = setup();
  group.matrixWorld.elements[12] = 5;
  const result = layer.install(fixture());
  assert.equal(result.ok, false);
  assert.match(result.reasons.join(), /non-identity world transform/);
  assert.equal(owned(group).length, 0);
});

test("labels posted rapid and feed moves without inventing cut, link or plunge semantics", () => {
  const { group, layer } = setup();
  layer.install(fixture());
  const rapid = byName(group, "rapid"), feed = byName(group, "feed");
  const r = layer.resolveHit({ object: rapid, index: 0 });
  assert.equal(r.move, "rapid");
  assert.equal(r.label, "Posted G0 rapid");
  assert.equal(r.segmentIndex, 3);
  assert.equal(r.motionId, "top:nc-line-23");
  const f = layer.resolveHit({ object: feed, index: 2 });
  assert.deepEqual([f.move, f.moveCode, f.segmentIndex, f.motionId, f.operationId, f.attribution], ["feed", 3, 1, "top:nc-line-22", "op-rough", EXPLICIT]);
  assert.ok(MOVE_LABELS.every((label) => !/cut|link|plunge/i.test(label)));
  assert.ok(layer.describe().lines.includes("Feed moves do not show whether a move cut, linked or plunged."));
  // Filters only toggle visibility: same objects, nothing disposed or rebuilt.
  layer.setDisplay({ rapids: false });
  assert.equal(byName(group, "rapid"), rapid);
  assert.equal(rapid.visible, false);
  assert.equal(rapid.geometry.disposed, 0);
  assert.deepEqual(layer.pickTargets(), [feed]);
  assert.equal(layer.resolveHit({ object: rapid, index: 0 }), null);
  layer.setDisplay({ visible: false });
  assert.deepEqual(layer.pickTargets(), []);
  assert.equal(layer.resolveHit({ object: feed, index: 0 }), null);
});

test("keeps unknown operation attribution unknown and declines invented attribution", () => {
  const { group, layer } = setup();
  layer.install(fixture());
  const hit = layer.resolveHit({ object: byName(group, "feed"), index: 10 });
  assert.deepEqual([hit.segmentIndex, hit.operationId, hit.sourceMotionId, hit.attribution], [7, null, null, LOWERED]);
  assert.equal(layer.setHighlight({ operationId: "op-side" }), false);
  assert.equal(byName(group, "feed-highlight").visible, false);
  assert.equal(layer.setHighlight({ operationId: "op-rough" }), true);
  assert.deepEqual(byName(group, "rapid-highlight").geometry.drawRange, { start: 0, count: 2 });
  assert.deepEqual(byName(group, "feed-highlight").geometry.drawRange, { start: 0, count: 10 });
  const forged = fixture();
  forged.operationIndices[7] = 1;
  const result = layer.install(forged);
  assert.equal(result.ok, false);
  assert.match(result.reasons.join(), /without explicit attribution/);
});

test("stale and diagnostic-only provenance stay with the captured result", () => {
  const { group, layer } = setup();
  const g = fixture({ status: "blocked", eligible: false });
  assert.equal(layer.install(g).ok, true);
  assert.equal(layer.info.diagnosticOnly, true);
  assert.equal(layer.info.generationStatus, "blocked");
  assert.match(layer.describe().status, /^Diagnostic only · generation status: blocked · export-eligible: no$/);
  const stamp = structuredClone(g.stamp);
  const feed = byName(group, "feed");
  const positions = feed.geometry.getAttribute("position").array;
  const opacity = feed.material.opacity;
  assert.equal(layer.markStale(), true);
  assert.equal(layer.info.stale, true);
  assert.deepEqual(layer.info.stamp, stamp);
  assert.equal(feed.material.color.hex, 0x9aa1aa);
  assert.ok(Math.abs(feed.material.opacity - opacity * 0.5) < 1e-12);
  assert.equal(feed.geometry.getAttribute("position").array, positions);
  assert.match(layer.describe().status, /^Stale: /);
  assert.equal(layer.resolveHit({ object: feed, index: 0 }).stale, true);
  // Captured copies: later edits to the caller's objects change nothing shown or reported.
  g.stamp.projectRevision = 99;
  g.motions[1].id = "edited";
  g.frames[0].originModel[0] = 1000;
  assert.equal(layer.info.stamp.projectRevision, 12);
  assert.equal(layer.info.frames[0].originModel[0], 10);
  assert.equal(layer.resolveHit({ object: feed, index: 0 }).motionId, "top:nc-line-21");
  assert.throws(() => { layer.info.stamp.projectRevision = 1; }, TypeError);
  // diagnosticOnly must agree with status and eligibility.
  const inconsistent = fixture({ status: "blocked", eligible: false });
  inconsistent.diagnosticOnly = false;
  assert.equal(layer.install(inconsistent).ok, false);
  assert.equal(layer.info, null);
  const complete = createAcceptedToolpathLayer({ THREE, group: new Group() });
  assert.equal(validateAcceptedToolpathGeometry(fixture()).ok, true);
  assert.equal(complete.install(fixture()).ok, true);
  assert.equal(complete.describe().status, "Accepted result · generation status: complete · export-eligible: yes");
  assert.equal(complete.describe().title, "Posted NC paths · r12");
});

test("declines malformed input without leaving old or partial resources and never mutates input", () => {
  const cases = {
    "positions not 6 per segment": (g) => { g.positions = new Float32Array(7); },
    "positions not Float32Array": (g) => { g.positions = [...g.positions]; },
    "non-finite coordinate": (g) => { g.positions[4] = NaN; },
    "coordinate outside bounds": (g) => { g.positions[0] = 500; },
    "unsupported move code": (g) => { g.moveCodes[0] = 4; },
    "index length mismatch": (g) => { g.motionIndices = new Uint32Array(3); },
    "wrong coordinate space": (g) => { g.coordinateSpace = "setup-mm"; },
    "source move kinds claimed": (g) => { g.sourceMoveKindsAvailable = true; },
    "no program witness": (g) => { g.programs = []; g.frames = []; },
    "motion range disagrees": (g) => { g.motions[1].segmentCount = 2; },
    "code disagrees with motion": (g) => { g.moveCodes[0] = 0; },
    "tool disagrees with motion": (g) => { g.tools[0].id = "other"; },
    "unknown attribution value": (g) => { g.programs[1].operationAttribution = "guessed"; },
    "bounds missing": (g) => { g.bounds = null; },
  };
  const { group, own, layer } = setup();
  for (const [name, mutate] of Object.entries(cases)) {
    assert.equal(layer.install(fixture()).ok, true);
    const old = owned(group);
    const bad = fixture();
    mutate(bad);
    const snapshot = { positions: Array.isArray(bad.positions) ? [...bad.positions] : [...bad.positions], tables: JSON.stringify([bad.motions, bad.programs, bad.frames, bad.stamp]) };
    const result = layer.install(bad);
    assert.equal(result.ok, false, name);
    assert.ok(result.reasons.length > 0, name);
    assert.deepEqual(group.children, [own], name);
    assert.ok(old.every((o) => o.geometry.disposed === 1 && o.material.disposed === 1), name);
    assert.equal(layer.info, null, name);
    assert.deepEqual({ positions: [...bad.positions], tables: JSON.stringify([bad.motions, bad.programs, bad.frames, bad.stamp]) }, snapshot, name);
  }
  // A valid install leaves the caller's buffers untouched too.
  const g = fixture();
  const before = { positions: [...g.positions], codes: [...g.moveCodes], tables: JSON.stringify([g.motions, g.programs, g.operations]) };
  layer.install(g);
  assert.deepEqual({ positions: [...g.positions], codes: [...g.moveCodes], tables: JSON.stringify([g.motions, g.programs, g.operations]) }, before);
});

test("reveal and highlight change draw ranges only", () => {
  const { group, layer } = setup();
  layer.install(fixture());
  const rapid = byName(group, "rapid"), feed = byName(group, "feed");
  assert.equal(layer.setReveal(4), 4);
  assert.deepEqual(rapid.geometry.drawRange, { start: 0, count: 2 });
  assert.deepEqual(feed.geometry.drawRange, { start: 0, count: 6 });
  assert.equal(layer.resolveHit({ object: feed, index: 4 }).segmentIndex, 2);
  assert.equal(layer.resolveHit({ object: feed, index: 6 }), null);
  assert.equal(layer.setReveal(1e9), 8);
  assert.equal(layer.setReveal(null), 8);
  assert.deepEqual(feed.geometry.drawRange, { start: 0, count: 12 });
  assert.equal(layer.setHighlight({ motionId: "top:nc-line-22" }), true);
  assert.deepEqual(byName(group, "feed-highlight").geometry.drawRange, { start: 2, count: 4 });
  assert.equal(byName(group, "rapid-highlight").visible, false);
  assert.ok(feed.material.opacity < 0.95 * 0.5);
  assert.equal(layer.setHighlight({ motionId: "top:nc-line-20" }), false);
  assert.equal(byName(group, "feed-highlight").visible, false);
  assert.equal(owned(group).length, 4);
  assert.ok(owned(group).every((o) => o.geometry.disposed === 0));
});

// Fixture posted order: segments 0–7 with codes [1, 3, 3, 0, 2, 2, 0, 1]; rapids are 3 and 6.
const RAPIDS = new Set([3, 6]);
// What a highlight of global segments [start, end) must draw at a given reveal, per class.
const expectedHighlight = (g, start, end, reveal) => {
  const out = { rapid: [], feed: [] };
  for (let i = start; i < Math.min(end, reveal); i++) out[RAPIDS.has(i) ? "rapid" : "feed"].push(inputSegment(g, i));
  return out;
};
const drawnHighlight = (group) => Object.fromEntries(["rapid", "feed"].map((move) => {
  const o = byName(group, `${move}-highlight`);
  return [move, o.visible ? drawn(o) : []];
}));

test("reveal limits highlights too: setReveal(0) shows none, and increasing or decreasing reveal tracks them", () => {
  const { group, layer } = setup();
  const g = fixture();
  layer.install(g);
  assert.equal(layer.setHighlight({ operationId: "op-rough" }), true); // segments 0–5, mixed rapid and feed
  const steps = [0, 1, 2, 3, 4, 5, 6, 7, 8, 6, 4, 3, 2, 0];
  for (const reveal of steps) {
    layer.setReveal(reveal);
    assert.deepEqual(drawnHighlight(group), expectedHighlight(g, 0, 6, reveal), `reveal ${reveal}`);
    const anyShown = byName(group, "rapid-highlight").visible || byName(group, "feed-highlight").visible;
    assert.equal(anyShown, reveal > 0, `reveal ${reveal}`);
    // Base lines dim only while some highlighted segment is actually drawn.
    assert.equal(byName(group, "feed").material.opacity < 0.95, anyShown, `reveal ${reveal}`);
  }
  layer.setReveal(0);
  for (const move of ["rapid", "feed"]) {
    const o = byName(group, `${move}-highlight`);
    assert.equal(o.visible, false);
    assert.equal(o.geometry.drawRange.count, 0);
    assert.equal(byName(group, move).geometry.drawRange.count, 0);
  }
  // Exact ranges at a reveal that splits the operation across classes: rapid 3 is revealed, feed 4 is not.
  layer.setReveal(4);
  assert.deepEqual(byName(group, "rapid-highlight").geometry.drawRange, { start: 0, count: 2 });
  assert.deepEqual(byName(group, "feed-highlight").geometry.drawRange, { start: 0, count: 6 });
  layer.setReveal(null);
  assert.deepEqual(byName(group, "feed-highlight").geometry.drawRange, { start: 0, count: 10 });
});

test("a selection entirely after the reveal draws nothing until the reveal reaches it", () => {
  const { group, layer } = setup();
  const g = fixture();
  layer.install(g);
  layer.setReveal(4);
  // Feed motion G2 on line 24 covers segments 4–5.
  assert.equal(layer.setHighlight({ motionId: "top:nc-line-24" }), true);
  assert.deepEqual(drawnHighlight(group), { rapid: [], feed: [] });
  assert.equal(byName(group, "feed").material.opacity, 0.95);
  layer.setReveal(5);
  assert.deepEqual(drawnHighlight(group), expectedHighlight(g, 4, 6, 5));
  assert.deepEqual(byName(group, "feed-highlight").geometry.drawRange, { start: 6, count: 2 });
  layer.setReveal(6);
  assert.deepEqual(byName(group, "feed-highlight").geometry.drawRange, { start: 6, count: 4 });
  layer.setReveal(3);
  assert.deepEqual(drawnHighlight(group), { rapid: [], feed: [] });
  // Rapid motion on side line 21 is segment 6 (rapid local 1); nothing until reveal passes 6.
  assert.equal(layer.setHighlight({ motionId: "side:nc-line-21" }), true);
  layer.setReveal(6);
  assert.deepEqual(drawnHighlight(group), { rapid: [], feed: [] });
  layer.setReveal(7);
  assert.deepEqual(drawnHighlight(group), expectedHighlight(g, 6, 7, 7));
  assert.deepEqual(byName(group, "rapid-highlight").geometry.drawRange, { start: 2, count: 2 });
  assert.equal(byName(group, "feed-highlight").visible, false);
  // A class filter hides that class's highlight as well.
  layer.setDisplay({ rapids: false });
  assert.equal(byName(group, "rapid-highlight").visible, false);
  // Highlighted segments are always a subset of the drawn base segments, at every reveal.
  layer.setDisplay({ rapids: true });
  for (const target of [{ operationId: "op-rough" }, ...g.motions.filter((m) => m.segmentCount).map((m) => ({ motionId: m.id }))]) {
    layer.setHighlight(target);
    for (const reveal of [0, 1, 2, 3, 4, 5, 6, 7, 8, 5, 2, 0]) {
      layer.setReveal(reveal);
      for (const move of ["rapid", "feed"]) {
        const base = drawn(byName(group, move)).map(String);
        const shown = drawnHighlight(group)[move].map(String);
        assert.ok(shown.every((s) => base.includes(s)), `${JSON.stringify(target)} ${move} reveal ${reveal}`);
      }
    }
  }
});

test("clear and dispose remove only owned children and release each resource once", () => {
  const { group, own, layer, changes } = setup();
  layer.install(fixture());
  const objects = owned(group);
  assert.equal(objects.length, 4);
  layer.clear();
  layer.clear();
  assert.deepEqual(group.children, [own]);
  assert.ok(objects.every((o) => o.geometry.disposed === 1 && o.material.disposed === 1 && o.parent === null));
  assert.equal(own.geometry.disposed, 0);
  assert.equal(own.material.disposed, 0);
  layer.install(fixture());
  const second = owned(group);
  layer.dispose();
  layer.dispose();
  assert.deepEqual(group.children, [own]);
  assert.ok(second.every((o) => o.geometry.disposed === 1 && o.material.disposed === 1));
  assert.deepEqual(layer.install(fixture()), { ok: false, reasons: ["The layer was disposed"] });
  assert.ok(changes() > 0);
});

test("a program whose only motion has no encoded start pose installs with nothing drawn", () => {
  const { group, layer } = setup();
  const g = fixture();
  g.positions = new Float32Array(0);
  for (const key of ["operationIndices", "toolIndices", "motionIndices"]) g[key] = new Uint32Array(0);
  g.moveCodes = new Uint8Array(0);
  g.motions = [g.motions[0]];
  g.programs = [{ ...g.programs[0], segmentCount: 0 }];
  g.frames = [g.frames[0]];
  g.bounds = null;
  const result = layer.install(g);
  assert.equal(result.ok, true, result.reasons?.join("; "));
  assert.equal(owned(group).length, 0);
  assert.equal(layer.info.counts.segments, 0);
  assert.deepEqual(layer.pickTargets(), []);
});
