// The machine profile manager, driven as a person would: by labels, buttons and files. Every
// test checks what reached the store (createProfileStore's contract, stood in for by
// machine-profile-manager-store-mock.mjs) and the host (onContextChange), and what the panel
// says about it. A browser and the real store are not involved: see the integration notes.
import { test } from "node:test";
import assert from "node:assert/strict";
import { resolveObjectURL } from "node:buffer";
import { mountMachineProfileManager } from "../machine-profile-manager.js";
import { Document, Event, text, button, buttons, control, controls, region, type, choose, selectedText, optionTexts, key, shown } from "./machine-profile-manager-dom.mjs";
import { createContractStore, exampleMachine, writes, ProfileError } from "./machine-profile-manager-store-mock.mjs";

const machine = (id, name, extra = {}) => ({ ...exampleMachine(name), id, revision: 3, travel_mm: [400, 250, 300], ...extra });
const LIBRARIES = [
  { id: "lib-a", name: "Shop library", revision: 1, defaults: {}, tools: [{ id: "t1", revision: 1, type: "end_mill", number: 1 }] },
  { id: "lib-b", name: "Aluminium", revision: 1, defaults: {}, tools: [] },
];
const makeStore = (extra = []) => createContractStore({
  libraries: structuredClone(LIBRARIES),
  machines: [machine("m-linux", "LinuxCNC mill"), machine("m-other", "Second mill", { max_feed_mm_min: 3000 }), ...extra],
  selection: { libraryId: "lib-a", machineId: "m-linux" },
});
const SELECTION = {
  libraryId: "lib-a", machineId: "m-linux",
  setups: { bottom: { machineId: "m-other", work_offset: 2, note: "keep me" }, gone: { machineId: "m-linux" } },
  toolRefs: [{ operationId: "top-1-roughing", setupId: "top", libraryId: "lib-a", toolId: "t1" }],
  extra: { keep: true },
};
const CONTEXT = { setups: [{ id: "top" }, { id: "bottom", label: "Bottom side" }], selection: SELECTION };

function mount({ store = makeStore(), context = CONTEXT, onContextChange, withHost = true } = {}) {
  const doc = new Document();
  const container = doc.createElement("div");
  doc.body.append(container);
  const hostNote = doc.createElement("p");
  hostNote.textContent = "host content";
  container.append(hostNote);
  const changes = [];
  const closed = [];
  const options = { store, context, onClose: () => closed.push(true) };
  if (withHost) options.onContextChange = onContextChange ?? ((next) => changes.push(next));
  const panel = mountMachineProfileManager(container, options);
  const root = region(container, "Machines and setups");
  return { doc, container, store, panel, changes, closed, root, hostNote };
}

const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => { for (let i = 0; i < 5; i++) await tick(); };
const job = (root) => region(root, "Current job");
const editor = (root) => region(root, /^(Machine profile |New machine profile$)/);
// What the panel announces now: visible alerts and status lines.
const notice = (root) => root.querySelectorAll("[role=alert], [role=status]").filter(shown).map(text).filter(Boolean).join(" | ");

// A file whose text arrives only when the test says so.
function held(name, content) {
  let release, reject;
  const gate = new Promise((ok, fail) => { release = ok; reject = fail; });
  return { file: { name, text: () => gate.then(() => content) }, release: () => release(), reject: (e) => reject(e) };
}
// Click an import button and answer the picker with `file`, or cancel it with null.
function importWith(doc, root, which, file) {
  doc.picker = (input) => { input.files = file ? [file] : []; input.dispatchEvent(new Event("change", { bubbles: true })); };
  button(root, which).click();
}
const bundle = (machines, extra = {}) => JSON.stringify({ format: "chipwise-browser-profiles", version: 1, revision: 1, libraries: [], machines, selection: {}, ...extra });

// ------------------------------------------------------------------------------------------

test("shows the profiles, the global default and the store's fields; fixed and unmodelled things are not editable", () => {
  const { root, store } = mount();
  const list = region(root, "Machine profiles");
  const rows = list.querySelectorAll("li button").map(text);
  assert.deepEqual(rows.map((r) => r.replace(/(default|this job)/g, " $1").replace(/\s+/g, " ").trim()), ["LinuxCNC mill default this job", "Second mill this job"]);

  const ed = editor(root);
  assert.match(text(ed.querySelector("h2")), /LinuxCNC mill/);
  assert.equal(control(ed, "Maximum feed").value, "5000");
  assert.match(text(control(ed, "Maximum feed").parentNode), /mm\/min/);
  assert.deepEqual(controls(ed, /^Travel [XYZ]$/).map((i) => i.value), ["400", "250", "300"]);
  assert.equal(control(ed, "Flood coolant").checked, true);
  assert.deepEqual(controls(ed, /^(xy|xz|yz)$/).map((c) => c.checked), [true, true, true]);
  // Read-only native settings are shown, not offered for editing.
  for (const fixed of ["Dialect", "Output units", "Tool-change position"]) assert.equal(controls(ed, fixed).length, 0, fixed);
  assert.match(text(ed), /Dialect\s*linuxcnc\s*fixed/);
  // Scope is stated where it matters; nothing is offered for what is not modelled.
  assert.match(text(ed), /run times only/);
  assert.match(text(ed), /not checked against home, a work offset/);
  assert.match(text(ed), /tool-change move itself and homing are not modelled/);
  assert.match(text(ed), /torque and power, axis acceleration, probing, rotary axes/);
  assert.equal(controls(root, /torque|power|accelerat|probe|rotary|holder/i).length, 0);
  assert.deepEqual(writes(store), []);
});

test("an edit is a visible draft beside the saved value until Save sends just the changed fields", () => {
  const { root, store, doc, changes } = mount();
  const clearance = control(editor(root), "Clearance height");
  type(clearance, "12");
  // Still the same input, still focused: typing does not rebuild the form.
  assert.equal(doc.activeElement, clearance);
  assert.equal(clearance.isConnected, true);
  type(control(editor(root), "Maximum feed"), "4000");
  for (const input of controls(editor(root), /^Travel [XYZ]$/)) type(input, "");
  control(editor(root), "Mist coolant").click();

  const ed = editor(root);
  assert.match(text(clearance.closest(".mpm-field")), /saved: 10 mm/);
  assert.match(text(ed), /4 unsaved changes/);
  assert.match(text(region(root, "Machine profiles")), /unsaved/);
  assert.equal(store.state.machines[0].job.clearance_mm, 10);
  assert.deepEqual(writes(store), []);

  // Typing the saved value back is no change.
  type(control(editor(root), "Maximum feed"), "5000");
  assert.match(text(editor(root)), /3 unsaved changes/);

  button(root, "Save changes").click();
  assert.deepEqual(writes(store), [{ method: "updateMachine", args: ["m-linux", { job: { clearance_mm: 12 }, travel_mm: null, mist: true }] }]);
  const saved = store.state.machines[0];
  assert.equal(saved.job.clearance_mm, 12);
  assert.equal(saved.job.retract_mm, 2);
  assert.equal("travel_mm" in saved, false);
  assert.match(text(editor(root)), /All changes saved/);
  assert.equal(control(editor(root), "Clearance height").value, "12");
  assert.equal(buttons(root, "Discard changes").length, 0);
  assert.match(notice(root), /Saved LinuxCNC mill/);
  assert.deepEqual(changes, []);
});

test("a value that cannot be sent stays as a marked draft and is never sent", () => {
  const { root, store } = mount();
  type(control(editor(root), "Maximum feed"), "fast");
  button(root, "Save changes").click();
  let feed = control(editor(root), "Maximum feed");
  assert.equal(feed.value, "fast");
  assert.equal(feed.getAttribute("aria-invalid"), "true");
  assert.match(text(feed.closest(".mpm-field")), /Enter a number/);
  assert.match(notice(root), /Not saved: fix the marked fields/);

  type(feed, "-5");
  assert.equal(feed.getAttribute("aria-invalid"), null);
  button(root, "Save changes").click();
  feed = control(editor(root), "Maximum feed");
  assert.match(text(feed.closest(".mpm-field")), /Must be more than 0/);
  type(control(editor(root), "Decimals"), "2.5");
  type(controls(editor(root), "Travel X")[0], "");
  button(root, "Save changes").click();
  assert.match(text(control(editor(root), "Decimals").closest(".mpm-field")), /whole number/);
  assert.match(text(editor(root)), /Fill X, Y and Z, or leave all empty/);
  assert.deepEqual(writes(store), []);
  assert.match(text(editor(root)), /3 unsaved changes/);

  button(root, "Discard changes").click();
  assert.equal(control(editor(root), "Maximum feed").value, "5000");
  assert.match(text(editor(root)), /All changes saved/);
  assert.deepEqual(writes(store), []);
});

test("the store's refusal lands on the field it names, and a storage failure is not shown as saved", () => {
  const { root, store } = mount();
  type(control(editor(root), "Retract height"), "20");
  button(root, "Save changes").click();
  assert.equal(writes(store).length, 1);
  const retract = control(editor(root), "Retract height");
  assert.equal(retract.value, "20");
  assert.match(text(retract.closest(".mpm-field")), /Retract must not be above clearance/);
  assert.match(notice(root), /Not saved: The profile is not valid/);
  assert.match(text(editor(root)), /1 unsaved change/);
  assert.equal(store.state.machines[0].job.retract_mm, 2);

  type(control(editor(root), "Retract height"), "1.5");
  store.failNext("updateMachine");
  button(root, "Save changes").click();
  assert.match(notice(root), /Not saved: Browser storage is full/);
  assert.equal(control(editor(root), "Retract height").value, "1.5");
  assert.match(text(editor(root)), /1 unsaved change/);
  assert.equal(store.state.machines[0].job.retract_mm, 2);
  // The host heard "before" for the write that failed in storage, so it could revoke first; the
  // refused one never reached a write.
  assert.deepEqual(store.events.filter((e) => e.kind === "updateMachine").map((e) => e.phase), ["before"]);

  button(root, "Save changes").click();
  assert.equal(store.state.machines[0].job.retract_mm, 1.5);
  assert.match(text(editor(root)), /All changes saved/);
});

test("a new profile starts from the store's template, must be named, and exists only after Create", () => {
  const { root, store, doc, changes } = mount();
  button(root, "New profile").click();
  const name = control(editor(root), "Name");
  assert.equal(doc.activeElement, name);
  assert.equal(name.value, "");
  assert.match(text(editor(root)), /Not saved yet/);
  assert.equal(control(editor(root), "Maximum feed").value, "5000");  // the template's
  button(root, "Create profile").click();
  assert.match(text(control(editor(root), "Name").closest(".mpm-field")), /Required/);
  assert.equal(store.calls.filter((c) => c.method === "createMachine").length, 0);

  type(control(editor(root), "Name"), "  Tormach 1100MX (LinuxCNC)  ");
  type(control(editor(root), "Clearance height"), "15");
  type(controls(editor(root), "Tool-change XY X")[0], "0");
  type(controls(editor(root), "Tool-change XY Y")[0], "-50");
  button(root, "Create profile").click();
  const [create] = writes(store);
  assert.equal(create.method, "createMachine");
  const row = create.args[0];
  assert.equal(row.name, "Tormach 1100MX (LinuxCNC)");
  assert.deepEqual(row.job, { clearance_mm: 15, retract_mm: 2, tool_change_xy_mm: [0, -50] });
  assert.equal(row.dialect, "linuxcnc");
  assert.equal("id" in row || "revision" in row, false);
  assert.match(text(editor(root).querySelector("h2")), /Tormach 1100MX \(LinuxCNC\)/);
  assert.equal(store.state.selection.machineId, "m-linux");  // not made the default
  assert.deepEqual(changes, []);

  button(root, "New profile").click();
  button(root, "Cancel").click();
  assert.equal(writes(store).length, 1);
});

test("copy and rename go through the store; a copy needs a name", () => {
  const { root, store, doc } = mount();
  button(root, "Copy…").click();
  const name = control(root, "Name of the copy");
  assert.equal(name.value, "LinuxCNC mill copy");
  type(name, "   ");
  button(root, "Make copy").click();
  assert.match(text(region(root, /^Copy /)), /Name the copy/);
  assert.equal(writes(store).length, 0);

  type(control(root, "Name of the copy"), "Tormach 1100MX");
  button(root, "Make copy").click();
  assert.deepEqual(writes(store), [{ method: "copyMachine", args: ["m-linux", { name: "Tormach 1100MX" }] }]);
  const copy = store.state.machines.at(-1);
  assert.match(text(editor(root).querySelector("h2")), /Tormach 1100MX/);
  assert.equal(doc.activeElement.getAttribute("aria-current"), "true");
  assert.match(text(doc.activeElement), /^Tormach 1100MX/);

  type(control(editor(root), "Name"), "Tormach 1100MX shop");
  button(root, "Save changes").click();
  assert.deepEqual(writes(store).at(-1), { method: "updateMachine", args: [copy.id, { name: "Tormach 1100MX shop" }] });
  assert.equal(store.state.machines.find((m) => m.id === "m-linux").name, "LinuxCNC mill");
});

test("deleting asks once, says what used the profile, and leaves those choices unresolved", () => {
  const { root, store, changes, doc } = mount();
  assert.match(text(editor(root).querySelector(".sub")), /Global default machine · Current job: the whole job/);
  button(root, "Delete…").click();
  const confirm = region(root, "Delete LinuxCNC mill");
  assert.match(text(confirm), /It is the global default machine and the current job's machine for the whole job\./);
  assert.match(text(confirm), /nothing is switched for you/);
  button(root, "Keep it").click();
  assert.equal(writes(store).length, 0);

  button(root, "Delete…").click();
  button(root, "Delete profile").click();
  assert.deepEqual(writes(store), [{ method: "removeMachine", args: ["m-linux"] }]);
  assert.match(text(doc.activeElement), /^Second mill/);  // focus lands on a profile, not lost
  assert.deepEqual(changes, []);
  assert.equal(store.state.selection.machineId, "m-linux");

  const defaults = region(root, "Global defaults");
  assert.equal(selectedText(control(defaults, "Default machine")), "Missing profile (deleted or not imported)");
  assert.match(text(defaults), /default machine is missing/);
  const whole = region(job(root), "Whole job");
  assert.equal(selectedText(control(whole, "Machine")), "Missing profile (deleted or not imported)");
  assert.equal(selectedText(control(region(job(root), "Setup top"), "Machine")), "Same as job (missing profile)");
  assert.equal(selectedText(control(region(job(root), "Bottom side"), "Machine")), "Second mill");
  assert.match(notice(root), /Deleted LinuxCNC mill/);
});

test("global defaults change only through the store's select, never the job", () => {
  const { root, store, changes } = mount();
  choose(control(region(root, "Global defaults"), "Default machine"), "Second mill");
  assert.deepEqual(writes(store), [{ method: "select", args: [{ libraryId: "lib-a", machineId: "m-other" }] }]);
  choose(control(region(root, "Global defaults"), "Default library"), /^Aluminium/);
  assert.deepEqual(writes(store).at(-1), { method: "select", args: [{ libraryId: "lib-b", machineId: "m-other" }] });
  assert.equal(optionTexts(control(region(root, "Global defaults"), "Default library")).at(-1), "Aluminium (no tools)");

  region(root, "Machine profiles").querySelectorAll("li button")[0].click();
  button(root, "Make global default").click();
  assert.deepEqual(store.state.selection, { libraryId: "lib-b", machineId: "m-linux" });
  assert.deepEqual(changes, []);

  store.failNext("select", new ProfileError("storage", "Browser storage is full."));
  choose(control(region(root, "Global defaults"), "Default machine"), "Second mill");
  assert.match(notice(root), /Global defaults not changed: Browser storage is full/);
  assert.equal(selectedText(control(region(root, "Global defaults"), "Default machine")), "LinuxCNC mill");
});

test("a setup's choice goes to the host as a whole new selection that keeps everything else", () => {
  const { root, store, changes, panel } = mount();
  const bottom = () => region(job(root), "Bottom side");
  choose(control(bottom(), "Machine"), "LinuxCNC mill");
  assert.equal(changes.length, 1);
  assert.deepEqual(changes[0], {
    ...SELECTION,
    setups: { bottom: { machineId: "m-linux", work_offset: 2, note: "keep me" }, gone: { machineId: "m-linux" } },
  });
  assert.deepEqual(writes(store), []);
  assert.match(text(job(root)), /Applying your change to the job/);

  // A second change before the host answers builds on the first, not on the stale context.
  choose(control(region(job(root), "Setup top"), "Work offset"), "G56");
  assert.deepEqual(changes[1].setups, { bottom: { machineId: "m-linux", work_offset: 2, note: "keep me" }, gone: { machineId: "m-linux" }, top: { work_offset: 3 } });

  panel.updateContext({ ...CONTEXT, selection: changes[1] });
  assert.doesNotMatch(text(job(root)), /Applying/);
  assert.equal(selectedText(control(bottom(), "Machine")), "LinuxCNC mill");
  assert.equal(selectedText(control(region(job(root), "Setup top"), "Work offset")), "G56");

  // "Same as job" removes only the setup's own machine; "Not set" removes only the offset.
  choose(control(bottom(), "Machine"), /^Same as job/);
  assert.deepEqual(changes[2].setups.bottom, { work_offset: 2, note: "keep me" });
  panel.updateContext({ ...CONTEXT, selection: changes[2] });
  choose(control(region(job(root), "Setup top"), "Work offset"), "Not set");
  assert.equal("top" in changes[3].setups, false);
  assert.deepEqual(changes[3].toolRefs, SELECTION.toolRefs);
  assert.deepEqual(changes[3].extra, { keep: true });

  // The whole job's machine.
  choose(control(region(job(root), "Whole job"), "Machine"), "Second mill");
  assert.equal(changes[4].machineId, "m-other");
  assert.deepEqual(changes[4].setups, changes[3].setups);
  assert.deepEqual(writes(store), []);
  assert.deepEqual(optionTexts(control(region(job(root), "Setup top"), "Work offset")), ["Not set", "G54", "G55", "G56", "G57", "G58", "G59"]);
  assert.match(text(job(root)), /does not change the global defaults|do not change the global defaults/);
  assert.match(text(job(root)), /Nothing here probes, measures or sets an offset/);
});

test("when the host refuses a change it is reported, and a host that answers at once shows no wait", () => {
  let panel;
  const { root, store } = mount({ onContextChange: () => { throw new Error("The job is busy"); } });
  choose(control(region(job(root), "Bottom side"), "Work offset"), "G59");
  assert.match(notice(root), /The job did not take the change: The job is busy/);
  assert.equal(selectedText(control(region(job(root), "Bottom side"), "Work offset")), "G55");
  assert.doesNotMatch(text(job(root)), /Applying/);
  assert.deepEqual(writes(store), []);

  const seen = [];
  const second = mount({ onContextChange: (next) => { seen.push(next); panel.updateContext({ ...CONTEXT, selection: next }); } });
  panel = second.panel;
  choose(control(region(job(second.root), "Bottom side"), "Work offset"), "G59");
  assert.equal(seen[0].setups.bottom.work_offset, 6);
  assert.doesNotMatch(text(job(second.root)), /Applying/);
  assert.equal(selectedText(control(region(job(second.root), "Bottom side"), "Work offset")), "G59");
});

test("with no part open, profiles still work and the setup choices are truthfully unavailable", () => {
  const { root, store, panel, changes } = mount({ context: null });
  assert.match(text(job(root)), /No part is open/);
  assert.equal(controls(job(root), /./).length, 0);
  type(control(editor(root), "Maximum spindle speed"), "18000");
  button(root, "Save changes").click();
  assert.deepEqual(writes(store), [{ method: "updateMachine", args: ["m-linux", { max_spindle_rpm: 18000 }] }]);

  panel.updateContext(CONTEXT);
  assert.equal(selectedText(control(region(job(root), "Bottom side"), "Machine")), "Second mill");
  panel.updateContext({ setups: [], selection: SELECTION });
  assert.match(text(job(root)), /no setups yet/);
  assert.deepEqual(changes, []);

  // A host that takes no changes gets read-only choices, not dead controls that look live.
  const readOnly = mount({ withHost: false });
  const select = control(region(job(readOnly.root), "Bottom side"), "Machine");
  assert.equal(select.disabled, true);
  assert.match(text(job(readOnly.root)), /shown read-only/);
});

test("changing a setup's library keeps its tool picks and says they name another library", () => {
  const { root, changes, panel } = mount();
  choose(control(region(job(root), "Setup top"), "Library"), /^Aluminium/);
  assert.deepEqual(changes[0].setups.top, { libraryId: "lib-b" });
  assert.deepEqual(changes[0].toolRefs, SELECTION.toolRefs);
  panel.updateContext({ ...CONTEXT, selection: changes[0] });
  assert.match(text(region(job(root), "Setup top")), /1 tool pick in Setup top still name tools from another library/);
  assert.doesNotMatch(text(region(job(root), "Bottom side")), /tool pick/);
});

test("a cancelled picker does nothing; a rejected file writes nothing and its words stay text", async () => {
  const { root, store, doc } = mount();
  const before = store.state;
  importWith(doc, root, "Import and merge…", null);
  await settle();
  assert.deepEqual(writes(store), []);
  assert.equal(notice(root), "All changes saved");

  const evil = "<img src=x onerror=alert(1)>";
  const bad = { ...machine("m-x", evil), max_feed_mm_min: -1 };
  importWith(doc, root, "Import and merge…", { name: `${evil}.json`, text: async () => bundle([bad]) });
  await settle();
  assert.equal(writes(store).length, 1);
  assert.deepEqual(writes(store)[0].args[1], { mode: "merge" });
  assert.deepEqual(store.state, before);
  const said = notice(root);
  assert.match(said, /was not imported; nothing was changed: The profile is not valid/);
  assert.ok(said.includes(evil));
  assert.match(said, /Maximum feed must be above 0/);
  assert.equal(doc.root.querySelectorAll("img").length, 0);

  importWith(doc, root, "Import and replace all…", { name: "broken.json", text: async () => "{not json" });
  await settle();
  assert.deepEqual(writes(store)[1].args[1], { mode: "replace" });
  assert.match(notice(root), /broken\.json was not imported; nothing was changed: Not a profile file/);
  assert.deepEqual(store.state, before);
});

test("only the latest file imports, in whatever order the reads finish", async () => {
  const { root, store, doc } = mount();
  const a = held("older.json", bundle([machine("m-a", "From A")]));
  const b = held("newer.json", bundle([machine("m-b", "From B")]));
  importWith(doc, root, "Import and merge…", a.file);
  assert.match(text(root), /Reading older\.json/);
  importWith(doc, root, "Import and merge…", b.file);
  b.release();
  await settle();
  a.release();
  await settle();
  const imports = writes(store);
  assert.equal(imports.length, 1);
  assert.match(imports[0].args[0], /From B/);
  assert.deepEqual(store.state.machines.map((m) => m.name), ["LinuxCNC mill", "Second mill", "From B"]);
  assert.match(notice(root), /Merged newer\.json/);
  assert.match(text(region(root, "Machine profiles")), /From B/);

  // A read that fails after a newer file was chosen says nothing over it.
  const c = held("late-failure.json", "");
  const d = held("replacement.json", bundle([machine("m-d", "Only D")]));
  importWith(doc, root, "Import and merge…", c.file);
  importWith(doc, root, "Import and replace all…", d.file);
  d.release();
  await settle();
  c.reject(new Error("disk went away"));
  await settle();
  assert.deepEqual(writes(store).at(-1).args[1], { mode: "replace" });
  assert.deepEqual(store.state.machines.map((m) => m.name), ["Only D"]);
  assert.match(notice(root), /Replaced all profiles with replacement\.json/);
});

test("an edit or a choice made while a file is read wins over the file", async () => {
  const { root, store, doc, panel } = mount();
  const a = held("profiles.json", bundle([machine("m-a", "From A")]));
  importWith(doc, root, "Import and replace all…", a.file);
  type(control(editor(root), "Maximum feed"), "4500");
  a.release();
  await settle();
  assert.deepEqual(writes(store), []);
  assert.match(notice(root), /profiles\.json was not imported: profiles or choices changed while it was being read/);
  assert.equal(control(editor(root), "Maximum feed").value, "4500");

  // A change made elsewhere (another panel) while reading also wins.
  const b = held("again.json", bundle([machine("m-b", "From B")]));
  importWith(doc, root, "Import and merge…", b.file);
  store.updateMachine("m-other", { mist: true });
  b.release();
  await settle();
  assert.equal(writes(store).filter((c) => c.method === "importJSON").length, 0);

  // A file that cannot be read is reported.
  const c = held("unreadable.json", "");
  importWith(doc, root, "Import and merge…", c.file);
  c.reject(new Error("permission denied"));
  await settle();
  assert.match(notice(root), /Could not read unreadable\.json: permission denied/);

  // Nothing lands after the panel is gone.
  const d = held("late.json", bundle([machine("m-d", "From D")]));
  importWith(doc, root, "Import and merge…", d.file);
  panel.destroy();
  d.release();
  await settle();
  assert.equal(writes(store).filter((c) => c.method === "importJSON").length, 0);
});

test("names from the store are shown as text", () => {
  const evil = '<b onmouseover="x()">bold</b><script>alert(1)</script>';
  const store = makeStore([machine("m-evil", evil)]);
  const { root, doc } = mount({ store });
  region(root, "Machine profiles").querySelectorAll("li button")[2].click();
  assert.equal(text(editor(root).querySelector("h2")), evil);
  assert.ok(text(region(root, "Machine profiles")).includes(evil));
  assert.ok(optionTexts(control(region(root, "Global defaults"), "Default machine")).includes(evil));
  assert.equal(doc.root.querySelectorAll("b, script").length, 0);
});

test("changes from elsewhere refresh the panel; a draft survives, is marked stale, and saves only its own fields", () => {
  const { root, store } = mount();
  type(control(editor(root), "Maximum feed"), "4200");
  store.updateMachine("m-linux", { max_spindle_rpm: 12000 });
  assert.equal(control(editor(root), "Maximum spindle speed").value, "12000");
  assert.equal(control(editor(root), "Maximum feed").value, "4200");
  assert.match(text(editor(root)), /saved profile changed since you started editing/);
  button(root, "Save changes").click();
  assert.deepEqual(writes(store).at(-1), { method: "updateMachine", args: ["m-linux", { max_feed_mm_min: 4200 }] });
  assert.equal(store.state.machines[0].max_spindle_rpm, 12000);

  // The profile disappears under a draft: the draft is offered back, not dropped.
  type(control(editor(root), "Clearance height"), "11");
  store.removeMachine("m-linux");
  assert.match(text(editor(root)), /no longer exists, so your unsaved changes to it cannot be saved/);
  assert.match(text(region(root, "Machine profiles")), /missing/);
  button(root, "Keep as new profile…").click();
  assert.equal(control(editor(root), "Clearance height").value, "11");
  type(control(editor(root), "Name"), "LinuxCNC mill again");
  button(root, "Create profile").click();
  const row = writes(store).at(-1).args[0];
  assert.equal(row.name, "LinuxCNC mill again");
  assert.equal(row.job.clearance_mm, 11);
  assert.equal(row.max_feed_mm_min, 4200);
});

test("export downloads the whole profile file; Close, Escape and destroy clean up", async () => {
  const { root, store, doc, closed, panel, container, hostNote } = mount();
  button(root, "Export all profiles").click();
  assert.equal(doc.downloads.length, 1);
  assert.equal(doc.downloads[0].name, "chipwise-profiles.json");
  assert.equal(await resolveObjectURL(doc.downloads[0].href).text(), store.exportJSON());
  assert.match(text(region(root, "Import and export")), /does not hold the current job's setup choices/);

  button(root, "Close").click();
  // Escape closes an open confirmation first, then the panel.
  button(root, "Delete…").click();
  key(button(root, "Keep it"), "Escape");
  assert.equal(buttons(root, "Delete profile").length, 0);
  assert.equal(closed.length, 1);
  key(button(root, "Close"), "Escape");
  assert.equal(closed.length, 2);

  // With unsaved changes, closing asks once instead of dropping them.
  type(control(editor(root), "Maximum feed"), "4100");
  button(root, "Close").click();
  assert.equal(closed.length, 2);
  assert.match(text(region(root, "Close with unsaved changes")), /1 profile has unsaved changes. Closing discards them/);
  button(root, "Keep editing").click();
  assert.equal(control(editor(root), "Maximum feed").value, "4100");
  key(button(root, "Close"), "Escape");
  button(root, "Close and discard").click();
  assert.equal(closed.length, 3);
  assert.deepEqual(writes(store), []);

  assert.equal(store.listeners, 1);
  panel.destroy();
  assert.equal(store.listeners, 0);
  assert.equal(resolveObjectURL(doc.downloads[0].href), undefined);
  assert.deepEqual(container.children, [hostNote]);
  store.updateMachine("m-other", { mist: true });
  panel.updateContext(CONTEXT);
  assert.deepEqual(container.children, [hostNote]);
  assert.equal(shown(hostNote), true);
});
