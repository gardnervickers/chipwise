// The R3 corrections component inside the real createApp (fake DOM, fake viewport): the
// missed-feature entry and Corrections slots, one persistent slot through host redraws and selection
// round trips, drafts, focus and caret, Escape, no focus stealing, the raw-pick guard, suppression
// with the excluded row and Undo, and the clarity fixes that need no engine (T-number labels;
// refused results never read as success). The component is driven ONLY through its delegated DOM
// events on the slot (the host API is show/mount/unmount/dispose); assertions read its state through
// the component's test-only __testing.internals().inspect(), never to drive it. The compute client
// is the lifecycle fake (corrections-helpers.mjs); no engine evidence is claimed here, and the fake
// DOM establishes no trusted browser behaviour.
//   nix develop -c env CHIPWISE_SITE=.cache/browser-builds/redesign-feature-host-preview node --test --test-concurrency=1 apps/web/tests/corrections-dom.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { installFakeDom } from "./fake-dom.mjs";
import { BAD_TEXT, load } from "./site.mjs";
import { deferredClients, hostSession, protocolResult, tick, until } from "./corrections-helpers.mjs";

const dom = installFakeDom();
const { createApp } = await load("src/ui/app.js");
const { __testing } = await load("src/ui/feature-corrections.js");
const L = await load("src/model/labels.js");
const C = await load("src/model/checks.js");

let t = 1000;
const flush = () => { t += 16; dom.flush(t); };
const viewport = new Proxy({}, { get: () => () => {} });
const clickSelect = (kind, id) => { for (const fn of document.listeners.click ?? []) fn({ target: { closest: (sel) => (sel === "[data-select]" ? { dataset: { select: kind, id } } : null) }, preventDefault() {} }); };
const clickAct = (act) => { for (const fn of document.listeners.click ?? []) fn({ target: { closest: (sel) => (sel === "[data-act]" ? { dataset: { act }, tagName: "BUTTON" } : null) }, preventDefault() {} }); };
const insp = () => document.getElementById("insp");
const peek = (app) => __testing.internals(app.corrections).inspect();

// A control the component rendered, as its delegated listeners see it. closest() answers only what
// the component and the host ask about it; the event bubbles from the slot to the document.
function control(app, dataset, { field = false, focus = null, value = "" } = {}) {
  const el = { dataset, disabled: false, value, isConnected: true, selectionStart: null, selectionEnd: null,
    getAttribute: (k) => (k === "data-fc-focus" ? focus : null), matches: () => false,
    closest: (sel) => (sel === "[data-fc-act]" ? (dataset.fcAct ? el : null) : sel === "input, select, textarea" ? (field ? el : null) : sel === "[data-fc-slot]" ? app.slot : null) };
  return el;
}
const fire = (app, type, target, extra = {}) => { const event = dom.event(type, { target, ...extra }); app.slot.dispatchEvent(event); return event; };
const press = (app, dataset) => fire(app, "click", control(app, dataset));
const typeInto = (app, key, value, index = null) => fire(app, "input", control(app, { fcInput: index == null ? "value" : "point", key, ...(index == null ? {} : { index: String(index) }) },
  { field: true, value, focus: index == null ? `v:${key}` : `p:${key}:${index}` }));
const submit = (app) => fire(app, "submit", control(app, {}));

function mount(session, workspace = "features") {
  const app = createApp({ session, viewport, params: new URLSearchParams(`workspace=${workspace}`) });
  app.scrubber.elements.track.__rect = { left: 292, top: 760, width: 692, height: 48 };
  dom.resize(); flush();
  // Count component repaints of the persistent slot.
  let writes = 0, markup = "";
  Object.defineProperty(app.slot, "innerHTML", { configurable: true, get: () => markup, set: (v) => { writes++; markup = String(v); } });
  return { app, writes: () => writes };
}
const fillHole = (app) => {
  for (const [k, v] of [["diameter", "4.2"], ["top_z", "-1"], ["bottom_z", "-11"], ["exit_clear_mm", "9"]]) typeInto(app, k, v);
  typeInto(app, "center", "92", 0); typeInto(app, "center", "32", 1);
};

test("the missed-feature entry and Corrections for feature, region and operation share one persistent slot; drafts survive redraws and round trips", async () => {
  const clients = deferredClients({ auto: (input) => protocolResult(input) });
  const s = hostSession({ createClient: clients.factory });
  const { app, writes } = mount(s);
  assert.match(document.getElementById("side").innerHTML, /Missed something\?/, "the entry point is in the Features list");
  clickSelect("add", "missed");
  flush();
  assert.ok(app.slot.isConnected && insp().contains(app.slot), "the slot sits in the inspector");
  assert.match(app.slot.innerHTML, /data-fc-root/);
  assert.match(insp().innerHTML, /setup \(work\) millimetres\. Recognition records positions in model millimetres, so its summary here shows sizes only/);
  assert.deepEqual(peek(app).target, {});

  // Open "add a hole" and type, through the component's own delegated events.
  press(app, { fcAct: "open", action: "add-hole" });
  assert.equal(peek(app).draft?.action, "add-hole");
  typeInto(app, "diameter", "5.5");
  const painted = writes();
  for (let i = 0; i < 5; i++) { app.invalidate(); flush(); }
  app.setCursor({ completed: 40, fraction: 0.5 }); flush();
  assert.equal(writes(), painted, "ordinary host redraws never repaint the slot");
  assert.equal(peek(app).draft.raw.diameter, "5.5");

  // Selection round trip (another feature, then back) and a workspace round trip.
  const feature = s.document.features.find((f) => !L.isRelationFeature(f));
  clickSelect("feature", feature.id); flush();
  assert.deepEqual(peek(app).target, { featureId: feature.id });
  assert.equal(peek(app).draft, null, "the other target has no draft");
  app.setWorkspace("program"); flush();
  assert.equal(app.slot.isConnected, false, "no Corrections slot beside the NC listing");
  app.setWorkspace("features"); flush();
  // R3 names the item with an unfinished draft; its link selects that durable target ({} here).
  press(app, { fcAct: "goto-draft", index: "0" });
  flush();
  assert.deepEqual(app.state.selection, { kind: "add", id: "missed" }, "the draft link selects the missed-feature entry");
  assert.equal(peek(app).draft.raw.diameter, "5.5", "the draft came back with its target");
  assert.match(app.slot.innerHTML, /5\.5/);

  // Operation and region slots (a region exists once one is added).
  const op = s.document.operations[1];
  clickSelect("operation", op.id); flush();
  assert.deepEqual(peek(app).target, { operationId: op.id });
  assert.ok(insp().contains(app.slot));
  const added = await s.applyCorrection({ token: s.describeCorrection({}).token, action: "add-pocket-region",
    values: { outer: [[40, 20], [64, 20], [64, 44], [40, 44]], holes: [], top_z: 0, floor_z: -3, toolId: "em6" } });
  assert.equal(added.status, "applied", added.reason);
  flush();
  assert.match(document.getElementById("side").innerHTML, /Manual regions[\s\S]*Manual pocket region/);
  clickSelect("region", added.regionId); flush();
  assert.deepEqual(peek(app).target, { regionId: added.regionId });
  assert.match(insp().innerHTML, /Manual region/);
  assert.ok(!BAD_TEXT.test(insp().innerHTML + app.slot.innerHTML + document.getElementById("side").innerHTML));
  app.dispose(); s.dispose();
});

test("focus and caret inside the slot survive a host re-render; Escape keeps a draft without deselecting; focus outside is never taken, even after an apply", async () => {
  const clients = deferredClients({ auto: (input) => protocolResult(input) });
  const s = hostSession({ createClient: clients.factory });
  const { app, writes } = mount(s);
  clickSelect("add", "missed"); flush();
  press(app, { fcAct: "open", action: "add-hole" });
  // A text field the component rendered (the fake DOM keeps markup as text, so place one node).
  const field = new dom.Element("input");
  for (const [k, v] of [["data-fc-input", "value"], ["data-key", "diameter"], ["data-fc-focus", "v:diameter"]]) field.setAttribute(k, v);
  const ranges = [];
  Object.assign(field, { selectionStart: 2, selectionEnd: 4, setSelectionRange: (a, b) => ranges.push([a, b]) });
  app.slot.appendChild(field);
  field.focus();
  fire(app, "focusin", field);
  field.value = "5.25";
  fire(app, "input", field);
  const painted = writes();
  insp().__html = null; // force the inspector markup to be replaced
  app.renderAll();
  assert.equal(document.activeElement, field, "focus restored to the same field");
  assert.deepEqual(ranges.at(-1), [2, 4], "caret restored");
  assert.equal(writes(), painted, "the slot's own content was not repainted");

  // Escape with an entry: R3 keeps the draft and stops the event, so the host doesn't deselect.
  const escape = fire(app, "keydown", field, { key: "Escape" });
  assert.equal(escape._stopped, true, "the component handled Escape");
  assert.deepEqual(app.state.selection, { kind: "add", id: "missed" }, "still selected");
  assert.equal(peek(app).draft?.raw.diameter, "5.25", "the draft is kept");

  // Focus elsewhere: host redraws never move it.
  const outside = document.getElementById("side");
  outside.focus();
  insp().__html = null; app.renderAll(); flush();
  assert.equal(document.activeElement, outside);

  // Apply while focus is outside: the component focuses its receipt after the apply settles (its
  // own paint finds this node); the host hands focus back to where the user put it.
  const receipt = new dom.Element("div");
  receipt.setAttribute("data-fc-focus", "receipt");
  app.slot.appendChild(receipt);
  const query = app.slot.querySelector.bind(app.slot);
  app.slot.querySelector = (sel) => (sel === '[data-fc-focus="receipt"]' ? receipt : query(sel));
  let stolen = 0;
  const focusReceipt = receipt.focus.bind(receipt);
  receipt.focus = () => { stolen++; focusReceipt(); };
  fillHole(app);
  outside.focus();
  submit(app);
  await until(() => stolen > 0, "the component's receipt focus");
  assert.equal(peek(app).receipt.result.status, "applied");
  await new Promise((r) => setTimeout(r, 5));
  assert.equal(document.activeElement, outside, "outside focus was not stolen");
  app.dispose(); s.dispose();
});

test("suppression: the excluded row shows it, and Undo restores the operation while the receipt turns historical", async () => {
  const clients = deferredClients();
  const s = hostSession({ createClient: clients.factory });
  const { app } = mount(s, "toolpaths");
  const op = s.document.operations[4];
  clickSelect("operation", op.id); flush();
  press(app, { fcAct: "open", action: "suppress-operation" });
  assert.equal(peek(app).draft?.action, "suppress-operation");
  submit(app);
  await until(() => peek(app).receipt, "the receipt");
  flush();
  const result = peek(app).receipt.result;
  assert.equal(result.validation.status, "intent_only", "suppression asks no native evidence");
  assert.equal(clients.calls.length, 0);
  assert.equal(s.document.operations.find((o) => o.id === op.id).enabled, false);
  const row = document.getElementById("side").innerHTML.match(new RegExp(`<div class="row op-row off[^"]*"[^>]*data-id="${op.id}"[\\s\\S]*?</div>\\s*</div>`))?.[0] ?? "";
  assert.match(row, /Excluded from the program/, "the host's operation list shows the excluded operation");
  assert.match(app.slot.innerHTML, /Operation suppressed/);
  assert.doesNotMatch(app.slot.innerHTML, /Earlier:/);
  assert.equal(s.freshness, "stale", "an applied correction retires the displayed result");

  clickAct("undo"); flush();
  assert.equal(s.document.operations.find((o) => o.id === op.id).enabled, true, "Undo is the way back");
  assert.match(app.slot.innerHTML, /Earlier: operation suppressed/, "the receipt is historical after Undo");
  assert.doesNotMatch(app.slot.innerHTML, /Undo reverts the latest project change/);
  assert.doesNotMatch(document.getElementById("side").innerHTML, new RegExp(`op-row off[^"]*"[^>]*data-id="${op.id}"`));
  app.dispose(); s.dispose();
});

test("a raw mesh pick never authorizes a correction target; the Features list does", () => {
  const s = hostSession({ createClient: deferredClients().factory });
  const { app } = mount(s);
  const feature = s.document.features.find((f) => !L.isRelationFeature(f));
  app.onPick({ kind: "feature", id: feature.id, face: 3 });
  flush();
  assert.equal(app.state.selection.picked, true);
  assert.match(insp().innerHTML, /Picked in the view/);
  assert.equal(app.slot.isConnected, false, "no Corrections slot for a pick");
  assert.match(document.getElementById("side").innerHTML, new RegExp(`data-id="${feature.id}" aria-selected="true"`), "the list shows what was picked");
  clickSelect("feature", feature.id);
  flush();
  assert.equal(app.state.selection.picked, undefined);
  assert.ok(app.slot.isConnected);
  assert.deepEqual(peek(app).target, { featureId: feature.id });
  assert.doesNotMatch(app.slot.innerHTML, /location|axis/i, "no model-frame position next to setup inputs");
  app.dispose(); s.dispose();
});

test("tool labels: one T number per captured tool across timeline, readout, list and inspector", () => {
  const s = hostSession({ createClient: deferredClients().factory });
  const { app } = mount(s, "toolpaths");
  const result = s.result;
  const dock = document.getElementById("dock");
  for (const entry of result.cuttingData) {
    const tool = L.toolFor(s.document, result, entry.toolId);
    const short = L.toolShort(tool);
    assert.match(short, /^T\d+ ⌀/);
    clickSelect("operation", entry.operationId);
    flush();
    assert.ok(app.scrubber.elements.now.innerHTML.includes(short), `readout ${short}`);
    assert.ok(document.getElementById("side").innerHTML.includes(`>${short}<`), `list ${short}`);
    assert.ok(insp().innerHTML.includes(L.toolLabel(tool)), `inspector ${L.toolLabel(tool)}`);
    assert.ok(dock.textContent.includes(`${short} ·`), `timeline ${short}`);
  }
  assert.doesNotMatch(app.scrubber.elements.now.innerHTML + dock.textContent, /\b(em|drill)\d[\d.]* ⌀/, "no raw tool IDs as labels");
  app.dispose(); s.dispose();
});

test("a refused or partial current result never reads as success; revision freshness stays truthful", () => {
  const s = hostSession({ scenarioId: "no-parallels", createClient: deferredClients().factory });
  const result = s.scenario.result;
  const summary = C.resultSummary(result);
  assert.equal(summary.kind, "refused");
  assert.match(summary.text, /1 refused, 2 not generated/);
  const current = C.readiness({ document: s.document, result, freshness: "current" });
  const fresh = current.find((r) => r.id === "fresh");
  assert.equal(fresh.tone, "bad");
  assert.equal(fresh.value, "Current · refused");
  assert.match(fresh.text, /current project revision, but not complete/);
  assert.equal(current.find((r) => r.id === "export").value, "Blocked", "export stays blocked");
  const complete = C.readiness({ document: s.document, result: hostSession().scenario.result, freshness: "current" }).find((r) => r.id === "fresh");
  assert.deepEqual([complete.tone, complete.value], ["ok", "Current"]);
  // Recorded keeps its own freshness wording, with the refusal stated in the status bar.
  const { app } = mount(s, "program");
  assert.match(document.getElementById("status").innerHTML, /Toolpaths match this project · 1 refused, 2 not generated/);
  app.dispose(); s.dispose();
});

test("component disposal releases the slot and the app's listeners", async () => {
  const s = hostSession({ createClient: deferredClients().factory });
  const { app } = mount(s);
  clickSelect("add", "missed"); flush();
  assert.ok(app.slot.isConnected);
  app.dispose();
  assert.equal(app.slot.isConnected, false);
  assert.doesNotThrow(() => app.corrections.show({}), "a disposed component ignores show()");
  assert.equal((document.listeners.click ?? []).length, 0, "the app's document listeners are gone");
  s.dispose();
  await tick();
});
