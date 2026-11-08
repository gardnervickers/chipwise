// Focused tests for src/ui/feature-review-panel.js. Run: nix develop -c node --test apps/web/tests/feature-review-panel.test.mjs
//
// Catalog fixtures here are HAND-BUILT in the output shape of createFeatureCatalog
// (packages/features/index.js). The real plate catalog is read from the demo copy when present.
// Edit descriptors are SYNTHETIC, shaped like createFeatureEdits().describe(); no backend runs here.
import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { renderFeatureReviewPanel, bindFeatureReviewPanel } from "../src/ui/feature-review-panel.js";

// ---- NONVISUAL DOM DOUBLE, NOT a browser DOM -----------------------------------------------------
// Parses the panel's own HTML into elements with attributes, closest/querySelectorAll for simple
// selectors ("tag", "[attr]", "[attr=\"v\"]", "tag[attr]"), value, disabled and contains, so the
// render→bind contract can be exercised. Events go straight to host listeners; no bubbling, layout
// or rendering is modelled.
const VOID = new Set(["input", "br", "img", "meta", "hr", "link"]);
const decode = (s) => s.replace(/&(amp|lt|gt|quot|#39);/g, (_, k) => ({ amp: "&", lt: "<", gt: ">", quot: '"', "#39": "'" })[k]);
class El {
  constructor(tag, attrs, parent) { this.tagName = tag.toUpperCase(); this.attrs = attrs; this.parent = parent; this.children = []; this.text = ""; }
  getAttribute(n) { return Object.hasOwn(this.attrs, n) ? this.attrs[n] : null; }
  hasAttribute(n) { return Object.hasOwn(this.attrs, n); }
  removeAttribute(n) { delete this.attrs[n]; }
  setAttribute(n, v) { this.attrs[n] = String(v); }
  get disabled() { return this.hasAttribute("disabled"); }
  get value() {
    if (this._value !== undefined) return this._value;
    if (this.tagName === "TEXTAREA") return this.text;
    if (this.tagName === "SELECT") {
      const opts = this.querySelectorAll("option");
      const chosen = opts.find((o) => o.hasAttribute("selected")) || opts[0];
      return chosen?.getAttribute("value") ?? "";
    }
    return this.getAttribute("value") ?? "";
  }
  set value(v) { this._value = String(v); }
  matches(sel) {
    const m = /^([a-z]*)((?:\[[^\]]+\])*)$/.exec(sel);
    if (!m || (m[1] && this.tagName !== m[1].toUpperCase())) return false;
    for (const a of m[2].matchAll(/\[([^=\]]+)(?:="([^"]*)")?\]/g)) {
      if (!this.hasAttribute(a[1]) || (a[2] !== undefined && this.getAttribute(a[1]) !== a[2])) return false;
    }
    return true;
  }
  closest(sel) { for (let e = this; e && e.tagName !== "#ROOT"; e = e.parent) if (e.matches(sel)) return e; return null; }
  querySelectorAll(sel) { const out = []; const walk = (e) => { for (const c of e.children) { if (c.matches(sel)) out.push(c); walk(c); } }; walk(this); return out; }
  querySelector(sel) { return this.querySelectorAll(sel)[0] ?? null; }
  contains(o) { for (; o; o = o.parent) if (o === this) return true; return false; }
}
function mount(html) {
  const host = new El("#root", {}, null);
  let cur = host;
  const re = /<\/([a-zA-Z0-9]+)\s*>|<([a-zA-Z0-9]+)((?:\s+[^\s=>/]+(?:="[^"]*")?)*)\s*\/?>|([^<]+)/g;
  for (const m of html.matchAll(re)) {
    if (m[1]) { let e = cur; while (e && e.tagName !== m[1].toUpperCase()) e = e.parent; if (e) cur = e.parent; }
    else if (m[2]) {
      const attrs = {};
      for (const a of m[3].matchAll(/([^\s=]+)(?:="([^"]*)")?/g)) attrs[a[1]] = a[2] === undefined ? "" : decode(a[2]);
      const el = new El(m[2], attrs, cur);
      cur.children.push(el);
      if (!VOID.has(m[2].toLowerCase())) cur = el;
    } else cur.text += decode(m[4]);
  }
  host.listeners = {};
  host.addEventListener = (type, fn) => (host.listeners[type] ??= new Set()).add(fn);
  host.removeEventListener = (type, fn) => host.listeners[type]?.delete(fn);
  return host;
}
const fire = (host, type, target) => { for (const fn of host.listeners[type] ?? []) fn({ type, target, preventDefault() {} }); };
function bound(vm) {
  const host = mount(renderFeatureReviewPanel(vm));
  const intents = [];
  const unbind = bindFeatureReviewPanel(host, (i) => intents.push(i));
  return { host, intents, unbind };
}

// ---- fixtures ----------------------------------------------------------------------------------

const SCOPE = '{"binding":{"sourceHash":"sha256:abc"}}';
const key = (kind, id) => JSON.stringify([SCOPE, kind, id]);
function catalog({ features = [], faces = [], reports = {}, annotations = [] } = {}) {
  const ns = { availability: "not_supplied", value: null };
  return {
    schemaVersion: 1, binding: { sourceHash: "sha256:0336b397faae8d94757b1fb0c4a1eca152428559298c6da66c9134851667781e", partId: "0", loaderVersion: 2, declaredFaceCount: faces.length },
    bindingStrength: "declared_loader_version_only", scopeKey: SCOPE,
    faces: faces.map(([id, kind, featureIds = []]) => ({ id, key: key("faces", id), descriptor: { id, kind, area: 100 }, origin: "extractor_surface_descriptor", independentProof: "not_established",
      featureIds, featureReferences: featureIds.map((featureId) => ({ featureId, status: "resolved", role: "faces", path: ["faces", 0] })) })),
    features: features.map(([id, faceIds, extra = {}]) => ({ id, family: "holes", key: key("features", id), record: { diameter: 6.6, location: [1, 2, 3], bottom: "through" },
      origin: "extractor_recognition_record", independentProof: "not_established", references: faceIds.map((faceId, i) => ({ faceId, role: "faces", path: ["faces", i] })),
      faceIds, members: [], unresolvedFaceIds: [], ...extra })),
    loops: { availability: "not_supplied", items: [] }, regions: { availability: "not_supplied", items: [] },
    sourceExistingAnnotations: annotations, meshEvidence: { availability: "source_bound", representation: "tessellated_approximation", faceMapping: "not_inferred_from_row_order" },
    reports: { refused: reports.refused ?? ns, unexplained: reports.unexplained ?? ns, unproved: reports.unproved ?? ns }, issues: [],
    accounting: { suppliedFaces: faces.length, recognizedFeatures: features.length, unclaimedFaceIds: faces.filter((f) => !(f[2] || []).length).map((f) => f[0]), unresolvedFaceReferences: [] },
  };
}
const baseCatalog = () => catalog({ features: [["holes:6", [6]], ["holes:7", [7]]], faces: [[0, "plane"], [6, "cylinder", ["holes:6"]], [7, "cylinder", ["holes:7"]]] });
const vmOf = (over = {}) => ({ catalog: baseCatalog(), provenance: "Hand-built test catalog", labels: null, projectEvidence: null, selection: null,
  view: { filter: "all", query: "", action: null, draft: null }, edits: null, rerun: null, ...over });

const TOKEN = `tok:"<&>'1`;
const descriptor = (token = TOKEN) => ({ version: 1, target: { sourceFeatureId: "holes:6" }, token,
  facts: [{ key: "diameter", label: "Diameter", value: 6.6, origin: "source", readOnly: true }],
  corrections: [{ key: "diameter", label: "Diameter", value: 6.8, origin: "user", automaticValue: 6.6, canReset: true }],
  actions: [
    { id: "add-hole", label: "Add hole", available: true, reason: "", fields: [
      { key: "center", label: "Center", type: "point2", required: true, unit: "mm" },
      { key: "diameter", label: "Diameter", type: "number", required: true, unit: "mm", value: 6.6 },
      { key: "top_z", label: "Top Z", type: "number", required: true, value: 5 },
      { key: "bottom_z", label: "Bottom Z", type: "number", required: true, value: -5 },
      { key: "bottom", label: "Bottom", type: "select", required: true, options: ["through", "blind"], value: "through" },
      { key: "exit_clear_mm", label: "Exit clearance", type: "number", required: false },
      { key: "toolId", label: "Tool", type: "tool-id", required: false, options: [{ value: "em6", label: "T3 em6" }] }] },
    { id: "add-pocket-region", label: "Add pocket region", available: true, reason: "", fields: [
      { key: "outer", label: "Outer", type: "ring", required: true }, { key: "holes", label: "Holes", type: "rings", required: true },
      { key: "top_z", label: "Top Z", type: "number", required: true, value: 0 }, { key: "floor_z", label: "Floor Z", type: "number", required: true, value: -3 },
      { key: "toolId", label: "Tool", type: "tool-id", required: false }] },
    { id: "suppress-operation", label: "Suppress operation", available: false, reason: "No operation uses this feature", fields: [] },
    { id: "split", label: "Split feature", available: false, reason: "Needs lineage-preserving model support", fields: [] }],
  limitations: ["Native validation happens when applied."] });
const ready = (over = {}) => ({ state: "ready", descriptor: descriptor(), ...over });
const BANNED = /\b(verified|safe|machinable|passed)\b/i;

// ---- tests -------------------------------------------------------------------------------------

test("real plate catalog: accounting, not-supplied reports and distinguishable duplicate labels", (t) => {
  const path = new URL("../feature-review-demo/plate.feature-catalog.json", import.meta.url);
  if (!existsSync(path)) { t.skip("plate.feature-catalog.json has not been copied into feature-review-demo/ yet"); return; }
  const real = JSON.parse(readFileSync(path, "utf8"));
  const labels = Object.fromEntries(real.features.filter((f) => f.family === "holes").map((f) => [f.key, { label: `Hole ⌀${f.record.diameter} ${f.record.bottom}` }]));
  const html = renderFeatureReviewPanel(vmOf({ catalog: real, labels }));
  assert.match(html, /declared loader version only, not artifact identity/);
  assert.match(html, /<dt>Faces supplied<\/dt><dd>14<\/dd>/);
  assert.match(html, /<dt>Features recognized<\/dt><dd>9<\/dd>/);
  assert.match(html, /<dt>No feature relation<\/dt><dd>6 faces<\/dd>/);
  for (const r of ["Refused", "Unexplained", "Unproved"]) assert.match(html, new RegExp(`<dt>${r} report</dt><dd class="cw-feature-ns">not supplied</dd>`));
  assert.match(html, /Unclaimed faces \(6\)/);
  // Duplicate human labels, counted from the real records (six ⌀6.6 through holes on this plate),
  // each also told apart by its source ID and location; unique labels get no ordinal.
  const groups = new Map();
  for (const f of real.features) { const l = labels[f.key]?.label ?? f.family; groups.set(l, [...(groups.get(l) || []), f]); }
  const repeated = [...groups.values()].filter((g) => g.length > 1);
  assert.ok(repeated.length > 0);
  for (const g of repeated) g.forEach((f, i) => {
    assert.ok(html.includes(`#${i + 1} of ${g.length} · <code>${f.id}</code> · at (${f.record.location.join(", ")})`), `${f.id}`);
  });
  for (const g of [...groups.values()].filter((x) => x.length === 1)) assert.ok(html.includes(`<span class="cw-feature-sub"><code>${g[0].id}</code>`), g[0].id);
  assert.ok(!BANNED.test(html));
});

test("typed source IDs and full keys round-trip exactly; labels and keys are escaped", () => {
  const weird = `holes:<img src=x onerror="a">'&`;
  const c = catalog({ features: [[weird, [6]]], faces: [[6, "cylinder", [weird]], ["6", "plane"]] });
  const html = renderFeatureReviewPanel(vmOf({ catalog: c, labels: { [key("features", weird)]: { label: "<b>Hole</b>" } } }));
  assert.ok(!html.includes("<img") && !html.includes("<b>Hole"));
  const { host, intents } = bound(vmOf({ catalog: c, labels: { [key("features", weird)]: { label: "<b>Hole</b>" } }, filter: "all" }));
  // Number face 6 and string face "6" are different faces; only the string one is unclaimed.
  const [faceString] = host.querySelectorAll('[data-cw-feature-select="sourceFace"]');
  fire(host, "click", faceString);
  assert.deepEqual(intents.pop(), { type: "select", target: { kind: "sourceFace", key: key("faces", "6"), id: "6" } });
  fire(host, "click", host.querySelector('[data-cw-feature-select="sourceFeature"]'));
  assert.deepEqual(intents.pop(), { type: "select", target: { kind: "sourceFeature", key: key("features", weird), id: weird } });
  const sel = bound(vmOf({ catalog: c, selection: { kind: "sourceFeature", key: key("features", weird) } }));
  const chip = sel.host.querySelectorAll('[data-cw-feature-select="sourceFace"]').find((el) => el.getAttribute("data-cw-id-type") === "number");
  fire(sel.host, "click", chip);
  assert.deepEqual(sel.intents.pop(), { type: "select", target: { kind: "sourceFace", key: key("faces", 6), id: 6 } });
});

test("duplicate source IDs are ambiguous: not selectable, never silently resolved, forged clicks refused", () => {
  const c = catalog({ features: [["holes:6", [6]], ["holes:6", [6]], ["holes:7", [7]]], faces: [[6, "cylinder", ["holes:6"]], [7, "cylinder", ["holes:7"]], [9, "plane"], [9, "plane"]] });
  const { host, intents } = bound(vmOf({ catalog: c }));
  const dupes = host.querySelectorAll('[data-cw-feature-select="sourceFeature"]').filter((el) => el.getAttribute("data-cw-id") === "holes:6");
  assert.equal(dupes.length, 2);
  assert.ok(dupes.every((el) => el.disabled && el.getAttribute("data-cw-available") === "false"));
  fire(host, "click", dupes[0]);
  dupes[0].removeAttribute("disabled");
  fire(host, "click", dupes[0]);
  const faces9 = host.querySelectorAll('[data-cw-feature-select="sourceFace"]').filter((el) => el.getAttribute("data-cw-id") === "9");
  assert.equal(faces9.length, 2);
  faces9.forEach((el) => { el.removeAttribute("disabled"); fire(host, "click", el); });
  assert.deepEqual(intents, []);
  const html = renderFeatureReviewPanel(vmOf({ catalog: c, selection: { kind: "sourceFeature", key: key("features", "holes:6") } }));
  assert.match(html, /Selection is ambiguous: 2 source rows share this ID, so nothing is selected/);
  assert.ok(!html.includes("cw-feature-row-sel"));
  assert.match(renderFeatureReviewPanel(vmOf({ catalog: c, selection: { kind: "sourceFeature", key: key("features", "gone") } })), /not in this catalog or project/);
});

test("reports: not supplied is never zero; supplied values are shown as supplied", () => {
  const ns = renderFeatureReviewPanel(vmOf());
  assert.equal((ns.match(/not supplied<\/dd>/g) || []).length, 4); // three reports + loops/regions
  assert.ok(!/<dt>Refused report<\/dt><dd[^>]*>0<\/dd>/.test(ns));
  const supplied = renderFeatureReviewPanel(vmOf({ catalog: catalog({ reports: { refused: { availability: "supplied", value: [] } } }) }));
  assert.match(supplied, /<dt>Refused report<\/dt><dd class="">0 entries<\/dd>/);
  assert.match(supplied, /<dt>Unproved report<\/dt><dd class="cw-feature-ns">not supplied<\/dd>/);
});

test("source recognition, source-file annotations and authored project intent stay separate", () => {
  const c = catalog({ features: [["holes:6", [6]], ["holes:8", [8, 99], { unresolvedFaceIds: [99] }]], faces: [[6, "cylinder", ["holes:6"]], [8, "cylinder", ["holes:8"]]],
    annotations: [{ kind: "thread", note: "M6" }] });
  const projectEvidence = [
    { id: "feature_a", origin: "detected", detectionStatus: "current", bindingStatus: "resolved", sourceFeatures: [{ id: "holes:6", status: "resolved" }], fields: { diameter: { value: 6.8, origin: "user" } } },
    { id: "feature_manual", origin: "manual", detectionStatus: "current", bindingStatus: "resolved", authoredGeometry: { kind: "hole" }, sourceFeatures: [], fields: { label: { value: "My hole", origin: "user" } } },
    { id: "feature_lost", origin: "detected", detectionStatus: "missing", bindingStatus: "missing", sourceFeatures: [{ id: "holes:5", status: "missing" }], fields: {} },
  ];
  const html = renderFeatureReviewPanel(vmOf({ catalog: c, projectEvidence }));
  assert.match(html, /Source recognition · holes/);
  assert.match(html, /In the source file[\s\S]*thread/);
  assert.match(html, /Authored in this project[\s\S]*My hole[\s\S]*authored by you/);
  assert.match(html, /feature_lost[\s\S]*detected, no unique source match/);
  assert.match(html, /project bound/);
  assert.match(html, /title="A value set by you in the project">yours/);
  assert.match(html, /identity resolved · source evidence incomplete \(1 face\)/);
  const detail = renderFeatureReviewPanel(vmOf({ catalog: c, selection: { kind: "sourceFeature", key: key("features", "holes:8") } }));
  assert.match(detail, /Face 99 · unresolved/);
  assert.match(detail, /Source evidence incomplete: 1 referenced face is unresolved, even though the feature ID resolves\. Independent proof: not established\./);
  assert.ok(!BANNED.test(html + detail));
  // The review filter lists the incomplete feature and the lost binding, not the clean ones.
  const review = renderFeatureReviewPanel(vmOf({ catalog: c, projectEvidence, view: { filter: "review" } }));
  assert.ok(review.includes('data-cw-id="holes:8"') && review.includes("feature_lost"));
  assert.ok(!review.includes('data-cw-id="holes:6"') && !review.includes("feature_manual"));
});

test("selection persists across filter and search; filter and query are view intents only", () => {
  const selection = { kind: "sourceFeature", key: key("features", "holes:6") };
  const hidden = renderFeatureReviewPanel(vmOf({ selection, view: { filter: "unclaimed" } }));
  assert.match(hidden, /Selected: holes \(holes:6\) <small>\(hidden by the filter\)<\/small>/);
  assert.match(renderFeatureReviewPanel(vmOf({ selection, view: { query: "holes:7" } })), /hidden by the filter/);
  const shown = renderFeatureReviewPanel(vmOf({ selection }));
  assert.ok(shown.includes("cw-feature-row-sel") && !shown.includes("hidden by the filter"));
  const { host, intents } = bound(vmOf({ selection }));
  fire(host, "click", host.querySelector('[data-cw-feature-filter="unclaimed"]'));
  fire(host, "click", host.querySelector('[data-cw-feature-filter="all"]')); // already active
  const q = host.querySelector("[data-cw-feature-query]");
  q.value = "hole";
  fire(host, "input", q);
  assert.deepEqual(intents, [{ type: "view", patch: { filter: "unclaimed" } }, { type: "view", patch: { query: "hole" } }]);
});

test("drafts: raw invalid input survives re-render, mismatched drafts are ignored, render is deterministic", () => {
  const draft = { token: TOKEN, action: "add-hole", raw: { center: ["1", ""], diameter: "-", top_z: "5", bottom_z: "-5", bottom: '"through"', exit_clear_mm: "", toolId: "" } };
  const vm = vmOf({ edits: ready(), view: { filter: "all", action: "add-hole", draft } });
  const html = renderFeatureReviewPanel(vm);
  assert.equal(renderFeatureReviewPanel(vm), html);
  const host = mount(html);
  assert.equal(host.querySelector('[data-cw-field="diameter"]').value, "-");
  assert.deepEqual(host.querySelectorAll('[data-cw-field="center"]').map((el) => el.value), ["1", ""]);
  assert.match(html, /Enter a finite number/);
  assert.match(html, /Enter X and Y as finite numbers/);
  assert.ok(!html.includes(">Required<"));
  assert.match(renderFeatureReviewPanel(vmOf({ edits: ready(), view: { action: "add-hole", draft: { ...draft, raw: { ...draft.raw, center: ["", ""] }, submitted: true } } })), />Required</);
  // A draft for another token (after a selection or revision change) is not shown.
  const fresh = mount(renderFeatureReviewPanel(vmOf({ edits: ready({ descriptor: descriptor("tok-2") }), view: { action: "add-hole", draft } })));
  assert.equal(fresh.querySelector('[data-cw-field="diameter"]').value, "6.6");
  // Typing emits the whole form's raw strings, invalid text included.
  const b = bound(vmOf({ edits: ready(), view: { action: "add-hole", draft: null } }));
  const d = b.host.querySelector('[data-cw-field="diameter"]');
  d.value = "1.";
  fire(b.host, "input", d);
  assert.deepEqual(b.intents.pop(), { type: "draft", token: TOKEN, action: "add-hole",
    raw: { center: ["", ""], diameter: "1.", top_z: "5", bottom_z: "-5", bottom: '"through"', exit_clear_mm: "", toolId: "" } });
});

test("submit emits exactly the descriptor token, action id and typed values under domain keys", () => {
  const { host, intents } = bound(vmOf({ edits: ready(), view: { action: "add-hole" } }));
  const [cx, cy] = host.querySelectorAll('[data-cw-field="center"]');
  cx.value = "-30"; cy.value = " 15.5 ";
  host.querySelector('[data-cw-field="toolId"]').value = '"em6"';
  fire(host, "submit", host.querySelector("[data-cw-feature-form]"));
  assert.deepEqual(intents, [{ type: "edit", payload: { token: TOKEN, action: "add-hole",
    values: { center: [-30, 15.5], diameter: 6.6, top_z: 5, bottom_z: -5, bottom: "through", toolId: "em6" } } }]);
  assert.equal(intents[0].payload.token, TOKEN);
});

test("field parsing: rings, ring, required and invalid values never produce an edit", () => {
  const { host, intents } = bound(vmOf({ edits: ready(), view: { action: "add-pocket-region" } }));
  const form = host.querySelector("[data-cw-feature-form]");
  const outer = host.querySelector('[data-cw-field="outer"]');
  outer.value = "0, 0\n10 0\n10, 10\n";
  fire(host, "submit", form);
  assert.deepEqual(intents.pop(), { type: "edit", payload: { token: TOKEN, action: "add-pocket-region",
    values: { outer: [[0, 0], [10, 0], [10, 10]], holes: [], top_z: 0, floor_z: -3 } } });
  host.querySelector('[data-cw-field="holes"]').value = "2,2\n3,2\n3,3\n\n5,5\n6,5\n6,6";
  fire(host, "submit", form);
  assert.deepEqual(intents.pop().payload.values.holes, [[[2, 2], [3, 2], [3, 3]], [[5, 5], [6, 5], [6, 6]]]);
  for (const [field, bad] of [["outer", "0,0,1,2"], ["outer", "0,0\n1,x\n2,2"], ["top_z", "1e999"], ["floor_z", ""], ["holes", "1,1\n2"]]) {
    const el = host.querySelector(`[data-cw-field="${field}"]`), before = el.value;
    el.value = bad;
    fire(host, "submit", form);
    const i = intents.pop();
    assert.equal(i.type, "draft", `${field}=${JSON.stringify(bad)}`);
    assert.equal(i.submitted, true);
    assert.equal(i.raw[field], bad);
    el.value = before;
  }
  // A select value must be one of the rendered options.
  const hole = bound(vmOf({ edits: ready(), view: { action: "add-hole" } }));
  hole.host.querySelectorAll('[data-cw-field="center"]').forEach((el) => { el.value = "1"; });
  hole.host.querySelector('[data-cw-field="bottom"]').value = '"forged"';
  fire(hole.host, "submit", hole.host.querySelector("[data-cw-feature-form]"));
  assert.equal(hole.intents.pop().type, "draft");
});

test("unavailable actions, missing tokens, applying state, unsupported fields and rerun are refused", () => {
  const html = renderFeatureReviewPanel(vmOf({ edits: ready() }));
  assert.match(html, /Split feature<\/button>\s*<span class="cw-feature-reason">Needs lineage-preserving model support/);
  assert.match(html, /Suppress operation<\/button>\s*<span class="cw-feature-reason">No operation uses this feature/);
  const { host, intents } = bound(vmOf({ edits: ready(), rerun: { available: false, reason: "A generation is running" } }));
  const split = host.querySelector('[data-cw-feature-open="split"]');
  fire(host, "click", split);
  split.removeAttribute("disabled");
  fire(host, "click", split);
  const rerunBtn = host.querySelector("[data-cw-feature-rerun]");
  rerunBtn.removeAttribute("disabled");
  fire(host, "click", rerunBtn);
  fire(host, "click", host.querySelector('[data-cw-feature-open="add-hole"]'));
  assert.deepEqual(intents, [{ type: "view", patch: { action: "add-hole" } }]);
  // No token: nothing can be opened or submitted.
  const noToken = renderFeatureReviewPanel(vmOf({ edits: ready({ descriptor: descriptor("") }), view: { action: "add-hole" } }));
  assert.match(noToken, /No edit token was issued/);
  assert.ok(!noToken.includes("data-cw-feature-form"));
  // Applying: the form renders but its submit is refused, even forged.
  const applying = bound(vmOf({ edits: { state: "applying", descriptor: descriptor() }, view: { action: "add-hole" } }));
  const f = applying.host.querySelector("[data-cw-feature-form]");
  assert.equal(f.getAttribute("data-cw-available"), "false");
  fire(applying.host, "submit", f);
  assert.deepEqual(applying.intents, []);
  // An unsupported field type blocks the action.
  const d = descriptor();
  d.actions[0].fields.push({ key: "surface", label: "Surface", type: "brep-face", required: true });
  const unsupported = renderFeatureReviewPanel(vmOf({ edits: ready({ descriptor: d }), view: { action: "add-hole" } }));
  assert.match(unsupported, /Unsupported field type "brep-face"/);
  assert.match(unsupported, /data-cw-feature-form data-cw-token="[^"]*" data-cw-action="add-hole" data-cw-available="false"/);
  // Not connected, unavailable, and an available whole-part rerun.
  assert.match(renderFeatureReviewPanel(vmOf()), /Edits are not connected in this view/);
  assert.match(renderFeatureReviewPanel(vmOf({ edits: { state: "unavailable", reason: "Select one feature" } })), /Edits unavailable: Select one feature/);
  const rr = bound(vmOf({ rerun: { available: true } }));
  fire(rr.host, "click", rr.host.querySelector("[data-cw-feature-rerun]"));
  assert.deepEqual(rr.intents, [{ type: "rerun", scope: "full_selected_part" }]);
  assert.match(renderFeatureReviewPanel(vmOf()), /Re-detect whole part[\s\S]*not a scoped rerun/);
});

test("results are reported as given, without success styling beyond the facts", () => {
  const applied = renderFeatureReviewPanel(vmOf({ edits: ready({ result: { status: "applied", featureId: "feature_9", revision: 8 } }) }));
  assert.match(applied, /Saved to the project as intent · featureId <code>feature_9<\/code> · revision 8\./);
  assert.match(applied, /Saved to the project as intent[\s\S]*Validation not reported: unknown\./);
  const refused = renderFeatureReviewPanel(vmOf({ edits: ready({ result: { status: "unavailable", code: "STALE_TOKEN", reason: "The project changed" } }) }));
  assert.match(refused, /Not applied \(STALE_TOKEN\): The project changed/);
  assert.ok(!BANNED.test(applied + refused));
});

// SYNTHETIC descriptor in the exact shape the published feature-edits.js describe() returns.
const TOOLS = [{ value: "em6", label: "6 mm end mill" }, { value: "dr6.6", label: "6.6 mm drill" }];
const actualDescriptor = (over = {}) => ({ version: 1, target: { sourceFeatureId: "holes:6", featureId: "feature_a" }, token: "feature-edit-abc",
  facts: [{ key: "source:holes:6", label: "Source holes:6", value: { diameter: 6.6, bottom: "through" }, origin: "source", readOnly: true }],
  corrections: [{ key: "toolId", label: "toolId", scope: "operation", value: "em6", origin: "user", automaticValue: "dr6.6", canReset: true }],
  actions: [
    { id: "add-hole", label: "Add explicit missed hole", available: true, reason: null, fields: [
      { key: "center", label: "Center in setup coordinates", type: "point2", required: true, unit: "mm" },
      { key: "diameter", label: "diameter", type: "number", required: true, unit: "mm" },
      { key: "top_z", label: "top_z", type: "number", required: true, unit: "mm" },
      { key: "bottom_z", label: "bottom_z", type: "number", required: true, unit: "mm" },
      { key: "bottom", label: "Bottom semantics", type: "select", required: true, value: "through", options: ["through", "flat", "drill_point", "unknown"].map((value) => ({ value, label: value })) },
      { key: "exit_clear_mm", label: "New declared exit clearance", type: "number", required: false, unit: "mm", min: 0 },
      { key: "toolId", label: "Saved tool ID", type: "tool-id", required: false, options: TOOLS }] },
    { id: "add-contour-region", label: "Add manual contour region", available: true, reason: null, fields: [
      { key: "outer", label: "Outer boundary", type: "ring", required: true }, { key: "holes", label: "Inner boundaries", type: "rings", required: false, value: [] },
      { key: "top_z", label: "Top level", type: "number", required: false, unit: "mm" }, { key: "floor_z", label: "Floor level", type: "number", required: true, unit: "mm" },
      { key: "toolId", label: "Saved tool ID", type: "tool-id", required: false, options: [] }] },
    { id: "correct-hole", label: "Correct this hole", available: false, reason: "Hole correction requires one enabled single-feature hole operation in the selected setup; grouped or shared targets require explicit separate intent.", fields: [] },
    { id: "assign-operation", label: "Assign tool or manual region strategy", available: true, reason: null, fields: [
      { key: "toolId", label: "Saved tool ID", type: "tool-id", required: false, value: "em6", options: TOOLS },
      { key: "kind", label: "Strategy", type: "select", required: false, options: [] }] },
    { id: "suppress-operation", label: "Suppress the entire related operation", available: true, reason: null, fields: [], affectedFeatureIds: ["feature_a", "feature_<b>"], affectedRegionIds: ["region_1"] },
    { id: "reset-field", label: "Reset one field to automatic", available: false, reason: "No supported user or tool override is present for this target.", fields: [], affectedFeatureIds: [], affectedRegionIds: [] }],
  limitations: ["These commands edit machining intent; they do not change the source BRep."],
  validation: { status: "not_validated" }, ...over });
const actual = (over = {}, edits = {}) => vmOf({ edits: { state: "ready", descriptor: actualDescriptor(over), ...edits } });

test("actual descriptor shape: unavailable context, correction scope, affected targets and backend reasons", () => {
  const html = renderFeatureReviewPanel(actual());
  assert.match(html, /toolId<\/dt><dd>em6 <span class="cw-feature-tag cw-feature-tag-user">yours<\/span> <span class="cw-feature-tag">on operation<\/span> <small>auto dr6\.6<\/small> <small>resettable<\/small>/);
  assert.match(html, /Suppress the entire related operation<\/button>[\s\S]*?Applies to the whole operation and every target it covers: features <code>feature_a<\/code>, <code>feature_&lt;b&gt;<\/code> · regions <code>region_1<\/code>\./);
  assert.match(html, /Reset one field to automatic<\/button>\s*<span class="cw-feature-reason">No supported user or tool override[^<]*<\/span>\s*<span class="cw-feature-affected">Applies to the whole operation and every target it covers: no targets listed\./);
  assert.match(html, /Correct this hole<\/button>\s*<span class="cw-feature-reason">Hole correction requires one enabled single-feature hole operation in the selected setup; grouped or shared targets require explicit separate intent\.<\/span>/);
  assert.ok(!/Add explicit missed hole<\/button>\s*<span class="cw-feature-affected">/.test(html), "no affected line without affected ids");
  assert.ok(!/feature_<b>/.test(html));
  // describe() could not build a context: token null, no actions, an unavailable code and reason.
  const blocked = renderFeatureReviewPanel(actual({ token: null, actions: [], corrections: [], facts: [], unavailable: { code: "SETUP_UNAVAILABLE", reason: "Select an existing setup <first>" } }));
  assert.match(blocked, /Edits unavailable \(SETUP_UNAVAILABLE\): Select an existing setup &lt;first&gt;/);
  assert.match(blocked, /No edit token was issued/);
  assert.ok(!blocked.includes("data-cw-feature-form"));
  assert.ok(!BANNED.test(html + blocked));
});

test("validation is shown as supplied: native_checked is scoped, unresolved keeps its reason, absence is unknown", () => {
  assert.match(renderFeatureReviewPanel(actual()), /Latest edit validation<\/h5><div class="cw-feature-validation cw-feature-validation-not_validated">\s*<b>Not validated<\/b>/);
  assert.match(renderFeatureReviewPanel(actual({ validation: undefined })), /Latest edit validation<\/h5><p class="cw-feature-note cw-feature-ns">Validation not reported: unknown\.<\/p>/);
  const checked = renderFeatureReviewPanel(actual({}, { result: { status: "applied", featureId: "feature_n", operationId: "operation_n", revision: 9,
    validation: { status: "native_checked", scope: "selected_setup_ordered_prefix", operationIds: ["operation_n"], reason: "Selected operations generated with declared continuous checks and post readback in the ordered setup prefix; this is not export approval." } } }));
  assert.match(checked, /Saved to the project as intent · featureId <code>feature_n<\/code> · operationId <code>operation_n<\/code> · revision 9\./);
  assert.match(checked, /<b>Native-checked<\/b> · scope: the selected setup&#39;s operations in order, up to the edited ones · operations <code>operation_n<\/code>/);
  assert.match(checked, /not export permission, whole-program approval, independent proof or physical acceptance; a fresh full generation and the export gate still apply/);
  const unresolved = renderFeatureReviewPanel(actual({}, { result: { status: "applied", regionId: "region_2", operationId: "operation_2", revision: 10,
    validation: { status: "unresolved", scope: "selected_setup_ordered_prefix", operationIds: ["operation_2"], reason: "No tool <em6> for through clearance" } } }));
  assert.match(unresolved, /cw-feature-validation-unresolved">\s*<b>Unresolved<\/b>/);
  assert.match(unresolved, /No tool &lt;em6&gt; for through clearance/);
  assert.ok(!unresolved.includes("Native-checked"));
  const intentOnly = renderFeatureReviewPanel(actual({}, { result: { status: "applied", operationId: "operation_3", revision: 11,
    validation: { status: "intent_only", scope: "selected_setup_ordered_prefix", operationIds: ["operation_3"], reason: "Operation suppression stores intent and invalidates prior generated results." } } }));
  assert.match(intentOnly, /<b>Intent only<\/b>[\s\S]*Operation suppression stores intent/);
  const odd = renderFeatureReviewPanel(actual({}, { result: { status: "applied", revision: 12, validation: { status: "approved<x>" } } }));
  assert.match(odd, /cw-feature-validation-unknown">\s*<b>Unrecognised status &quot;approved&lt;x&gt;&quot;<\/b>/);
  const pending = renderFeatureReviewPanel(actual({}, { result: { status: "unavailable", code: "EDIT_PENDING", reason: "Another feature edit is awaiting native evidence." } }));
  assert.match(pending, /Not applied \(EDIT_PENDING\): Another feature edit is awaiting native evidence\./);
  assert.ok(!BANNED.test(checked + unresolved + intentOnly + odd));
});

test("actual fields: saved tool IDs are never called compatible, clearance is not prefilled, min and bulge are honoured", () => {
  const vm = actual();
  vm.view = { action: "add-hole" };
  const html = renderFeatureReviewPanel(vm);
  assert.ok(!/compatib/i.test(html));
  assert.match(html, /Saved tool IDs from the project snapshot\. Suitability is decided by the native engine\./);
  const { host, intents } = bound(vm);
  assert.equal(host.querySelector('[data-cw-field="exit_clear_mm"]').value, "");
  const set = (k, v) => { host.querySelector(`[data-cw-field="${k}"]`).value = v; };
  host.querySelectorAll('[data-cw-field="center"]').forEach((el, i) => { el.value = ["-30", "-15"][i]; });
  set("diameter", "6.6"); set("top_z", "5"); set("bottom_z", "-5"); set("exit_clear_mm", "-1");
  const form = host.querySelector("[data-cw-feature-form]");
  fire(host, "submit", form);
  assert.equal(intents.pop().type, "draft");
  assert.match(renderFeatureReviewPanel({ ...vm, view: { action: "add-hole", draft: { token: "feature-edit-abc", action: "add-hole", raw: { exit_clear_mm: "-1" }, submitted: true } } }), /Must be at least 0/);
  set("exit_clear_mm", "2"); set("toolId", '"dr6.6"'); set("bottom", '"drill_point"');
  fire(host, "submit", form);
  assert.deepEqual(intents.pop(), { type: "edit", payload: { token: "feature-edit-abc", action: "add-hole",
    values: { center: [-30, -15], diameter: 6.6, top_z: 5, bottom_z: -5, bottom: "drill_point", exit_clear_mm: 2, toolId: "dr6.6" } } });
  // An empty optional tool list is shown, left out, and does not block; bulge vertices pass through.
  const contour = actual();
  contour.view = { action: "add-contour-region" };
  assert.match(renderFeatureReviewPanel(contour), /No saved tool IDs in the project snapshot<\/span>/);
  const c = bound(contour);
  c.host.querySelector('[data-cw-field="outer"]').value = "0, 0, 0.5\n10, 0\n10, 10, -1";
  c.host.querySelector('[data-cw-field="floor_z"]').value = "-2";
  fire(c.host, "submit", c.host.querySelector("[data-cw-feature-form]"));
  assert.deepEqual(c.intents.pop(), { type: "edit", payload: { token: "feature-edit-abc", action: "add-contour-region",
    values: { outer: [[0, 0, 0.5], [10, 0], [10, 10, -1]], holes: [], floor_z: -2 } } });
  // An optional select with no choices does not block the action; the prefilled tool is kept.
  const assign = actual();
  assign.view = { action: "assign-operation" };
  assert.match(renderFeatureReviewPanel(assign), /Strategy<\/span><span class="cw-feature-ns">No choices offered<\/span>/);
  const a = bound(assign);
  fire(a.host, "submit", a.host.querySelector("[data-cw-feature-form]"));
  assert.deepEqual(a.intents.pop(), { type: "edit", payload: { token: "feature-edit-abc", action: "assign-operation", values: { toolId: "em6" } } });
  // A required list with no choices blocks the action.
  const required = actual();
  required.edits.descriptor.actions[3].fields[1].required = true;
  required.view = { action: "assign-operation" };
  const requiredHtml = renderFeatureReviewPanel(required);
  assert.match(requiredHtml, /No choices offered: this action cannot be submitted here/);
  assert.match(requiredHtml, /data-cw-action="assign-operation" data-cw-available="false"/);
});

test("API.md documents async apply forwarding with a pending guard and the applying state", () => {
  const api = readFileSync(new URL("../feature-review-demo/API.md", import.meta.url), "utf8");
  assert.match(api, /await featureEdits\.apply\(intent\.payload\)/);
  assert.match(api, /if \(applying\) return;/);
  assert.match(api, /state: "applying"/);
  assert.match(api, /refreshDescriptor\(\);/);
  // The applying state disables submit even for a forged submit on the re-rendered form.
  const pendingVm = actual({}, { state: "applying" });
  pendingVm.view = { action: "assign-operation" };
  const p = bound(pendingVm);
  fire(p.host, "submit", p.host.querySelector("[data-cw-feature-form]"));
  assert.deepEqual(p.intents, []);
});

test("unbind removes every listener", () => {
  const { host, intents, unbind } = bound(vmOf({ rerun: { available: true } }));
  assert.deepEqual(Object.keys(host.listeners).sort(), ["click", "input", "submit"]);
  unbind();
  assert.ok(Object.values(host.listeners).every((set) => set.size === 0));
  fire(host, "click", host.querySelector("[data-cw-feature-rerun]"));
  assert.deepEqual(intents, []);
});
