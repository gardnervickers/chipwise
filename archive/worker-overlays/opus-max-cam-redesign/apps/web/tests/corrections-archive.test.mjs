// ACTUAL engine: a correction preflight reuses the Session's client, which releases the accepted
// result's retained archive (compute() does so without any onSimulation retirement). Before the
// check: playback, drag and stock stop, native stock is marked unavailable and the drawn stock is
// cleared; the copied events, transform, assemblies and timeline stay with the unchanged result.
// A cancelled check changes nothing else; an applied one retires the result until Generate. Also
// the clarity states of a refused CURRENT result and native T-number / stock-at-playhead labels.
// Run each test in its own process (memory):
//   nix develop -c env CHIPWISE_SITE=.cache/browser-builds/redesign-feature-host-preview node --test --test-concurrency=1 --test-name-pattern="retained frames" apps/web/tests/corrections-archive.test.mjs
//   nix develop -c env CHIPWISE_SITE=.cache/browser-builds/redesign-feature-host-preview node --test --test-concurrency=1 --test-name-pattern="zero-frame" apps/web/tests/corrections-archive.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { installFakeDom } from "./fake-dom.mjs";
import { isSimulationBuild, liveSession, load } from "./live-helpers.mjs";
import { MISSED_HOLE, apply, until } from "./corrections-helpers.mjs";

const dom = installFakeDom();
const { createApp } = await load("src/ui/app.js");
const L = await load("src/model/labels.js");
const { resultSummary } = await load("src/model/checks.js");
assert.ok(isSimulationBuild(), "CHIPWISE_SITE must be a simulation build");

// The live-failed preparation: one narrow holder obstruction beside the 4.2 mm hole; only that
// drilling enabled.
const fixture = { id: "holder-contact-fixture", name: "Controlled narrow holder obstruction", role: "fixture",
  shape: { kind: "box", size: [2, 2, 10] }, frame: { origin: [104, 32, 45], xAxis: [1, 0, 0], yAxis: [0, 1, 0], zAxis: [0, 0, 1] } };
const addFixture = (draft) => {
  draft.setups[0].fixtures = [structuredClone(fixture)];
  for (const op of draft.operations) op.enabled = op.values.kind?.auto === "holes" && op.values.diameter?.auto === 4.2;
};
let t = 1000;
const flush = () => { t += 16; dom.flush(t); };
const html = (id) => document.getElementById(id).innerHTML;
function mountApp(session) {
  const calls = { stock: [], diagnostic: [] };
  const viewport = new Proxy({}, { get: (_, name) => (...args) => {
    if (name === "setRemainingStock") calls.stock.push(args[0]);
    if (name === "setDiagnostic") calls.diagnostic.push(args[0]);
  } });
  const app = createApp({ session, viewport, params: new URLSearchParams() });
  app.scrubber.elements.track.__rect = { left: 292, top: 760, width: 692, height: 48 };
  dom.resize(); flush();
  return { app, calls };
}
const settle = async (done, label) => { for (let i = 0; i < 120 && !done(); i++) { await new Promise((r) => setTimeout(r, 25)); flush(); } assert.ok(done(), label); };

test("retained frames: refused current result reads as refused; a preflight releases the archive but keeps its diagnostics; cancel keeps the result; apply retires it", async () => {
  const s = await liveSession({ edit: addFixture });
  assert.equal((await s.generate()).status, "accepted");
  const { app, calls } = mountApp(s);
  await settle(() => s.outcome.simulation.status === "ready" && app.state.stockView?.status === "ready", "timeline and stock ready");
  flush();

  // Clarity: current revision, but refused, never a green "Up to date".
  const summary = resultSummary(s.result);
  assert.equal(summary.kind, "refused");
  assert.match(html("hdr"), /Current · refused/);
  assert.doesNotMatch(html("hdr"), /Up to date/);
  assert.match(html("status"), new RegExp(`current for revision ${s.store.revision} · ${summary.text}`));
  // Native readout names the captured tool by its T number; ready stock is at the playhead.
  const drill = L.toolShort(L.toolFor(s.document, s.result, "drill4.2"));
  assert.ok(app.scrubber.elements.now.innerHTML.includes(drill), `readout ${drill}`);
  assert.doesNotMatch(app.scrubber.elements.now.innerHTML, /drill4\.2 ⌀/);
  const cursor = app.state.stockView.cursor;
  assert.match(html("view-ui"), /Simulated stock · at the playhead/);
  assert.ok(html("view-ui").includes(`completed ${cursor.completed}, fraction ${cursor.fraction}`), "the exact native cursor in its details");
  app.setWorkspace("program"); flush();
  assert.match(html("side"), /Current · refused/);
  assert.match(html("side"), /data-act="download" disabled/);
  app.setWorkspace("toolpaths"); flush();

  const before = { outcome: s.outcome, generated: s.store.generated, document: s.document, sim: s.outcome.simulation,
    events: JSON.stringify(s.outcome.simulation.metadata.events) };
  assert.ok(calls.stock.at(-1), "native stock is drawn");
  // Playing and holding a drag when the check starts.
  app.play(); flush();
  const band = app.scrubber.elements.layer.children.find((el) => el.classList.contains("band"));
  const x = 292 + parseFloat(band.style.left) + 4;
  app.scrubber.elements.track.dispatchEvent(dom.event("pointerdown", { clientX: x, pointerId: 41, target: band }));
  assert.ok(app.scrubber.dragging);

  const cancelled = apply(s, {}, "add-hole", { ...MISSED_HOLE, exit_clear_mm: 9 });
  await until(() => s.correctionChecking, "the preflight");
  assert.equal(app.state.playing, false, "playback stopped");
  assert.equal(app.scrubber.dragging, false, "drag retired");
  assert.equal(calls.stock.at(-1), null, "drawn stock cleared synchronously");
  assert.equal(app.state.stockView.status, "unavailable");
  const sim = s.outcome.simulation;
  assert.equal(s.outcome, before.outcome, "the same accepted result");
  assert.equal(sim.stock, "unavailable");
  assert.match(sim.stockReason, /released for a correction check/);
  assert.equal(sim.status, "ready", "its timeline stays");
  assert.equal(sim.timeline, before.sim.timeline);
  assert.equal(sim.setupTransform, before.sim.setupTransform);
  assert.equal(sim.toolAssemblies, before.sim.toolAssemblies);
  assert.equal(JSON.stringify(sim.metadata.events), before.events, "copied diagnostics kept");
  assert.equal(await s.seekStock({ completed: 0, fraction: 0 }), null, "old stock no longer seekable");
  assert.equal(app.context().events.length, 1);

  assert.equal(s.cancelCorrection(), true);
  const c = await cancelled;
  assert.equal(c.code, "VALIDATION_CANCELLED");
  assert.equal(s.document, before.document);
  assert.equal(s.store.generated, before.generated);
  assert.equal(s.outcome, before.outcome);
  assert.equal(s.freshness, "current");
  flush();
  assert.equal(calls.stock.at(-1), null, "no stale stock comes back");
  assert.match(html("view-ui"), /Remaining stock unavailable/);
  assert.match(html("hdr"), /Current · refused/);

  // Applied: the prefix's refused predecessor leaves it unresolved; the result retires.
  const applied = await apply(s, {}, "add-hole", { ...MISSED_HOLE, exit_clear_mm: 9 });
  assert.equal(applied.status, "applied", applied.reason);
  assert.equal(applied.validation.status, "unresolved");
  assert.notEqual(applied.validation.outcomes?.[0]?.status, "generated", "not generated after the refused predecessor");
  assert.equal(s.outcome, null);
  assert.equal(s.freshness, "stale");
  await assert.rejects(() => s.exportBundle());
  flush();
  assert.equal(app.state.diagnostic ?? null, null);
  assert.equal(calls.stock.at(-1), null);
  assert.equal((await s.generate()).status, "accepted", "a full Generate makes a new accepted result");
  assert.notEqual(s.store.generated, before.generated);
  app.dispose(); s.dispose();
});

test("zero-frame: a preflight clears the pre-event stock but keeps the open diagnostic and its trial geometry", async () => {
  const s = await liveSession({ library: { tool_change_xy_mm: [97, 32] }, edit: addFixture });
  assert.equal((await s.generate()).status, "accepted");
  assert.equal(s.outcome.simulation.metadata.availableInterval.lastCompleted, 0);
  const { app, calls } = mountApp(s);
  app.act("first-diagnostic");
  await settle(() => app.state.stockView?.status === "ready", "pre-event stock");
  flush();
  assert.ok(calls.stock.at(-1));
  const events = JSON.stringify(s.outcome.simulation.metadata.events);
  const pending = apply(s, {}, "add-hole", { ...MISSED_HOLE, exit_clear_mm: 9 });
  await until(() => s.correctionChecking, "the preflight");
  assert.equal(calls.stock.at(-1), null, "pre-event stock cleared");
  assert.equal(app.state.stockView.status, "unavailable");
  assert.ok(app.state.diagnostic, "the diagnostic stays open");
  flush();
  assert.ok(calls.diagnostic.at(-1)?.curve?.length >= 2, "its trial geometry is still drawn from the copied event");
  assert.match(html("view-ui"), /Rejected trial motion/);
  assert.match(html("view-ui"), /Remaining stock unavailable/);
  assert.equal(JSON.stringify(s.outcome.simulation.metadata.events), events);
  const applied = await pending;
  assert.equal(applied.status, "applied", applied.reason);
  assert.equal(applied.validation.status, "unresolved");
  flush();
  assert.equal(s.outcome, null);
  assert.equal(app.state.diagnostic, null, "the applied edit retires the result and its diagnostic");
  app.dispose(); s.dispose();
});
