// Remembered tool picks (toolRefs) stay as they are through every ordinary choice of library or
// machine, and stop planning until you explicitly let step2cam pick again for the stale ones.
// The real app.js (harness.mjs) and the REAL profile-store.js beside it, with the CONTRACT MOCK
// screens (profile-host-components-mock.mjs) standing in for the Machines screen's choices.
// Fake DOM and fake worker: no native planner, no browser.
import { test } from "node:test";
import assert from "node:assert/strict";
import { openPage, answer, refusal, settle, until, held, OPS } from "./harness.mjs";
import { mounts, realScreens } from "./profile-host-components-mock.mjs";
import { validateProfileSnapshot } from "../profile-store.js";

const keptProfile = (page) => {
  const key = [...page.storage.keys()].find((k) => k.startsWith("chipwise-job-profile:"));
  return key ? JSON.parse(page.storage.get(key)).selection : null;
};
const action = (page, name) => page.$("profile-status").querySelectorAll("[data-profile-action]").find((b) => b.dataset.profileAction === name);
const sentAfter = async (page, count, what) => { await until(() => page.sent.length > count, what); return page.last; };
const PLAN = { top: [OPS.roughing, OPS.h1, OPS.h2] };
// Tools of the seed library that the harness answer also lists, so the inspector can show them.
const A_TOOLS = { "top-1-roughing": { tool: "em6" }, "top-2-holes": { tool: "drill5" }, "top-3-holes": { tool: "em3" } };

// plate.step planned with library A (the seed) and its tools remembered; a copy B in the store.
async function eligibleA() {
  realScreens.mount = null;
  const page = await openPage({ profiles: "actual-store" });
  page.reply(page.last, answer({ setups: PLAN, settings: A_TOOLS }));
  await settle();
  page.$("open-tools").fire("click");
  const store = mounts.at(-1).options.store;
  page.$("manager-back").fire("click");
  const a = store.state.selection.libraryId;
  const b = store.copyLibrary(a, { name: "Library B" });
  page.reply(await sentAfter(page, 1, "the re-plan after the copy"), answer({ setups: PLAN, settings: A_TOOLS, tag: "a" }));
  await settle();
  const refs = keptProfile(page).toolRefs;
  assert.deepEqual(refs.map((r) => [r.libraryId, r.toolId]), [[a, "em6"], [a, "drill5"], [a, "em3"]]);
  return { page, store, a, b, refs };
}
function chooseOnMachines(page, change) {
  page.$("open-machine").fire("click");
  const screen = mounts.at(-1);
  screen.options.onContextChange(change(structuredClone(screen.contexts.at(-1).selection)));
  page.$("manager-back").fire("click");
}

test("an eligible plan's picks survive choosing library B for the whole job: no plan, no G-code, until you let them be picked again", async () => {
  const { page, a, b } = await eligibleA();
  // Your own values: a numeric change and a tool of your choice, with their history.
  page.editOperation("top-2-holes", "stepdown_mm", 0.4);
  page.reply(page.last, answer({ setups: PLAN, settings: { ...A_TOOLS, "top-2-holes": { tool: "drill5", stepdown_mm: 0.4 } }, tag: "mine" }));
  await settle();
  page.stage("operations");
  page.select("top-1-roughing");
  const pick = page.input("[data-tool]");
  pick.value = "em3";
  pick.fire("change");
  page.reply(page.last, answer({ setups: PLAN, settings: { ...A_TOOLS, "top-1-roughing": { tool: "em3" }, "top-2-holes": { tool: "drill5", stepdown_mm: 0.4 } }, tag: "mine2" }));
  await settle();
  const kept = keptProfile(page).toolRefs;
  const changes = structuredClone(page.storedJob().operations);
  const count = page.sent.length;

  chooseOnMachines(page, (sel) => ({ ...sel, libraryId: b.id }));
  await settle();
  assert.equal(keptProfile(page).libraryId, b.id);
  assert.deepEqual(keptProfile(page).toolRefs, kept);  // verbatim: same tuples, same order
  assert.equal(page.sent.length, count);  // no CAM request
  assert.equal(await page.save("top"), null);  // no G-code
  assert.match(page.text("profile-status"), /references a removed tool or a different library/);
  assert.match(page.text("profile-status"), /Pick tools again from Library B for 3 operations/);
  assert.deepEqual(page.storedJob().operations, changes);

  // Choosing back to A resolves them again as they were.
  chooseOnMachines(page, (sel) => ({ ...sel, libraryId: a }));
  const back = await sentAfter(page, count, "the re-plan back on A");
  assert.deepEqual(page.profileOf(back).selection.toolRefs, kept);
  page.reply(back, answer({ setups: PLAN, settings: { ...A_TOOLS, "top-1-roughing": { tool: "em3" }, "top-2-holes": { tool: "drill5", stepdown_mm: 0.4 } }, tag: "back" }));
  await settle();

  // B again, and the explicit recovery: only the stale picks go; your changes and history stay.
  const n = page.sent.length;
  chooseOnMachines(page, (sel) => ({ ...sel, libraryId: b.id }));
  await settle();
  assert.equal(page.sent.length, n);
  action(page, "repick").fire("click");
  const replan = await sentAfter(page, n, "the re-plan after the explicit recovery");
  const used = page.profileOf(replan);
  assert.deepEqual(used.selection.toolRefs, []);
  assert.equal(used.selection.libraryId, b.id);
  assert.equal((await validateProfileSnapshot(used)).id, used.id);
  assert.deepEqual(replan.overrides, { "top-1-roughing": { tool: "em3" }, "top-2-holes": { stepdown_mm: 0.4 } });
  assert.deepEqual(page.storedJob().operations, changes);
  // Your tool, which is not in B, stays yours, shown and refused until you change or reset it.
  page.reply(replan, refusal("top-1-roughing", "tool em3 is not in the setup's library", { setups: PLAN, requested: { "top-1-roughing": { kind: "roughing", tool: "em3" } } }));
  await settle();
  assert.equal(await page.save("top"), null);
  page.stage("operations");
  page.select("top-1-roughing");
  assert.match(page.inspector().html, /data-reset="tool"/);
  assert.deepEqual(keptProfile(page).toolRefs, []);  // an ineligible answer remembers nothing
  page.$("undo").fire("click");  // the history is there: undo takes back your tool
  assert.deepEqual(page.last.overrides, { "top-2-holes": { stepdown_mm: 0.4 } });
});

test("following a new global default library keeps the picks and stops; a machine or work offset change alone plans", async () => {
  const { page, store, b, refs } = await eligibleA();
  const count = page.sent.length;
  chooseOnMachines(page, (sel) => ({ ...sel, setups: { top: { work_offset: 2 } } }));
  const offset = await sentAfter(page, count, "the re-plan for the work offset");
  assert.deepEqual(page.profileOf(offset).selection.toolRefs, refs);
  page.reply(offset, answer({ setups: PLAN, settings: A_TOOLS, tag: "g55" }));
  await settle();
  assert.deepEqual(keptProfile(page).toolRefs, refs);

  const n = page.sent.length;
  store.select({ libraryId: b.id, machineId: store.state.selection.machineId });
  await settle();
  assert.equal(keptProfile(page).libraryId, b.id);
  assert.deepEqual(keptProfile(page).toolRefs, refs);
  assert.deepEqual(keptProfile(page).setups, { top: { work_offset: 2 } });
  assert.equal(page.sent.length, n);
  assert.equal(await page.save("top"), null);
  action(page, "repick").fire("click");
  const replan = await sentAfter(page, n, "the re-plan after the recovery");
  assert.deepEqual(page.profileOf(replan).selection.toolRefs, []);
});

test("a choice of library made while the file is read keeps the file's picks; the load waits for the explicit recovery", async () => {
  const { page, b, refs } = await eligibleA();
  const slow = held("plate.step", "ISO-10303-21; plate");
  const count = page.sent.length;
  page.choose(slow.file);
  chooseOnMachines(page, (sel) => ({ ...sel, libraryId: b.id }));
  slow.release();
  await settle();
  assert.equal(page.sent.length, count);  // the load waits: nothing is planned with other tools
  assert.equal(keptProfile(page).libraryId, b.id);
  assert.deepEqual(keptProfile(page).toolRefs, refs);
  assert.match(page.text("profile-status"), /references a removed tool or a different library/);
  action(page, "repick").fire("click");
  const load = await sentAfter(page, count, "the load");
  assert.ok(load.bytes);
  assert.deepEqual(page.profileOf(load).selection.toolRefs, []);
  assert.equal(page.profileOf(load).selection.libraryId, b.id);
});

test("a job file's picks are taken as they are, resolved or not", async () => {
  const { page, b, refs } = await eligibleA();
  const count = page.sent.length;
  const profile = { libraryId: b.id, machineId: keptProfile(page).machineId, setups: {}, toolRefs: refs };
  page.choose(new File([JSON.stringify({ format: "chipwise-job", version: 1, setup: {}, operations: {}, profile })], "plate.job.json"));
  await settle();
  assert.deepEqual(keptProfile(page), profile);
  assert.equal(page.sent.length, count);
  assert.equal(await page.save("top"), null);
  page.$("save-job").fire("click");
  assert.deepEqual(JSON.parse(await page.downloads.at(-1).blob.text()).profile, profile);
});
