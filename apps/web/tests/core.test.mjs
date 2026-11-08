import test from "node:test";
import assert from "node:assert/strict";
import { FakeTimers, MemoryStorage, load } from "./harness.mjs";

const { triangulate } = await load("src/core/triangulate.js");
const { signedArea, roundedRect, circle } = await load("src/core/geom2d.js");
const { fixturePart, toModel, toSetup, FRAMES } = await load("src/core/fixture-part.js");
const { P, createDemoProject, context, detectionFor, param, operationLabel, regionDef } = await load("src/core/model.js");
const { runDemoChecks } = await load("src/core/checks.js");
const { illustrativePreview } = await load("src/core/preview.js");
const { applyAction } = await load("src/core/actions.js");
const { createDemoCompute } = await load("src/core/compute-demo.js");
const { Workspace, STORAGE_KEY } = await load("src/core/workspace.js");

const part = fixturePart();

function workspace({ autoCheck = true, autoPreview = true } = {}) {
  const timers = new FakeTimers();
  const storage = new MemoryStorage();
  storage.setItem("chipwise.web.view.v1", JSON.stringify({ autoCheck, autoPreview }));
  const compute = createDemoCompute({ part, timers, now: timers.now });
  const ws = new Workspace({ part, compute, storage, timers, now: timers.now });
  return { ws, timers, storage, compute };
}

const opByFixture = (ws, key) => ws.doc.operations.find((o) => o.sourceKey === `fixture:${key}`);
const featureByFixture = (ws, key) => ws.ctx.featureByFixture(key);
const codes = (ws) => ws.issues.map((i) => i.code).sort();

test("triangulation covers the face minus its holes", () => {
  const outer = roundedRect(60, 40, 120, 80, 6, 10);
  const holes = [roundedRect(40, 40, 50, 30, 3, 6), circle(10, 10, 3.3, 32), circle(100, 40, 4, 24)];
  const { points, triangles } = triangulate(outer, holes);
  const area = triangles.reduce((s, [a, b, c]) => s + Math.abs(signedArea([points[a], points[b], points[c]])), 0);
  const expected = Math.abs(signedArea(outer)) - holes.reduce((s, h) => s + Math.abs(signedArea(h)), 0);
  assert.ok(Math.abs(area - expected) < 1e-6 * expected, `${area} vs ${expected}`);
});

test("fixture part: every face is meshed and every feature has faces", () => {
  const { mesh, features } = part;
  const perFace = new Map();
  for (let i = 0; i < mesh.indices.length; i++) {
    const f = mesh.faceIds[mesh.indices[i]];
    perFace.set(f, (perFace.get(f) || 0) + 1);
  }
  for (const face of mesh.faces) assert.ok(perFace.get(face.id) > 0, `face ${face.label} has no triangles`);
  for (const f of features.values()) assert.ok(f.faces.length > 0, f.id);
  assert.equal(mesh.positions.length, mesh.normals.length);
  const back = FRAMES.back;
  assert.deepEqual(toSetup(back, toModel(back, [1, 2, 3])).map((v) => Math.round(v * 1e9) / 1e9), [1, 2, 3]);
});

test("demo project is a valid canonical document with durable, reconciled ids", () => {
  const doc = createDemoProject(part);
  assert.equal(P.validateProject(doc), doc);
  assert.equal(doc.setups.length, 2);
  assert.equal(doc.operations.length, 7);
  assert.ok(doc.operations.every((o) => doc.setups.some((s) => s.id === o.setupId)));
  const ctx = context(doc, part);
  for (const o of doc.operations) for (const f of o.featureIds) assert.ok(ctx.feature(f) && !ctx.feature(f).missing, f);
  const ids = doc.operations.map((o) => o.id);
  P.reconcileDetection(doc, detectionFor(part));
  assert.deepEqual(doc.operations.map((o) => o.id), ids);
  assert.deepEqual(P.generationIssues(doc), []);
});

test("initial demo check: unclassified recess, pocket corners, unthreaded holes", async () => {
  const { ws, timers } = workspace();
  await timers.advance(2000);
  assert.equal(ws.check.status, "current");
  assert.ok(ws.checkIsCurrent);
  assert.deepEqual(codes(ws), ["corner-radius", "feature-uncovered", "thread-missing", "thread-missing"]);
  const cov = ws.check.last.coverage;
  assert.equal(cov.features[featureByFixture(ws, "f-recess1").id].status, "unassigned");
  assert.equal(cov.features[featureByFixture(ws, "f-pocket1").id].status, "at-risk");
  assert.equal(cov.features[featureByFixture(ws, "f-hole1").id].status, "assigned");
  assert.match(cov.basis, /not material-removal simulation/);
  for (const i of ws.issues) assert.equal(ws.check.last.provenance.computed, false, i.key);
});

test("correction loop: a suggestion resolves its issue on recheck and the diff says so", async () => {
  const { ws, timers } = workspace();
  await timers.advance(2000);
  const corner = ws.issues.find((i) => i.code === "corner-radius");
  ws.focusIssue(corner.key);
  assert.equal(ws.selection.kind, "operation");
  const res = ws.applySuggestion(corner.key, corner.suggestions[0].id);
  assert.ok(res.changed);
  assert.equal(ws.check.status, "stale");
  assert.ok(ws.applied.has(corner.key));
  assert.equal(ws.applySuggestion(corner.key, corner.suggestions[0].id).refused, "already-applied", "a suggestion applies once");
  const pocket = opByFixture(ws, "op-top-pocket");
  assert.equal(param(ws.ctx, pocket, "tool").value, "em6");
  assert.equal(param(ws.ctx, pocket, "tool").origin, "user");
  assert.equal(param(ws.ctx, pocket, "spindleRpm").value, 10000, "auto feeds follow the new tool");
  await timers.advance(2000);
  assert.equal(ws.check.status, "current");
  assert.ok(ws.check.diff.resolved.some((i) => i.key === corner.key));
  assert.equal(ws.check.diff.added.length, 0);
  assert.ok(!ws.issues.some((i) => i.code === "corner-radius"));
});

test("unclassified recess: region-from-feature suggestion makes a region and an operation that cover it", async () => {
  const { ws, timers } = workspace();
  await timers.advance(2000);
  const uncovered = ws.issues.find((i) => i.code === "feature-uncovered");
  const s = uncovered.suggestions.find((x) => x.id === "region");
  ws.applySuggestion(uncovered.key, s.id);
  assert.equal(ws.doc.regions.length, 1);
  const region = ws.doc.regions[0];
  assert.equal(region.origin, "manual");
  assert.equal(region.geometry.selection, "manual");
  const op = ws.doc.operations.find((o) => o.regionIds.includes(region.id));
  assert.ok(op);
  assert.equal(ws.selection.id, op.id);
  await timers.advance(2000);
  assert.ok(!ws.issues.some((i) => i.code === "feature-uncovered"), JSON.stringify(ws.issues.map((i) => i.title)));
  assert.equal(ws.check.last.coverage.features[featureByFixture(ws, "f-recess1").id].evidence[0].kind, "region");
  assert.ok(ws.check.diff.resolved.some((i) => i.key === uncovered.key));
  assert.deepEqual(P.generationIssues(ws.doc), []);
});

test("a suggestion from an older check is refused, not applied over newer edits", async () => {
  const { ws, timers } = workspace({ autoCheck: false });
  ws.runCheck("manual");
  await timers.advance(2000);
  const corner = ws.issues.find((i) => i.code === "corner-radius");
  const pocket = opByFixture(ws, "op-top-pocket");
  ws.do({ type: "setParam", opId: pocket.id, key: "spindleRpm", value: 9000 });
  const before = ws.store.save();
  assert.equal(ws.applySuggestion(corner.key, corner.suggestions[0].id).refused, "stale");
  assert.equal(ws.store.save(), before, "the stale suggestion changed nothing");
});

test("a check computed for an older revision is rejected by the generation gate", async () => {
  const { ws, timers } = workspace({ autoCheck: false });
  ws.runCheck("manual");
  const pocket = opByFixture(ws, "op-top-pocket");
  ws.do({ type: "setParam", opId: pocket.id, key: "spindleRpm", value: 30000 });
  await timers.advance(2000);
  assert.equal(ws.jobs.find((j) => j.kind === "check").status, "rejected");
  assert.equal(ws.check.last, null);
  assert.equal(ws.check.status, "never");
  ws.runCheck("manual");
  await timers.advance(2000);
  assert.equal(ws.check.status, "current");
  assert.ok(ws.issues.some((i) => i.code === "rpm-limit"));
});

test("a newer check cancels the one in flight", async () => {
  const { ws, timers } = workspace({ autoCheck: false });
  ws.runCheck("first");
  ws.runCheck("second");
  await timers.advance(2000);
  const checks = ws.jobs.filter((j) => j.kind === "check");
  assert.deepEqual(checks.map((j) => j.status), ["accepted", "cancelled"]);
});

test("simulated adapter failure keeps the last result, marked failed", async () => {
  const { ws, timers, compute } = workspace({ autoCheck: false });
  ws.runCheck();
  await timers.advance(2000);
  const before = ws.issues.length;
  compute.simulateFailure("check");
  ws.runCheck();
  await timers.advance(2000);
  assert.equal(ws.check.status, "failed");
  assert.equal(ws.issues.length, before);
  assert.equal(ws.check.failure.message.length > 0, true);
  assert.equal(ws.store.generated, null, "demo checks never occupy the store's generation gate");
  assert.equal(ws.doc.operations.length, 7, "a failure does not touch intent");
});

test("previews are independent: editing one operation invalidates only its sketch", async () => {
  const { ws, timers } = workspace({ autoCheck: false });
  ws.setDisplay({ previews: "all" });
  await timers.advance(2000);
  for (const op of ws.doc.operations) {
    const e = ws.previews.get(op.id);
    assert.equal(e.status, "current", `${operationLabel(ws.ctx, op)}: ${e.result?.error}`);
    assert.ok(e.result.polylines.length > 0);
    assert.equal(e.result.illustrative, true);
  }
  const pocket = opByFixture(ws, "op-top-pocket"), drill = opByFixture(ws, "op-top-drill");
  ws.do({ type: "setParam", opId: pocket.id, key: "stepover", value: 2 });
  assert.equal(ws.previews.get(pocket.id).status, "stale");
  assert.equal(ws.previews.get(drill.id).status, "current");
  await timers.advance(100);
  assert.equal(ws.previews.get(pocket.id).status, "stale", "still debounced: no sketch has started");
  await timers.advance(2000); // past the debounce and the sketch: stepover 2 is sketched and cached
  assert.equal(ws.previews.get(pocket.id).status, "current");
  ws.do({ type: "setParam", opId: pocket.id, key: "stepover", value: 2.5 });
  await timers.advance(2000);
  assert.equal(ws.previews.get(pocket.id).status, "current");
  ws.undo();
  assert.equal(ws.previews.get(pocket.id).status, "current", "undo restores a cached sketch");
  assert.equal(ws.previews.get(pocket.id).fromCache, true);
});

test("a preview finishing after its inputs changed is rejected", async () => {
  const { ws, timers } = workspace({ autoCheck: false, autoPreview: false });
  const pocket = opByFixture(ws, "op-top-pocket");
  ws.requestPreview(pocket.id);
  ws.do({ type: "setParam", opId: pocket.id, key: "stepover", value: 2 });
  await timers.advance(2000);
  const log = ws.jobs.find((j) => j.kind === "preview");
  assert.equal(log.status, "cancelled", "the edit cancels the in-flight sketch");
  ws.requestPreview(pocket.id);
  const job = ws.previews.get(pocket.id).job;
  // A result arriving for other inputs is refused even if nothing cancelled it.
  ws.previews.get(pocket.id).job = null;
  ws.do({ type: "setParam", opId: pocket.id, key: "stepover", value: 3 });
  await timers.advance(2000);
  assert.equal(job.state, "done");
  assert.equal(ws.jobs[0].status, "rejected");
});

test("overrides persist, show their origin, reset to auto, and note a changed tool", async () => {
  const { ws, timers } = workspace();
  const pocket = opByFixture(ws, "op-top-pocket");
  ws.do({ type: "setParam", opId: pocket.id, key: "spindleRpm", value: 30000 });
  await timers.advance(2000);
  assert.ok(ws.issues.some((i) => i.code === "rpm-limit"));
  ws.do({ type: "setParam", opId: pocket.id, key: "spindleRpm", value: 9000 });
  ws.do({ type: "setParam", opId: pocket.id, key: "tool", value: "em6" });
  await timers.advance(2000);
  const basis = ws.issues.find((i) => i.code === "override-basis");
  assert.ok(basis, "override entered for another tool is pointed out");
  assert.equal(param(ws.ctx, ws.ctx.operations.get(pocket.id), "spindleRpm").value, 9000);
  ws.applySuggestion(basis.key, "reset");
  const p = param(ws.ctx, ws.ctx.operations.get(pocket.id), "spindleRpm");
  assert.equal(p.overridden, false);
  assert.equal(p.value, 10000);
  assert.equal(p.origin, "derived");
});

test("drawn regions: invalid boundaries are issues, a vertex edit fixes them, avoid regions clip sketches", async () => {
  const { ws, timers } = workspace({ autoPreview: false });
  const setup = ws.doc.setups.find((s) => s.sourceKey === "fixture:setup-top");
  ws.startDraw(setup.id);
  for (const p of [[20, 30], [60, 50], [60, 30], [20, 50]]) ws.drawPoint(p); // a bow tie
  const id = ws.finishDraw();
  assert.ok(id);
  await timers.advance(2000);
  assert.ok(ws.issues.some((i) => i.code === "region-self-intersects" && i.target.id === id));
  // Moving the left-hand vertices leaves another bow tie ((20,50)–(60,30) still crosses
  // (60,50)–(20,30)): the check must keep saying so.
  ws.do({ type: "moveVertex", regionId: id, index: 1, point: [20, 50] });
  ws.do({ type: "moveVertex", regionId: id, index: 3, point: [60, 50] });
  await timers.advance(2000);
  assert.ok(ws.issues.some((i) => i.code === "region-self-intersects" && i.target.id === id), "a still-crossed boundary is not cleared");
  // Putting the right-hand vertices in order untangles it.
  ws.do({ type: "moveVertex", regionId: id, index: 1, point: [60, 30] });
  ws.do({ type: "moveVertex", regionId: id, index: 2, point: [60, 50] });
  ws.do({ type: "moveVertex", regionId: id, index: 3, point: [20, 50] });
  assert.deepEqual(regionDef(ws.ctx.regions.get(id)).points, [[20, 30], [60, 30], [60, 50], [20, 50]]);
  await timers.advance(2000);
  assert.ok(!ws.issues.some((i) => i.code === "region-self-intersects"));
  assert.ok(ws.issues.some((i) => i.code === "region-unused"));
  const pocket = opByFixture(ws, "op-top-pocket");
  // The pocket's corner-radius warning outranks "partial"; clear it so the avoid mask is what
  // the status reports.
  assert.equal(ws.check.last.coverage.features[featureByFixture(ws, "f-pocket1").id].status, "at-risk");
  ws.do({ type: "setParam", opId: pocket.id, key: "tool", value: "em6" });
  const before = illustrativePreview(ws.ctx, ws.ctx.operations.get(pocket.id));
  ws.do({ type: "setRegion", regionId: id, patch: { mode: "avoid" } });
  ws.do({ type: "associateRegion", opId: pocket.id, regionId: id });
  const after = illustrativePreview(ws.ctx, ws.ctx.operations.get(pocket.id));
  assert.ok(after.ok);
  assert.ok(after.stats.cutLength < before.stats.cutLength * 0.8, `${after.stats.cutLength} vs ${before.stats.cutLength}`);
  await timers.advance(2000);
  assert.ok(ws.issues.some((i) => i.code === "avoid-masks"));
  assert.equal(ws.check.last.coverage.features[featureByFixture(ws, "f-pocket1").id].status, "partial");
});

test("save, start fresh, reopen: identical intent, durable ids, overrides and regions kept", async () => {
  const { ws, timers, storage } = workspace();
  const pocket = opByFixture(ws, "op-top-pocket");
  ws.do({ type: "setParam", opId: pocket.id, key: "feed", value: 777 });
  const setup = ws.doc.setups[0];
  ws.do({ type: "addRegion", setupId: setup.id, points: [[70, 10], [90, 10], [90, 30]], mode: "avoid" });
  ws.do({ type: "renameOperation", opId: pocket.id, name: "Pocket, my way" });
  const fp = ws.fingerprint;
  ws.save();
  assert.equal(ws.dirty, false);
  assert.ok(storage.getItem(STORAGE_KEY));
  ws.newDemo();
  assert.notEqual(ws.fingerprint, fp);
  assert.ok(ws.reopenSaved());
  assert.equal(ws.fingerprint, fp);
  assert.equal(ws.dirty, false);
  const reopened = ws.ctx.operations.get(pocket.id);
  assert.equal(param(ws.ctx, reopened, "feed").value, 777);
  assert.equal(operationLabel(ws.ctx, reopened), "Pocket, my way");
  assert.equal(ws.doc.regions.length, 1);
  assert.equal(JSON.parse(ws.store.save()).generated, undefined, "generated outcomes are not saved");
  assert.equal(ws.openText("{\"nope\":1}"), false);
  assert.equal(ws.fingerprint, fp, "a failed open leaves the project alone");
  await timers.advance(2000);
});

test("undo and redo are labelled and revisions only move forward", () => {
  const { ws } = workspace({ autoCheck: false, autoPreview: false });
  const pocket = opByFixture(ws, "op-top-pocket");
  const r0 = ws.revision;
  ws.do({ type: "setParam", opId: pocket.id, key: "feed", value: 500 });
  assert.match(ws.undoLabel, /feed/);
  ws.undo();
  assert.equal(ws.redoLabel, ws.redoLabels.at(-1));
  assert.ok(ws.revision > r0 + 1);
  ws.redo();
  assert.equal(param(ws.ctx, ws.ctx.operations.get(pocket.id), "feed").value, 500);
  assert.equal(ws.do({ type: "setParam", opId: pocket.id, key: "feed", value: 500 }).changed, false, "no-op edits record nothing");
});

test("excluding an operation keeps its intent and reports the uncovered features", async () => {
  const { ws, timers } = workspace();
  const drill = opByFixture(ws, "op-top-drill");
  ws.do({ type: "setEnabled", opId: drill.id, enabled: false });
  await timers.advance(2000);
  const uncovered = ws.issues.filter((i) => i.code === "feature-uncovered");
  assert.equal(uncovered.length, 5);
  const fix = uncovered.find((i) => i.related.featureIds[0] === featureByFixture(ws, "f-hole1").id);
  assert.ok(fix.suggestions.some((s) => s.action.type === "setEnabled"));
  assert.ok(ws.ctx.operations.get(drill.id).featureIds.length === 4);
});

test("re-running fixture detection keeps ids, overrides and regions", () => {
  const { ws } = workspace({ autoCheck: false, autoPreview: false });
  const pocket = opByFixture(ws, "op-top-pocket");
  ws.do({ type: "setParam", opId: pocket.id, key: "tool", value: "em6" });
  ws.do({ type: "addRegion", setupId: ws.doc.setups[0].id, points: [[70, 10], [90, 10], [90, 30]] });
  const ids = ws.doc.operations.map((o) => o.id);
  ws.redetect();
  assert.deepEqual(ws.doc.operations.map((o) => o.id), ids);
  assert.equal(param(ws.ctx, ws.ctx.operations.get(pocket.id), "tool").value, "em6");
  assert.equal(ws.doc.regions.length, 1);
  assert.equal(regionDef(ws.doc.regions[0]).points.length, 3);
});

test("every check suggestion applies cleanly in the initial state", async () => {
  const { ws, timers } = workspace();
  await timers.advance(2000);
  const doc = ws.doc;
  for (const issue of runDemoChecks(doc, part).issues) {
    for (const s of issue.suggestions.filter((x) => !x.ui)) {
      const store = new P.ProjectStore(doc);
      assert.ok(store.transact(s.label, (d) => { applyAction(d, structuredClone(s.action), part); }), `${issue.key} / ${s.id}`);
    }
  }
});
