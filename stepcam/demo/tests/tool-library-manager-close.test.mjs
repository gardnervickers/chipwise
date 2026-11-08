// The Tool Library manager's close question, as the host's own ways out ask it through
// requestClose(proceed): the real component in the fake DOM of tool-library-manager-dom.mjs,
// against the stand-in store. Not a browser.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createDocument, text, find, findAll, press, control, type, key } from "./tool-library-manager-dom.mjs";
import { createContractStore } from "./tool-library-manager-store.mjs";
import { mountToolLibraryManager } from "../tool-library-manager.js";

function mount() {
  const doc = createDocument();
  const container = doc.createElement("div");
  doc.body.append(container);
  const store = createContractStore();
  const closes = [], went = [];
  const handle = mountToolLibraryManager(container, { store, onClose: () => closes.push("close") });
  const root = container.querySelector(".tlm");
  const details = () => root.querySelector(".tlm-details");
  return {
    doc, root, store, handle, closes, went,
    // A host way out: records where it went, as the host's navigation would.
    leave: (where) => handle.requestClose(() => went.push(where)),
    asking: () => text(root.querySelector(".tlm-notice")),
    openTool: (label) => find(root.querySelector(".tlm-tools"), "button", label).click(),
    field: (label) => control(details(), label),
  };
}

// Unsaved edits on two tools: T1's feed and diameter, and T3's feed.
function dirty(m) {
  m.openTool("T1");
  type(m.field("Feed"), "700");
  type(m.field("Cutting diameter"), "7");
  m.openTool("T3");
  type(m.field("Feed"), "250");
}

test("with nothing unsaved a host's way out goes on at once; Close still just closes", () => {
  const m = mount();
  assert.equal(m.leave("back"), true);
  assert.deepEqual(m.went, ["back"]);
  assert.deepEqual(m.closes, []);
  assert.equal(m.asking(), "");
  press(m.root, "Close");
  assert.deepEqual(m.closes, ["close"]);
  assert.deepEqual(m.went, ["back"]);
});

test("with unsaved edits a host's way out asks; Keep editing keeps every draft and forgets where it was going", () => {
  const m = mount();
  dirty(m);
  assert.equal(m.leave("stage:post"), false);
  assert.deepEqual(m.went, []);
  assert.match(m.asking(), /You have unsaved changes in 2 forms/);
  assert.equal(text(m.doc.activeElement), "Keep editing");
  press(m.root, "Keep editing");
  assert.equal(m.asking(), "");
  assert.equal(m.field("Feed").value, "250");
  m.openTool("T1");
  assert.equal(m.field("Feed").value, "700");
  assert.equal(m.field("Cutting diameter").value, "7");
  assert.deepEqual(m.store.mutations(), []);

  // A later Close, discarded, closes: it does not go where the kept request was going.
  press(m.root, "Close");
  press(m.root, "Close without saving");
  assert.deepEqual(m.closes, ["close"]);
  assert.deepEqual(m.went, []);
  assert.deepEqual(m.store.mutations(), []);
});

test("an explicit discard goes only where the latest request was going, once", () => {
  const m = mount();
  dirty(m);
  m.leave("stage:post");
  m.leave("machines");  // asked again before answering: the latest way out replaces the first
  assert.match(m.asking(), /unsaved changes in 2 forms/);
  press(m.root, "Close without saving");
  assert.deepEqual(m.went, ["machines"]);
  assert.deepEqual(m.closes, []);
  assert.deepEqual(m.store.mutations(), []);
  assert.equal(findAll(m.root, "button", "Close without saving").length, 0);

  // Close after a host request replaces it too.
  m.leave("back");
  press(m.root, "Close");
  press(m.root, "Close without saving");
  assert.deepEqual(m.closes, ["close"]);
  assert.deepEqual(m.went, ["machines"]);
});

test("Escape, or moving elsewhere in the manager, cancels the question and forgets the request", () => {
  const m = mount();
  dirty(m);
  m.leave("back");
  key(m.doc.activeElement, "Escape");
  assert.equal(m.asking(), "");
  assert.equal(m.field("Feed").value, "250");

  m.leave("stage:part");
  m.openTool("T1");
  assert.equal(m.asking(), "");
  assert.equal(m.field("Feed").value, "700");

  press(m.root, "Close");
  press(m.root, "Close without saving");
  assert.deepEqual(m.closes, ["close"]);
  assert.deepEqual(m.went, []);

  m.handle.destroy();
  assert.equal(m.leave("after destroy"), false);
  assert.deepEqual(m.went, []);
});
