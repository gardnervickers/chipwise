// Standalone harness for the feature review panel. Recognition facts come from the real frozen plate
// catalog (plate.feature-catalog.json, produced by createFeatureCatalog over the repository's plate
// recognition fixture; not a live re-extraction). Everything marked SYNTHETIC is added here for
// illustration. Edit descriptors are SYNTHETIC stand-ins shaped like createFeatureEdits().describe():
// no backend runs, nothing is applied, and edit intents are only logged.
import { renderFeatureReviewPanel, bindFeatureReviewPanel } from "../src/ui/feature-review-panel.js";

const $ = (id) => document.getElementById(id);
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

let real = null;
const state = {
  synthetic: false,
  rerunOffered: false,
  selection: null,
  view: { filter: "all", query: "", action: null, draft: null },
  edits: null,
  tokens: 0,
  log: [],
};

// ---- owner-side view model (what the app's owner would build) ----------------------------------

const keyOf = (catalog, kind, id) => JSON.stringify([catalog.scopeKey, kind, id]);

function withSynthetic(catalog) {
  if (!state.synthetic) return catalog;
  const c = structuredClone(catalog);
  const feature = (id, faceIds, extra = {}) => ({ id, family: "holes", key: keyOf(c, "features", id),
    record: { note: "SYNTHETIC record for the demo" }, origin: "extractor_recognition_record", independentProof: "not_established",
    references: faceIds.map((faceId, i) => ({ faceId, role: "faces", path: ["faces", i] })), faceIds, members: [], unresolvedFaceIds: [], ...extra });
  c.features.push(feature("SYNTHETIC:dup", [6]), feature("SYNTHETIC:dup", [7]), feature("SYNTHETIC:unresolved", [8, 99], { unresolvedFaceIds: [99] }));
  return c;
}

function labelsFor(catalog) {
  return Object.fromEntries(catalog.features.map((f) => {
    if (String(f.id).startsWith("SYNTHETIC")) return [f.key, { label: `SYNTHETIC ${f.id.slice(10)} example` }];
    if (f.family === "holes") return [f.key, { label: `Hole ⌀${f.record.diameter} ${f.record.bottom}` }];
    if (f.family === "hole_patterns") return [f.key, { label: `Hole pattern · ${f.record.kind} · ${f.members.length} holes` }];
    return [f.key, { label: f.family }];
  }));
}

function projectEvidence() {
  if (!state.synthetic) return null;
  return [
    { id: "SYNTHETIC-feature-bound", origin: "detected", detectionStatus: "current", bindingStatus: "resolved",
      sourceFeatures: [{ id: "holes:6", status: "resolved" }], fields: { diameter: { value: 6.8, origin: "user" } } },
    { id: "SYNTHETIC-feature-manual", origin: "manual", detectionStatus: "current", bindingStatus: "resolved", authoredGeometry: { note: "SYNTHETIC" },
      sourceFeatures: [], fields: { label: { value: "SYNTHETIC manual hole", origin: "user" } } },
    { id: "SYNTHETIC-feature-lost", origin: "detected", detectionStatus: "missing", bindingStatus: "missing",
      sourceFeatures: [{ id: "holes:99", status: "missing" }], fields: { label: { value: "SYNTHETIC lost binding", origin: "auto" } } },
  ];
}

// SYNTHETIC stand-in for featureEdits.describe(target), in the published feature-edits.js shape for
// a project with no operations and no saved tools. Called only when the selection changes, never on
// a re-render, so a token is issued once per selection, as the integration requires.
function describe(catalog, selection) {
  const token = `demo-token-${++state.tokens}`;
  const feature = selection?.kind === "sourceFeature" ? catalog.features.filter((f) => f.key === selection.key) : [];
  const source = feature.length === 1 ? feature[0] : null;
  const num = (key, label, required, extra = {}) => ({ key, label, type: "number", required, unit: "mm", ...extra });
  const tool = { key: "toolId", label: "Saved tool ID", type: "tool-id", required: false, options: [] };
  const region = [{ key: "outer", label: "Outer boundary", type: "ring", required: true }, { key: "holes", label: "Inner boundaries", type: "rings", required: false, value: [] },
    num("top_z", "Top level", true), num("floor_z", "Floor level", true), tool];
  return {
    version: 1, target: source ? { sourceFeatureId: source.id } : {}, token,
    facts: source ? [{ key: `source:${source.id}`, label: `Source ${source.id}`, value: source.record, origin: "source", readOnly: true }] : [],
    corrections: [],
    actions: [
      { id: "add-hole", label: "Add explicit missed hole", available: true, reason: null, fields: [
        { key: "center", label: "Center in setup coordinates", type: "point2", required: true, unit: "mm" },
        num("diameter", "diameter", true), num("top_z", "top_z", true), num("bottom_z", "bottom_z", true),
        { key: "bottom", label: "Bottom semantics", type: "select", required: true, value: "through", options: ["through", "flat", "drill_point", "unknown"].map((value) => ({ value, label: value })) },
        num("exit_clear_mm", "New declared exit clearance", false, { min: 0 }), tool] },
      { id: "add-pocket-region", label: "Add manual pocket region", available: true, reason: null, fields: region },
      { id: "add-contour-region", label: "Add manual contour region", available: true, reason: null, fields: region.map((f) => (f.key === "top_z" ? { ...f, required: false } : f)) },
      { id: "correct-hole", label: "Correct this hole", available: false, reason: "Hole correction requires one enabled single-feature hole operation in the selected setup; grouped or shared targets require explicit separate intent.", fields: [] },
      { id: "assign-operation", label: "Assign tool or manual region strategy", available: false, reason: "Select one related operation in this setup; assignment never borrows an unrelated operation geometry.", fields: [] },
      { id: "suppress-operation", label: "Suppress the entire related operation", available: false, reason: "Select one enabled related operation in this setup.", fields: [], affectedFeatureIds: [], affectedRegionIds: [] },
      { id: "reset-field", label: "Reset one field to automatic", available: false, reason: "No supported user or tool override is present for this target.", fields: [] },
    ],
    limitations: ["SYNTHETIC descriptor for this demo: no backend runs, nothing can be applied.",
      "These commands edit machining intent; they do not change the source BRep.",
      "Stored intent can remain unresolved. Native checks do not approve export or physical machining.",
      "Split, merge, arbitrary face reconstruction and targeted re-extraction are unavailable. Re-extraction covers the full selected part.",
      "Tool IDs are saved library choices. Compatibility and cutting feasibility are decided by the native engine."],
    validation: { status: "not_validated" },
  };
}

// Labelled SYNTHETIC examples of apply() results, to show how each is displayed. No backend ran.
const RESULT_EXAMPLES = {
  none: undefined,
  native_checked: { status: "applied", featureId: "SYNTHETIC-feature", operationId: "SYNTHETIC-operation", revision: 8,
    validation: { status: "native_checked", scope: "selected_setup_ordered_prefix", operationIds: ["SYNTHETIC-operation"], reason: "SYNTHETIC example: selected operations generated with declared checks in the ordered setup prefix; this is not export approval." } },
  unresolved: { status: "applied", regionId: "SYNTHETIC-region", operationId: "SYNTHETIC-operation", revision: 8,
    validation: { status: "unresolved", scope: "selected_setup_ordered_prefix", operationIds: ["SYNTHETIC-operation"], reason: "SYNTHETIC example: no tool selected and no through clearance declared." } },
  intent_only: { status: "applied", operationId: "SYNTHETIC-operation", revision: 8,
    validation: { status: "intent_only", scope: "selected_setup_ordered_prefix", operationIds: ["SYNTHETIC-operation"], reason: "SYNTHETIC example: operation suppression stores intent and invalidates prior generated results." } },
  missing: { status: "applied", featureId: "SYNTHETIC-feature", revision: 8 },
  refused: { status: "unavailable", code: "STALE_EDIT", reason: "SYNTHETIC example: the edit selection changed; refresh its descriptor before applying." },
};

function refreshDescriptor() {
  state.edits = { state: "ready", descriptor: describe(withSynthetic(real), state.selection) };
  state.view.action = null;
  state.view.draft = null;
}

function vm() {
  const catalog = withSynthetic(real);
  return { catalog, provenance: `Frozen plate recognition fixture (createFeatureCatalog over tests/fixtures; not a live re-extraction)${state.synthetic ? " · SYNTHETIC review cases added" : ""}`,
    labels: labelsFor(catalog), projectEvidence: projectEvidence(), selection: state.selection, view: state.view, edits: state.edits,
    rerun: state.rerunOffered ? { available: true } : { available: false, reason: "No detector in this demo" } };
}

// ---- intents -------------------------------------------------------------------------------------

function onIntent(intent) {
  log(intent);
  if (intent.type === "draft") { state.view.draft = { token: intent.token, action: intent.action, raw: intent.raw, submitted: intent.submitted }; if (intent.submitted) render(); return; }
  if (intent.type === "view") { Object.assign(state.view, intent.patch); if ("action" in intent.patch) state.view.draft = null; return render(); }
  if (intent.type === "select") {
    // The owner checks the key against its current catalog before selecting.
    const catalog = withSynthetic(real);
    const items = intent.target.kind === "sourceFeature" ? catalog.features : intent.target.kind === "sourceFace" ? catalog.faces : [];
    if (intent.target.kind !== "projectFeature" && !items.some((x) => x.key === intent.target.key)) return;
    state.selection = intent.target.kind === "projectFeature" ? { kind: "projectFeature", featureId: intent.target.featureId } : { kind: intent.target.kind, key: intent.target.key };
    refreshDescriptor();
    return render();
  }
  if (intent.type === "clearSelection") { state.selection = null; refreshDescriptor(); return render(); }
  if (intent.type === "edit") {
    // An app would forward intent.payload unchanged to featureEdits.apply. This demo has no backend.
    $("demo-note").textContent = `Edit logged for action "${intent.payload.action}". Not applied: this demo has no feature-edit backend.`;
  }
}

function log(intent) {
  state.log.unshift(JSON.stringify(intent));
  state.log.length = Math.min(state.log.length, 30);
  $("demo-log").innerHTML = state.log.map((line) => `<li><code>${esc(line)}</code></li>`).join("");
}

// ---- render --------------------------------------------------------------------------------------

let last = null;
function render(force = false) {
  const host = $("panel");
  const html = renderFeatureReviewPanel(vm());
  if (!force && html === last) return;
  const active = document.activeElement;
  const fk = host.contains(active) ? active.getAttribute("data-fk") : null;
  host.innerHTML = html;
  last = html;
  if (fk) host.querySelector(`[data-fk="${CSS.escape(fk)}"]`)?.focus();
}

async function start() {
  try {
    const response = await fetch("plate.feature-catalog.json");
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    real = await response.json();
  } catch (error) {
    $("panel").innerHTML = `<p class="demo-error">plate.feature-catalog.json could not be loaded (${esc(error.message)}). Copy the frozen catalog into this folder; see README.md.</p>`;
    return;
  }
  refreshDescriptor();
  bindFeatureReviewPanel($("panel"), onIntent);
  $("knob-synthetic").addEventListener("change", (e) => { state.synthetic = e.target.checked; state.selection = null; refreshDescriptor(); render(); });
  $("knob-rerun").addEventListener("change", (e) => { state.rerunOffered = e.target.checked; render(); });
  $("knob-result").addEventListener("change", (e) => {
    state.edits = { ...state.edits, result: RESULT_EXAMPLES[e.target.value] };
    $("demo-note").textContent = e.target.value === "none" ? "" : "Showing a SYNTHETIC apply() result example. No backend ran and nothing was saved.";
    render();
  });
  // Replaces the panel's HTML like an unrelated progress tick would; drafts come back from view state.
  $("knob-rerender").addEventListener("click", () => render(true));
  render();
}
start();
