// How the page's program follows its tools and machine. These run the real app.js (harness.mjs)
// against the CONTRACT MOCKS of the profile store and screens (profile-host-store-mock.mjs,
// profile-host-components-mock.mjs): they prove the host's wiring to the agreed API, not the
// backend's store, the real screens or the native worker.
import { test } from "node:test";
import assert from "node:assert/strict";
import { openPage, answer, refusal, settle, until, held, PLATE, OPS } from "./harness.mjs";
import { profileHostMock as mock } from "./profile-host-store-mock.mjs";
import { mounts } from "./profile-host-components-mock.mjs";

async function fresh(options = {}) {
  mock.reset();
  return openPage({ profiles: "mock", ...options });
}
async function ready(data = answer(), options = {}) {
  const page = await fresh(options);
  page.reply(page.last, data);
  await settle();
  return page;
}
const store = () => mock.store;
const snapshot = (page, message = page.last) => page.profileOf(message);
const keptProfile = (page) => {
  const key = [...page.storage.keys()].find((k) => k.startsWith("chipwise-job-profile:"));
  return key ? JSON.parse(page.storage.get(key)).selection : null;
};
const action = (page, name) => page.$("profile-status").querySelectorAll("[data-profile-action]").find((b) => b.dataset.profileAction === name);
const sentAfter = async (page, count, what) => { await until(() => page.sent.length > count, what); return page.last; };
const TWO = { top: [OPS.roughing, OPS.h1], bottom: [OPS.roughing] };

test("the load and every source-bound re-plan carry a copy of the part's snapshot, and only an answer naming it back is taken", async () => {
  const page = await fresh();
  const load = page.last;
  assert.ok("profileSnapshot" in page.posted[0]);
  const sent = snapshot(page, load);
  assert.equal(sent.format, "chipwise-cam-profile-snapshot");
  assert.deepEqual(sent.selection, { libraryId: "mock-library", machineId: "mock-machine", setups: {}, toolRefs: [] });
  assert.equal(sent.storeRevision, 1);

  // A planner that does not name the snapshot (a legacy worker) gives nothing, not even the file.
  page.reply(load, { ...answer({ tag: "legacy" }), profileSnapshotId: null });
  await settle();
  assert.equal(await page.save("top"), null);
  assert.match(page.text("inspector"), /did not name the tool library and machine snapshot/);
  assert.match(page.text("inspector"), /Nothing open/);

  const again = await page.open("plate.step", PLATE.slice(0));
  page.reply(again, answer({ tag: "named" }));
  await settle();
  assert.match((await page.save("top")).text, /answer named/);

  page.setPlan("margin", 5);
  const replan = page.last;
  assert.deepEqual(Object.keys(page.posted.at(-1)).sort(), ["id", "overrides", "plan", "profileSnapshot", "source"]);
  assert.equal(snapshot(page, replan).id, sent.id);
  assert.notEqual(snapshot(page, replan), snapshot(page, again));  // a copy each time
  page.reply(replan, { ...answer({ tag: "other-snapshot" }), profileSnapshotId: "f".repeat(64) });
  await settle();
  assert.equal(await page.save("top"), null);
  assert.match(page.text("banner"), /did not name the tool library and machine snapshot/);
  assert.doesNotMatch(page.text("code-rows"), /other-snapshot/);

  // The next request answered with its own snapshot is the page's again.
  page.setPlan("margin", 6);
  page.reply(page.last, answer({ tag: "margin-6" }));
  await settle();
  assert.match((await page.save("top")).text, /answer margin-6/);
});

test("a store change takes the program off synchronously, before the store writes, and a failed write keeps it off", async () => {
  const page = await ready();
  const [stale] = page.saveButtons();
  assert.equal(stale.disabled, false);
  const sent = page.sent.length;
  page.$("open-tools").fire("click");
  const s = mounts.at(-1).options.store;
  assert.equal(s, store());

  // The host listened first: by the time any other listener hears "before", it is all off.
  let during = null;
  const stop = s.subscribe((event) => {
    if (event.phase !== "before") return;
    const downloads = page.downloads.length;
    stale.fire("click");
    during = { downloads: page.downloads.length - downloads, button: page.text("to-post"), written: page.storage.get("chipwise.profiles.v1") ?? null, revision: event.revision };
  });
  s.updateTool("mock-library", "em6", { feed_mm_min: 650 });
  stop();
  assert.deepEqual(during, { downloads: 0, button: "Save G-code · re-planning…", written: null, revision: 2 });
  await settle();
  const replan = await sentAfter(page, sent, "the re-plan with the new snapshot");
  assert.equal(snapshot(page, replan).storeRevision, 2);
  assert.equal(snapshot(page, replan).library.tools.find((t) => t.id === "em6").feed_mm_min, 650);
  assert.equal(await page.save("top"), null);
  page.reply(replan, answer({ tag: "feed-650" }));
  await settle();
  assert.match((await page.save("top")).text, /answer feed-650/);

  // The browser refuses the write: the store keeps its old state, the program stays off, and no
  // "after" ever brings it back by itself.
  const [stale2] = page.saveButtons();
  const setItem = globalThis.localStorage.setItem;
  globalThis.localStorage.setItem = (k, v) => { if (k === "chipwise.profiles.v1") throw new Error("quota exceeded"); setItem(k, v); };
  const before = page.sent.length, saved = page.storage.get("chipwise.profiles.v1");
  assert.throws(() => s.updateTool("mock-library", "em6", { feed_mm_min: 700 }), /could not be saved/);
  globalThis.localStorage.setItem = setItem;
  await settle();
  assert.equal(page.sent.length, before);
  assert.equal(page.storage.get("chipwise.profiles.v1"), saved);
  assert.equal(await page.press(stale2), null);
  assert.equal(await page.save("top"), null);
  assert.match(page.text("profile-status"), /could not be saved in this browser, so it was not made/);
  assert.match(page.text("to-post"), /tools\/machine/);
  page.dismiss();
  await settle();
  assert.equal(await page.save("top"), null);

  // Planning again is your choice, and makes a new program rather than reviving the old one.
  action(page, "retry").fire("click");
  const retry = await sentAfter(page, before, "the re-plan with the saved profiles");
  assert.equal(snapshot(page, retry).storeRevision, 2);
  assert.equal(await page.save("top"), null);
  page.reply(retry, answer({ tag: "saved-profiles" }));
  await settle();
  assert.match((await page.save("top")).text, /answer saved-profiles/);
});

test("snapshots made while the store keeps changing: only the latest goes, whatever order they finish", async () => {
  const page = await ready();
  const s = store(), sent = page.sent.length;
  mock.hold();
  s.updateTool("mock-library", "em6", { feed_mm_min: 610 });
  s.updateTool("mock-library", "em6", { feed_mm_min: 620 });
  await settle();
  assert.equal(mock.parked.length, 2);
  assert.equal(page.sent.length, sent);
  assert.equal(await page.save("top"), null);

  mock.parked[1].release();
  const latest = await sentAfter(page, sent, "the latest snapshot's re-plan");
  assert.equal(snapshot(page, latest).storeRevision, 3);
  mock.parked[0].release();
  await settle();
  assert.equal(page.sent.length, sent + 1);  // the older snapshot went nowhere
  mock.stopHolding();

  // Another change while that re-plan runs: its answer is not taken.
  s.updateTool("mock-library", "em6", { feed_mm_min: 630 });
  const newest = await sentAfter(page, sent + 1, "the newest re-plan");
  page.reply(latest, answer({ tag: "feed-620" }));
  await settle();
  assert.equal(await page.save("top"), null);
  assert.doesNotMatch(page.text("code-rows"), /feed-620/);
  page.reply(newest, answer({ tag: "feed-630" }));
  await settle();
  assert.match((await page.save("top")).text, /answer feed-630/);
});

test("a store change while the file is being opened: its answer is shown but not saved, and it is planned again", async () => {
  const page = await fresh();
  const load = page.last;
  store().updateTool("mock-library", "em6", { feed_mm_min: 640 });
  await settle();
  assert.equal(page.sent.length, 1);  // the file's bytes went once; its answer still names the file
  page.reply(load, answer({ tag: "first-snapshot" }));
  const replan = page.last;
  assert.notEqual(replan.id, load.id);
  assert.ok(replan.source);
  assert.equal(snapshot(page, replan).storeRevision, 2);
  assert.equal(await page.save("top"), null);
  page.reply(replan, answer({ tag: "second-snapshot" }));
  await settle();
  assert.match((await page.save("top")).text, /answer second-snapshot/);
});

test("a tool an eligible plan used is remembered; deleting it stops planning until step2cam may pick again, and your changes stay", async () => {
  const page = await ready();
  assert.deepEqual(keptProfile(page).toolRefs.map((r) => r.toolId), ["em6", "em6", "em6"]);
  assert.equal(page.storedJob(), null);  // remembered picks are not changes of yours
  page.editOperation("top-2-holes", "stepdown_mm", 0.4);
  page.reply(page.last, answer({ tag: "mine", settings: { "top-2-holes": { stepdown_mm: 0.4 } } }));
  await settle();
  const sent = page.sent.length;

  store().removeTool("mock-library", "em6");
  await settle();
  assert.equal(page.sent.length, sent);  // unresolved: nothing is planned with another tool
  assert.equal(await page.save("top"), null);
  assert.match(page.text("profile-status"), /references a removed tool/);
  assert.match(page.text("to-post"), /tools\/machine/);
  assert.equal(page.$("busy").hidden, true);
  assert.deepEqual(keptProfile(page).toolRefs.length, 3);  // kept as it was until you say

  action(page, "repick").fire("click");
  const replan = await sentAfter(page, sent, "the re-plan without the remembered picks");
  assert.deepEqual(replan.overrides, { "top-2-holes": { stepdown_mm: 0.4 } });
  assert.deepEqual(snapshot(page, replan).selection.toolRefs, []);
  page.reply(replan, answer({ tag: "em3", settings: { "top-1-roughing": { tool: "em3" }, "top-2-holes": { tool: "em3", stepdown_mm: 0.4 }, "top-3-holes": { tool: "em3" } } }));
  await settle();
  assert.match((await page.save("top")).text, /answer em3/);
  assert.deepEqual(keptProfile(page).toolRefs.map((r) => r.toolId), ["em3", "em3", "em3"]);
});

test("an ineligible answer leaves the remembered tools as they were", async () => {
  const page = await ready();
  const before = keptProfile(page).toolRefs;
  page.editOperation("top-2-holes", "stepdown_mm", 0.2);
  page.reply(page.last, refusal("top-2-holes", "camlib refused top-2-holes: stepdown too small"));
  await settle();
  assert.deepEqual(keptProfile(page).toolRefs, before);
});

test("the Machines screen's choice for a setup is the part's: off at once, kept by the file's hash, planned with, and labelled on Post", async () => {
  const page = await ready(answer({ setups: TWO }));
  const s = store();
  const second = s.copyLibrary("mock-library", { name: "Second tools" });
  page.reply(page.last, answer({ setups: TWO, tag: "copied" }));
  await settle();

  page.$("open-machine").fire("click");
  const screen = mounts.at(-1);
  assert.equal(screen.kind, "machine");
  assert.deepEqual(screen.options.context.setups.map((x) => x.id), ["top", "bottom"]);
  assert.equal(typeof screen.options.onContextChange, "function");
  const sent = page.sent.length, chosen = structuredClone(screen.options.context.selection);
  chosen.setups = { bottom: { libraryId: second.id, machineId: "mock-machine", work_offset: 2 } };
  screen.options.onContextChange(chosen);
  // Synchronously: nothing to save, the choice kept, the screen told; the plan waits for its snapshot.
  assert.equal(page.sent.length, sent);
  assert.match(page.text("to-post"), /re-planning/);
  assert.deepEqual(keptProfile(page).setups, { bottom: { libraryId: second.id, machineId: "mock-machine", work_offset: 2 } });
  assert.deepEqual(screen.contexts.at(-1).selection.setups, chosen.setups);
  // The bottom setup's remembered pick is from the library it no longer has: choosing a library is
  // not choosing to have tools picked again. It stays, and nothing is planned until you say.
  assert.deepEqual(keptProfile(page).toolRefs.map((r) => [r.setupId, r.libraryId]), [["top", "mock-library"], ["top", "mock-library"], ["bottom", "mock-library"]]);
  await settle();
  assert.equal(page.sent.length, sent);
  assert.equal(await page.save("top"), null);
  assert.match(page.text("profile-status"), /references a removed tool or a different library/);
  assert.match(page.text("profile-status"), /Pick tools again from Second tools for 1 operation/);
  action(page, "repick").fire("click");
  assert.deepEqual(keptProfile(page).toolRefs.map((r) => r.setupId), ["top", "top"]);  // only the stale one went
  const replan = await sentAfter(page, sent, "the re-plan with the setup's choice");
  const used = snapshot(page, replan);
  assert.equal(used.bindings.setups.bottom.library.id, second.id);
  assert.equal(used.setupProfiles.bottom.work_offset, 2);
  // As the native worker would, the bottom program posts a tool of the library it was given.
  const bottomTool = { "bottom-1-roughing": { tool: second.tools.find((t) => t.type === "end_mill").id } };
  page.reply(replan, answer({ setups: TWO, tag: "per-setup", settings: bottomTool }));
  await settle();
  assert.deepEqual(keptProfile(page).toolRefs.find((r) => r.setupId === "bottom"), { operationId: "bottom-1-roughing", setupId: "bottom", libraryId: second.id, toolId: bottomTool["bottom-1-roughing"].tool });

  page.$("manager-back").fire("click");
  page.stage("post");
  const cards = page.text("inspector");
  assert.match(cards, /Setup top .*Tools: Example tools \(mock\) · Machine: Example three-axis LinuxCNC mill · G54/);
  assert.match(cards, /Setup bottom .*Tools: Second tools · Machine: Example three-axis LinuxCNC mill · G55/);
  assert.match((await page.save("bottom")).text, /; tool library: Second tools; machine profile: Example three-axis LinuxCNC mill; work offset G55/);

  // Renaming the library after the answer does not relabel what the program was planned with.
  const count = page.sent.length;
  s.updateLibrary(second.id, { name: "Renamed tools" });
  page.stage("post");
  assert.match(page.text("inspector"), /Tools: Second tools/);
  assert.equal(await page.save("bottom"), null);
  page.reply(await sentAfter(page, count, "the re-plan after the rename"), answer({ setups: TWO, tag: "renamed", settings: bottomTool }));
  await settle();
  page.stage("post");
  assert.match(page.text("inspector"), /Tools: Renamed tools/);
});

test("switching the active library switches the part's too, visibly, and plans with it once its picks may be made again", async () => {
  const page = await ready();
  const s = store();
  const second = s.copyLibrary("mock-library", { name: "Second tools" });
  page.reply(page.last, answer({ tag: "copied" }));
  await settle();
  assert.match(page.text("open-tools"), /Example tools \(mock\)/);
  const sent = page.sent.length;
  s.select({ libraryId: second.id, machineId: "mock-machine" });
  assert.match(page.text("open-tools"), /Second tools/);
  assert.equal(keptProfile(page).libraryId, second.id);
  // Following the default is not choosing to have tools picked again: the old picks stay, and
  // nothing is planned or saved until you say.
  assert.deepEqual(keptProfile(page).toolRefs.map((r) => r.libraryId), ["mock-library", "mock-library", "mock-library"]);
  await settle();
  assert.equal(page.sent.length, sent);
  assert.equal(await page.save("top"), null);
  action(page, "repick").fire("click");
  const replan = await sentAfter(page, sent, "the re-plan with the active library");
  assert.equal(snapshot(page, replan).selection.libraryId, second.id);
  assert.deepEqual(snapshot(page, replan).selection.toolRefs, []);  // the picks from the old library went when you said
  page.reply(replan, answer({ tag: "second" }));
  await settle();
  page.stage("post");
  assert.match(page.text("inspector"), /Tools: Second tools/);
});

test("a part with a library of its own keeps it when the active library changes", async () => {
  const page = await ready();
  const second = store().copyLibrary("mock-library", { name: "Second tools" });
  page.reply(page.last, answer({ tag: "copied" }));
  await settle();
  changeLibrary(page, second.id);
  await settle();
  action(page, "repick").fire("click");  // the picks from the library before stop planning until you say
  await settle();
  // As the native worker would, the plan posts the copied library's own tool ids.
  const copied = second.tools.find((t) => t.number === 3).id;
  const own = Object.fromEntries(["top-1-roughing", "top-2-holes", "top-3-holes"].map((id) => [id, { tool: copied }]));
  page.reply(page.last, answer({ tag: "second", settings: own }));
  await settle();
  assert.deepEqual([...new Set(keptProfile(page).toolRefs.map((r) => r.toolId))], [copied]);
  const third = store().copyLibrary("mock-library", { name: "Third tools" });
  page.reply(page.last, answer({ tag: "third", settings: own }));
  await settle();
  const sent = page.sent.length;
  store().select({ libraryId: third.id, machineId: "mock-machine" });
  assert.equal(keptProfile(page).libraryId, second.id);
  assert.match(page.text("open-tools"), /Second tools/);
  const replan = await sentAfter(page, sent, "the re-plan after the store change");
  assert.equal(snapshot(page, replan).selection.libraryId, second.id);
});

test("a choice made while a file is read wins over the one kept for it, and keeps the file's own setup choices", async () => {
  const page = await ready();
  const second = store().copyLibrary("mock-library", { name: "Second tools" });
  page.reply(page.last, answer({ tag: "copied" }));
  await settle();
  page.$("open-machine").fire("click");
  const first = mounts.at(-1);
  first.options.onContextChange({ ...first.options.context.selection, setups: { top: { libraryId: "mock-library", machineId: "mock-machine", work_offset: 3 } } });
  page.$("manager-back").fire("click");
  await settle();
  page.reply(page.last, answer({ tag: "offset" }));
  await settle();
  assert.equal(keptProfile(page).libraryId, "mock-library");

  const slow = held("plate.step", "ISO-10303-21; plate");
  const sent = page.sent.length;
  page.choose(slow.file);
  page.$("open-machine").fire("click");
  const screen = mounts.at(-1);
  assert.deepEqual(screen.options.context.setups, []);
  screen.options.onContextChange({ ...screen.options.context.selection, libraryId: second.id });
  slow.release();
  const load = await sentAfter(page, sent, "the load");
  assert.ok(load.bytes);
  assert.equal(snapshot(page, load).selection.libraryId, second.id);
  assert.equal(keptProfile(page).libraryId, second.id);
  assert.deepEqual(keptProfile(page).setups, { top: { libraryId: "mock-library", machineId: "mock-machine", work_offset: 3 } });
  assert.equal(snapshot(page, load).selection.machineId, "mock-machine");
});

test("a job file read while the store changes still lands, and a choice made meanwhile wins over the job's", async () => {
  const page = await ready();
  const second = store().copyLibrary("mock-library", { name: "Second tools" });
  page.reply(page.last, answer({ tag: "copied" }));
  await settle();
  const jobRead = held("plate.job.json", JSON.stringify({ format: "chipwise-job", version: 1, setup: { margin: 4 }, operations: {}, profile: { libraryId: "mock-library", machineId: "mock-machine", setups: {}, toolRefs: [] } }));
  page.choose(jobRead.file);
  store().updateTool("mock-library", "em6", { feed_mm_min: 660 });
  changeLibrary(page, second.id);
  jobRead.release();
  await settle();
  // The picks remembered from the library before stay and stop planning until you say.
  const waiting = page.sent.length;
  assert.match(page.text("profile-status"), /references a removed tool or a different library/);
  action(page, "repick").fire("click");
  const replan = await sentAfter(page, waiting, "the re-plan once the picks may be made again");
  assert.equal(replan.plan.margin, 4);  // the job's changes landed
  assert.equal(snapshot(page, replan).selection.libraryId, second.id);  // your later choice won
  assert.equal(snapshot(page, replan).storeRevision, 3);
  page.reply(replan, answer({ tag: "job" }));
  await settle();
  assert.match((await page.save("top")).text, /answer job/);
});

function changeLibrary(page, libraryId) {
  page.$("open-machine").fire("click");
  const screen = mounts.at(-1);
  screen.options.onContextChange({ ...screen.options.context.selection, libraryId });
  page.$("manager-back").fire("click");
}

test("a setup choice the plan no longer has stays and stops the save until it is cleared", async () => {
  const page = await ready(answer({ setups: TWO }));
  const second = store().copyLibrary("mock-library", { name: "Second tools" });
  page.reply(page.last, answer({ setups: TWO, tag: "copied" }));
  await settle();
  page.$("open-machine").fire("click");
  const screen = mounts.at(-1);
  screen.options.onContextChange({ ...screen.options.context.selection, setups: { bottom: { libraryId: second.id, machineId: "mock-machine" } } });
  page.$("manager-back").fire("click");
  await settle();
  action(page, "repick").fire("click");  // the bottom's pick from the library before
  await settle();
  // As the native worker would, the bottom program posts a tool of its own library.
  const bottomTool = { "bottom-1-roughing": { tool: second.tools.find((t) => t.type === "end_mill").id } };
  page.reply(page.last, answer({ setups: TWO, tag: "two", settings: bottomTool }));
  await settle();

  page.setFlag("second_side", false);
  const reason = "The profile names setup bottom, which this plan does not have.";
  page.reply(page.last, refusal("top-1-roughing", reason));
  await settle();
  assert.equal(await page.save("top"), null);
  page.stage("setups");
  assert.match(page.text("inspector"), /A choice for setup bottom, which this plan does not have/);
  assert.deepEqual(keptProfile(page).setups, { bottom: { libraryId: second.id, machineId: "mock-machine" } });
  const clear = page.inspector().querySelectorAll("[data-clear-setup]").find((b) => b.dataset.clearSetup === "bottom");
  const sent = page.sent.length;
  clear.fire("click");
  // Cleared, the bottom follows the part's library; its pick from its own library stays, and
  // stops planning until you say.
  await settle();
  assert.equal(page.sent.length, sent);
  assert.deepEqual(keptProfile(page).setups, {});
  assert.deepEqual(keptProfile(page).toolRefs.map((r) => [r.setupId, r.libraryId]), [["top", "mock-library"], ["top", "mock-library"], ["bottom", second.id]]);
  action(page, "repick").fire("click");
  assert.deepEqual(keptProfile(page).toolRefs.map((r) => r.setupId), ["top", "top"]);
  const replan = await sentAfter(page, sent, "the re-plan without the stale choice");
  assert.deepEqual(snapshot(page, replan).selection.setups, {});
  assert.equal(replan.plan.second_side, false);
  page.reply(replan, answer({ tag: "cleared" }));
  await settle();
  assert.match((await page.save("top")).text, /answer cleared/);
});

test("profiles that cannot be read stop planning, leave what is saved alone, and a temporary session is only by your choice", async () => {
  const page = await fresh({ storage: { "chipwise.profiles.v1": "{not json" }, sample: async () => PLATE.slice(0) });
  await settle();
  assert.equal(page.sent.length, 0);
  assert.match(page.text("profile-status"), /not available: Stored profiles are not valid JSON; original data was preserved/);
  assert.equal(page.$("busy").hidden, true);
  assert.equal(page.$("open-tools").disabled, true);
  assert.match(page.text("to-post"), /tools\/machine/);
  assert.equal(page.storage.get("chipwise.profiles.v1"), "{not json");

  action(page, "temporary").fire("click");
  const load = await sentAfter(page, 0, "the load in a temporary session");
  assert.equal(snapshot(page, load).selection.libraryId, "mock-library");
  page.reply(load, answer({ tag: "temporary" }));
  await settle();
  assert.match((await page.save("top")).text, /answer temporary/);
  assert.match(page.text("profile-status"), /Temporary session/);
  store().updateTool("mock-library", "em6", { feed_mm_min: 500 });
  await settle();
  assert.equal(page.storage.get("chipwise.profiles.v1"), "{not json");
  assert.equal(keptProfile(page), null);  // nothing about it is kept in this browser
});

test("tools.json arriving late holds the first load until its snapshot is made", async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const page = await fresh({ fetchTools: (tools) => gate.then(tools), sample: async () => PLATE.slice(0) });
  await settle();
  assert.equal(page.sent.length, 0);
  assert.equal(page.$("open-tools").disabled, true);
  assert.match(page.text("to-post"), /opening/);
  assert.equal(page.$("busy").hidden, false);
  release();
  const load = await sentAfter(page, 0, "the load");
  assert.equal(snapshot(page, load).storeRevision, 1);
  assert.equal(page.$("open-tools").disabled, false);
});
