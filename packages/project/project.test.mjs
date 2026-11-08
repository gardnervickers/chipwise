import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  ProjectStore, assertReadyToGenerate, clearOverride, createFeature,
  createFixture, createGeometryReference, createOperation, createProject, createRegion,
  createSetup, effectiveValue, generationIssues, openProject, projectFingerprint,
  reconcileDetection, resetOverride, resolvedPlan, serializeProject, setOverride,
} from "./index.js";
import { fixturesForSetup } from "./sample-vise.js";

const source = { filename: "bracket.step", contentHash: "sha256:original", selectedPart: "part:bracket" };
function fixture() {
  const document = createProject({ id: "project-fixture", source });
  document.values.part = { auto: { min: [0, 0, 0], max: [20, 10, 5] } };
  document.features.push(createFeature({ id: "feature-hole", origin: "detected", sourceKey: "hole:geometry-A", geometry: createGeometryReference(source, { entityKeys: ["holes:7"], signature: "cylinder-A" }), values: { kind: { auto: "hole" }, diameter: { auto: 5 } } }));
  document.setups.push(createSetup({ id: "setup-top", values: { stock: { user: { min: [0, 0, -5], max: [20, 10, 0] } }, zero: { auto: "stock" } } }));
  document.operations.push(createOperation({ id: "operation-drill", origin: "detected", sourceKey: "drill:geometry-A", setupId: "setup-top", featureIds: ["feature-hole"], values: { kind: { auto: "drilling" }, rpm: { auto: 1000 } } }));
  return document;
}
const candidate = (overrides = {}) => ({ id: "holes:91", sourceKey: "hole:geometry-A", geometry: createGeometryReference(source, { entityKeys: ["holes:91"], signature: "cylinder-A" }), automatic: { kind: "hole", diameter: 6 }, ...overrides });

test("roundtrip retains durable identity, source/part, frames, snapshots, and explicit null", () => {
  const document = fixture();
  document.snapshots = { profiles: [{ id: "desktop", spindle: 10000 }], tools: [{ id: "drill-5", diameter: 5 }], material: { id: "6061", hardness: null } };
  setOverride(document.operations[0], "rpm", null);
  const reopened = openProject(serializeProject(document));
  assert.deepEqual(reopened, document);
  assert.deepEqual(effectiveValue(reopened.operations[0], "rpm"), { value: null, origin: "user" });
  assert.equal(reopened.source.contentHash, reopened.features[0].geometry.sourceHash);
});

test("user, tool, auto precedence preserves null and reset removes both override layers", () => {
  const operation = fixture().operations[0];
  setOverride(operation, "rpm", 2000, "tool");
  setOverride(operation, "rpm", null);
  assert.deepEqual(effectiveValue(operation, "rpm"), { value: null, origin: "user" });
  clearOverride(operation, "rpm");
  assert.deepEqual(effectiveValue(operation, "rpm"), { value: 2000, origin: "tool" });
  resetOverride(operation, "rpm");
  assert.deepEqual(effectiveValue(operation, "rpm"), { value: 1000, origin: "auto" });
  resetOverride(operation, "absent");
  assert.equal(effectiveValue(operation, "absent"), null);
});

test("one transaction is atomic, undo/redo are monotonic, and operation order is intent", () => {
  const store = new ProjectStore(fixture());
  const original = store.fingerprint;
  assert.throws(() => store.transact("bad", (draft) => { draft.units = "inch"; }), /millimeters/);
  assert.equal(store.revision, 0);
  assert.equal(store.canUndo, false);
  store.transact("two changes", (draft) => {
    setOverride(draft.operations[0], "rpm", 2500);
    draft.operations.push(createOperation({ id: "operation-finish", setupId: "setup-top", featureIds: ["feature-hole"] }));
  });
  assert.equal(store.revision, 1);
  assert.equal(store.undo(), true);
  assert.equal(store.revision, 2);
  assert.equal(store.fingerprint, original);
  assert.equal(store.redo(), true);
  assert.equal(store.revision, 3);
  const beforeReorder = store.fingerprint;
  store.transact("reorder", (draft) => draft.operations.reverse());
  assert.equal(store.revision, 4);
  assert.notEqual(store.fingerprint, beforeReorder);
  assert.deepEqual(resolvedPlan(store.document).setups[0].operations.map((op) => op.id), ["operation-finish", "operation-drill"]);
  assert.throws(() => store.document.operations.push({}), TypeError);
});

test("regeneration preserves user corrections and ids despite detector renumbering", () => {
  const document = fixture();
  setOverride(document.features[0], "diameter", 5.25);
  setOverride(document.operations[0], "rpm", 1800);
  document.operations[0].featureIds = ["feature-hole"];
  document.operations[0].enabled = false;
  reconcileDetection(document, {
    features: [candidate()],
    operations: [{ id: "op-999", sourceKey: "drill:geometry-A", setupId: "renumbered-wrong-setup", featureIds: ["wrong-feature"], enabled: true, automatic: { kind: "drilling", rpm: 1300 } }],
  });
  assert.equal(document.features[0].id, "feature-hole");
  assert.equal(document.operations[0].id, "operation-drill");
  assert.deepEqual(document.features[0].geometry.entityKeys, ["holes:91"]);
  assert.deepEqual(effectiveValue(document.features[0], "diameter"), { value: 5.25, origin: "user" });
  assert.deepEqual(effectiveValue(document.operations[0], "rpm"), { value: 1800, origin: "user" });
  assert.equal(document.operations[0].setupId, "setup-top");
  assert.deepEqual(document.operations[0].featureIds, ["feature-hole"]);
  assert.equal(document.operations[0].enabled, false);
  document.operations[0].enabled = true;
  const resolved = resolvedPlan(document).setups[0].operations[0];
  assert.equal(resolved.featureDefinitions[0].diameter, 5.25);
  assert.equal(resolved.featureDefinitions[0].fieldOrigins.diameter, "user");
  assert.equal(resolved.fieldOrigins.rpm, "user");
});

test("failed/removed generated operations remain editable and persisted", () => {
  const document = fixture();
  setOverride(document.operations[0], "rpm", 1800);
  reconcileDetection(document, { features: [], operations: [] });
  assert.equal(document.operations.length, 1);
  assert.equal(document.operations[0].detectionStatus, "missing");
  assert.equal(document.features[0].geometry.resolution.status, "missing");
  assert.throws(() => assertReadyToGenerate(document), /unresolved targets/);
  assert.deepEqual(openProject(serializeProject(document)), document);
});

test("ambiguous geometry is retained and blocked rather than bound arbitrarily", () => {
  const document = fixture();
  reconcileDetection(document, { features: [candidate({ sourceKey: "new-A" }), candidate({ id: "holes:92", sourceKey: "new-B" })] });
  assert.equal(document.features.length, 1);
  assert.equal(document.features[0].id, "feature-hole");
  assert.equal(document.features[0].geometry.resolution.status, "ambiguous");
  assert.deepEqual(document.features[0].geometry.resolution.candidates, ["new-A", "new-B"]);
  assert.throws(() => resolvedPlan(document), /ambiguous/);
});

test("authored manual regions survive empty detections and carry complete geometry into plans", () => {
  const document = fixture();
  const definition = { kind: "polygon", units: "mm", space: "setup", setupId: "setup-top", outer: [[0, 0], [2, 0], [2, 2]], holes: [] };
  document.regions.push(createRegion({ id: "region-manual", geometry: createGeometryReference(source, { selection: "manual", definition }) }));
  document.operations[0].featureIds = [];
  document.operations[0].regionIds = ["region-manual"];
  reconcileDetection(document, { regions: [] });
  assert.equal(document.regions[0].geometry.resolution.status, "resolved");
  assert.deepEqual(resolvedPlan(document).setups[0].operations[0].regions[0].geometry.definition, definition);
});

test("shared native/browser fixture has the same fingerprint and sole-source fixture geometry", () => {
  const document = openProject(readFileSync(new URL("./example-project.json", import.meta.url), "utf8"));
  const expected = readFileSync(new URL("./example-project.fingerprint.txt", import.meta.url), "utf8").trim();
  assert.equal(projectFingerprint(document), expected);
  assert.deepEqual(fixturesForSetup(document.setups[0]), document.setups[0].fixtures);
  assert.deepEqual(resolvedPlan(document).setups[0].fixtures, document.setups[0].fixtures);
  assert.equal(document.source.selectedPart, "0");
  // This contract fixture deliberately retains high jaws. Readiness is not a
  // collision-clear result; the runtime must check the actual modeled solids.
  assert.equal(document.setups[0].fixtures[1].frame.origin[2] + document.setups[0].fixtures[1].shape.size[2] / 2, 2);
});

test("fixture dimensions/pose are authoritative, undoable, persisted, and invalidate async checks", () => {
  const document = fixture();
  document.setups[0].fixtures.push(createFixture({ id: "vise-fixed", name: "Fixed jaw", role: "jaw", size: [30, 10, 15] }));
  const store = new ProjectStore(document);
  const initial = store.fingerprint;
  const old = store.beginGeneration();
  store.transact("move jaw", (draft) => { draft.setups[0].fixtures[0].frame.origin[1] = 20; });
  assert.notEqual(store.fingerprint, initial);
  assert.equal(store.acceptGeneration(old, { status: "success", collision: "clear" }), false);
  assert.equal(ProjectStore.open(store.save()).document.setups[0].fixtures[0].frame.origin[1], 20);
  store.undo();
  assert.equal(store.fingerprint, initial);
  assert.equal(store.document.setups[0].fixtures[0].id, "vise-fixed");
  assert.throws(() => store.transact("bad dimension", (draft) => { draft.setups[0].fixtures[0].shape.size[0] = 0; }), /positive/);
  assert.equal(store.document.setups[0].fixtures[0].shape.size[0], 30);
});

test("unsupported fixture tilt remains editable but blocks enabled generation", () => {
  const document = fixture();
  const frame = { origin: [0, 0, 0], xAxis: [1, 0, 0], yAxis: [0, 0, 1], zAxis: [0, -1, 0] };
  document.setups[0].fixtures.push(createFixture({ id: "tilted-jaw", size: [20, 5, 10], frame }));
  assert.equal(openProject(serializeProject(document)).setups[0].fixtures[0].id, "tilted-jaw");
  assert(generationIssues(document).some((issue) => issue.entityId === "tilted-jaw" && issue.reason.includes("tilted")));
  assert.throws(() => resolvedPlan(document), /tilted fixture/);
});

test("reopening is atomic and invalidates work even for same-revision projects", () => {
  const store = new ProjectStore(fixture());
  const old = store.beginGeneration("same-request");
  const saved = store.save();
  assert.throws(() => store.reopen("{ truncated"), SyntaxError);
  assert.equal(store.revision, 0);
  assert.equal(store.acceptGeneration(old, { status: "success", geometry: { positions: new Float32Array([1, 2, 3]) } }), true);
  const next = store.beginGeneration("same-request");
  store.reopen(saved);
  assert.equal(store.revision, 1);
  assert.equal(store.acceptGeneration(next, { status: "failure" }), false);
  assert.equal(store.generated, null);
  assert.equal(store.canUndo, false);
});

test("manual source selections rebind by unique signature while retaining original source identity", () => {
  const document = fixture();
  document.features[0].geometry.selection = "manual";
  document.source.contentHash = "sha256:replacement";
  const replacement = { ...document.source };
  reconcileDetection(document, { features: [candidate({ sourceKey: "new-hole", geometry: createGeometryReference(replacement, { entityKeys: ["holes:2"], signature: "cylinder-A" }) })] });
  const geometry = document.features[0].geometry;
  assert.equal(geometry.sourceHash, "sha256:original");
  assert.deepEqual(geometry.entityKeys, ["holes:7"]);
  assert.equal(geometry.resolution.sourceHash, "sha256:replacement");
  assert.deepEqual(geometry.resolution.entityKeys, ["holes:2"]);
  assertReadyToGenerate(document);
});

test("many-to-many relationships and dangling targets are inspectable but unresolved enabled ops refuse generation", () => {
  const document = fixture();
  document.operations.push(createOperation({ id: "operation-ream", setupId: "setup-top", featureIds: ["feature-hole", "missing-feature"] }));
  assert.equal(openProject(serializeProject(document)).operations.length, 2);
  assert(generationIssues(document).some((issue) => issue.entityId === "missing-feature"));
  document.operations[1].enabled = false;
  assertReadyToGenerate(document);
});

test("source part, ordered intent and profile snapshots enter fingerprints; revision and project id do not", () => {
  const document = fixture();
  const initial = projectFingerprint(document);
  document.revision = 100;
  document.id = "another-project";
  assert.equal(projectFingerprint(document), initial);
  document.source.selectedPart = "part:other";
  assert.notEqual(projectFingerprint(document), initial);
  document.source.selectedPart = source.selectedPart;
  document.snapshots.tools.push({ id: "drill", rpm: 1500 });
  assert.notEqual(projectFingerprint(document), initial);
});

test("stale successes AND failures, superseded jobs, undo, and same-revision reopen are rejected", () => {
  const store = new ProjectStore(fixture());
  const old = store.beginGeneration("reused-request");
  store.transact("speed", (draft) => setOverride(draft.operations[0], "rpm", 2000));
  assert.equal(store.acceptGeneration(old, { status: "failure", message: "old" }), false);
  assert.equal(store.acceptGeneration(old, { status: "success", jobs: [] }), false);
  store.undo();
  assert.equal(store.acceptGeneration(old, { status: "success" }), false);
  const active = store.beginGeneration("reused-request");
  const reopened = ProjectStore.open(store.save());
  const reopenedStamp = reopened.beginGeneration("reused-request");
  assert.equal(reopenedStamp.projectRevision, active.projectRevision);
  assert.equal(reopenedStamp.projectFingerprint, active.projectFingerprint);
  assert.equal(reopened.acceptGeneration(active, { status: "failure" }), false);
  assert.equal(reopened.acceptGeneration(reopenedStamp, { status: "success", jobs: [{ id: "job" }] }), true);
  assert.equal(reopened.acceptGeneration(reopenedStamp, { status: "failure" }), false);
  assert.equal(JSON.parse(reopened.save()).generated, undefined);
  assert.equal(JSON.parse(reopened.save()).operations[0].id, "operation-drill");
});

test("only explicit schema migrations load; generated plans never masquerade as authority", () => {
  const legacy = fixture();
  legacy.schemaVersion = 0;
  legacy.source.hash = legacy.source.contentHash;
  delete legacy.source.contentHash;
  delete legacy.operations[0].detectionStatus;
  assert.equal(openProject(legacy).source.contentHash, source.contentHash);
  assert.equal(openProject(legacy).operations[0].id, "operation-drill");
  assert.throws(() => openProject({ ...fixture(), schemaVersion: 42 }), /Unsupported project schema/);
  assert.throws(() => openProject({ format: "specify-cam-plan", setups: [] }), /Unsupported project schema/);
  assert.throws(() => openProject({ ...fixture(), generated: {} }), /non-authoritative/);
  const bad = fixture();
  bad.operations[0].values.mesh = { auto: { positions: [0, 0, 0] } };
  assert.throws(() => serializeProject(bad), /generated output/);
  delete bad.operations[0].values.mesh;
  bad.operations[0].values.surface_error_mm = { user: 0 };
  assert.throws(() => serializeProject(bad), /generated output/);
});

test("safe sample fixture helper consumes authoritative solids without making visual geometry", () => {
  const sample = JSON.parse(readFileSync(new URL("../../tests/fixtures/browser-cam/vise-plate.json", import.meta.url), "utf8"));
  assert.deepEqual(fixturesForSetup(sample.setup), sample.setup.fixtures);
  assert.equal(sample.setup.fixtures[0].id, "vise-fixed-jaw");
  assert.equal(sample.setup.fixtures[0].frame.origin[2] + sample.setup.fixtures[0].shape.size[2] / 2, -4);
});

test("legacy resolved plans preserve required setup metadata and fresh derived inputs without saving them", () => {
  const document = fixture();
  const inputStamp = new ProjectStore(document).beginGeneration();
  const inputs = { inputStamp, operationInputs: { "operation-drill": { positions: [0, 0, 0], indices: [0] } }, planMetadata: { warnings: ["fresh warning"] } };
  const plan = resolvedPlan(document, inputs);
  assert.equal(plan.format, "specify-cam-plan");
  assert.deepEqual(plan.part, { min: [0, 0, 0], max: [20, 10, 5] });
  assert.deepEqual(plan.setups[0].stock, { min: [0, 0, -5], max: [20, 10, 0] });
  assert.deepEqual(plan.setups[0].operations[0].features, ["holes:7"]);
  assert.deepEqual(plan.setups[0].operations[0].featureIds, ["feature-hole"]);
  assert.deepEqual(plan.warnings, ["fresh warning"]);
  assert.equal(serializeProject(document).includes("positions"), false);
  setOverride(document.operations[0], "depth", 2);
  assert.throws(() => resolvedPlan(document, inputs), /does not match current/);
  const fresh = new ProjectStore(document).beginGeneration();
  assert.throws(() => resolvedPlan(document, { inputStamp: fresh, operationInputs: { "operation-drill": { depth: 99, tool: "old" } } }), /may contain only/);
  assert.equal(resolvedPlan(document).setups[0].operations[0].depth, 2);
});
