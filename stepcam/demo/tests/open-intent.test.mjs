// Choosing a file is what counts, not when its bytes arrive: from the moment a STEP file or job
// file is chosen, the old program cannot be saved, and only the latest choice goes on, however
// long the reads take and in whatever order they finish. These run the real app.js (harness.mjs).
import { test } from "node:test";
import assert from "node:assert/strict";
import { openPage, answer, held, settle, until, OTHER_SOURCE } from "./harness.mjs";

async function ready() {
  const page = await openPage();
  page.reply(page.last, answer());
  await settle();
  return page;
}

const BRACKET = new TextEncoder().encode("ISO-10303-21; bracket").buffer;
const bracket = (tag = "bracket") => answer({ name: "bracket.step", source: OTHER_SOURCE, tag });
const jobText = (setup) => JSON.stringify({ format: "chipwise-job", version: 1, step: { name: "plate.step" }, setup, operations: {} });
const sentAfter = async (page, count, what) => { await until(() => page.sent.length > count, what); return page.last; };

test("a STEP file being read already stops the old program from saving", async () => {
  const page = await ready();
  const [stale] = page.saveButtons();
  assert.equal(stale.disabled, false);
  const sent = page.sent.length;

  const slow = held("bracket.step", "ISO-10303-21; bracket");
  page.choose(slow.file);
  // No tick has passed: the read has not finished, nothing went to the worker.
  assert.equal(page.sent.length, sent);
  assert.equal(await page.press(stale), null);
  assert.equal(await page.save("top"), null);
  assert.deepEqual(page.saveButtons(), []);
  assert.match(page.text("to-post"), /opening/);
  assert.match(page.text("meta"), /No part open/);
  assert.equal(page.$("busy").hidden, false);

  await settle();
  assert.equal(page.sent.length, sent);
  assert.equal(await page.press(stale), null);

  slow.release();
  const load = await sentAfter(page, sent, "bracket.step to be sent");
  assert.equal(load.name, "bracket.step");
  page.reply(load, bracket());
  await settle();
  const saved = await page.save("top");
  assert.equal(saved.name, "bracket-top.nc");
  assert.match(saved.text, /; answer bracket/);
  assert.equal(page.downloads.length, 1);
});

test("an older file read that finishes after a newer one neither overwrites it nor reaches the worker", async () => {
  const page = await ready();
  const sent = page.sent.length;
  const a = held("slow-A.step", "ISO-10303-21; plate");
  const b = held("newer-B.step", "ISO-10303-21; bracket");
  page.choose(a.file);
  page.drop(b.file);

  b.release();
  const load = await sentAfter(page, sent, "newer-B.step to be sent");
  assert.equal(load.name, "newer-B.step");
  page.reply(load, answer({ name: "newer-B.step", source: OTHER_SOURCE, tag: "newer-b" }));
  await settle();
  assert.match((await page.save("top")).text, /answer newer-b/);

  a.release();
  await settle();
  assert.equal(page.sent.length, sent + 1);  // slow-A.step was never sent
  assert.match(page.text("meta"), /newer-B\.step/);
  const saved = await page.save("top");
  assert.equal(saved.name, "newer-B-top.nc");
  assert.match(saved.text, /answer newer-b/);
});

test("an older file read that finishes first waits on nothing and is not sent", async () => {
  const page = await ready();
  const sent = page.sent.length;
  const a = held("slow-A.step", "ISO-10303-21; plate");
  const b = held("newer-B.step", "ISO-10303-21; bracket");
  page.choose(a.file);
  page.choose(b.file);
  a.release();
  await settle();
  assert.equal(page.sent.length, sent);
  assert.match(page.text("to-post"), /opening/);
  assert.equal(await page.save("top"), null);

  b.release();
  const load = await sentAfter(page, sent, "newer-B.step to be sent");
  assert.equal(load.name, "newer-B.step");
  assert.equal(page.sent.length, sent + 1);
});

test("a file that cannot be read leaves nothing to save and says why, briefly", async () => {
  const page = await ready();
  const [stale] = page.saveButtons();
  const sent = page.sent.length;
  const slow = held("bracket.step", "");
  page.choose(slow.file);
  slow.reject(new Error(`The file could not be read: ${"x".repeat(5000)}`));
  await settle();

  assert.equal(page.sent.length, sent);
  assert.equal(await page.press(stale), null);
  assert.deepEqual(page.saveButtons(), []);
  assert.match(page.text("inspector"), /Nothing open/);
  assert.match(page.text("inspector"), /Could not read bracket\.step: The file could not be read/);
  assert.match(page.text("banner"), /Could not read bracket\.step/);
  assert.ok(page.text("banner").length < 400);
  assert.equal(page.$("busy").hidden, true);
  assert.doesNotMatch(page.text("to-post"), /opening/);
  assert.equal(page.$("save-job").disabled, true);
  page.dismiss();
  assert.equal(await page.save("top"), null);
  assert.equal(page.downloads.length, 0);

  // Opening a file again recovers.
  const load = await page.open("bracket.step", BRACKET);
  page.reply(load, bracket());
  await settle();
  assert.match((await page.save("top")).text, /answer bracket/);
});

test("an older file's failed read changes nothing for the newer file", async () => {
  const page = await ready();
  const sent = page.sent.length;
  const a = held("slow-A.step", "");
  const b = held("newer-B.step", "ISO-10303-21; bracket");
  page.choose(a.file);
  page.choose(b.file);
  b.release();
  const load = await sentAfter(page, sent, "newer-B.step to be sent");

  a.reject(new Error("permission revoked"));  // while newer-B.step is still being planned
  await settle();
  assert.match(page.text("to-post"), /opening/);
  assert.equal(page.$("banner").hidden, true);

  page.reply(load, answer({ name: "newer-B.step", source: OTHER_SOURCE, tag: "newer-b" }));
  await settle();
  const c = held("slow-C.step", "");
  page.choose(c.file);
  page.choose(new File([BRACKET], "newer-D.step"));
  const d = await sentAfter(page, sent + 1, "newer-D.step to be sent");
  page.reply(d, answer({ name: "newer-D.step", source: OTHER_SOURCE, tag: "newer-d" }));
  await settle();
  c.reject(new Error("permission revoked"));  // after newer-D.step is ready
  await settle();
  assert.doesNotMatch(page.text("banner"), /permission revoked/);
  assert.doesNotMatch(page.text("inspector"), /permission revoked/);
  assert.match((await page.save("top")).text, /answer newer-d/);
});

for (const late of ["release", "reject"]) {
  test(`the page's own sample, read late (${late}), does not replace a file you chose`, async () => {
    const sample = held("plate.step", "ISO-10303-21; plate");
    const page = await openPage({ sample: () => sample.file.arrayBuffer() });
    assert.equal(page.sent.length, 0);
    assert.match(page.text("to-post"), /opening/);

    const load = await page.open("bracket.step", BRACKET);
    page.reply(load, bracket());
    await settle();
    if (late === "release") sample.release(); else sample.reject(new Error("sample fetch failed"));
    await settle();

    assert.equal(page.sent.length, 1);
    assert.match(page.text("meta"), /bracket\.step/);
    assert.doesNotMatch(page.text("banner"), /sample fetch failed/);
    assert.match((await page.save("top")).text, /answer bracket/);
  });
}

test("the page's own sample, read normally, opens as before", async () => {
  const page = await openPage();
  assert.equal(page.last.name, "plate.step");
  page.reply(page.last, answer());
  await settle();
  assert.match(page.text("meta"), /plate\.step/);
  assert.equal((await page.save("top")).name, "plate-top.nc");
});

test("a job file being read stops the save, keeps the part, and gives way to a newer STEP file", async () => {
  const page = await ready();
  const [stale] = page.saveButtons();
  const sent = page.sent.length;
  const jobRead = held("plate.job.json", jobText({ margin: 9 }));
  page.choose(jobRead.file);
  assert.equal(await page.press(stale), null);
  assert.equal(await page.save("top"), null);
  assert.match(page.text("to-post"), /reading job/);
  assert.match(page.text("meta"), /plate\.step/);  // the part stays
  assert.ok(page.saveButtons().length && page.saveButtons().every((b) => b.disabled));
  assert.equal(page.sent.length, sent);

  const load = await page.open("bracket.step", BRACKET);
  page.reply(load, bracket());
  await settle();
  jobRead.release();
  await settle();

  assert.equal(page.sent.length, sent + 1);  // the job planned nothing
  page.stage("setups");
  assert.equal(page.input('[data-plan="margin"]').value, "2");
  assert.equal(page.storedJob(), null);
  assert.match((await page.save("top")).text, /answer bracket/);
});

test("of two job files read at once the later wins, and a change made meanwhile wins over both", async () => {
  const page = await ready();
  const sent = page.sent.length;
  const first = held("first.job.json", jobText({ margin: 7 }));
  const second = held("second.job.json", jobText({ margin: 8 }));
  page.choose(first.file);
  page.choose(second.file);
  second.release();
  const request = await sentAfter(page, sent, "the second job to be planned");
  assert.equal(request.plan.margin, 8);
  page.reply(request, answer({ tag: "job-8" }));
  await settle();
  first.release();
  await settle();
  assert.equal(page.sent.length, sent + 1);
  page.stage("setups");
  assert.equal(page.input('[data-plan="margin"]').value, "8");
  assert.match((await page.save("top")).text, /answer job-8/);

  // A change made while a job is read, even one that alone would not re-plan, wins over it.
  const third = held("third.job.json", jobText({ margin: 3 }));
  page.choose(third.file);
  page.stage("setups");
  const material = page.input("[data-material]");
  material.value = "aluminium_6061";
  material.fire("change");
  const edit = page.last;
  assert.equal(page.sent.length, sent + 2);
  assert.equal(edit.plan.margin, 8);
  third.release();
  await settle();
  assert.equal(page.sent.length, sent + 2);
  page.reply(edit, answer({ tag: "material" }));
  await settle();
  page.stage("setups");
  assert.equal(page.input('[data-plan="margin"]').value, "8");
  assert.match(page.text("meta"), /aluminium 6061/);
  assert.match((await page.save("top")).text, /answer material/);

  // A late failure to read an older job says nothing.
  const fourth = held("fourth.job.json", "");
  page.choose(fourth.file);
  page.setPlan("margin", 5);
  const margin = page.last;
  fourth.reject(new Error("disk gone"));
  await settle();
  page.reply(margin, answer({ tag: "margin-5" }));
  await settle();
  assert.doesNotMatch(page.text("banner"), /not a job file|disk gone/);
  assert.match((await page.save("top")).text, /answer margin-5/);
});

for (const [what, settleRead] of [
  ["cannot be read", (r) => r.reject(new Error("disk gone"))],
  ["is not JSON", (r) => r.release()],
]) {
  test(`a job file that ${what} keeps the save stopped until something else is planned`, async () => {
    const page = await ready();
    const [stale] = page.saveButtons();
    const sent = page.sent.length;
    const jobRead = held("broken.job.json", "{ not json");
    page.choose(jobRead.file);
    settleRead(jobRead);
    await settle();

    assert.equal(page.sent.length, sent);  // nothing re-planned behind your back
    assert.equal(await page.press(stale), null);
    assert.equal(await page.save("top"), null);
    assert.match(page.text("inspector"), /broken\.job\.json is not a job file\. Nothing in it was applied/);
    assert.match(page.text("to-post"), /plan failed/);
    assert.match(page.text("meta"), /plate\.step/);
    page.dismiss();
    assert.equal(await page.save("top"), null);
    assert.equal(page.downloads.length, 0);

    // Opening a job that reads recovers.
    page.choose(new File([jobText({ margin: 6 })], "good.job.json"));
    const request = await sentAfter(page, sent, "the good job to be planned");
    assert.equal(request.plan.margin, 6);
    page.reply(request, answer({ tag: "job-6" }));
    await settle();
    assert.match((await page.save("top")).text, /answer job-6/);
  });
}

test("a job read that interrupts a re-plan plans again once read, and the interrupted answer is not taken", async () => {
  const page = await ready();
  page.setPlan("margin", 5);
  const interrupted = page.last;
  page.choose(new File([jobText({ margin: 5 })], "same.job.json"));
  const again = await sentAfter(page, page.sent.length, "the job to be planned");
  assert.notEqual(again.id, interrupted.id);
  assert.equal(again.plan.margin, 5);
  page.reply(interrupted, answer({ tag: "interrupted" }));
  await settle();
  assert.equal(await page.save("top"), null);
  page.reply(again, answer({ tag: "again" }));
  await settle();
  assert.match((await page.save("top")).text, /answer again/);
});

test("a canceled picker or an empty drop changes nothing", async () => {
  const page = await ready();
  const sent = page.sent.length;
  page.choose(null);
  page.drop(null);
  await settle();
  assert.equal(page.sent.length, sent);
  assert.match(page.text("meta"), /plate\.step/);
  assert.equal(page.$("banner").hidden, true);
  assert.equal(page.$("busy").hidden, true);
  assert.equal(page.saveButtons()[0].disabled, false);
  assert.match((await page.save("top")).text, /answer base/);
});
