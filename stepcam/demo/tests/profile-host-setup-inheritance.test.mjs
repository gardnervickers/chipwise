// A setup's own choice may name only some of its library, machine and work offset; the side it
// does not name is the whole job's. The page keeps the choice as made and fills in the absent
// ids only on the copy the snapshot is made from. The real app.js (harness.mjs) and the REAL
// profile-store.js (whose snapshot needs both ids for every setup), with the CONTRACT MOCK
// screens (profile-host-components-mock.mjs) standing in for the Machines screen's choices.
// Fake DOM and fake worker: the native G54/G55 programs are not made here.
import { test } from "node:test";
import assert from "node:assert/strict";
import { openPage, answer, settle, until, OPS, PLATE } from "./harness.mjs";
import { mounts, realScreens } from "./profile-host-components-mock.mjs";
import { validateProfileSnapshot } from "../profile-store.js";

const keptProfile = (page) => {
  const key = [...page.storage.keys()].find((k) => k.startsWith("chipwise-job-profile:"));
  return key ? JSON.parse(page.storage.get(key)).selection : null;
};
const action = (page, name) => page.$("profile-status").querySelectorAll("[data-profile-action]").find((b) => b.dataset.profileAction === name);
const sentAfter = async (page, count, what) => { await until(() => page.sent.length > count, what); return page.last; };
const TWO = { top: [OPS.roughing], bottom: [OPS.roughing] };

// plate.step planned in two setups on the seed library A and machine M; a library B and a
// machine M2 in the store too.
async function twoSetups() {
  realScreens.mount = null;
  const page = await openPage({ profiles: "actual-store" });
  page.reply(page.last, answer({ setups: TWO }));
  await settle();
  page.$("open-tools").fire("click");
  const store = mounts.at(-1).options.store;
  page.$("manager-back").fire("click");
  const { libraryId: a, machineId: m } = store.state.selection;
  const b = store.copyLibrary(a, { name: "Library B" });
  page.reply(await sentAfter(page, 1, "the re-plan after the copy"), answer({ setups: TWO, tag: "b" }));
  await settle();
  const m2 = store.copyMachine(m, { name: "Machine M2" });
  page.reply(await sentAfter(page, 2, "the re-plan after the copy"), answer({ setups: TWO, tag: "m2" }));
  await settle();
  return { page, store, a, m, b: b.id, m2: m2.id };
}
function choose(page, change) {
  page.$("open-machine").fire("click");
  const screen = mounts.at(-1);
  screen.options.onContextChange(change(structuredClone(screen.contexts.at(-1).selection)));
  page.$("manager-back").fire("click");
}
// The snapshot of the last request, after the real store's own check of it.
async function used(page, message = page.last) {
  const snapshot = page.profileOf(message);
  assert.equal((await validateProfileSnapshot(snapshot)).id, snapshot.id);
  return snapshot;
}

test("a work offset alone: planned with the job's library and machine, kept partial through planning, saving and opening again", async () => {
  const { page, a, m } = await twoSetups();
  const count = page.sent.length;
  choose(page, (sel) => ({ ...sel, setups: { bottom: { work_offset: 2 } } }));
  assert.deepEqual(keptProfile(page).setups, { bottom: { work_offset: 2 } });
  const replan = await sentAfter(page, count, "the re-plan for the offset");
  const snapshot = await used(page, replan);
  assert.deepEqual(snapshot.selection.setups, { bottom: { work_offset: 2, libraryId: a, machineId: m } });
  assert.deepEqual(snapshot.bindings.setups.bottom, { library: snapshot.bindings.library, machine: snapshot.bindings.machine });
  assert.equal(snapshot.setupProfiles.bottom.work_offset, 2);
  assert.equal(snapshot.library.work_offset, 1);

  page.reply(replan, answer({ setups: TWO, tag: "offset" }));
  await settle();
  // Remembered picks name the library the setup was planned with; the choice stays partial.
  assert.deepEqual(keptProfile(page).toolRefs.map((r) => [r.setupId, r.libraryId]), [["top", a], ["bottom", a]]);
  assert.deepEqual(keptProfile(page).setups, { bottom: { work_offset: 2 } });
  page.stage("post");
  assert.match(page.text("inspector"), /Setup bottom .*Machine: Example three-axis LinuxCNC mill · G55/);
  assert.match((await page.save("bottom")).text, /work offset G55/);
  assert.match((await page.save("top")).text, /work offset G54/);
  page.$("save-job").fire("click");
  assert.deepEqual(JSON.parse(await page.downloads.at(-1).blob.text()).profile.setups, { bottom: { work_offset: 2 } });

  // The same file again: the kept choice comes back partial, and is projected again.
  const load = await page.open("plate.step", PLATE.slice(0));
  assert.deepEqual((await used(page, load)).selection.setups, { bottom: { work_offset: 2, libraryId: a, machineId: m } });
  page.reply(load, answer({ setups: TWO, tag: "again" }));
  await settle();
  assert.deepEqual(keptProfile(page).setups, { bottom: { work_offset: 2 } });
});

test("a machine alone or a library alone: the other side is the job's; a library alone waits on its stale picks first", async () => {
  const { page, a, m, b, m2 } = await twoSetups();
  let count = page.sent.length;
  choose(page, (sel) => ({ ...sel, setups: { bottom: { machineId: m2 } } }));
  let replan = await sentAfter(page, count, "the re-plan for the machine");
  assert.deepEqual((await used(page, replan)).selection.setups, { bottom: { machineId: m2, libraryId: a } });
  page.reply(replan, answer({ setups: TWO, tag: "m2" }));
  await settle();
  assert.deepEqual(keptProfile(page).setups, { bottom: { machineId: m2 } });

  count = page.sent.length;
  choose(page, (sel) => ({ ...sel, setups: { bottom: { libraryId: b } } }));
  await settle();
  assert.equal(page.sent.length, count);  // the bottom's pick from A stays and stops planning
  action(page, "repick").fire("click");
  replan = await sentAfter(page, count, "the re-plan for the library");
  const snapshot = await used(page, replan);
  assert.deepEqual(snapshot.selection.setups, { bottom: { libraryId: b, machineId: m } });
  assert.deepEqual(snapshot.selection.toolRefs.map((r) => r.setupId), ["top"]);
  assert.deepEqual(keptProfile(page).setups, { bottom: { libraryId: b } });
});

test("ids a setup names are its own: null, empty, undefined, missing, unknown keys and malformed rows are refused, not filled in", async () => {
  const { page } = await twoSetups();
  const cases = [
    { bottom: { libraryId: null, work_offset: 2 } },
    { bottom: { machineId: "" } },
    { bottom: { libraryId: undefined, work_offset: 1 } },
    { bottom: { libraryId: "no-such-library" } },
    { bottom: { work_offset: 1, note: "not a field" } },
    { bottom: "G55" },
    { bottom: null },
    { bottom: [2] },
    { bottom: { work_offset: 9 } },
  ];
  for (const setups of cases) {
    const count = page.sent.length;
    choose(page, (sel) => ({ ...sel, setups }));
    await settle();
    assert.equal(page.sent.length, count, JSON.stringify(setups));
    assert.equal(await page.save("top"), null, JSON.stringify(setups));
    assert.match(page.text("profile-status"), /could not be prepared|not all there/, JSON.stringify(setups));
    const clear = page.$("profile-status").querySelectorAll("[data-clear-setup]").map((b) => b.dataset.clearSetup);
    // A row the store cannot read at all gets only "Try again" (as before); one naming an id that
    // is not there is offered to clear.
    if (action(page, "retry")) assert.deepEqual(clear, [], JSON.stringify(setups));
    else assert.deepEqual(clear, ["bottom"], JSON.stringify(setups));
    page.$("open-machine").fire("click");
    const shown = mounts.at(-1).contexts.at(-1).selection.setups;
    assert.equal(Object.hasOwn(shown.bottom ?? {}, "libraryId") ? shown.bottom.libraryId : "absent", Object.hasOwn(setups.bottom ?? {}, "libraryId") ? setups.bottom.libraryId : "absent");
    assert.deepEqual(shown, structuredClone(setups), JSON.stringify(setups));  // kept as made
    page.$("manager-back").fire("click");
  }
  // Absent sides inherit again once the row is a choice the store can take.
  const count = page.sent.length;
  choose(page, (sel) => ({ ...sel, setups: { bottom: { work_offset: 3 } } }));
  await sentAfter(page, count, "the re-plan with a valid row");
});

test("a whole-job change reaches only the inherited sides, and their stale picks wait for the explicit recovery", async () => {
  const { page, a, m, b, m2 } = await twoSetups();
  let count = page.sent.length;
  choose(page, (sel) => ({ ...sel, setups: { bottom: { work_offset: 2 }, top: { libraryId: b, machineId: m2, work_offset: 1 } } }));
  await settle();
  action(page, "repick").fire("click");  // the top's pick from A
  let replan = await sentAfter(page, count, "the re-plan for the setups");
  let snapshot = await used(page, replan);
  assert.deepEqual(snapshot.selection.setups, { bottom: { work_offset: 2, libraryId: a, machineId: m }, top: { libraryId: b, machineId: m2, work_offset: 1 } });
  const topTool = snapshot.setupProfiles.top.tools.find((t) => t.type === "end_mill").id;
  page.reply(replan, answer({ setups: TWO, settings: { "top-1-roughing": { tool: topTool } }, tag: "both" }));
  await settle();
  const refs = keptProfile(page).toolRefs;
  assert.deepEqual(refs.map((r) => [r.setupId, r.libraryId]), [["top", b], ["bottom", a]]);

  count = page.sent.length;
  choose(page, (sel) => ({ ...sel, libraryId: b, machineId: m2 }));
  await settle();
  assert.equal(page.sent.length, count);  // the bottom now inherits B: its pick from A is stale
  assert.deepEqual(keptProfile(page).toolRefs, refs);
  assert.deepEqual(keptProfile(page).setups, { bottom: { work_offset: 2 }, top: { libraryId: b, machineId: m2, work_offset: 1 } });
  // Nothing about the setups' own choices is wrong: only the stale pick is offered as the way back.
  assert.deepEqual(page.$("profile-status").querySelectorAll("[data-clear-setup]"), []);
  action(page, "repick").fire("click");
  replan = await sentAfter(page, count, "the re-plan after the recovery");
  snapshot = await used(page, replan);
  assert.deepEqual(snapshot.selection.setups, { bottom: { work_offset: 2, libraryId: b, machineId: m2 }, top: { libraryId: b, machineId: m2, work_offset: 1 } });
  assert.deepEqual(snapshot.selection.toolRefs, [refs[0]]);  // the top's pick, unaffected, stays
  assert.deepEqual(keptProfile(page).setups, { bottom: { work_offset: 2 }, top: { libraryId: b, machineId: m2, work_offset: 1 } });
});
