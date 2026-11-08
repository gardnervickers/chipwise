import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ProjectStore, effectiveValue, setOverride } from "./index.js";
import { adoptDetectedPlan, createDetectedProject, libraryFromProject, resolveDetectedPlan } from "./detector-adapter.js";

const read = (path) => JSON.parse(readFileSync(new URL(`../../${path}`, import.meta.url), "utf8"));
function inputs() {
  const analysis = read("tests/fixtures/plate.analysis.json");
  return {
    source: { filename: "plate.step", contentHash: `sha256:${analysis.binding.source_sha256}`, selectedPart: String(analysis.binding.part) },
    analysis, plan: read("tests/fixtures/rust-golden/plate.plan.json"),
    library: read("examples/tools.example.json"), sample: read("tests/fixtures/browser-cam/vise-plate.json"),
  };
}
const kind = (operation) => effectiveValue(operation, "kind")?.value;

test("canonical detector->project->tool repair->resolve preserves all current geometry and fixture solids", () => {
  const input = inputs();
  const { store, bindings } = createDetectedProject(input);
  assert.equal(store.document.features.length, input.analysis.features.length);
  assert.equal(store.document.operations.length, input.plan.setups[0].operations.length);
  store.transact("Choose the facing tool", (draft) => setOverride(draft.operations.find((operation) => kind(operation) === "facing"), "toolId", "em6"));
  const stamp = store.beginGeneration();
  const plan = resolveDetectedPlan(store.document, bindings, stamp);
  assert.deepEqual(plan.setups[0].fixtures, input.sample.setup.fixtures);
  assert.equal(plan.setups[0].operations.find((operation) => operation.kind === "facing").toolId, "em6");
  const roughing = plan.setups[0].operations.find((operation) => operation.kind === "roughing");
  assert.deepEqual(roughing.positions, input.plan.setups[0].operations.find((operation) => operation.kind === "roughing").positions);
  assert.equal(store.save().includes('"positions"'), false);
  assert.deepEqual(libraryFromProject(store.document), { ...input.library, fixture_clearance_mm: 2 });
  const reopened = ProjectStore.open(store.save());
  const reopenedPlan = resolveDetectedPlan(reopened.document, bindings, reopened.beginGeneration());
  assert.deepEqual(reopenedPlan, plan);
});

test("fresh detection preserves edited tool, fixture dimensions and durable identities after feature renumbering", () => {
  const input = inputs();
  const { store } = createDetectedProject(input);
  store.transact("Correct tool and jaw", (draft) => {
    setOverride(draft.operations.find((operation) => kind(operation) === "facing"), "toolId", "em6");
    draft.setups[0].fixtures[0].shape.size[0] = 121;
  });
  const ids = store.document.features.map((feature) => feature.id);
  const operationIds = store.document.operations.map((operation) => operation.id);
  const remap = new Map(input.analysis.features.map((feature, index) => [feature.id, `renumbered:${100 + index}`]));
  for (const feature of input.analysis.features) feature.id = remap.get(feature.id);
  for (const setup of input.plan.setups) for (const operation of setup.operations) if (operation.features) operation.features = operation.features.map((id) => remap.get(id));
  const inputStamp = store.beginGeneration();
  const bindings = adoptDetectedPlan(store, { ...input, inputStamp });
  assert.deepEqual(store.document.features.map((feature) => feature.id), ids);
  assert.deepEqual(store.document.operations.map((operation) => operation.id), operationIds);
  assert.equal(store.document.setups[0].fixtures[0].shape.size[0], 121);
  assert.equal(effectiveValue(store.document.operations.find((operation) => kind(operation) === "facing"), "toolId").value, "em6");
  assert(resolveDetectedPlan(store.document, bindings, store.beginGeneration()).setups[0].operations.length > 0);
});

test("source/part/frame mismatches, stale adoption and missing roughing meshes refuse explicitly", () => {
  const input = inputs();
  assert.throws(() => createDetectedProject({ ...input, source: { ...input.source, selectedPart: "another-part" } }), /selected part/);
  const { store, bindings } = createDetectedProject(input);
  const oldStamp = store.beginGeneration();
  store.transact("Tool", (draft) => setOverride(draft.operations[0], "toolId", "em6"));
  assert.throws(() => adoptDetectedPlan(store, { ...input, inputStamp: oldStamp }), /current project input stamp/);
  const missing = structuredClone(bindings);
  delete missing.geometry.find((binding) => Object.hasOwn(binding.derived, "positions")).derived.positions;
  assert.throws(() => resolveDetectedPlan(store.document, missing, store.beginGeneration()), /fresh roughing mesh/);
  store.transact("Origin", (draft) => { draft.setups[0].frame.origin[0] += 1; });
  assert.throws(() => resolveDetectedPlan(store.document, bindings, store.beginGeneration()), /frame changed/);
});

test("generated authoring plans cannot be re-adopted as detected authority", () => {
  const input = inputs();
  const { store, bindings } = createDetectedProject(input);
  const plan = resolveDetectedPlan(store.document, bindings, store.beginGeneration());
  assert.throws(() => adoptDetectedPlan(store, { ...input, plan, inputStamp: store.beginGeneration() }), /Detector plan|fresh detector/);
});
