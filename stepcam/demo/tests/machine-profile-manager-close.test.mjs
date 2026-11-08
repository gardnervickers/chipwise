// The machine profile manager's close question, as the host's own ways out ask it through
// requestClose(proceed): the real component in the fake DOM of machine-profile-manager-dom.mjs,
// against the stand-in store. Not a browser.
import { test } from "node:test";
import assert from "node:assert/strict";
import { mountMachineProfileManager } from "../machine-profile-manager.js";
import { Document, text, button, buttons, control, region, type, key } from "./machine-profile-manager-dom.mjs";
import { createContractStore, exampleMachine, writes } from "./machine-profile-manager-store-mock.mjs";

const machine = (id, name) => ({ ...exampleMachine(name), id, revision: 3 });

function mount() {
  const doc = new Document();
  const container = doc.createElement("div");
  doc.body.append(container);
  const store = createContractStore({
    libraries: [{ id: "lib-a", name: "Shop library", revision: 1, defaults: {}, tools: [{ id: "t1", revision: 1, type: "end_mill", number: 1 }] }],
    machines: [machine("m-linux", "LinuxCNC mill"), machine("m-other", "Second mill")],
    selection: { libraryId: "lib-a", machineId: "m-linux" },
  });
  const closed = [], went = [];
  const panel = mountMachineProfileManager(container, {
    store, onClose: () => closed.push(true), onContextChange: () => {},
    context: { setups: [{ id: "top" }], selection: { libraryId: "lib-a", machineId: "m-linux", setups: {}, toolRefs: [] } },
  });
  const root = region(container, "Machines and setups");
  return {
    doc, root, store, panel, closed, went,
    leave: (where) => panel.requestClose(() => went.push(where)),
    asking: () => buttons(root, "Close and discard").length > 0,
    editor: () => region(root, /^(Machine profile |New machine profile$)/),
  };
}

// Unsaved: a change to LinuxCNC mill's spindle speed, and a new profile being named.
function dirty(m) {
  type(control(m.editor(), "Maximum spindle speed"), "18000");
  button(m.root, "New profile").click();
  type(control(m.editor(), "Name"), "Draft mill");
}

test("with nothing unsaved a host's way out goes on at once; Close still just closes", () => {
  const m = mount();
  assert.equal(m.leave("back"), true);
  assert.deepEqual(m.went, ["back"]);
  assert.deepEqual(m.closed, []);
  assert.equal(m.asking(), false);
  button(m.root, "Close").click();
  assert.deepEqual(m.closed, [true]);
});

test("with unsaved edits a host's way out asks; Keep editing keeps every draft and forgets where it was going", () => {
  const m = mount();
  dirty(m);
  assert.equal(m.leave("stage:post"), false);
  assert.deepEqual(m.went, []);
  assert.match(text(region(m.root, "Close with unsaved changes")), /2 profiles have unsaved changes. Closing discards them/);
  assert.equal(m.doc.activeElement, button(m.root, "Keep editing"));
  button(m.root, "Keep editing").click();
  assert.equal(m.asking(), false);
  assert.equal(control(m.editor(), "Name").value, "Draft mill");
  region(m.root, "Machine profiles").querySelectorAll("li button")[0].click();
  assert.equal(control(m.editor(), "Maximum spindle speed").value, "18000");
  assert.deepEqual(writes(m.store), []);

  // A later Close, discarded, closes: it does not go where the kept request was going.
  button(m.root, "Close").click();
  button(m.root, "Close and discard").click();
  assert.deepEqual(m.closed, [true]);
  assert.deepEqual(m.went, []);
  assert.deepEqual(writes(m.store), []);
});

test("an explicit discard goes only where the latest request was going, once; Close while asking asks again", () => {
  const m = mount();
  dirty(m);
  m.leave("stage:post");
  m.leave("tool library");
  button(m.root, "Close and discard").click();
  assert.deepEqual(m.went, ["tool library"]);
  assert.deepEqual(m.closed, []);
  assert.equal(m.asking(), false);
  assert.deepEqual(writes(m.store), []);

  // The Close button while the question is open is a new request: it asks, and replaces the host's.
  m.leave("back");
  button(m.root, "Close").click();
  assert.deepEqual(m.closed, []);
  assert.equal(m.asking(), true);
  button(m.root, "Close and discard").click();
  assert.deepEqual(m.closed, [true]);
  assert.deepEqual(m.went, ["tool library"]);
});

test("Escape cancels the question and forgets the request; Escape again asks for Close only", () => {
  const m = mount();
  dirty(m);
  m.leave("back");
  key(button(m.root, "Keep editing"), "Escape");
  assert.equal(m.asking(), false);
  assert.equal(control(m.editor(), "Name").value, "Draft mill");
  key(control(m.editor(), "Name"), "Escape");
  assert.equal(m.asking(), true);
  button(m.root, "Close and discard").click();
  assert.deepEqual(m.closed, [true]);
  assert.deepEqual(m.went, []);

  m.panel.destroy();
  assert.equal(m.leave("after destroy"), false);
  assert.deepEqual(m.went, []);
});
