// The real-engine session over the actual compute client (with a scripted fake worker, see
// fake-worker.mjs), the canonical ProjectStore, detector adapter and LinuxCNC export gate.
// Run: CHIPWISE_PROJECT_DIR=<checkout>/packages/project node --test apps/web/tests/real-session.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { checkoutDir, flush, load } from "./harness.mjs";
import { createFakeEngine } from "./fake-worker.mjs";

const { openRealSession } = await load("src/real/session.js");
const { createComputeClient } = await load("compute/client.js");
const P = await load("project/index.js");

const file = (path) => join(checkoutDir, path);
const toolsPath = ["demo/tools.json", "examples/tools.example.json"].map(file).find(existsSync);
// Served path → frozen checkout file, as the build lays them out.
const SITE = {
  "samples/vise-plate.json": file("tests/fixtures/browser-cam/vise-plate.json"),
  "plate.step": file("tests/fixtures/plate.step"),
  "tools.json": toolsPath,
};
const detection = {
  analysis: JSON.parse(readFileSync(file("tests/fixtures/plate.analysis.json"), "utf8")),
  mesh: JSON.parse(readFileSync(file("tests/fixtures/plate.mesh.json"), "utf8")),
  plan: JSON.parse(readFileSync(file("tests/fixtures/rust-golden/plate.plan.json"), "utf8")),
};
const base = new URL("http://site.test/");
const fetchImpl = async (url, { buildInfo = { compute_artifacts: true }, missing = [] } = {}) => {
  const path = new URL(url).pathname.slice(1);
  if (missing.includes(path)) return new Response("not found", { status: 404 });
  if (path === "build-info.json") return new Response(JSON.stringify(buildInfo));
  if (!SITE[path]) return new Response("not found", { status: 404 });
  return new Response(readFileSync(SITE[path]));
};
const sample = JSON.parse(readFileSync(SITE["samples/vise-plate.json"], "utf8"));
const settle = async (n = 6) => { for (let i = 0; i < n; i++) await flush(); };
const waitFor = async (cond, what) => {
  for (let i = 0; i < 400; i++) { if (cond()) return; await new Promise((r) => setTimeout(r, 2)); }
  throw new Error(`timed out waiting for ${what}`);
};

async function open(options = {}) {
  const engine = createFakeEngine({ detection });
  const session = await openRealSession({ base, fetchImpl: (u) => fetchImpl(u, options), workerBudget: 1,
    createClient: (o) => createComputeClient({ ...o, workerFactory: engine.factory }) });
  return { engine, session, store: session.store };
}
const kind = (op) => P.effectiveValue(op, "kind")?.value;
const facingOf = (store) => store.document.operations.find((op) => kind(op) === "facing");

test("opens the canonical plate/vise through the real client and adopts the sample's vise once", async () => {
  const { session, store } = await open();
  assert.equal(store.document.source.contentHash, `sha256:${sample.source.sha256}`);
  assert.equal(store.document.source.selectedPart, String(detection.analysis.binding.part));
  assert.deepEqual(store.document.setups.flatMap((s) => s.fixtures), sample.setup.fixtures);
  assert.ok(session.fixturesMatchSample);
  assert.equal(store.revision, 1, "the detected plan is adopted in exactly one transaction");
  assert.deepEqual(store.document.operations.map(kind), ["facing", "roughing", "holes", "holes", "holes"]);
  assert.equal(session.status, "never");
  const ex = session.exportState();
  assert.equal(ex.ok, false);
  assert.equal(ex.code, "EXPORT_STALE");
  session.dispose();
});

test("fails explicitly when the build lacks compute artifacts or the source bytes; no demo fallback", async () => {
  await assert.rejects(open({ buildInfo: { compute_artifacts: false } }), /no real compute artifacts/);
  await assert.rejects(open({ missing: ["plate.step"] }), /not served: HTTP 404/);
  await assert.rejects(open({ missing: ["build-info.json"] }), /build manifest/);
});

test("tool correction → generate → exact export; edit, undo and reopen disable export until regenerated", async () => {
  const { engine, session, store } = await open();
  const facing = facingOf(store);
  const roughingBefore = structuredClone(store.document.operations.find((op) => kind(op) === "roughing").values);
  const ids = store.document.operations.map((op) => op.id);
  assert.equal(session.setTool(facing.id, sample.verificationCases[0].toolId), true);
  assert.deepEqual(P.effectiveValue(facingOf(store), "toolId"), { value: "em6", origin: "user" });
  assert.deepEqual(store.document.operations.find((op) => kind(op) === "roughing").values, roughingBefore, "roughing is untouched");
  const savedBefore = store.save();

  const first = await session.generate();
  assert.equal(first.status, "accepted");
  assert.equal(session.status, "current");
  assert.equal(store.save(), savedBefore, "generation does not change the saved project");
  assert.ok(!/"generated"|"nc"|G0 X0/.test(store.save()), "generated outcomes are never saved in the project JSON");
  const sent = engine.requests.at(-1);
  assert.equal(sent.plan.setups[0].operations.find((o) => o.id === facing.id).toolId, "em6", "the resolved plan carries the user's tool");
  assert.deepEqual(sent.plan.setups[0].fixtures, store.document.setups[0].fixtures, "the plan's fixtures are the document's");
  const ex1 = session.exportState();
  assert.ok(ex1.ok, ex1.message);
  assert.equal(ex1.programs[0].nc, first.response.result.programs[0].nc, "export is the exact accepted NC");
  assert.equal(ex1.programs[0].bytes, Buffer.byteLength(first.response.result.programs[0].nc, "utf8"));
  assert.equal(session.cuttingDataOf(facing.id).toolId, "em6");

  // Save → reopen: same ids, tools and fixtures; the old result is no longer current.
  const saved = store.save();
  session.reopen(saved);
  assert.equal(session.status, "stale");
  assert.equal(session.exportState().code, "EXPORT_STALE");
  assert.deepEqual(store.document.operations.map((op) => op.id), ids);
  assert.deepEqual(P.effectiveValue(facingOf(store), "toolId"), { value: "em6", origin: "user" });
  assert.deepEqual(store.document.setups.flatMap((s) => s.fixtures), sample.setup.fixtures);
  assert.equal(store.acceptGeneration(first.response, { status: "success", result: first.response.result }), false, "an old success is rejected after reopen");
  assert.equal(store.acceptGeneration(first.response, { status: "failure", error: "old" }), false, "an old failure is rejected after reopen");
  const second = await session.generate();
  assert.equal(second.status, "accepted");
  assert.equal(session.exportState().programs[0].nc, ex1.programs[0].nc, "regeneration after reopen gives the same exact NC");

  // Edit → stale; undo → still stale until regenerated; then the same NC again.
  session.setTool(facing.id, "em8");
  assert.equal(session.status, "stale");
  assert.equal(session.exportState().code, "EXPORT_STALE");
  assert.ok(store.undo());
  assert.equal(session.exportState().code, "EXPORT_STALE");
  await session.generate();
  assert.equal(session.exportState().programs[0].nc, ex1.programs[0].nc);

  // Reset returns the facing tool to the engine's choice (no user layer).
  session.resetTool(facing.id);
  assert.equal(P.effectiveValue(facingOf(store), "toolId"), null);
  session.dispose();
});

test("an edit cancels pending generation; the late request is never accepted", async () => {
  const { engine, session, store } = await open();
  const facing = facingOf(store);
  let release;
  engine.next.push({ hold: new Promise((r) => { release = r; }) });
  const pending = session.generate();
  await waitFor(() => engine.requests.length > 0, "the request to reach the engine");
  assert.equal(session.status, "pending");
  session.setTool(facing.id, "em6");
  assert.equal(session.status, "never", "nothing pending or current after the edit");
  release();
  assert.equal((await pending).status, "cancelled");
  assert.equal(store.generated, null);
  assert.equal(session.log[0].status, "cancelled");
  assert.equal(session.exportState().code, "EXPORT_STALE");
  // Generate does not invalidate itself: beginGeneration notifies without changing the document.
  assert.equal((await session.generate()).status, "accepted");
  session.dispose();
});

test("engine failure and an ineligible result are explicit and do not export", async () => {
  const { engine, session } = await open();
  engine.next.push({ fail: "engine refused the plan" });
  const failed = await session.generate();
  assert.equal(failed.status, "failed");
  assert.equal(session.status, "failed");
  assert.match(session.currentFailure.error.message, /engine refused/);
  assert.equal(session.exportState().ok, false);
  engine.next.push({ ineligible: true });
  assert.equal((await session.generate()).status, "accepted");
  assert.equal(session.status, "current");
  assert.equal(session.exportState().code, "EXPORT_INELIGIBLE");
  session.dispose();
});

test("a client that delivers late anyway is still stopped by the store's generation gate", async () => {
  const engine = createFakeEngine({ detection });
  let late = null;
  const createClient = (o) => {
    const real = createComputeClient({ ...o, workerFactory: engine.factory });
    if (o.workerBudget === 1 && !late) return real; // bootstrap detection
    return { ...real, invalidate() {}, cancel() {}, dispose: real.dispose, async compute(input) {
      await new Promise((r) => { late = r; });
      if (input.fail) throw new Error("late failure");
      return { ...input.stamp, type: "result", result: { stamp: input.stamp, status: "complete", programs: [] } };
    } };
  };
  const session = await openRealSession({ base, fetchImpl, createClient, workerBudget: 2 });
  const facing = facingOf(session.store);
  const pending = session.generate();
  await waitFor(() => late, "the late client");
  session.setTool(facing.id, "em6");
  late();
  assert.equal((await pending).status, "rejected");
  assert.equal(session.store.generated, null);
  assert.equal(session.exportState().code, "EXPORT_STALE");
  session.dispose();
  await settle();
});

test("real workspace: the visible flow renders explicit states and never offers stale NC", async () => {
  const { Workspace } = await load("src/core/workspace.js");
  const { buildPlatePart } = await load("src/core/sample-part.js");
  const R = await load("src/ui/real-panels.js");
  const { MemoryStorage } = await import("./harness.mjs");
  const { session, store } = await open();
  const part = buildPlatePart(sample, detection.analysis, detection.mesh);
  const ws = new Workspace({ part, real: session, storage: new MemoryStorage() });
  const all = () => {
    const html = [R.renderRealTopbar(ws).chips, R.renderRealTree(ws), R.renderRealInspector(ws), R.renderRealDrawer(ws, "verify"), R.renderRealDrawer(ws, "program"),
      R.renderRealDrawer(ws, "requests"), R.renderRealToolbar(ws), R.renderRealLegend(ws)].join("\n");
    assert.ok(!/undefined|NaN|\[object Object\]/.test(html), html.match(/.{60}(undefined|NaN|\[object Object\]).{60}/)?.[0]);
    assert.ok(!/>\s*Verified\s*</i.test(html), "no umbrella verified badge");
    return html;
  };
  const facing = facingOf(store);
  assert.match(all(), /Not generated yet/);
  assert.equal(ws.runCheck(), null, "demo checks do not run on the real project");
  ws.select({ kind: "operation", id: facing.id });
  assert.match(all(), /Engine choice/);
  assert.equal(ws.do({ type: "setTool", opId: facing.id, toolId: "em6" }).changed, true);
  assert.equal(ws.do({ type: "addRegion" }).changed, false, "demo edits are refused on the real project");
  let html = all();
  assert.match(html, /badge user[^>]*>Yours/);
  assert.match(html, /Export disabled/);
  const res = await session.generate();
  html = all();
  assert.match(html, /Generated · current r/);
  assert.match(html, /not_configured/);
  assert.match(html, /not_checked/);
  assert.match(html, /unavailable_python_decoder/);
  assert.match(html, /Vise check: no contact · 3 solids/);
  assert.match(html, /never exported \(export: false\)/);
  const nc = res.response.result.programs[0].nc;
  assert.ok(R.renderRealDrawer(ws, "program").includes(nc.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;")), "the whole NC is shown");
  assert.match(R.renderRealDrawer(ws, "program"), new RegExp(`${Buffer.byteLength(nc)} bytes`));
  assert.equal((R.renderRealDrawer(ws, "program").match(/data-download-run/g) || []).length, 1, "one download button");
  assert.match(R.renderRealDrawer(ws, "program"), /Download checked run \(\.zip\)/);
  assert.match(R.renderRealToolbar(ws), /data-display="pathRapids" data-value="false" title="[^"]*">Rapid \(G0\)/, "path toggles enabled with current paths");
  assert.match(R.renderRealDrawer(ws, "verify"), /From the posted LinuxCNC NC of the current accepted result/);
  assert.match(R.renderRealDrawer(ws, "verify"), /Cut \/ link \/ plunge<\/dt><dd>not available from posted NC/);
  ws.select({ kind: "operation", id: facing.id });
  assert.match(all(), /Highlighted in the view: <b>2<\/b> posted motions/);
  ws.select(null);
  ws.save();
  assert.equal(ws.dirty, false);
  assert.ok(ws.reopenSaved());
  html = all();
  assert.match(html, /Stale · result r/);
  assert.match(R.renderRealDrawer(ws, "program"), /Export disabled/);
  assert.ok(!R.renderRealDrawer(ws, "program").includes("G0 X0"), "stale NC is not offered");
  assert.ok(!R.renderRealDrawer(ws, "program").includes("data-download-run"), "no download while stale");
  assert.match(R.renderRealToolbar(ws), /Rapid \(G0\)/);
  assert.match(R.renderRealToolbar(ws), /data-display="pathRapids"[^>]* disabled/, "path toggles disabled without current paths");
  assert.match(R.renderRealLegend(ws), /No paths drawn: the project changed/);
  assert.equal(ws.doc.operations.find((o) => o.id === facing.id).values.toolId.user, "em6");
  await session.generate();
  assert.equal(session.exportState().programs[0].nc, nc);
  assert.ok(ws.newDemo(), "revert to the detected project");
  assert.equal(P.effectiveValue(facingOf(store), "toolId"), null);
  assert.equal(session.status, "stale");
  session.dispose();
});

test("export captures the exact NC and the shared report as one pair; an edit during capture refuses it", async () => {
  const { createHash } = await import("node:crypto");
  const { session, store } = await open();
  session.setTool(facingOf(store).id, "em6");
  const res = await session.generate();
  assert.equal(res.status, "accepted");
  const nc = res.response.result.programs[0].nc;
  const ex = await session.exportArtifacts();
  assert.equal(ex.ok, true, ex.message);
  assert.equal(ex.programs.length, 1);
  assert.equal(ex.programs[0].nc, nc, "NC is not rewritten");
  assert.equal(ex.report.format, "chipwise-linuxcnc-export-report");
  assert.equal(ex.report.programs[0].ncSha256, createHash("sha256").update(nc, "utf8").digest("hex"));
  assert.equal(ex.report.programs[0].ncUtf8Bytes, Buffer.byteLength(nc));
  assert.deepEqual(ex.report.stamp, store.generated.stamp);
  assert.equal(ex.report.artifactProvenance.status, "unavailable_in_accepted_result", "no binary identity is synthesized");
  assert.equal(ex.report.artifactProvenance.wasmSha256, null);
  assert.equal(ex.report.artifactProvenance.bindingsSha256, null);
  await waitFor(() => session.reportOf(store.generated.stamp), "the display report");
  assert.equal(session.reportOf(store.generated.stamp).artifactProvenance.status, "unavailable_in_accepted_result");

  const racing = session.exportArtifacts();
  session.resetTool(facingOf(store).id);
  const refused = await racing;
  assert.equal(refused.ok, false);
  assert.equal(refused.code, "EXPORT_STALE");
  assert.equal((await session.exportArtifacts()).ok, false, "nothing exports after the edit");
  session.dispose();
  await settle();
});

test("posted paths: decoded once from the accepted result, cleared on edit and while a new run is pending", async () => {
  const R = await load("src/ui/real-panels.js");
  const { session, store } = await open();
  assert.equal(session.currentPaths, null);
  assert.equal((await session.generate()).status, "accepted");
  const paths = session.currentPaths;
  assert.equal(paths.generationId, store.generated.stamp.generationId);
  const g = paths.geometry;
  assert.ok(g, paths.error?.message);
  assert.equal(g.coordinateSpace, "model-mm");
  assert.equal(g.diagnosticOnly, false);
  const setup = store.document.setups[0];
  assert.deepEqual(g.frames, [{ setupId: setup.id, rotation: [setup.frame.xAxis, setup.frame.yAxis, setup.frame.zAxis], originModel: setup.frame.origin }]);
  assert.deepEqual(setup.frame.origin, [-52, -32, 6]);
  // Model mm = setup + origin (identity rotation): the first feed of op 1 ends at setup (0, 0, -1).
  const firstFeed = [...g.moveCodes].indexOf(1);
  assert.deepEqual([...g.positions.subarray(6 * firstFeed + 3, 6 * firstFeed + 6)], [-52, -32, 5]);
  assert.equal(g.omissions.length, 1, "the start pose after M6 is an omission, not a drawn segment");
  const facing = facingOf(store);
  assert.deepEqual(session.pathOf(facing.id), { segments: 1, motions: 2, attributed: true, highlightable: true, attribution: ["explicit-source-ranges-one-block-per-motion"] });
  const ws = { real: session, doc: store.document, revision: store.revision };
  assert.equal(R.pathState(ws).drawn, true);

  session.setTool(facing.id, "em6");
  assert.equal(session.status, "stale");
  assert.equal(session.currentPaths, null, "an edit retires the paths");
  assert.match(R.pathState(ws).text, /project changed/);
  const pending = session.generate();
  assert.equal(session.currentPaths, null, "nothing current while the new run is pending");
  assert.match(R.pathState(ws).text, /generating/);
  await pending;
  assert.notEqual(session.currentPaths.generationId, paths.generationId);
  session.resetTool(facing.id);
  assert.equal(session.currentPaths, null, "undoing the tool is an edit too");
  session.dispose();
  await settle();
});

test("an incomplete result shows its posted prefix as diagnostic only, with no job-wide vise clear", async () => {
  const { Workspace } = await load("src/core/workspace.js");
  const { buildPlatePart } = await load("src/core/sample-part.js");
  const R = await load("src/ui/real-panels.js");
  const { MemoryStorage } = await import("./harness.mjs");
  const { engine, session } = await open();
  const ws = new Workspace({ part: buildPlatePart(sample, detection.analysis, detection.mesh), real: session, storage: new MemoryStorage() });
  engine.next.push({ status: "incomplete" });
  assert.equal((await session.generate()).status, "accepted");
  assert.equal(session.currentPaths.geometry.diagnosticOnly, true);
  assert.equal(session.exportState().ok, false);
  const fx = R.fixtureState(ws);
  assert.equal(fx.short, "prefix only");
  assert.notEqual(fx.tone, "ok");
  assert.match(R.renderRealTree(ws), /engine check: emitted prefix only/);
  assert.match(R.renderRealDrawer(ws, "verify"), /Diagnostic only/);
  assert.ok(!/okbox"><b>Vise/.test(R.renderRealDrawer(ws, "verify")), "no clear box for a prefix");

  engine.next.push({ noPrograms: true });
  session.setTool(facingOf(session.store).id, "em6");
  assert.equal((await session.generate()).status, "accepted");
  assert.equal(R.fixtureState(ws).short, "nothing checked");
  assert.match(R.renderRealTree(ws), /no posted program for this setup: not checked/);
  assert.ok(session.currentPaths.error, "no program: nothing to draw, with the reason");
  assert.match(R.pathState(ws).text, /^No paths drawn: /);
  assert.equal(R.programFixtureState(ws, { setup: "setup-elsewhere", motions: 4, verification: { clearMotions: 4, uncertainMotions: 0, fixtureBodies: 3 } }).checked, false,
    "a program for a setup not in the project is not checked here");
  session.dispose();
  await settle();
});

test("the sample-fixture claim is derived from the current document, not cached", async () => {
  const R = await load("src/ui/real-panels.js");
  const { session, store } = await open();
  assert.equal(session.fixturesMatchSample, true);
  const saved = JSON.parse(store.save());
  saved.setups[0].fixtures[0].shape.size = [120, 12, 18];
  session.reopen(JSON.stringify(saved));
  assert.equal(session.fixturesMatchSample, false);
  const ws = { real: session, doc: store.document, ctx: { setups: new Map(store.document.setups.map((s) => [s.id, s])), operations: new Map(), features: new Map() }, selection: { kind: "setup", id: store.document.setups[0].id }, view: { display: {} } };
  const html = R.renderRealInspector(ws);
  assert.match(html, /edited: not the sample's boxes/);
  assert.ok(!html.includes("exactly samples/vise-plate.json"));
  session.dispose();
});

test("one checked-run ZIP from the shared bundle helper: exact NC and same-stamp report; an edit refuses it", async () => {
  const { createHash } = await import("node:crypto");
  const { session, store } = await open();
  assert.equal((await session.exportBundle()).ok, false, "nothing to download before generating");
  const res = await session.generate();
  const nc = res.response.result.programs[0].nc;
  const ex = await session.exportBundle();
  assert.equal(ex.ok, true, ex.message);
  const b = ex.bundle;
  assert.equal(b.mimeType, "application/zip");
  assert.ok(b.bytes instanceof Uint8Array);
  assert.equal(b.sha256, createHash("sha256").update(b.bytes).digest("hex"));
  assert.deepEqual(b.stamp, store.generated.stamp);
  assert.deepEqual(b.entries.map((e) => e.name), ["setup-1.ngc", "report.json"]);
  assert.equal(b.entries[0].bytes, Buffer.byteLength(nc));
  assert.ok(Buffer.from(b.bytes).includes(Buffer.from(nc, "utf8")), "the stored entry holds the exact NC bytes");
  const racing = session.exportBundle();
  session.setTool(facingOf(store).id, "em6");
  const refused = await racing;
  assert.equal(refused.ok, false);
  assert.equal(refused.code, "EXPORT_STALE");
  session.dispose();
  await settle();
});

test("reopen refuses a project for another source", async () => {
  const { session, store } = await open();
  const other = JSON.parse(store.save());
  other.source.contentHash = "sha256:" + "0".repeat(64);
  assert.throws(() => session.reopen(JSON.stringify(other)), /not the open plate\.step/);
  session.dispose();
});
