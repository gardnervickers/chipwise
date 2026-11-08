// The host against the REAL profile-store.js beside app.js (the screens are still the contract
// mocks: this harness's DOM cannot host the real ones). Skipped when profile-store.js is not
// there. What it proves depends on which store is present; it is not native or browser evidence.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { openPage, answer, settle, until, PLATE } from "./harness.mjs";
import { mounts } from "./profile-host-components-mock.mjs";

const STORE = new URL("../profile-store.js", import.meta.url);
const skip = existsSync(STORE) ? false : "profile-store.js is not present yet";
const real = skip ? null : await import(STORE.href);

async function ready() {
  const page = await openPage({ profiles: "actual-store" });
  page.reply(page.last, answer());
  await settle();
  page.$("open-tools").fire("click");
  const store = mounts.at(-1).options.store;
  page.$("manager-back").fire("click");
  return { page, store };
}
const sentAfter = async (page, count, what) => { await until(() => page.sent.length > count, what); return page.last; };
const keptProfile = (page) => {
  const key = [...page.storage.keys()].find((k) => k.startsWith("chipwise-job-profile:"));
  return key ? JSON.parse(page.storage.get(key)).selection : null;
};

test("the snapshots the host sends on load and re-plan are ones the real store validates", { skip }, async () => {
  const page = await openPage({ profiles: "actual-store" });
  const load = page.last;
  const sent = page.profileOf(load);
  assert.equal((await real.validateProfileSnapshot(sent)).id, sent.id);
  page.reply(load, answer());
  await settle();
  page.setPlan("margin", 5);
  assert.equal((await real.validateProfileSnapshot(page.profileOf(page.last))).id, sent.id);
});

test("a real store edit takes the program off synchronously and re-plans with the newer revision", { skip }, async () => {
  const { page, store } = await ready();
  const [stale] = page.saveButtons();
  const state = store.state, library = state.libraries.find((l) => l.id === state.selection.libraryId);
  const tool = library.tools.find((t) => t.type === "end_mill");
  const before = page.profileOf(page.last), count = page.sent.length;
  let downloads = null;
  const stop = store.subscribe((event) => { if (event.phase === "before") { const n = page.downloads.length; stale.fire("click"); downloads = page.downloads.length - n; } });
  store.updateTool(library.id, tool.id, { feed_mm_min: tool.feed_mm_min + 10 });
  stop();
  assert.equal(downloads, 0);
  const replan = await sentAfter(page, count, "the re-plan");
  const used = page.profileOf(replan);
  assert.ok(used.storeRevision > before.storeRevision);
  assert.notEqual(used.id, before.id);
  assert.equal((await real.validateProfileSnapshot(used)).id, used.id);
  page.reply(replan, answer({ tag: "edited" }));
  await settle();
  assert.match((await page.save("top")).text, /answer edited/);
});

test("with the real store, deleting a tool a plan used stops planning until step2cam may pick again", { skip }, async () => {
  const { page, store } = await ready();
  const refs = keptProfile(page).toolRefs;
  assert.ok(refs.length && refs.every((r) => r.toolId === "em6"));
  const count = page.sent.length;
  store.removeTool(refs[0].libraryId, "em6");
  await settle();
  assert.equal(page.sent.length, count);
  assert.equal(await page.save("top"), null);
  page.$("profile-status").querySelectorAll("[data-profile-action]").find((b) => b.dataset.profileAction === "repick").fire("click");
  const replan = await sentAfter(page, count, "the re-plan without the remembered picks");
  assert.deepEqual(page.profileOf(replan).selection.toolRefs, []);
});

test("with the real store, saved profiles that cannot be read stop planning and stay as they were", { skip }, async () => {
  const page = await openPage({ profiles: "actual-store", storage: { "chipwise.profiles.v1": "{not json" }, sample: async () => PLATE.slice(0) });
  await settle();
  assert.equal(page.sent.length, 0);
  assert.match(page.text("profile-status"), /not available/);
  assert.equal(page.storage.get("chipwise.profiles.v1"), "{not json");
});
