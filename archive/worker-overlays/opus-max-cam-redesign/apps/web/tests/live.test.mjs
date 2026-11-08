// The live 267 slice with the REAL engine (WASM in-process, no browser), through public APIs only.
//   nix develop -c env CHIPWISE_SITE=.cache/browser-builds/redesign-live-preview node --test --test-concurrency=1 apps/web/tests/live.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { installFakeDom } from "./fake-dom.mjs";
import { isSimulationBuild, liveSession, load } from "./live-helpers.mjs";

const dom = installFakeDom();
const { nativeSource } = await load("src/model/sources.js");
const { stockMesh } = await load("src/model/stock.js");
const { simulationEvents } = await load("src/model/checks.js");
const L = await load("src/model/labels.js");
assert.ok(isSimulationBuild(), "CHIPWISE_SITE must be the 267 simulation build");

let shared = null;
async function generated() {
  if (shared) return shared;
  shared = await liveSession();
  const run = await shared.generate();
  assert.equal(run.status, "accepted", run.error?.message);
  return shared;
}
const opIds = (s) => s.document.operations.map((op) => op.id);

test("Generate retains a real archive; the native timeline comes from that archive's own metadata", async () => {
  const s = await generated();
  assert.equal(s.freshness, "current");
  const sim = s.outcome.simulation;
  assert.equal(sim.status, "ready", sim.reason);
  assert.equal(sim.stock, "available");
  const nt = sim.timeline;
  const program = s.result.programs[0];
  assert.equal(nt.frames.length, nt.availableInterval.lastCompleted - nt.availableInterval.firstCompleted);
  assert.equal(nt.metadata.truncated, false);
  assert.equal(nt.frames.length, program.motions, "this complete archive covers every posted motion");
  let at = nt.availableInterval.firstCompleted;
  for (const r of nt.operationRanges) { assert.equal(r.firstCompleted, at); at = r.lastCompleted; assert.ok(opIds(s).includes(r.operationId)); }
  assert.equal(at, nt.availableInterval.lastCompleted);
  const src = nativeSource({ timeline: nt, result: s.result, geometry: s.outcome.geometry });
  assert.equal(src.linked, true, "posted motion attribution proven one-to-one");
  assert.ok(src.timeline.timeKnown && Math.abs(src.timeline.total.time - nt.nominalDurationSeconds) < 1e-9);
  assert.deepEqual(simulationEvents(sim.metadata.events), [], "the clear archive records no diagnostics");
  assert.equal(sim.metadata.eventsTruncated, false);
});

test("boundary and incoming-operation semantics come from the native sample; assemblies are the captured ones", async () => {
  const s = await generated();
  const nt = s.outcome.simulation.timeline;
  const src = nativeSource({ timeline: nt, result: s.result, geometry: s.outcome.geometry });
  for (let i = 1; i < nt.operationRanges.length; i++) {
    const prev = nt.operationRanges[i - 1], next = nt.operationRanges[i];
    const boundary = src.pose({ completed: next.firstCompleted, fraction: 0 });
    assert.equal(boundary.poseOperationId, prev.operationId, "exact boundary keeps the previous committed pose");
    assert.equal(boundary.incomingOperationId, next.operationId);
    assert.equal(boundary.operationId, next.operationId, "the UI's current operation is the incoming one");
    assert.equal(boundary.toolId, prev.toolIds.at(-1), "and the previous tool stays in the spindle");
    const inside = src.pose({ completed: next.firstCompleted, fraction: 0.5 });
    assert.equal(inside.toolId, next.toolIds[0]);
    assert.deepEqual(inside.assembly, nt.toolAssemblies.find((a) => a.id === next.toolIds[0]), "exact captured assembly");
    assert.deepEqual(src.opStart(next.operationId), { completed: next.firstCompleted, fraction: 0 });
  }
  const t = nt.setupTransform;
  const pose = src.pose({ completed: 10, fraction: 0.25 });
  assert.deepEqual(pose.point, [0, 1, 2].map((k) => t.originModel[k] + t.rotation[0][k] * pose.tipSetup[0] + t.rotation[1][k] * pose.tipSetup[1] + t.rotation[2][k] * pose.tipSetup[2]), "captured transform applied once");
  for (const basis of ["time", "motion"]) for (const f of [0, 0.2, 0.5, 0.97, 1]) {
    const v = f * src.timeline.total[basis];
    assert.ok(Math.abs(src.valueAt(basis, src.cursorAt(basis, v)) - v) < 1e-6 * Math.max(1, v), `${basis} ${f}`);
  }
});

test("native remaining stock: forward, reverse and repeated seeks agree; empty columns stay empty; seeks coalesce", async () => {
  const s = await generated();
  const nt = s.outcome.simulation.timeline;
  const last = nt.availableInterval.lastCompleted;
  // Mid-roughing from THIS archive's own range (counts differ between engine identities).
  const rough = nt.operationRanges[1];
  const mid = { completed: Math.floor((rough.firstCompleted + rough.lastCompleted) / 2), fraction: 0.5 };
  const start = await s.seekStock({ completed: 0, fraction: 0 });
  const middle = await s.seekStock(mid);
  const end = await s.seekStock({ completed: last, fraction: 0 });
  const again = await s.seekStock(mid);
  assert.deepEqual(again.nativeCursor, mid);
  assert.deepEqual([...again.stock.heights], [...middle.stock.heights], "reverse seek returns the same native stock");
  assert.deepEqual([...again.stock.lowerHeights], [...middle.stock.lowerHeights]);
  const top = start.stock.max[2], floor = start.stock.min[2];
  assert.ok(start.stock.heights.every((h) => h === top), "at the start every column is the original stock top");
  // Native upper bounds never rise as the program advances, and the end differs from the start.
  for (const [a, b] of [[start, middle], [middle, end]]) assert.ok([...b.stock.heights].every((h, i) => h <= a.stock.heights[i] + 1e-9), "upper heights only fall");
  assert.ok([...end.stock.heights].some((h, i) => h < start.stock.heights[i]), "material was removed");
  const endMesh = stockMesh(end.stock);
  const emptyColumns = [...end.stock.heights].filter((h) => !(h > floor + 1e-6)).length;
  assert.ok(emptyColumns > 0, "roughing cleared columns to the stock floor");
  assert.equal(endMesh.emptyColumns, emptyColumns, "every floor column renders empty");
  const src = nativeSource({ timeline: nt, result: s.result, geometry: s.outcome.geometry });
  assert.deepEqual(src.pose(mid).tipSetup, middle.pose.tipMm, "playhead pose = stock snapshot pose");
  const cursors = [1, 2, 3, 4, 5].map((k) => ({ completed: Math.floor((k * last) / 6), fraction: 0 }));
  const settled = await Promise.allSettled(cursors.map((c) => s.seekStock(c)));
  assert.equal(settled.at(-1).status, "fulfilled");
  assert.deepEqual(settled.at(-1).value.nativeCursor, cursors.at(-1));
  assert.ok(settled.slice(0, -1).some((r) => r.status === "rejected" && r.reason.name === "AbortError"), "earlier seeks were superseded");
});

test("the app scrubs the native archive: drags drive pose and coalesced stock; Program shows the exact NC", async () => {
  const s = await generated();
  let lastStock;
  const viewport = new Proxy({}, { get: (_, name) => (...args) => { if (name === "setRemainingStock") lastStock = args[0]; } });
  const { createApp } = await load("src/ui/app.js");
  const app = createApp({ session: s, viewport, params: new URLSearchParams() });
  const { track } = app.scrubber.elements;
  track.__rect = { left: 292, top: 760, width: 692, height: 48 };
  dom.resize();
  dom.flush(1000);
  assert.equal(app.context().source.kind, "native");
  const bands = app.scrubber.elements.layer.children.filter((el) => el.classList.contains("band"));
  assert.equal(bands.length, s.outcome.simulation.timeline.operationRanges.length);
  const x = (i, f) => track.__rect.left + parseFloat(bands[i].style.left) + f * parseFloat(bands[i].style.width);
  track.dispatchEvent(dom.event("pointerdown", { clientX: x(1, 0.2), pointerId: 41, target: bands[1] }));
  for (let k = 1; k <= 12; k++) track.dispatchEvent(dom.event("pointermove", { clientX: x(1, 0.2 + k * 0.05), pointerId: 41 }));
  track.dispatchEvent(dom.event("pointerup", { clientX: x(1, 0.8), pointerId: 41 }));
  for (let i = 0; i < 40 && app.state.stockView?.status !== "ready"; i++) { await new Promise((r) => setTimeout(r, 25)); dom.flush(1000 + i); }
  const ctx = app.context();
  assert.equal(app.state.stockView.status, "ready", JSON.stringify(app.state.stockView));
  assert.deepEqual(app.state.stockView.cursor, ctx.cursor, "the stock shown is for the playhead");
  assert.ok(lastStock?.heights?.length > 0, "the viewport received native stock");
  assert.equal(ctx.pose.native, true);
  assert.equal(ctx.curOpId, s.outcome.simulation.timeline.operationRanges[1].operationId);
  app.setWorkspace("program");
  dom.flush(3000);
  assert.match(document.getElementById("insp").innerHTML, /data-nc/, "the posted NC listing opens");
});

test("the checked ZIP is the exact accepted NC with its report", async () => {
  const s = await generated();
  const bundle = await s.exportBundle();
  assert.deepEqual(bundle.entries.map((e) => e.name), ["setup-1.ngc", "report.json"]);
  assert.ok(Buffer.from(bundle.bytes).includes(Buffer.from(s.result.programs[0].nc, "utf8")));
});

test("an edit retires the result and releases its archive; a pending stock seek can't land; regenerate", async () => {
  const s = await generated();
  const live = s.outcome;
  const pending = s.seekStock({ completed: Math.floor(s.outcome.simulation.timeline.availableInterval.lastCompleted / 3), fraction: 0.25 });
  const facing = s.document.operations.find((op) => L.opKind(op) === "facing");
  s.setTool(facing.id, "em6");
  const settled = await Promise.allSettled([pending]);
  assert.ok(settled[0].status === "rejected" ? settled[0].reason.name === "AbortError" : settled[0].value === null, "stale stock never applies");
  assert.equal(s.outcome, null);
  assert.equal(s.freshness, "stale");
  assert.equal(s.client.simulation, null, "the client released the retained archive");
  assert.equal(await s.seekStock({ completed: 0, fraction: 0 }), null);
  assert.ok(live.simulation.metadata, "the old capture keeps its own data but is no longer displayed");
  await assert.rejects(() => s.exportBundle(), undefined, "no export after the edit");
  assert.equal((await s.generate()).status, "accepted");
  const nt = s.outcome.simulation.timeline;
  assert.ok(nt.operationRanges.find((r) => r.operationId === facing.id).toolIds.includes("em6"), "the new archive uses the user's tool");
  s.dispose();
});
