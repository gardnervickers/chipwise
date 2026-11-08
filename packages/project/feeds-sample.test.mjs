import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ProjectStore, effectiveValue, setOverride, resetOverride } from "./index.js";
import { createFeedsSampleProject, resolveFeedsSamplePlan } from "./feeds-sample.js";
import { createDetectedProject, resolveDetectedPlan } from "./detector-adapter.js";

const read = (path) => JSON.parse(readFileSync(new URL(`../../${path}`, import.meta.url), "utf8"));
function inputs() {
  const analysis = read("tests/fixtures/plate.analysis.json");
  return {
    source: { filename: "plate.step", contentHash: `sha256:${analysis.binding.source_sha256}`, selectedPart: String(analysis.binding.part) },
    analysis, plan: read("tests/fixtures/rust-golden/plate.plan.json"),
    sample: read("tests/fixtures/browser-cam/feeds-vise-plate.json"),
    baseSample: read("tests/fixtures/browser-cam/vise-plate.json"),
    profiles: read("tests/fixtures/browser-cam/feeds-vise-profiles.json"),
  };
}
const resolve = (store, bindings) => resolveFeedsSamplePlan(store.document, bindings, store.beginGeneration());
const find = (store, kind) => store.document.operations.find((operation) => effectiveValue(operation, "kind")?.value === kind);

test("opt-in sample saves all immutable model inputs and rebinds the exact canonical fixture scene after reopen", () => {
  const input = inputs();
  const { store, bindings } = createFeedsSampleProject(input);
  const plan = resolve(store, bindings);
  assert.deepEqual(plan.setups[0].fixtures, input.baseSample.setup.fixtures);
  assert.equal(plan.setups[0].operations.length, 4);
  assert.equal(find(store, "roughing").enabled, false);
  assert.match(effectiveValue(find(store, "roughing"), "disabledReason").value, /instantaneous entry/);
  for (const operation of plan.setups[0].operations) {
    assert.equal(operation.feeds.profiles.machine.name, "illustrative-portable-0746kw");
    assert.equal(operation.feeds.profiles.tool.tool_id, operation.toolId);
    assert.equal(operation.feeds.profile_binding.illustrative, true);
    assert.equal(operation.feed_mm_min, undefined);
    assert.equal(operation.spindle_rpm, undefined);
  }
  const reopened = ProjectStore.open(store.save());
  assert.deepEqual(resolve(reopened, bindings), plan);
  assert.equal(reopened.fingerprint, store.fingerprint);
  const before = store.fingerprint;
  store.transact("Change illustrative material assumption", (draft) => {
    draft.snapshots.profiles.find((profile) => profile.id === "illustrative-feeds-inputs").values.profiles.material.unit_power_kw_per_cm3_min *= 1.01;
  });
  assert.notEqual(store.fingerprint, before);
});

test("tool changes select current geometry/profile; user overrides persist and reset restores recalculation", () => {
  const { store, bindings } = createFeedsSampleProject(inputs());
  const id = find(store, "facing").id;
  store.transact("Select smaller sample tool and intentional feed", (draft) => {
    const operation = draft.operations.find((operation) => operation.id === id);
    setOverride(operation, "toolId", "em3");
    setOverride(operation, "feed_mm_min", 100);
  });
  let resolved = resolve(store, bindings).setups[0].operations.find((operation) => operation.id === id);
  assert.equal(resolved.feeds.profiles.tool.diameter_mm, 3);
  assert.equal(resolved.feed_mm_min, 100);
  assert.equal(resolved.fieldOrigins.feed_mm_min, "user");
  store.transact("Reset feed to automatic", (draft) => resetOverride(draft.operations.find((operation) => operation.id === id), "feed_mm_min"));
  resolved = resolve(store, bindings).setups[0].operations.find((operation) => operation.id === id);
  assert.equal(resolved.feed_mm_min, undefined);
  assert.equal(resolved.feeds.profiles.tool.tool_id, "em3");
  store.transact("Reset selected tool", (draft) => resetOverride(draft.operations.find((operation) => operation.id === id), "toolId"));
  assert.equal(resolve(store, bindings).setups[0].operations.find((operation) => operation.id === id).feeds.profiles.tool.tool_id, "em6");
});

test("missing or mismatched frozen inputs refuse binding instead of becoming a static machine-aware fallback", () => {
  const { store, bindings } = createFeedsSampleProject(inputs());
  store.transact("Unknown tool profile", (draft) => setOverride(draft.operations[0], "toolId", "not-configured"));
  assert.throws(() => resolve(store, bindings), /no frozen feeds profile/);
  store.undo();
  store.transact("Different tool stickout", (draft) => { draft.snapshots.tools.find((tool) => tool.id === "em6").stickout += 1; });
  assert.throws(() => resolve(store, bindings), /stickout differs/);
});

test("bore override reference stays explicit and old default library sample remains unchanged", () => {
  const input = inputs();
  const { store, bindings } = createFeedsSampleProject(input);
  store.transact("Explicit bore feed", (draft) => {
    const operation = draft.operations.find((operation) => effectiveValue(operation, "diameter")?.value === 8);
    setOverride(operation, "toolId", "em6"); // native automatic bore model must refuse this edit
    setOverride(operation, "feed_mm_min", 100);
  });
  const bore = resolve(store, bindings).setups[0].operations.find((operation) => operation.diameter === 8);
  assert.equal(bore.feeds.path_feed_reference, "peripheral_contour_xy");
  assert.equal(bore.feed_reference, undefined); // native boundary must refuse ambiguity
  const legacy = createDetectedProject({ ...input, sample: input.baseSample, library: read("examples/tools.example.json") });
  assert(resolveDetectedPlan(legacy.store.document, legacy.bindings, legacy.store.beginGeneration()).setups[0].operations.every((operation) => operation.feeds === undefined));
});
