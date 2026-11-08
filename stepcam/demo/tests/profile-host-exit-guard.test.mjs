// Every way out of the Tool library and Machines screens asks the screen first. The real app.js
// (harness.mjs) with, first, the CONTRACT MOCK screens (profile-host-components-mock.mjs: an
// `unsaved` flag stands for the screen's drafts), then the REAL tool-library-manager.js and
// machine-profile-manager.js, each in its own fake DOM, mounted through that mock's realScreens
// bridge, against the real profile-store.js. Fake DOMs and a fake worker: not a browser.
//
// The stage tabs are not in the harness's DOM when app.js binds them; "Save G-code" (to-post) is
// the stage way out here, through the same leaveManager(() => setStage(...)) call.
import { test } from "node:test";
import assert from "node:assert/strict";
import { openPage, answer, settle } from "./harness.mjs";
import { profileHostMock as mock } from "./profile-host-store-mock.mjs";
import { mounts, realScreens } from "./profile-host-components-mock.mjs";
import { createDocument, text as tlmText, find as tlmFind, press as tlmPress, control as tlmControl, type as tlmType, key as tlmKey } from "./tool-library-manager-dom.mjs";
import { Document, text as mpmText, button as mpmButton, buttons as mpmButtons, control as mpmControl, region as mpmRegion, type as mpmType, key as mpmKey } from "./machine-profile-manager-dom.mjs";
import { mountToolLibraryManager } from "../tool-library-manager.js";
import { mountMachineProfileManager } from "../machine-profile-manager.js";

const stageOf = (page) => page.app.dataset.stage;
const open = (page) => !page.$("manager").hidden;

async function mockPage() {
  realScreens.mount = null;
  mock.reset();
  const page = await openPage({ profiles: "mock" });
  page.reply(page.last, answer());
  await settle();
  return page;
}

test("with nothing unsaved, Back, Escape, Save G-code, the top bar and the other screen each go at once", async () => {
  const page = await mockPage();
  page.$("open-tools").fire("click");
  page.$("manager-back").fire("click");
  assert.equal(mounts.at(-1).destroyed, true);
  assert.equal(open(page), false);
  page.$("open-tools").fire("click");
  page.key("Escape");
  assert.equal(open(page), false);
  page.$("open-tools").fire("click");
  page.$("open-tools").fire("click");
  assert.equal(open(page), false);
  page.$("open-tools").fire("click");
  page.$("open-machine").fire("click");
  assert.equal(mounts.at(-2).destroyed, true);
  assert.equal(mounts.at(-1).kind, "machine");
  page.$("to-post").fire("click");
  assert.equal(mounts.at(-1).destroyed, true);
  assert.equal(open(page), false);
  assert.equal(stageOf(page), "post");
});

test("with unsaved edits every way out leaves the screen up until it is discarded there, and goes only where last asked", async () => {
  const page = await mockPage();
  assert.equal(stageOf(page), "operations");
  page.$("open-tools").fire("click");
  const tools = mounts.at(-1);
  tools.unsaved = true;
  for (const leave of [
    () => page.$("manager-back").fire("click"),
    () => page.key("Escape"),
    () => page.$("to-post").fire("click"),
    () => page.$("open-tools").fire("click"),
    () => page.$("open-machine").fire("click"),
  ]) {
    leave();
    assert.equal(tools.destroyed, false);
    assert.equal(open(page), true);
    assert.equal(mounts.at(-1), tools);
    assert.equal(stageOf(page), "operations");
    assert.equal(typeof tools.asking, "function");
    tools.keepEditing();
  }

  // Kept: a later way out does not go where an earlier, kept one was going.
  page.$("to-post").fire("click");
  tools.keepEditing();
  page.$("manager-back").fire("click");
  tools.discard();
  assert.equal(tools.destroyed, true);
  assert.equal(open(page), false);
  assert.equal(stageOf(page), "operations");

  // Asked twice before the answer: only the latest goes.
  page.$("open-machine").fire("click");
  const machine = mounts.at(-1);
  machine.unsaved = true;
  page.$("to-post").fire("click");
  page.$("open-tools").fire("click");
  machine.discard();
  assert.equal(machine.destroyed, true);
  assert.equal(mounts.at(-1).kind, "tools");
  assert.equal(stageOf(page), "operations");

  // The screen's own Close needs no second question; a way out it had been asked for goes nowhere.
  const second = mounts.at(-1);
  second.unsaved = true;
  page.$("to-post").fire("click");
  const stale = second.asking;
  second.options.onClose();
  assert.equal(second.destroyed, true);
  page.$("open-machine").fire("click");
  stale();
  assert.equal(open(page), true);
  assert.equal(mounts.at(-1).kind, "machine");
  assert.equal(mounts.at(-1).destroyed, false);
  assert.equal(stageOf(page), "operations");
});

test("the Setups stage's Choose per setup… asks the open screen before switching", async () => {
  const page = await mockPage();
  page.stage("setups");
  page.$("open-tools").fire("click");
  const tools = mounts.at(-1);
  tools.unsaved = true;
  page.inspector().querySelectorAll("[data-open-manager]").find((b) => b.dataset.openManager === "machine").fire("click");
  assert.equal(mounts.at(-1), tools);
  tools.discard();
  assert.equal(mounts.at(-1).kind, "machine");
  assert.equal(stageOf(page), "setups");
});

// ------------------------------------------------------------------------------------------
// The real screens
// ------------------------------------------------------------------------------------------

async function realPage() {
  const screens = {};
  realScreens.mount = (kind, options) => {
    const doc = kind === "tools" ? createDocument() : new Document();
    const container = doc.createElement("div");
    doc.body.append(container);
    const handle = kind === "tools" ? mountToolLibraryManager(container, options) : mountMachineProfileManager(container, options);
    const root = kind === "tools" ? container.querySelector(".tlm") : mpmRegion(container, "Machines and setups");
    screens[kind] = { doc, container, root, handle };
    return handle;
  };
  const page = await openPage({ profiles: "actual-store" });
  page.reply(page.last, answer());
  await settle();
  return { page, screens };
}

test("the real Tool library: Back, Save G-code, Escape and the Machines button ask; Keep editing keeps the exact drafts; discard goes only where asked", async () => {
  const { page, screens } = await realPage();
  try {
    page.$("open-tools").fire("click");
    let tl = screens.tools;
    const details = () => tl.root.querySelector(".tlm-details");
    const openTool = (n) => tlmFind(tl.root.querySelector(".tlm-tools"), "button", n).click();
    const store = mounts.at(-1).options.store;
    const feedOf = (id) => store.state.libraries[0].tools.find((t) => t.id === id).feed_mm_min;
    const saved = feedOf("em6");

    // A saved change, then drafts on two tools.
    openTool("T3");
    tlmType(tlmControl(details(), "Feed"), String(saved + 11));
    tlmKey(tlmControl(details(), "Feed"), "Enter");
    assert.equal(feedOf("em6"), saved + 11);
    await settle();
    tlmType(tlmControl(details(), "Feed"), "123");
    openTool("T1");
    tlmType(tlmControl(details(), "Name"), "Unsaved name");

    page.$("to-post").fire("click");
    assert.match(tlmText(tl.root.querySelector(".tlm-notice")), /unsaved changes in 2 forms/);
    assert.equal(open(page), true);
    assert.equal(stageOf(page), "operations");
    tlmPress(tl.root, "Keep editing");
    assert.equal(tlmControl(details(), "Name").value, "Unsaved name");
    openTool("T3");
    assert.equal(tlmControl(details(), "Feed").value, "123");

    // Back (and Escape outside) ask too; the kept Save G-code goes nowhere afterwards.
    page.key("Escape");
    assert.equal(open(page), true);
    tlmPress(tl.root, "Keep editing");
    page.$("manager-back").fire("click");
    assert.equal(open(page), true);
    tlmPress(tl.root, "Close without saving");
    assert.equal(open(page), false);
    assert.equal(mounts.at(-1).destroyed, true);
    assert.equal(stageOf(page), "operations");
    assert.equal(feedOf("em6"), saved + 11);  // what was saved stays saved

    // Reopened, the screen starts from the store: the discarded drafts are gone.
    page.$("open-tools").fire("click");
    tl = screens.tools;
    openTool("T3");
    assert.equal(tlmControl(details(), "Feed").value, String(saved + 11));
    tlmType(tlmControl(details(), "Feed"), "321");
    page.$("open-machine").fire("click");
    assert.equal(mounts.at(-1).kind, "tools");
    tlmPress(tl.root, "Close without saving");
    assert.equal(mounts.at(-1).kind, "machine");
    assert.equal(open(page), true);
    assert.equal(stageOf(page), "operations");

    // Clean, the way out goes at once.
    page.$("to-post").fire("click");
    assert.equal(open(page), false);
    assert.equal(stageOf(page), "post");
  } finally { realScreens.mount = null; }
});

test("the real Machines screen: the other screen, Save G-code, Back and its own Close ask; Escape inside forgets the request", async () => {
  const { page, screens } = await realPage();
  try {
    page.$("open-machine").fire("click");
    const mp = screens.machine;
    const editor = () => mpmRegion(mp.root, /^(Machine profile |New machine profile$)/);
    const spindle = () => mpmControl(editor(), "Maximum spindle speed");
    const before = spindle().value;
    mpmType(spindle(), "17777");
    const asking = () => mpmButtons(mp.root, "Close and discard").length > 0;

    page.$("open-tools").fire("click");
    assert.equal(asking(), true);
    assert.equal(mounts.at(-1).kind, "machine");
    mpmButton(mp.root, "Keep editing").click();
    assert.equal(spindle().value, "17777");

    page.$("to-post").fire("click");
    assert.equal(asking(), true);
    mpmKey(mpmButton(mp.root, "Keep editing"), "Escape");  // inside the screen: the screen's
    assert.equal(asking(), false);
    assert.equal(open(page), true);
    assert.equal(spindle().value, "17777");

    page.$("manager-back").fire("click");
    assert.match(mpmText(mpmRegion(mp.root, "Close with unsaved changes")), /1 profile has unsaved changes/);
    mpmButton(mp.root, "Close and discard").click();
    assert.equal(open(page), false);
    assert.equal(stageOf(page), "operations");  // the Save G-code given up on is not replayed

    // Its own Close asks once and closes through the host; clean, Back goes at once.
    page.$("open-machine").fire("click");
    const again = screens.machine;
    assert.equal(mpmControl(mpmRegion(again.root, /^Machine profile /), "Maximum spindle speed").value, before);
    mpmType(mpmControl(mpmRegion(again.root, /^Machine profile /), "Maximum spindle speed"), "16666");
    mpmButton(again.root, "Close").click();
    assert.equal(open(page), true);
    mpmButton(again.root, "Close and discard").click();
    assert.equal(open(page), false);
    page.$("open-machine").fire("click");
    page.$("manager-back").fire("click");
    assert.equal(open(page), false);
    assert.equal(stageOf(page), "operations");
  } finally { realScreens.mount = null; }
});
