// A choice made while a file is read, against the choice kept for that file: the fields you
// changed win, even back to the active ones or cleared; the fields you did not change stay as
// kept. These run the real app.js (harness.mjs) against the CONTRACT MOCKS of the profile store
// and screens (profile-host-store-mock.mjs, profile-host-components-mock.mjs).
import { test } from "node:test";
import assert from "node:assert/strict";
import { openPage, answer, settle, until, held } from "./harness.mjs";
import { profileHostMock as mock } from "./profile-host-store-mock.mjs";
import { mounts } from "./profile-host-components-mock.mjs";

const store = () => mock.store;
const profileKey = (page) => [...page.storage.keys()].find((k) => k.startsWith("chipwise-job-profile:"));
const keptProfile = (page) => JSON.parse(page.storage.get(profileKey(page))).selection;
function keepFor(page, selection) {
  const key = profileKey(page), kept = JSON.parse(page.storage.get(key));
  kept.selection = structuredClone(selection);
  page.storage.set(key, JSON.stringify(kept));
}

// plate.step planned, with a second library (and machine) in the store, its profile kept by hash.
async function withSecond() {
  mock.reset();
  const page = await openPage({ profiles: "mock" });
  page.reply(page.last, answer());
  await settle();
  const library = store().copyLibrary("mock-library", { name: "Saved B" });
  await settle();
  page.reply(page.last, answer({ tag: "library" }));
  await settle();
  const machine = store().copyMachine("mock-machine", { name: "Saved M2" });
  await settle();
  page.reply(page.last, answer({ tag: "machine" }));
  await settle();
  const tool = store().state.libraries.find((l) => l.id === library.id).tools[0].id;
  return { page, library: library.id, machine: machine.id, tool };
}

// plate.step again, its bytes held while `during` makes choices on the Machines screen.
async function heldRead(page, during) {
  const slow = held("plate.step", "ISO-10303-21; plate");
  const count = page.sent.length;
  page.choose(slow.file);
  page.$("open-machine").fire("click");
  const screen = mounts.at(-1);
  during(screen.options.onContextChange, structuredClone(screen.options.context.selection));
  page.$("manager-back").fire("click");
  slow.release();
  await until(() => page.sent.length > count, "the load");
  return page.profileOf(page.last).selection;
}

test("choosing the kept library and then the active one while the file is read loads with the active one; the kept setup choices and picks stay", async () => {
  const { page, library, tool } = await withSecond();
  const saved = {
    libraryId: library, machineId: "mock-machine",
    setups: { top: { libraryId: library, machineId: "mock-machine", work_offset: 3 } },
    toolRefs: [{ operationId: "top-1-roughing", setupId: "top", libraryId: library, toolId: tool }],
  };
  keepFor(page, saved);
  const sent = await heldRead(page, (change, shown) => {
    assert.equal(shown.libraryId, "mock-library");  // the screen shows the active choice while the file is read
    change({ ...shown, libraryId: library });
    change({ ...shown, libraryId: "mock-library" });
  });
  assert.equal(sent.libraryId, "mock-library");  // your last choice, though it is the active one
  assert.equal(sent.machineId, "mock-machine");
  assert.deepEqual(sent.setups, saved.setups);
  assert.deepEqual(sent.toolRefs, saved.toolRefs);
  assert.deepEqual(keptProfile(page), { ...saved, libraryId: "mock-library" });
});

test("the machine back to the active one and a setup's choice cleared while the file is read win field by field; the next read starts afresh", async () => {
  const { page, library, machine, tool } = await withSecond();
  const saved = {
    libraryId: library, machineId: machine,
    setups: {
      top: { libraryId: library, machineId: machine, work_offset: 3 },
      bottom: { libraryId: library, machineId: machine, work_offset: 2 },
      side: { libraryId: library, machineId: machine, work_offset: 4 },
    },
    toolRefs: [{ operationId: "side-1-roughing", setupId: "side", libraryId: library, toolId: tool }],
  };
  keepFor(page, saved);
  const sent = await heldRead(page, (change, shown) => {
    change({ ...shown, machineId: machine });
    change({ ...shown, machineId: "mock-machine" });
    change({ ...shown, setups: { top: { libraryId: "mock-library", machineId: "mock-machine", work_offset: 5 } } });
    change({ ...shown, setups: {} });  // top's own choice cleared: it follows the part
    change({ ...shown, setups: { bottom: { libraryId: "mock-library", machineId: "mock-machine" } } });
  });
  const expected = {
    libraryId: library,  // not changed: as kept
    machineId: "mock-machine",
    setups: {
      bottom: { libraryId: "mock-library", machineId: "mock-machine", work_offset: 2 },  // its offset not changed
      side: saved.setups.side,  // not changed at all
    },
    toolRefs: saved.toolRefs,
  };
  assert.deepEqual(sent, expected);
  assert.deepEqual(keptProfile(page), expected);

  // Another read of the file, where only the library is chosen and chosen back: what the read
  // before changed is not this read's, so the kept machine and work offset stay.
  page.reply(page.last, answer({ tag: "first read" }));
  await settle();
  keepFor(page, saved);
  const again = await heldRead(page, (change, shown) => {
    change({ ...shown, libraryId: library });
    change({ ...shown, libraryId: "mock-library" });
  });
  assert.deepEqual(again, { ...saved, libraryId: "mock-library" });
});

test("another active machine while the file is read reaches the open screen; choosing only the library from it keeps the machine kept for the file", async () => {
  const { page, library, machine } = await withSecond();
  const global = store().copyMachine("mock-machine", { name: "Global M3" });
  await settle();
  page.reply(page.last, answer({ tag: "global" }));
  await settle();
  keepFor(page, { libraryId: "mock-library", machineId: machine, setups: {}, toolRefs: [] });
  const slow = held("plate.step", "ISO-10303-21; plate");
  const count = page.sent.length;
  page.choose(slow.file);
  page.$("open-machine").fire("click");
  const screen = mounts.at(-1);
  assert.equal(screen.options.context.selection.machineId, "mock-machine");
  const updates = screen.contexts.length;
  store().select({ libraryId: "mock-library", machineId: global.id });
  await settle();
  assert.ok(screen.contexts.length > updates, "the screen is given the context again");
  const shown = structuredClone(screen.contexts.at(-1).selection);
  assert.equal(shown.machineId, global.id);
  screen.options.onContextChange({ ...shown, libraryId: library });
  slow.release();
  await until(() => page.sent.length > count, "the load");
  const sent = page.profileOf(page.last).selection;
  assert.deepEqual(sent, { libraryId: library, machineId: machine, setups: {}, toolRefs: [] });
  assert.deepEqual(keptProfile(page), sent);
});
