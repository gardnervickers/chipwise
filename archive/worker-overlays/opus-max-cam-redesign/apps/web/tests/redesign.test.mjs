// Focused checks of the redesign's model, session semantics and views over the REAL recorded
// engine output. No browser and no engine run here (see engine.test.mjs for live generation).
//   nix develop -c node --test apps/web/tests/redesign.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { BAD_TEXT, flat, load, openSession } from "./site.mjs";

const T = await load("src/model/timeline.js");
const C = await load("src/model/checks.js");
const L = await load("src/model/labels.js");
const V = await load("src/ui/views.js");
const { createContextBuilder } = await load("src/ui/context.js");

const uiState = (over = {}) => ({ workspace: "toolpaths", selection: null, hover: null, tip: null,
  layers: { part: true, original: true, remaining: true, fixtures: true, tool: true, holder: true, feed: true, rapid: true, upcoming: true },
  showOpen: true, isolate: false, featureFilter: "all", dev: true, pop: null, basis: "time", cursor: { completed: 0, fraction: 0 }, playing: false, speed: 10, ...over });

test("the recorded sample opens with its real result bound to exactly this project content", async () => {
  const s = await openSession();
  assert.equal(s.freshness, "recorded");
  assert.equal(s.scenario.result.stamp.projectFingerprint, s.store.fingerprint);
  assert.equal(s.store.generated, null, "a recording is never accepted into the store gate");
  assert.ok(s.outcome.geometry && s.outcome.timeline, s.outcome.error?.message);
  const tl = s.outcome.timeline;
  assert.equal(tl.n, 4970);
  assert.equal(tl.bands.length, 5);
  assert.equal(tl.stubs.length, 0);
  assert.ok(tl.attributed);
  assert.deepEqual(tl.bands.map((b) => b.opId), s.document.operations.map((op) => op.id), "bands follow program order");
  for (let i = 1; i < tl.bands.length; i++) assert.equal(tl.bands[i].start, tl.bands[i - 1].end, "bands are contiguous");
  assert.ok(tl.timeKnown && tl.total.time > 60 && Number.isFinite(tl.total.time), `nominal ${tl.total.time}s`);
  assert.deepEqual(tl.toolChanges.map((c) => c.toolId), ["em12", "drill4.2", "drill6.6", "drill8"]);
  s.dispose();
});

test("cursor, value and pose agree across both bases", async () => {
  const s = await openSession();
  const { timeline: tl, geometry: g } = s.outcome;
  for (const basis of ["time", "motion"]) {
    for (const f of [0, 0.123, 0.36, 0.5, 0.999]) {
      const v = f * tl.total[basis];
      const c = T.cursorAt(tl, basis, v);
      assert.ok(Math.abs(T.valueAt(tl, basis, c) - v) < 1e-6 * Math.max(1, v), `${basis} roundtrip at ${f}`);
      const pose = T.poseAt(tl, g, c);
      // Only a tool-change anchor that hasn't arrived may have an unknown point.
      assert.ok(pose && (pose.point ? pose.point.every(Number.isFinite) : pose.anchor && pose.unknown), `${basis} at ${f}`);
      assert.equal(pose.operationId, g.motions[c.motion].operationId);
    }
  }
  const end = T.poseAt(tl, g, { motion: tl.n - 1, fraction: 1 });
  const last = g.positions.length - 3;
  assert.deepEqual(end.point.map((v) => Math.fround(v)), [g.positions[last], g.positions[last + 1], g.positions[last + 2]]);
  // Monotone nominal time; rapids use the declared rate only.
  for (let i = 0; i < tl.n; i++) assert.ok(tl.cum.time[i + 1] >= tl.cum.time[i]);
  assert.equal(tl.rapidMmMin, 5000);
  s.dispose();
});

test("track layout keeps every band visible and maps pixels continuously", async () => {
  const s = await openSession();
  const tl = s.outcome.timeline;
  for (const basis of ["time", "motion"]) {
    const layout = T.layoutTrack(tl, basis, 900);
    const sum = layout.bands.reduce((a, b) => a + b.w, 0);
    assert.ok(Math.abs(sum - layout.area) < 1e-6, `widths fill the track (${sum} vs ${layout.area})`);
    assert.ok(layout.bands.every((b) => b.w >= 14 - 1e-9));
    let prev = -1;
    for (let x = 0; x <= layout.area; x += 7) { const v = layout.toValue(x); assert.ok(v >= prev - 1e-9); prev = v; assert.ok(Math.abs(layout.toX(v) - x) < 1e-6 || v === tl.total[basis]); }
  }
  s.dispose();
});

test("the no-parallels recording shows a real refusal, blocked operations and a blocked export", async () => {
  const s = await openSession({ scenarioId: "no-parallels" });
  assert.equal(s.freshness, "recorded");
  const tl = s.outcome.timeline;
  assert.equal(tl.bands.length, 2);
  assert.deepEqual(tl.stubs.map((x) => x.outcome.status), ["refused", "blocked", "blocked"]);
  const result = s.outcome.result;
  const opsById = new Map(s.document.operations.map((op) => [op.id, op]));
  const problems = C.problems({ document: s.document, result, freshness: s.freshness, opsById });
  assert.deepEqual(problems.map((p) => p.id.split(":")[0]), ["refused", "blocked", "blocked", "export"]);
  assert.match(problems[0].text, /avoid area/);
  const rows = C.readiness({ document: s.document, result, freshness: s.freshness });
  const byId = Object.fromEntries(rows.map((r) => [r.id, r]));
  assert.equal(byId.fresh.value, "Recorded");
  assert.equal(byId.ops.tone, "bad");
  assert.equal(byId[`fixture:${result.programs[0].setup}`].value, "Partial", "a posted prefix is never a job-wide clear");
  assert.equal(byId.material.value, "Not configured");
  assert.equal(byId.export.value, "Blocked");
  const ctx = createContextBuilder(s)(uiState());
  const refused = result.operationOutcomes.find((o) => o.status === "refused");
  const witness = ctx.witnessFor(refused.id);
  assert.equal(witness.length, 1);
  const setup = s.document.setups[0];
  assert.deepEqual(L.toSetup(setup.frame, witness[0].point).slice(0, 2), [97, 32], "the refused hole the engine names at (97, 32)");
  s.dispose();
});

test("any edit retires the recorded result; revert restores it because the content matches", async () => {
  const s = await openSession();
  const facing = s.document.operations.find((op) => L.opKind(op) === "facing");
  assert.ok(s.setTool(facing.id, "em6"));
  assert.equal(s.freshness, "stale");
  assert.equal(s.outcome, null);
  assert.ok(s.undo());
  assert.equal(s.freshness, "stale", "undo does not resurrect an old outcome");
  assert.ok(s.redo());
  assert.ok(s.setEnabled(facing.id, false));
  assert.equal(s.document.operations.find((op) => op.id === facing.id).enabled, false);
  const store = s.store;
  s.revert();
  assert.equal(s.store, store, "one ProjectStore for the whole session");
  assert.equal(s.freshness, "recorded");
  assert.ok(s.outcome.timeline);
  assert.ok(!/"nc"|"programs"/.test(s.store.save()), "saved project JSON holds intent only");
  s.dispose();
});

test("poseAt never borrows a point across a program or tool boundary, and an anchor is unknown until it arrives", () => {
  // Minimal repro: zero-segment motion 0 (program 0, tool A) followed by program 1 / tool B.
  const geometry = {
    positions: new Float32Array([10, 20, 30, 11, 20, 30]), moveCodes: new Uint8Array([1]),
    motions: [
      { programIndex: 0, toolId: "A", operationId: "a", code: "G0", ncLine: 20, segmentStart: 0, segmentCount: 0 },
      { programIndex: 1, toolId: "B", operationId: "b", code: "G1", ncLine: 5, segmentStart: 0, segmentCount: 1 },
    ],
  };
  const tl = { length: new Float64Array([0, 1]) };
  for (const fraction of [0, 0.5, 1]) {
    const pose = T.poseAt(tl, geometry, { motion: 0, fraction });
    assert.equal(pose.point, null, `fraction ${fraction}: unknown, not [10,20,30]`);
    assert.equal(pose.unknown, true);
    assert.equal(pose.toolId, "A");
  }
  // Same program and tool: the anchor's target is proven only on arrival.
  geometry.motions[1] = { ...geometry.motions[1], programIndex: 0, toolId: "A" };
  assert.equal(T.poseAt(tl, geometry, { motion: 0, fraction: 0.5 }).point, null, "travel from the tool change is not invented");
  assert.deepEqual(T.poseAt(tl, geometry, { motion: 0, fraction: 1 }).point, [10, 20, 30]);
  assert.equal(T.segmentsDone(T.poseAt(tl, geometry, { motion: 0, fraction: 1 })), 0);
});

// A scripted client: resolves with the recorded result under the current stamp, or never.
function scriptedClient({ result, hang = false, fail = null }) {
  const calls = [];
  return () => ({
    compute: (input) => { calls.push(input); if (fail) return Promise.reject(Object.assign(new Error(fail), { code: "COMPUTE_FAILED" }));
      return hang ? new Promise(() => {}) : Promise.resolve({ ...input.stamp, result }); },
    invalidate() {}, cancel() {}, dispose() {}, calls,
  });
}

test("a result accepted while a subscriber edits is not installed as current", async () => {
  const s = await openSession();
  s.createClient = scriptedClient({ result: s.scenario.result });
  const op = s.document.operations[0];
  let edited = false;
  s.store.subscribe(() => { if (s.store.generated && !edited) { edited = true; s.setEnabled(op.id, false); } });
  const run = await s.generate();
  assert.equal(run.status, "rejected");
  assert.equal(s.live, null, "the stale capture was never installed");
  assert.equal(s.outcome, null);
  assert.equal(s.freshness, "stale");
  s.dispose();
});

test("while regenerating, a previous live result is never shown as current; failure and cancel stay explicit", async () => {
  const s = await openSession();
  s.createClient = scriptedClient({ result: s.scenario.result });
  assert.equal((await s.generate()).status, "accepted");
  assert.equal(s.freshness, "current");
  assert.equal(s.outcome.origin, "live");
  s.client = null;
  s.createClient = scriptedClient({ result: s.scenario.result, hang: true });
  const pending = s.generate();
  await Promise.resolve();
  assert.ok(s.pending);
  assert.notEqual(s.outcome?.origin, "live", "the store no longer holds the old generation");
  assert.equal(s.outcome?.origin, "recorded", "the recorded result still matches this exact content");
  s.cancel();
  void pending;
  assert.equal(s.freshness, "recorded");
  s.client = null;
  s.createClient = scriptedClient({ fail: "worker exploded" });
  assert.equal((await s.generate()).status, "failed");
  assert.equal(s.failure.message, "worker exploded");
  assert.equal(s.result?.stamp?.projectFingerprint, s.store.fingerprint, "only a result for this content is exposed");
  s.setEnabled(s.document.operations[0].id, false);
  assert.equal(s.result, null);
  assert.equal(s.freshness, "stale");
  s.dispose();
});

test("save marks the project saved only when the browser kept it", async () => {
  const none = await openSession();
  none.setEnabled(none.document.operations[0].id, false);
  const failed = none.save();
  assert.equal(failed.ok, false);
  assert.match(failed.reason, /Not saved/);
  assert.ok(none.dirty, "still unsaved");
  none.storage = { setItem() { throw new Error("quota exceeded"); }, getItem: () => null };
  assert.match(none.save().reason, /quota exceeded/);
  assert.ok(none.dirty);
  const memory = new Map();
  none.storage = { setItem: (k, v) => memory.set(k, v), getItem: (k) => memory.get(k) ?? null };
  assert.equal(none.save().ok, true);
  assert.equal(none.dirty, false);
  none.dispose();
});

test("engine free text is rounded for display and keeps its raw form", () => {
  assert.equal(C.roundForDisplay("the drill tip goes 3.4034 mm below"), "the drill tip goes 3.4 mm below");
  assert.equal(C.roundForDisplay("hole 0 at (97.0000, 32.0000) radius 2.1000"), "hole 0 at (97, 32) radius 2.1");
  assert.equal(C.roundForDisplay("clears 0.3 mm and leaves a 0.5 mm web"), "clears 0.3 mm and leaves a 0.5 mm web");
});

test("every view renders over real data without placeholders, and says what isn't checked", async () => {
  for (const scenarioId of ["sample", "no-parallels"]) {
    const s = await openSession({ scenarioId });
    const ctxOf = createContextBuilder(s);
    const tl = s.outcome.timeline;
    const old = T.cursorAt(tl, "time", tl.total.time * 0.36);
    const mid = { completed: old.motion, fraction: old.fraction };
    const html = [];
    for (const workspace of ["features", "toolpaths", "program"]) {
      const ctx = ctxOf(uiState({ workspace, cursor: mid }));
      html.push(V.header(ctx), V.statusBar(ctx), ...V.viewOverlay(ctx), V.featuresSide(ctx), V.toolpathsSide(ctx), V.programSide(ctx), V.ncPanel(ctx), V.issuesPopover(ctx), V.projectMenu(ctx), V.developerPanel(ctx));
      for (const op of s.document.operations) html.push(V.operationInspector(ctxOf(uiState({ workspace, cursor: mid, selection: { kind: "operation", id: op.id } })), op));
      for (const f of s.document.features) html.push(V.featureInspector(ctxOf(uiState({ workspace, selection: { kind: "feature", id: f.id } })), f));
      for (const id of ["stock", "origin", ...s.document.setups[0].fixtures.map((f) => f.id)]) html.push(V.setupInspector(ctx, id));
    }
    const text = html.map(flat).join("\n");
    const bad = text.match(new RegExp(`.{60}(${BAD_TEXT.source}).{40}`));
    assert.ok(!bad, `${scenarioId}: ${bad?.[0]}`);
    for (const phrase of ["Recorded", "Remaining stock", "Display only: checks always use every fixture", "Not configured", "Not checked",
      "Download checked run (.zip)", "Downloads come only from a result generated in this session", "Sample values from the tool library snapshot"]) assert.ok(text.includes(phrase), `${scenarioId}: ${phrase}`);
    assert.ok(!/>\s*Verified\s*</i.test(text), "no umbrella verified state");
    assert.ok(/data-act="download" disabled/.test(text), "no download from a recording");
    if (scenarioId === "no-parallels") for (const phrase of ["was refused", "avoid area", "Not generated", "Blocked"]) assert.ok(text.includes(phrase), phrase);
    s.dispose();
  }
});
