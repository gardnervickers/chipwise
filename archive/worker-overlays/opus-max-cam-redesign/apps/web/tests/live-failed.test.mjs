// Real 267 failed generations (supported inputs only) and how the UI keeps their diagnostics.
//   nix develop -c env CHIPWISE_SITE=.cache/browser-builds/redesign-live-preview node --test --test-concurrency=1 apps/web/tests/live-failed.test.mjs
//
// Preparation follows the native failed-generation proofs: a narrow 2x2x10 fixture box at
// [104,32,45] (setup mm) beside the 4.2 mm hole at [97,32]; the zero-frame case also declares the
// library's tool_change_xy_mm [97,32], so the very first plunge is the rejected trial.
import assert from "node:assert/strict";
import test from "node:test";
import { installFakeDom } from "./fake-dom.mjs";
import { isSimulationBuild, liveSession, load } from "./live-helpers.mjs";

const dom = installFakeDom();
const { simulationEvents } = await load("src/model/checks.js");
const { setupToModel } = await load("src/model/sources.js");
const { createContextBuilder } = await load("src/ui/context.js");
const { createApp } = await load("src/ui/app.js");
assert.ok(isSimulationBuild(), "CHIPWISE_SITE must be the 267 simulation build");

const fixture = { id: "holder-contact-fixture", name: "Controlled narrow holder obstruction", role: "fixture",
  shape: { kind: "box", size: [2, 2, 10] }, frame: { origin: [104, 32, 45], xAxis: [1, 0, 0], yAxis: [0, 1, 0], zAxis: [0, 0, 1] } };
// As in the proofs: the setup holds only that fixture, and only the 4.2 mm drilling stays enabled.
const addFixture = (draft) => {
  draft.setups[0].fixtures = [structuredClone(fixture)];
  for (const op of draft.operations) op.enabled = op.values.kind?.auto === "holes" && op.values.diameter?.auto === 4.2;
};
const uiState = { workspace: "toolpaths", selection: null, basis: "time", cursor: { completed: 0, fraction: 0 }, layers: { remaining: true }, st: {} };

function mountApp(session) {
  const calls = { stock: [], diagnostic: [], emphasis: [] };
  const viewport = new Proxy({}, { get: (_, name) => (...args) => {
    if (name === "setRemainingStock") calls.stock.push(args[0]);
    if (name === "setDiagnostic") calls.diagnostic.push(args[0]);
    if (name === "setEmphasis") calls.emphasis.push(args[0]);
  } });
  const app = createApp({ session, viewport, params: new URLSearchParams() });
  app.scrubber.elements.track.__rect = { left: 292, top: 760, width: 692, height: 48 };
  dom.resize();
  dom.flush(1000);
  return { app, calls };
}
const settle = async (app, done) => { for (let i = 0; i < 60 && !done(); i++) { await new Promise((r) => setTimeout(r, 25)); dom.flush(2000 + i); } };

test("holder contact: the accepted refusal keeps its native event; Program is safe with no NC; the witness opens on pre-event stock", async () => {
  const s = await liveSession({ edit: addFixture });
  const run = await s.generate();
  assert.equal(run.status, "accepted", run.error?.message);
  assert.equal(s.freshness, "current", "a refused result is still the current accepted outcome");
  assert.deepEqual(s.result.programs, [], "nothing was posted");
  assert.equal(s.result.export.eligible, false);
  const sim = s.outcome.simulation;
  const m = sim.metadata;
  assert.equal(m.events.length, 1);
  assert.equal(m.eventsTruncated, false);
  const [event] = simulationEvents(m.events);
  assert.equal(event.status, "violation");
  assert.equal(event.reconstructible, true);
  assert.equal(event.beforeCompleted, m.availableInterval.lastCompleted, "the trial follows the last retained motion");
  assert.deepEqual(event.objects, ["holder-contact-fixture"]);
  assert.deepEqual(event.parts, ["holder"]);
  assert.equal(event.toolId, "drill4.2");
  assert.ok(event.witnesses.length >= 1);
  const ctx = createContextBuilder(s)(uiState);
  assert.equal(ctx.showingResult, true);
  assert.ok(ctx.result.operationOutcomes.some((o) => o.status === "refused"), "the refusal is visible");
  assert.equal(ctx.events.length, 1, "the captured event is visible");

  const { app, calls } = mountApp(s);
  app.setWorkspace("program");
  dom.flush(3000);
  assert.match(document.getElementById("insp").innerHTML, /No posted program/);
  assert.match(document.getElementById("side").innerHTML, /data-act="download" disabled/);
  app.setWorkspace("toolpaths");
  dom.flush(3100);
  // Open the diagnostic the way Issues does.
  for (const fn of document.listeners.click ?? []) fn({ target: { closest: (sel) => (sel === "[data-event]" ? { dataset: { event: event.id, completed: String(event.beforeCompleted) } } : null) }, preventDefault() {} });
  assert.deepEqual(app.state.diagnostic.cursor, { completed: event.beforeCompleted, fraction: 0 }, "pre-event cursor, never the witness fraction");
  await settle(app, () => app.state.stockView?.status === "ready");
  assert.deepEqual(app.state.stockView.cursor, { completed: event.beforeCompleted, fraction: 0 }, "stock shown is the pre-event native stock");
  dom.flush(4000);
  const overlay = calls.diagnostic.filter(Boolean).at(-1);
  assert.ok(overlay, "a separate diagnostic overlay was drawn");
  assert.ok(overlay.curve.length >= 2, "the trial curve");
  assert.deepEqual(overlay.witnesses[0], setupToModel(sim.setupTransform, event.witnesses[0]), "witness transformed once");
  assert.equal(overlay.pose.assembly.id, "drill4.2", "trial tool from the captured assembly");

  // A scrub within the SAME operation retires the diagnostic: its trial geometry and label go at once.
  const ctxBefore = app.context();
  assert.equal(ctxBefore.curOpId, event.opId);
  const drawnBefore = calls.diagnostic.length;
  app.setCursor({ completed: 0, fraction: 0.5 });
  assert.equal(app.context().curOpId, event.opId, "still the same operation");
  assert.equal(app.state.diagnostic, null);
  assert.equal(calls.diagnostic.length, drawnBefore + 1, "the overlay was cleared synchronously, without a full render");
  assert.equal(calls.diagnostic.at(-1), null);
  assert.doesNotMatch(document.getElementById("view-ui").innerHTML, /Rejected trial motion/, "and its label");
  dom.flush(4500);
  assert.equal(calls.diagnostic.at(-1), null, "a later render doesn't bring it back");

  // Playback/stock retirement keeps the captured diagnostics for the same accepted result.
  s._onSimulation({ type: "retire", requestId: s.outcome.stamp.requestId, reason: "Retained simulation worker stopped" });
  assert.equal(s.outcome.simulation.stock, "unavailable");
  assert.equal(s.outcome.simulation.metadata.events.length, 1);
  assert.equal(createContextBuilder(s)(uiState).events.length, 1);
  // An actual edit still retires the result and its diagnostics.
  assert.ok(s.setEnabled(s.document.operations[0].id, true), "a real edit (re-enable facing)");
  assert.equal(s.outcome, null);
  assert.equal(createContextBuilder(s)(uiState).events.length, 0);
  dom.flush(5000);
  assert.equal(app.state.diagnostic, null);
  s.dispose();
});

test("zero-frame failure: no timeline, yet the result, its event and pre-event stock stay available", async () => {
  const s = await liveSession({ library: { tool_change_xy_mm: [97, 32] }, edit: addFixture });
  const run = await s.generate();
  assert.equal(run.status, "accepted", run.error?.message);
  const sim = s.outcome.simulation;
  assert.equal(sim.metadata.availableInterval.lastCompleted, 0);
  assert.equal(sim.status, "unavailable", "no committed motion to scrub");
  assert.equal(sim.metadata.events.length, 1, "captured diagnostics survive the timeline failure");
  const [event] = simulationEvents(sim.metadata.events);
  assert.equal(event.beforeCompleted, 0);
  assert.equal(event.reconstructible, true);
  const ctx = createContextBuilder(s)(uiState);
  assert.equal(ctx.showingResult, true);
  assert.equal(ctx.tl, null);
  assert.equal(ctx.events.length, 1);
  const { app, calls } = mountApp(s);
  const remainingShown = () => calls.emphasis.at(-1)?.layers?.remaining;
  const overlayHtml = () => document.getElementById("view-ui").innerHTML;
  assert.match(app.scrubber.elements.root.textContent, /refused this result before any posted motion/);
  assert.equal(remainingShown(), false, "nothing to show before a diagnostic is opened");
  app.act("first-diagnostic");
  dom.flush(5500);
  assert.match(overlayHtml(), /Remaining stock: loading/, "pending is stated while the seek runs");
  await settle(app, () => app.state.stockView?.status === "ready");
  dom.flush(5600);
  assert.deepEqual(app.state.stockView.cursor, { completed: 0, fraction: 0 });
  const stock = calls.stock.filter(Boolean).at(-1);
  assert.ok(stock.heights.every((h) => h === stock.max[2]), "pre-event stock is the untouched original stock");
  assert.equal(app.context().tl, null, "still no playable timeline");
  assert.equal(remainingShown(), true, "the pre-event native stock is visible without a timeline");
  assert.match(overlayHtml(), /Stock before the trial · after motion 0/, "its status is shown");
  // Hiding is display-only: the result's checks and export authority don't change.
  const before = JSON.stringify({ status: s.result.status, export: s.result.export, outcomes: s.result.operationOutcomes, events: s.outcome.simulation.metadata.events });
  for (const fn of document.listeners.click ?? []) fn({ target: { closest: (sel) => (sel === "[data-layer]" ? { dataset: { layer: "remaining" }, disabled: false } : null) }, preventDefault() {} });
  dom.flush(5700);
  assert.equal(remainingShown(), false);
  assert.match(overlayHtml(), /Remaining stock hidden/);
  assert.equal(JSON.stringify({ status: s.result.status, export: s.result.export, outcomes: s.result.operationOutcomes, events: s.outcome.simulation.metadata.events }), before);
  for (const fn of document.listeners.click ?? []) fn({ target: { closest: (sel) => (sel === "[data-layer]" ? { dataset: { layer: "remaining" }, disabled: false } : null) }, preventDefault() {} });
  dom.flush(5800);
  assert.equal(remainingShown(), true);
  app.setWorkspace("program");
  dom.flush(6000);
  assert.match(document.getElementById("insp").innerHTML, /No posted program/);
  app.setWorkspace("toolpaths");
  dom.flush(6100);
  // An edit retires the result: the old stock is cleared and hidden, and its status disappears.
  assert.ok(s.setEnabled(s.document.operations[0].id, true));
  dom.flush(6200);
  assert.equal(s.outcome, null);
  assert.equal(calls.stock.at(-1), null, "stale stock cleared");
  assert.equal(remainingShown(), false, "and hidden");
  assert.doesNotMatch(overlayHtml(), /Stock before the trial/);
  s.dispose();
});
