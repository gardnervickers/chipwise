// What the STEP to CAM page lets you save, and when: the program must be the engine's answer to
// exactly the changes on the page, for the open file, with nothing waiting on the worker, and the
// engine must say the whole program was made. These run the real app.js (harness.mjs).
import { test } from "node:test";
import assert from "node:assert/strict";
import { openPage, answer, refusal, settle, SOURCE, OTHER_SOURCE, OPS } from "./harness.mjs";

// A page with plate.step open and its first plan in.
async function ready() {
  const page = await openPage();
  page.reply(page.last, answer());
  await settle();
  return page;
}

const FACED = { top: [OPS.facing, OPS.roughing, OPS.h1, OPS.h2] };
const TWO_SIDED = { top: [OPS.facing, OPS.roughing, OPS.h1, OPS.h2], bottom: [OPS.roughing] };

test("a complete, eligible answer can be saved, and every re-plan names the file it is for", async () => {
  const page = await openPage();
  const load = page.last;
  assert.equal(load.name, "plate.step");
  assert.ok(load.bytes);
  page.reply(load, answer());
  await settle();
  const saved = await page.save("top");
  assert.equal(saved.name, "plate-top.nc");
  assert.match(saved.text, /; answer base/);

  page.setPlan("margin", 5);
  const replan = page.last;
  assert.deepEqual(Object.keys(replan).sort(), ["id", "overrides", "plan", "source"]);
  assert.deepEqual(replan.source, SOURCE);
  assert.deepEqual(Object.keys(replan.source).sort(), ["part", "sha256"]);
  assert.equal(replan.plan.margin, 5);
  page.reply(replan, answer({ tag: "margin-5" }));
  await settle();
  page.undo();
  assert.deepEqual(page.last.source, SOURCE);
});

test("while a re-plan runs and after it fails, the old program cannot be saved, banner dismissed or not", async () => {
  const page = await ready();
  const [stale] = page.saveButtons();  // rendered while it was fine to save
  assert.equal(stale.disabled, false);

  page.setPlan("margin", 5);
  const request = page.last;
  assert.ok(page.saveButtons().every((b) => b.disabled));
  assert.equal(await page.press(stale), null);
  assert.equal(await page.save("top"), null);
  assert.match(page.text("to-post"), /re-planning/);

  page.fail(request, "injected planning failure");
  await settle();
  assert.ok(page.saveButtons().length && page.saveButtons().every((b) => b.disabled));
  assert.equal(await page.save("top"), null);
  assert.equal(await page.press(stale), null);
  assert.match(page.text("inspector"), /injected planning failure/);
  assert.match(page.text("to-post"), /plan failed/);

  page.dismiss();
  assert.equal(page.$("banner").hidden, true);
  assert.ok(page.saveButtons().every((b) => b.disabled));
  assert.match(page.text("inspector"), /injected planning failure/);
  assert.equal(await page.press(stale), null);

  // The change is still yours, shown as you made it.
  page.stage("setups");
  assert.equal(page.input('[data-plan="margin"]').value, "5");
  assert.match(page.text("inspector"), /injected planning failure/);

  // Undo is the way back, and it is saveable once the engine has answered it.
  page.undo();
  const back = page.last;
  assert.notEqual(back.id, request.id);
  assert.equal(back.plan.margin, undefined);
  assert.equal(await page.save("top"), null);
  page.reply(back, answer({ tag: "undone" }));
  await settle();
  assert.match((await page.save("top")).text, /; answer undone/);
  assert.equal(page.downloads.length, 1);
});

test("only the answer to the latest request is taken, whatever order the answers arrive in", async () => {
  const page = await ready();
  page.setPlan("margin", 5);
  const first = page.last;
  page.setPlan("margin", 6);
  const second = page.last;

  page.reply(first, answer({ tag: "margin-5" }));
  await settle();
  assert.equal(await page.save("top"), null);
  assert.match(page.text("to-post"), /re-planning/);

  page.reply(second, answer({ tag: "margin-6" }));
  page.reply(first, answer({ tag: "margin-5-again" }));
  page.fail(first, "late failure");
  await settle();
  const saved = await page.save("top");
  assert.match(saved.text, /; answer margin-6/);
  assert.doesNotMatch(page.text("banner"), /late failure/);
});

test("an answer for another file is not taken, and opening the file again recovers", async () => {
  const page = await ready();
  page.setPlan("margin", 5);
  page.reply(page.last, answer({ tag: "other-file", source: OTHER_SOURCE }));
  await settle();
  assert.equal(await page.save("top"), null);
  assert.ok(page.saveButtons().every((b) => b.disabled));
  assert.match(page.text("inspector"), /Open it again/);
  assert.doesNotMatch(page.text("code-rows"), /other-file/);
  assert.match(page.text("code-rows"), /answer base/);

  const load = await page.open("plate.step", new TextEncoder().encode("ISO-10303-21; plate").buffer);
  assert.ok(load.bytes);
  assert.equal(load.source, undefined);
  page.reply(load, answer({ tag: "reopened" }));
  await settle();
  assert.match((await page.save("top")).text, /answer reopened/);
});

test("opening another file drops the old file's programs, and a failed open leaves nothing to save", async () => {
  const page = await ready();
  const [stale] = page.saveButtons();
  page.setPlan("margin", 5);
  const oldReplan = page.last;

  const load = await page.open("bracket.step", new TextEncoder().encode("bracket").buffer);
  assert.equal(await page.press(stale), null);
  page.reply(oldReplan, answer({ tag: "old-file" }));  // late, and about the old file
  await settle();
  assert.equal(await page.press(stale), null);
  assert.doesNotMatch(page.text("code-rows"), /old-file/);

  page.fail(load, "not a STEP file");
  await settle();
  assert.equal(await page.press(stale), null);
  assert.deepEqual(page.saveButtons(), []);
  assert.match(page.text("inspector"), /Nothing open/);
  assert.match(page.text("inspector"), /not a STEP file/);
  assert.match(page.text("banner"), /not a STEP file/);
  assert.equal(page.$("save-job").disabled, true);
  assert.equal(page.$("undo").disabled, true);
  assert.equal(page.downloads.length, 0);
});

for (const [what, data, reason] of [
  ["uncertain", answer({ status: "uncertain", exported: { eligible: false, blockedReasons: ["Whether the tool change keeps the spindle running is unknown."], limitations: [] } }), /spindle running is unknown/],
  ["complete but not eligible", answer({ exported: { eligible: false, blockedReasons: ["The output units could not be confirmed."], limitations: [] } }), /units could not be confirmed/],
  ["silent about export", answer({ exported: null }), /did not confirm/],
  ["eligible but posting failed", answer({ post_error: "the post ran out of tool numbers" }), /ran out of tool numbers/],
]) {
  test(`the engine's word decides: ${what} cannot be saved, though it has programs`, async () => {
    const page = await openPage();
    page.reply(page.last, data);
    await settle();
    const buttons = page.saveButtons();
    assert.ok(buttons.length > 0);
    assert.ok(buttons.every((b) => b.disabled));
    assert.equal(await page.press(buttons[0]), null);
    assert.match(page.text("inspector"), reason);
    assert.doesNotMatch(page.text("to-post"), /^Save G-code$/);
    page.dismiss();
    assert.equal(await page.save("top"), null);
  });
}

test("an operation the engine is not certain of says so where you look at it", async () => {
  const page = await openPage();
  const reason = "Its depth after the tool change is unknown.";
  page.reply(page.last, answer({
    status: "uncertain",
    outcomes: { "top-2-holes": { id: "top-2-holes", setup: "top", kind: "holes", status: "uncertain", reason } },
    exported: { eligible: false, blockedReasons: ["One operation may not be complete."], limitations: [] },
  }));
  await settle();
  page.stage("operations");
  page.select("top-2-holes");
  assert.match(page.text("inspector"), /Not certain it was made in full: Its depth after the tool change is unknown/);
  page.stage("post");
  assert.match(page.text("tree"), /Its depth after the tool change is unknown/);
  assert.equal(await page.save("top"), null);
});

test("a refused change stays yours, on its operation and visible, until you reset it", async () => {
  const page = await ready();
  page.editOperation("top-2-holes", "stepdown_mm", 0.2);
  const request = page.last;
  assert.deepEqual(request.overrides, { "top-2-holes": { stepdown_mm: 0.2 } });
  page.reply(request, refusal("top-2-holes", "camlib refused top-2-holes: stepdown too small"));
  await settle();
  const sent = page.sent.length;

  page.stage("post");
  assert.match(page.text("inspector"), /stepdown too small/);
  assert.equal(await page.save("top"), null);
  page.dismiss();
  await settle();
  assert.equal(page.sent.length, sent);  // no retry behind your back
  assert.deepEqual(page.storedJob().operations, { "top-2-holes": { fingerprint: "holes|f:h1", changes: { stepdown_mm: 0.2 } } });

  page.stage("operations");
  page.select("top-2-holes");
  assert.equal(page.input('[data-edit="stepdown_mm"]').value, "0.2");
  assert.ok(page.input('[data-reset="stepdown_mm"]'));
  assert.match(page.text("inspector"), /Refused: camlib refused top-2-holes: stepdown too small/);

  page.input("[data-reset-op]").fire("click");
  const reset = page.last;
  assert.deepEqual(reset.overrides, {});
  assert.equal(await page.save("top"), null);
  page.reply(reset, answer({ tag: "reset" }));
  await settle();
  assert.match((await page.save("top")).text, /answer reset/);
  assert.equal(page.storedJob(), null);
});

test("after a refusal nothing moves to another operation", async () => {
  const page = await ready();
  page.editOperation("top-3-holes", "stepdown_mm", 0.5);
  page.reply(page.last, answer({ tag: "h2", settings: { "top-3-holes": { stepdown_mm: 0.5 } } }));
  await settle();
  page.setPlan("top_stock", 3);
  page.reply(page.last, refusal("top-1-facing", "camlib refused top-1-facing: no tool fits", { setups: FACED }));
  await settle();
  const sent = page.sent.length;
  await settle();
  assert.equal(page.sent.length, sent);
  assert.deepEqual(page.storedJob().operations, { "top-3-holes": { fingerprint: "holes|f:h2", changes: { stepdown_mm: 0.5 } } });
  assert.equal(await page.save("top"), null);
});

test("a change follows its operation to a new number when exactly one operation cuts the same", async () => {
  const page = await ready();
  page.editOperation("top-3-holes", "stepdown_mm", 0.5);
  page.reply(page.last, answer({ tag: "h2", settings: { "top-3-holes": { stepdown_mm: 0.5 } } }));
  await settle();

  page.setPlan("top_stock", 3);
  // Facing comes first now: top-3-holes is the other hole group, and took the change.
  page.reply(page.last, answer({ setups: FACED, tag: "misapplied", settings: { "top-3-holes": { stepdown_mm: 0.5 } } }));
  await settle();
  const follow = page.last;
  assert.deepEqual(follow.overrides, { "top-4-holes": { stepdown_mm: 0.5 } });
  assert.deepEqual(follow.source, SOURCE);
  assert.equal(await page.save("top"), null);

  page.reply(follow, answer({ setups: FACED, tag: "followed", settings: { "top-4-holes": { stepdown_mm: 0.5 } } }));
  await settle();
  assert.match((await page.save("top")).text, /answer followed/);
  assert.deepEqual(page.storedJob().operations, { "top-4-holes": { fingerprint: "holes|f:h2", changes: { stepdown_mm: 0.5 } } });
});

test("a change that matches no single operation is kept, not guessed at, and stops the save until reset", async () => {
  const page = await ready();
  page.editOperation("top-1-roughing", "stepdown_mm", 2);
  page.reply(page.last, answer({ tag: "rough-2", settings: { "top-1-roughing": { stepdown_mm: 2 } } }));
  await settle();
  assert.ok(await page.save("top"));

  page.setFlag("second_side", true);
  const request = page.last;
  assert.deepEqual(request.overrides, { "top-1-roughing": { stepdown_mm: 2 } });
  // Two roughing operations now; top-1 is the facing.
  page.reply(request, answer({ setups: TWO_SIDED, tag: "two-sided" }));
  await settle();
  const sent = page.sent.length;
  assert.equal(page.last.id, request.id);  // nothing moved, so nothing re-planned
  assert.equal(await page.save("top"), null);
  assert.match(page.text("inspector"), /top-1-roughing/);
  assert.deepEqual(page.storedJob().operations, { "top-1-roughing": { fingerprint: "roughing|", changes: { stepdown_mm: 2 } } });
  page.dismiss();
  assert.equal(await page.save("top"), null);

  page.input('[data-reset-change="top-1-roughing"]').fire("click");
  assert.equal(page.sent.length, sent + 1);
  const reset = page.last;
  assert.deepEqual(reset.overrides, {});
  assert.equal(reset.plan.second_side, true);
  page.reply(reset, answer({ setups: TWO_SIDED, tag: "two-sided-reset" }));
  await settle();
  assert.match((await page.save("top")).text, /answer two-sided-reset/);
});

test("an engine that does not name the file gives nothing to save, and a re-plan says why instead of guessing", async () => {
  const page = await openPage();
  page.reply(page.last, answer({ source: null }));
  await settle();
  assert.equal(await page.save("top"), null);
  assert.match(page.text("inspector"), /lost track of this file/);

  page.setPlan("margin", 5);
  assert.equal(page.sent.length, 1);  // nothing to name the file with: not sent
  assert.match(page.text("banner"), /lost track of this file/);
  assert.equal(page.input('[data-plan="margin"]').value, "5");
  assert.equal(await page.save("top"), null);
});

// operationSettings: what each operation was asked for, step2cam's defaults with your values
// over them, refused ones too. The inspector edits these; only what was posted is derived from.
const HOLE_DEFAULTS = { kind: "holes", tool: "drill5", stepdown_mm: 1, peck_mm: 1.5, feed_mm_min: 200, spindle_rpm: 3000 };
const asked = (holes) => ({
  "top-1-roughing": { kind: "roughing", tool: "em6", stepdown_mm: 1, stepover_mm: 2.4 },
  "top-2-holes": { ...HOLE_DEFAULTS, ...holes },
  "top-3-holes": HOLE_DEFAULTS,
});
// The operation's inspector, freshly selected (clicking a selected row would unselect it).
function inspect(page, opId) {
  page.stage("post");
  page.stage("operations");
  page.select(opId);
}

test("after a refusal with no programs, the request's values stay editable, yours as typed, and you can recover", async () => {
  const page = await ready();
  page.editOperation("top-2-holes", "stepdown_mm", 0.2);
  const reason = "camlib refused top-2-holes: stepdown too small";
  page.reply(page.last, refusal("top-2-holes", reason, { requested: asked({ stepdown_mm: 0.2 }) }));
  await settle();

  inspect(page, "top-2-holes");
  assert.equal(page.input('[data-edit="stepdown_mm"]').value, "0.2");
  assert.ok(page.input('[data-reset="stepdown_mm"]'));
  assert.equal(page.input('[data-edit="peck_mm"]').value, "1.5");  // only the request has it
  assert.equal(page.input('[data-edit="feed_mm_min"]').value, "200");
  assert.equal(page.inspector().querySelectorAll("option").find((o) => o.selected)?.value, "drill5");
  assert.match(page.text("inspector"), /Refused: camlib refused top-2-holes: stepdown too small/);
  assert.doesNotMatch(page.text("inspector"), /Surface speed|Chip load/);  // nothing was posted
  assert.match(page.text("inspector"), /not posted/);
  assert.equal(await page.save("top"), null);

  // Editing another of the request's values sends both, still on this operation.
  page.stage("post");
  page.editOperation("top-2-holes", "peck_mm", 2);
  assert.deepEqual(page.last.overrides, { "top-2-holes": { stepdown_mm: 0.2, peck_mm: 2 } });
  page.reply(page.last, refusal("top-2-holes", reason, { requested: asked({ stepdown_mm: 0.2, peck_mm: 2 }) }));
  await settle();

  // Resetting the refused value: while it re-plans, the refused value is not shown as step2cam's.
  inspect(page, "top-2-holes");
  page.input('[data-reset="stepdown_mm"]').fire("click");
  const reset = page.last;
  assert.deepEqual(reset.overrides, { "top-2-holes": { peck_mm: 2 } });
  assert.equal(page.input('[data-edit="stepdown_mm"]').value, "1");
  assert.equal(page.input('[data-reset="stepdown_mm"]'), null);
  assert.equal(page.input('[data-edit="peck_mm"]').value, "2");
  page.reply(reset, answer({ tag: "recovered", settings: { "top-2-holes": { peck_mm: 2 } }, requested: asked({ peck_mm: 2 }) }));
  await settle();
  assert.match((await page.save("top")).text, /answer recovered/);

  // Undo brings the refused value back, and it is refused again.
  page.undo();
  assert.deepEqual(page.last.overrides, { "top-2-holes": { stepdown_mm: 0.2, peck_mm: 2 } });
  page.reply(page.last, refusal("top-2-holes", reason, { requested: asked({ stepdown_mm: 0.2, peck_mm: 2 }) }));
  await settle();
  inspect(page, "top-2-holes");
  assert.equal(page.input('[data-edit="stepdown_mm"]').value, "0.2");
  assert.equal(await page.save("top"), null);
});

test("an early refusal gives only your values back, and they stay yours to reset", async () => {
  const page = await ready();
  page.editOperation("top-2-holes", "stepdown_mm", 0.2);
  page.reply(page.last, refusal("top-2-holes", "the tool library has no drill for top-2-holes", {
    requested: { "top-1-roughing": { kind: "roughing" }, "top-2-holes": { kind: "holes", stepdown_mm: 0.2 }, "top-3-holes": { kind: "holes" } },
  }));
  await settle();
  inspect(page, "top-2-holes");
  assert.equal(page.input('[data-edit="stepdown_mm"]').value, "0.2");
  assert.match(page.text("inspector"), /no drill for top-2-holes/);
  page.input("[data-reset-op]").fire("click");
  assert.deepEqual(page.last.overrides, {});
  page.reply(page.last, answer({ tag: "reset" }));
  await settle();
  assert.match((await page.save("top")).text, /answer reset/);
});

test("the editor shows what was asked for, not what an earlier or clamped posting used", async () => {
  const page = await ready();
  page.editOperation("top-2-holes", "stepdown_mm", 0.5);
  page.reply(page.last, answer({
    tag: "asked",
    settings: { "top-2-holes": { stepdown_mm: 0.8, feed_mm_min: 300 } },
    requested: asked({ tool: "em6", stepdown_mm: 0.5, feed_mm_min: 250, spindle_rpm: 10000 }),
  }));
  await settle();
  inspect(page, "top-2-holes");
  assert.equal(page.input('[data-edit="stepdown_mm"]').value, "0.5");
  assert.equal(page.input('[data-edit="feed_mm_min"]').value, "250");
  assert.ok(page.inspector().querySelectorAll(".src").some((el) => /posted with 300/.test(el.getAttribute("title"))));
  assert.match(page.text("inspector"), /0\.01 mm/);  // chip load from the posted 300 mm/min
  assert.doesNotMatch(page.text("inspector"), /0\.0083/);
  assert.match((await page.save("top")).text, /answer asked/);  // the engine's word still decides
});

test("the simulation says what its check covers and what it does not", async () => {
  const page = await ready();
  page.stage("simulate");
  await settle();
  const said = page.text("inspector");
  assert.match(said, /About on size \(−0\.1 to \+0\.05 mm\)/);
  assert.match(said, /Over 0\.1 mm into the part/);
  assert.match(said, /No feed move found over 0\.1 mm into the part, and no rapid into stock, in the sampled top\/bottom preview\. Side setups, walls, holders and unsupported tool shapes are not checked\./);
  assert.doesNotMatch(said, /whole program|every feed move|±/);
});
