// The roughing toolpath strategy in the operation inspector, run through the real app.js
// (harness.mjs). The worker here is the harness's fake: these show what the page offers, keeps,
// sends and says from the native rows of STRATEGY_CONTRACT-frozen.md (strategyCapabilities,
// operationSettings[] and programs[].settings[]). They prove nothing about the toolpaths camlib
// makes for each strategy; that is the native and browser acceptance's.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { openPage, answer, refusal, settle, until, SOURCE, PLATE } from "./harness.mjs";

const ROUGH = "top-1-roughing", HOLE = "top-2-holes";
const CAPS = {
  version: 1,
  operations: {
    roughing: {
      key: "strategy", default: "automatic", automaticEffective: "raster",
      choices: [{ value: "automatic", label: "Automatic" }, { value: "raster", label: "Raster" }, { value: "offset", label: "Offset clearing" }],
    },
  },
};

// An answer with the native strategy rows: the roughing's request and, unless refused, what its
// program was posted with.
function planned({ tag = "base", strategy = "automatic", effective = "raster", caps = CAPS, settings = {} } = {}) {
  const rows = { strategy, effective_strategy: effective, ...settings };
  const data = answer({ tag, settings: { [ROUGH]: rows }, requested: { [ROUGH]: { kind: "roughing", tool: "em6", stepdown_mm: 1, ...rows }, [HOLE]: { kind: "holes", tool: "em6" } } });
  return caps === null ? data : { ...data, strategyCapabilities: structuredClone(caps) };
}
function refused(opId, reason, requested) {
  return { ...refusal(opId, reason, { requested }), strategyCapabilities: structuredClone(CAPS) };
}

async function ready(data = planned()) {
  const page = await openPage();
  page.reply(page.last, data);
  await settle();
  return page;
}

const decode = (s) => s.replace(/&(amp|lt|gt|quot);/g, (e) => ({ "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"' })[e]);

// The operation's inspector. A tree row's click toggles its selection, so it is clicked only
// when the row is not selected already.
function inspect(page, opId = ROUGH) {
  page.stage("operations");
  const row = page.$("tree").querySelectorAll("[data-key]").find((el) => el.dataset.key === opId);
  if (!row?.classList.contains("is-selected")) page.select(opId);
  return page.inspector();
}
// The strategy select's options as rendered, or null when there is none.
function options(page, opId = ROUGH) {
  const m = inspect(page, opId).innerHTML.match(/<select data-strategy[^>]*>([\s\S]*?)<\/select>/);
  return m && [...m[1].matchAll(/<option value="([^"]*)"([^>]*)>([^<]*)<\/option>/g)]
    .map(([, value, attrs, label]) => ({ value: decode(value), label: decode(label), selected: /\bselected\b/.test(attrs), disabled: /\bdisabled\b/.test(attrs) }));
}
const chosen = (page, opId) => options(page, opId)?.find((o) => o.selected) ?? null;
// A read-only inspector row: its value and where it says it came from.
function row(page, label, opId = ROUGH) {
  const m = inspect(page, opId).innerHTML.match(new RegExp(`<span class="label">${label}</span><span class="value">([^<]*)</span><span class="src">([^<]*)</span>`));
  return m ? { value: decode(m[1]), src: decode(m[2]) } : null;
}
const isMine = (page, opId = ROUGH) => Boolean(inspect(page, opId).querySelector('[data-reset="strategy"]'));
function choose(page, value, opId = ROUGH) {
  const select = inspect(page, opId).querySelector("[data-strategy]");
  select.value = value;
  select.fire("change");
}
function edit(page, key, value, opId = ROUGH) {
  const input = inspect(page, opId).querySelector(`[data-edit="${key}"]`);
  input.value = String(value);
  input.fire("change");
}
const resetStrategy =(page, opId = ROUGH) => inspect(page, opId).querySelector('[data-reset="strategy"]').fire("click");
async function openJob(page, operations) {
  const count = page.sent.length;
  page.choose(new File([JSON.stringify({ format: "chipwise-job", version: 1, step: { name: "plate.step", sha256: plateSha }, setup: {}, operations })], "plate.job.json"));
  await until(() => page.sent.length > count, "the job's plan to be sent");
  return page.last;
}
const plateSha = createHash("sha256").update(new Uint8Array(PLATE)).digest("hex");
const roughJob = (changes) => ({ [ROUGH]: { fingerprint: "roughing|", changes } });

test("the choices are exactly the answer's, for roughing only; without a version 1 offer there is no select", async () => {
  const page = await ready();
  assert.deepEqual(options(page), [
    { value: "automatic", label: "Automatic", selected: true, disabled: false },
    { value: "raster", label: "Raster", selected: false, disabled: false },
    { value: "offset", label: "Offset clearing", selected: false, disabled: false },
  ]);
  assert.match(inspect(page).innerHTML, /aria-label="Toolpath strategy"/);
  assert.equal(isMine(page), false);
  assert.doesNotMatch(inspect(page).innerHTML, /adaptive/i);
  assert.equal(options(page, HOLE), null);
  assert.doesNotMatch(page.text("inspector"), /Toolpath strategy/);

  // Two choices offered: two shown.
  const two = structuredClone(CAPS);
  two.operations.roughing.choices = [{ value: "automatic", label: "Automatic" }, { value: "offset", label: "Offset clearing" }];
  edit(page, "stepdown_mm", 2);
  page.reply(page.last, planned({ tag: "two", caps: two, settings: { stepdown_mm: 2 } }));
  await settle();
  assert.deepEqual(options(page).map((o) => o.value), ["automatic", "offset"]);

  for (const caps of [null, { ...CAPS, version: 2 }, { version: 1, operations: {} }, { version: 1, operations: { roughing: { ...CAPS.operations.roughing, default: "adaptive" } } }, { version: 1, operations: { roughing: { ...CAPS.operations.roughing, key: "pattern" } } }, { version: 1, operations: { facing: CAPS.operations.roughing } }]) {
    const other = await ready(planned({ caps }));
    assert.equal(options(other), null, JSON.stringify(caps));
    assert.doesNotMatch(other.text("inspector"), /Toolpath strategy|Automatic uses|Posted with/);
  }
});

test("a manual choice is a string beside your other edits, sent for the same file and snapshot, and the program is withdrawn at once", async () => {
  const page = await ready();
  edit(page, "stepdown_mm", 2);
  const before = page.last;
  page.reply(before, planned({ tag: "stepdown", settings: { stepdown_mm: 2 } }));
  await settle();
  assert.match((await page.save()).text, /answer stepdown/);

  choose(page, "offset");
  const asked = page.last;
  assert.notEqual(asked.id, before.id);
  assert.deepEqual(asked.overrides, { [ROUGH]: { stepdown_mm: 2, strategy: "offset" } });
  assert.deepEqual(asked.source, SOURCE);
  assert.equal(typeof page.profileOf(asked)?.id, "string");
  assert.equal(page.profileOf(asked).id, page.profileOf(before).id);
  assert.equal(page.storedJob().operations[ROUGH].changes.strategy, "offset");
  // Withdrawn before any answer.
  assert.ok(page.saveButtons().every((b) => b.disabled));
  assert.equal(await page.save(), null);
  assert.match(page.text("to-post"), /re-planning/);
  assert.equal(chosen(page).value, "offset");
  assert.equal(isMine(page), true);
  assert.equal(inspect(page).querySelector('[data-edit="stepdown_mm"]').value, "2");
  assert.deepEqual(row(page, "Posted with"), { value: "Raster, asked as Automatic", src: "earlier plan" });

  page.reply(asked, planned({ tag: "offset", strategy: "offset", effective: "offset", settings: { stepdown_mm: 2 } }));
  await settle();
  assert.deepEqual(row(page, "Posted with"), { value: "Offset clearing, asked as Offset clearing", src: "program" });
  assert.match((await page.save()).text, /answer offset/);

  // Automatic takes away only the strategy.
  choose(page, "automatic");
  assert.deepEqual(page.last.overrides, { [ROUGH]: { stepdown_mm: 2 } });
  assert.deepEqual(page.storedJob().operations[ROUGH].changes, { stepdown_mm: 2 });
  assert.equal(chosen(page).value, "automatic");
  assert.equal(isMine(page), false);
  assert.equal(await page.save(), null);
});

test("manual Raster stays manual though it makes Automatic's path; its reset is Automatic again", async () => {
  const page = await ready();
  assert.deepEqual(row(page, "Automatic uses"), { value: "Raster", src: "step2cam" });
  assert.deepEqual(row(page, "Posted with"), { value: "Raster, asked as Automatic", src: "program" });
  choose(page, "raster");
  assert.deepEqual(page.last.overrides, { [ROUGH]: { strategy: "raster" } });
  page.reply(page.last, planned({ tag: "raster", strategy: "raster", effective: "raster" }));
  await settle();
  assert.equal(chosen(page).value, "raster");
  assert.equal(isMine(page), true);
  assert.match(inspect(page).innerHTML, /data-reset="strategy" title="Yours. Click to go back to Automatic."/);
  assert.deepEqual(row(page, "Posted with"), { value: "Raster, asked as Raster", src: "program" });
  assert.match(page.text("save-job"), /1 change/);

  resetStrategy(page);
  assert.deepEqual(page.last.overrides, {});
  assert.equal(chosen(page).value, "automatic");
  assert.equal(isMine(page), false);
});

test("the posted program's rows are evidence of output; the request's are only what was prepared", async () => {
  // Posted settings win over the request when both are there.
  const page = await ready();
  const mixed = planned();
  mixed.operationSettings.find((r) => r.id === ROUGH).effective_strategy = "offset";
  edit(page, "stepdown_mm", 2);
  page.reply(page.last, mixed);
  await settle();
  assert.equal(row(page, "Posted with").value, "Raster, asked as Automatic");
  assert.equal(row(page, "Prepared as"), null);

  // A program without the new field says nothing generated, rather than guessing.
  const old = planned();
  delete old.programs[0].settings[0].effective_strategy;
  edit(page, "stepdown_mm", 3);
  page.reply(page.last, old);
  await settle();
  assert.equal(row(page, "Posted with"), null);
  assert.equal(row(page, "Prepared as"), null);
  assert.equal(chosen(page).value, "automatic");
});

test("with no override of yours Automatic is selected, whatever the plan shown was asked for; an explicit automatic from a job is kept and reset alone", async () => {
  const page = await ready();
  choose(page, "offset");
  page.reply(page.last, planned({ tag: "offset", strategy: "offset", effective: "offset" }));
  await settle();
  page.undo();
  assert.deepEqual(page.last.overrides, {});
  assert.equal(chosen(page).value, "automatic");
  assert.equal(isMine(page), false);
  assert.deepEqual(row(page, "Posted with"), { value: "Offset clearing, asked as Offset clearing", src: "earlier plan" });
  assert.equal(await page.save(), null);
  page.$("redo").fire("click");
  assert.deepEqual(page.last.overrides, { [ROUGH]: { strategy: "offset" } });
  assert.equal(chosen(page).value, "offset");

  const imported = await ready();
  const asked = await openJob(imported, roughJob({ strategy: "automatic", stepdown_mm: 2 }));
  assert.deepEqual(asked.overrides, { [ROUGH]: { strategy: "automatic", stepdown_mm: 2 } });
  imported.reply(asked, planned({ tag: "explicit", settings: { stepdown_mm: 2 } }));
  await settle();
  assert.equal(chosen(imported).value, "automatic");
  assert.equal(isMine(imported), true);
  assert.equal(options(imported).some((o) => o.disabled), false);
  assert.match((await imported.save()).text, /answer explicit/);
  resetStrategy(imported);
  assert.deepEqual(imported.last.overrides, { [ROUGH]: { stepdown_mm: 2 } });
});

test("Undo, Redo, Save job, this browser and a job file keep the choice", async () => {
  const page = await ready();
  edit(page, "stepdown_mm", 2);
  page.reply(page.last, planned({ settings: { stepdown_mm: 2 } }));
  await settle();
  choose(page, "offset");
  page.reply(page.last, planned({ tag: "offset", strategy: "offset", effective: "offset", settings: { stepdown_mm: 2 } }));
  await settle();

  page.undo();
  assert.deepEqual(page.last.overrides, { [ROUGH]: { stepdown_mm: 2 } });
  page.$("redo").fire("click");
  assert.deepEqual(page.last.overrides, { [ROUGH]: { stepdown_mm: 2, strategy: "offset" } });
  page.reply(page.last, planned({ tag: "redone", strategy: "offset", effective: "offset", settings: { stepdown_mm: 2 } }));
  await settle();

  page.$("save-job").fire("click");
  const saved = JSON.parse(await page.downloads.at(-1).blob.text());
  assert.equal(page.downloads.at(-1).name, "plate.job.json");
  assert.deepEqual(saved.operations[ROUGH], { fingerprint: "roughing|", changes: { stepdown_mm: 2, strategy: "offset" } });

  // Reopened in this browser.
  const again = await openPage({ storage: Object.fromEntries(page.storage) });
  assert.deepEqual(again.last.overrides, { [ROUGH]: { stepdown_mm: 2, strategy: "offset" } });
  again.reply(again.last, planned({ tag: "reopened", strategy: "offset", effective: "offset", settings: { stepdown_mm: 2 } }));
  await settle();
  assert.equal(chosen(again).value, "offset");
  assert.equal(isMine(again), true);

  // The saved job file, opened over a fresh plan.
  const other = await ready();
  const asked = await openJob(other, saved.operations);
  assert.deepEqual(asked.overrides, { [ROUGH]: { stepdown_mm: 2, strategy: "offset" } });
  assert.equal(chosen(other).value, "offset");
  assert.equal(await other.save(), null);
});

test("a value step2cam does not offer stays yours and visible, refuses, blocks Save, and is corrected or reset alone", async () => {
  const page = await ready();
  const asked = await openJob(page, roughJob({ strategy: "adaptive", stepdown_mm: 2 }));
  assert.deepEqual(asked.overrides, { [ROUGH]: { strategy: "adaptive", stepdown_mm: 2 } });
  const reason = 'unsupported roughing strategy "adaptive"';
  page.reply(asked, refused(ROUGH, reason, { [ROUGH]: { kind: "roughing", tool: "em6", stepdown_mm: 2, strategy: "adaptive", effective_strategy: null } }));
  await settle();
  assert.deepEqual(options(page)[0], { value: "", label: "“adaptive” · not offered", selected: true, disabled: true });
  assert.deepEqual(options(page).slice(1).map((o) => [o.value, o.selected]), [["automatic", false], ["raster", false], ["offset", false]]);
  assert.equal(isMine(page), true);
  assert.match(page.text("inspector"), /“adaptive” is not a toolpath strategy step2cam offers here/);
  assert.deepEqual(row(page, "Prepared as"), { value: "not prepared, asked as “adaptive”", src: "request" });
  assert.equal(row(page, "Posted with"), null);
  assert.equal(await page.save(), null);
  assert.match(page.text("banner"), /unsupported roughing strategy/);
  assert.equal(page.storedJob().operations[ROUGH].changes.strategy, "adaptive");

  // Choosing the placeholder again changes nothing.
  const count = page.sent.length;
  choose(page, "");
  assert.equal(page.sent.length, count);

  choose(page, "raster");
  assert.deepEqual(page.last.overrides, { [ROUGH]: { strategy: "raster", stepdown_mm: 2 } });
  page.reply(page.last, planned({ tag: "corrected", strategy: "raster", effective: "raster", settings: { stepdown_mm: 2 } }));
  await settle();
  assert.match((await page.save()).text, /answer corrected/);

  // A malformed value is shown as it is, safely, and its reset keeps the rest.
  const bad = await ready();
  for (const [value, shownAs] of [[7, "“7”"], [{ kind: "x" }, '“{"kind":"x"}”'], ["<b>x</b>", "“<b>x</b>”"]]) {
    await openJob(bad, roughJob({ strategy: value, stepdown_mm: 2 }));
    bad.reply(bad.last, refused(ROUGH, "the strategy is not one of automatic, raster, offset", { [ROUGH]: { kind: "roughing", strategy: value, effective_strategy: null } }));
    await settle();
    assert.equal(options(bad)[0].label, `${shownAs} · not offered`);
    assert.doesNotMatch(inspect(bad).innerHTML, /<b>/);
    assert.equal(chosen(bad).value, "");
    assert.equal(await bad.save(), null);
  }
  resetStrategy(bad);
  assert.deepEqual(bad.last.overrides, { [ROUGH]: { stepdown_mm: 2 } });
});

test("a strategy where none is offered stays visible with its own reset, never as a working select", async () => {
  const page = await ready();
  await openJob(page, { [HOLE]: { fingerprint: "holes|f:h1", changes: { strategy: "raster", stepdown_mm: 2 } } });
  page.reply(page.last, refused(HOLE, "a strategy override is only for roughing", { [HOLE]: { kind: "holes", strategy: "raster" } }));
  await settle();
  assert.equal(options(page, HOLE), null);
  assert.match(page.text("inspector"), /Toolpath strategy “raster”/);
  assert.match(page.text("inspector"), /offers no toolpath strategy for this operation/);
  assert.equal(await page.save(), null);
  resetStrategy(page, HOLE);
  assert.deepEqual(page.last.overrides, { [HOLE]: { stepdown_mm: 2 } });

  // An answer that lists no strategies at all: yours is kept, not offered.
  const old = await ready(planned({ caps: null }));
  await openJob(old, roughJob({ strategy: "offset" }));
  old.reply(old.last, planned({ caps: null, strategy: "offset", effective: "offset" }));
  await settle();
  assert.equal(options(old), null);
  assert.match(old.text("inspector"), /lists no toolpath strategies/);
  assert.match(old.text("inspector"), /“offset”/);
  resetStrategy(old);
  assert.deepEqual(old.last.overrides, {});
});

test("a supported choice the engine refuses keeps your choice, posts nothing and blocks Save; a failed plan too", async () => {
  const page = await ready();
  edit(page, "stepdown_mm", 2);
  page.reply(page.last, planned({ settings: { stepdown_mm: 2 } }));
  await settle();
  choose(page, "offset");
  page.reply(page.last, refused(ROUGH, "offset clearing found no entry for this tool", { [ROUGH]: { kind: "roughing", stepdown_mm: 2, strategy: "offset", effective_strategy: "offset" } }));
  await settle();
  assert.equal(chosen(page).value, "offset");
  assert.equal(isMine(page), true);
  assert.deepEqual(row(page, "Prepared as"), { value: "Offset clearing, asked as Offset clearing; not posted", src: "request" });
  assert.equal(row(page, "Posted with"), null);
  assert.ok(page.saveButtons().every((b) => b.disabled));
  assert.equal(await page.save(), null);
  assert.match(page.text("banner"), /found no entry.*Undo/);

  page.undo();
  assert.deepEqual(page.last.overrides, { [ROUGH]: { stepdown_mm: 2 } });
  page.reply(page.last, planned({ tag: "back", settings: { stepdown_mm: 2 } }));
  await settle();
  assert.match((await page.save()).text, /answer back/);

  choose(page, "offset");
  page.fail(page.last, "the planner stopped");
  await settle();
  assert.equal(chosen(page).value, "offset");
  assert.deepEqual(row(page, "Posted with"), { value: "Raster, asked as Automatic", src: "earlier plan" });
  assert.equal(await page.save(), null);
  assert.match(page.text("inspector"), /the planner stopped/);
});

test("an older answer does not replace the latest choice, and nothing saves until the latest one's answer", async () => {
  const page = await ready();
  choose(page, "raster");
  const first = page.last;
  choose(page, "offset");
  const second = page.last;
  assert.deepEqual(second.overrides, { [ROUGH]: { strategy: "offset" } });

  page.reply(first, planned({ tag: "raster", strategy: "raster", effective: "raster" }));
  await settle();
  assert.equal(chosen(page).value, "offset");
  assert.deepEqual(row(page, "Posted with"), { value: "Raster, asked as Automatic", src: "earlier plan" });
  assert.doesNotMatch(page.text("code-rows"), /answer raster/);
  assert.equal(await page.save(), null);

  page.reply(second, planned({ tag: "offset", strategy: "offset", effective: "offset" }));
  page.reply(first, planned({ tag: "raster-again", strategy: "raster", effective: "raster" }));
  await settle();
  assert.equal(chosen(page).value, "offset");
  assert.deepEqual(row(page, "Posted with"), { value: "Offset clearing, asked as Offset clearing", src: "program" });
  assert.match((await page.save()).text, /answer offset/);
});
