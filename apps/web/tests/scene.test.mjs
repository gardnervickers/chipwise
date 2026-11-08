// The real scene binding check (src/real/scene.js) over the frozen plate/vise sample: it must
// pass for one consistent setup frame and fail when the frame is applied twice or not at all.
// NC text heuristics are diagnostics only and never part of that check.
// Run: CHIPWISE_PROJECT_DIR=<checkout>/packages/project node --test apps/web/tests/scene.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { checkoutDir, load } from "./harness.mjs";

const { buildPlatePart } = await load("src/core/sample-part.js");
const { sceneBinding, sampleDiagnostics, ncExtents } = await load("src/real/scene.js");
const { toSetup } = await load("src/core/fixture-part.js");

const read = (path) => JSON.parse(readFileSync(join(checkoutDir, path), "utf8"));
const sample = read("tests/fixtures/browser-cam/vise-plate.json");
const part = buildPlatePart(sample, read("tests/fixtures/plate.analysis.json"), read("tests/fixtures/plate.mesh.json"));
const holes = [...part.features.values()].filter((f) => f.family === "hole");
const s = sample.setup;
const frameOf = (origin) => ({ origin, xAxis: s.rotation[0], yAxis: s.rotation[1], zAxis: s.rotation[2] });
const docWith = (frame) => ({
  setups: [{ id: "setup-top", frame, fixtures: structuredClone(s.fixtures), values: { stock: { auto: structuredClone(s.stock) } } }],
  values: {}, snapshots: { tools: [{ id: "drill", number: 12, diameter: 4.2 }] },
});
// A drilling program in the given frame: rapid over each hole centre, then a straight plunge.
const ncFor = (frame) => ["G21", "G90", "G54", "T12 M6", ...holes.flatMap((h) => {
  const [x, y] = toSetup(frame, [h.center[0], h.center[1], h.zTop]);
  return [`G0 X${x.toFixed(3)} Y${y.toFixed(3)} Z10`, `G1 X${x.toFixed(3)} Y${y.toFixed(3)} Z-12 F150`, "G0 Z10"];
}), "M30", ""].join("\n");
const ids = (scene) => Object.fromEntries(scene.checks.map((c) => [c.id.split("|")[0], c.ok]));

// The frame the path decoder captures from an accepted plan setup.
const pathFrame = (frame) => ({ setupId: "setup-top", originModel: [...frame.origin], rotation: [frame.xAxis, frame.yAxis, frame.zAxis] });

test("one consistent setup frame: mesh, stock, vise and the paths' captured frame agree", () => {
  const frame = frameOf(s.origin_model);
  const scene = sceneBinding({ doc: docWith(frame), sample, bbox: part.bbox, pathFrames: [pathFrame(frame)] });
  assert.ok(scene.ok, JSON.stringify(scene.checks, null, 1));
  assert.deepEqual(Object.keys(ids(scene)).sort(), ["fixtures", "frame", "jaws", "part-in-stock", "path-frame"]);
  assert.deepEqual(scene.part.min.map(Math.round), [2, 2, -11]);
  assert.deepEqual(scene.part.max.map(Math.round), [102, 62, -1]);
});

test("a frame applied twice, or paths placed with another frame, is caught", () => {
  const good = frameOf(s.origin_model);
  const twice = frameOf(s.origin_model.map((v) => 2 * v));
  // The project holds the frame twice applied: drawn part leaves the stock, the frame differs,
  // and paths placed with the accepted (sample) frame no longer match the drawn setup.
  const doubled = ids(sceneBinding({ doc: docWith(twice), sample, bbox: part.bbox, pathFrames: [pathFrame(good)] }));
  assert.equal(doubled.frame, false);
  assert.equal(doubled["part-in-stock"], false);
  assert.equal(doubled["path-frame"], false);
  // Paths placed with the identity frame (model coordinates taken as setup coordinates).
  const raw = ids(sceneBinding({ doc: docWith(good), sample, bbox: part.bbox, pathFrames: [pathFrame(frameOf([0, 0, 0]))] }));
  assert.equal(raw.frame, true);
  assert.equal(raw["path-frame"], false);
  // Edited fixtures are reported as not the sample's.
  const edited = docWith(good);
  edited.setups[0].fixtures[0].shape.size = [120, 12, 18];
  assert.equal(ids(sceneBinding({ doc: edited, sample, bbox: part.bbox })).fixtures, false);
});

test("NC heuristics are diagnostics only: no pass/fail, counts reported", () => {
  const good = frameOf(s.origin_model);
  const scene = sceneBinding({ doc: docWith(good), sample, bbox: part.bbox, pathFrames: [pathFrame(good)] });
  assert.ok(!scene.checks.some((c) => /plunge|approach|clearance/i.test(c.text)), "no NC heuristic in the identity checks");
  const right = sampleDiagnostics({ doc: docWith(good), holes, programs: [{ setup: "setup-top", nc: ncFor(good) }] });
  const plunges = right.find((d) => d.id.startsWith("plunges|"));
  assert.equal(plunges.found, holes.length);
  assert.ok(right.every((d) => !("ok" in d)));
  // Posted in model coordinates: the heuristic finds no plunge, and only says so.
  const wrong = sampleDiagnostics({ doc: docWith(good), holes, programs: [{ setup: "setup-top", nc: ncFor(frameOf([0, 0, 0])) }] });
  assert.equal(wrong.find((d) => d.id.startsWith("plunges|")).found, 0);
});

test("NC extents track modal motion and skip comments and tool-length lines", () => {
  const ext = ncExtents(["G0 X0 Y0 Z10", "(X999 comment)", "G43 H1 Z50", "G1 Z-2 F100", "X10", "G0 Z10", "Y200"].join("\n"), 0);
  assert.deepEqual(ext.cutting, { min: [0, 0, -2], max: [10, 0, -2] });
  assert.deepEqual(ext.all.max, [10, 200, 10]);
  assert.deepEqual(ext.plunges, [[0, 0]]);
});
