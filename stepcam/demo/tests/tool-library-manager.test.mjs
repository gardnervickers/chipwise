// The Tool Library manager, driven through its DOM against a stand-in of the agreed profile
// store: what it shows, what it asks the store for, and what it keeps when the store says no.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createDocument, text, find, findAll, press, control, type, choose, key, visible } from "./tool-library-manager-dom.mjs";
import { createContractStore, seedState, COMMON, GEOMETRY } from "./tool-library-manager-store.mjs";
import { mountToolLibraryManager } from "../tool-library-manager.js";

const JOB = () => ({
  setups: [{ id: "top", label: "Top" }, { id: "bottom", label: "Bottom" }],
  selection: {
    libraryId: "lib-shop", machineId: "mill-1",
    setups: { top: { libraryId: "lib-shop", machineId: "mill-1", work_offset: 1 }, bottom: { libraryId: "lib-spare", machineId: "mill-1" } },
    toolRefs: [{ operationId: "top-1-roughing", setupId: "top", libraryId: "lib-shop", toolId: "tool-em6" }],
  },
});

function mount({ store = createContractStore(), context, onClose } = {}) {
  const doc = createDocument();
  const container = doc.createElement("div");
  doc.body.append(container);
  const closes = [];
  const handle = mountToolLibraryManager(container, { store, context, onClose: onClose ?? (() => closes.push("close")) });
  const root = container.querySelector(".tlm");
  return {
    doc, container, root, store, handle, closes,
    libraries: () => root.querySelector(".tlm-libraries"),
    tools: () => root.querySelector(".tlm-tools"),
    details: () => root.querySelector(".tlm-details"),
    status: () => { const s = root.querySelector(".tlm-status"); return visible(s) ? text(s) : ""; },
    openTool: (label) => find(root.querySelector(".tlm-tools"), "button", label).click(),
    openLibrary: (label) => find(root.querySelector(".tlm-libraries"), "button", label).click(),
    field: (label) => control(root.querySelector(".tlm-details"), label),
    fieldRow: (label) => control(root.querySelector(".tlm-details"), label).parentNode.parentNode,
    named: (name) => store.calls.filter((c) => c.name === name),
  };
}
const shopTool = (store, id) => store.state.libraries.find((l) => l.id === "lib-shop").tools.find((t) => t.id === id);

test("opens on the default library and its tools, offering the four supported cutter types", () => {
  const m = mount();
  const shop = find(m.libraries(), "button", "Shop tools");
  assert.match(text(shop), /Default/);
  assert.equal(shop.getAttribute("aria-current"), "true");
  assert.doesNotMatch(text(find(m.libraries(), "button", "Spare tools")), /Default/);
  assert.deepEqual(m.tools().querySelectorAll("button").filter((b) => /^T\d/.test(text(b))).map((b) => text(b).split(" ")[0]), ["T1", "T2", "T3"]);
  assert.deepEqual(control(m.tools(), "Cutter type").querySelectorAll("option").map(text), ["End mill", "Drill", "Thread mill", "Chamfer mill"]);
  assert.equal(find(m.details(), "button", "Default library").disabled, true);

  // Looking at another library is not choosing it.
  m.openLibrary("Spare tools");
  assert.match(text(m.tools()), /No tools in this library yet/);
  assert.equal(find(m.details(), "button", "Use as default").disabled, false);
  assert.deepEqual(m.store.mutations(), []);
  assert.equal(m.store.state.selection.libraryId, "lib-shop");
});

test("a tool form is the store's descriptors: IDs read only, T number and length register apart, flutes and material only when described", () => {
  const m = mount();
  m.openTool("T1");
  assert.deepEqual(m.named("toolFields").map((c) => c.args[0]), ["end_mill"]);
  const id = m.field("Stable tool ID");
  assert.equal(id.readOnly, true);
  assert.equal(id.value, "tool-em6");
  assert.equal(m.field("Revision").readOnly, true);
  assert.equal(m.field("Cutter type").readOnly, true);
  assert.equal(m.field("Cutter type").value, "End mill");
  assert.equal(m.field("Controller tool number (T)").value, "1");
  assert.equal(m.field("Length-register override").value, "");
  assert.equal(m.field("Flutes").value, "3");
  assert.equal(m.field("Tool material").value, "carbide");
  assert.equal(m.field("Holder diameter").value, "20");
  assert.match(text(m.details()), /Holder and reach/);
  m.handle.destroy();

  const plain = mount({ store: createContractStore({ fields: (t) => [...COMMON, ...GEOMETRY[t]].filter((s) => !["flutes", "tool_material"].includes(s.key)) }) });
  plain.openTool("T1");
  assert.throws(() => plain.field("Flutes"), /no control/);
  assert.throws(() => plain.field("Tool material"), /no control/);
  assert.equal(plain.field("Cutting diameter").value, "6");
});

test("edits stay a visible draft until saved, and saving sends only the changed fields", () => {
  const m = mount();
  m.openTool("T1");
  type(m.field("Cutting diameter"), "7");
  type(m.field("Flutes"), "");
  assert.match(text(m.fieldRow("Cutting diameter")), /Saved value: 6/);
  assert.match(text(m.fieldRow("Flutes")), /Saved value: 3/);
  assert.ok(findAll(m.details(), "span", "Unsaved changes").length, "the form says it has unsaved changes");
  assert.ok(findAll(m.tools(), "span", "Unsaved").length, "the tool row says so too");
  assert.equal(shopTool(m.store, "tool-em6").diameter, 6, "nothing is saved yet");
  assert.deepEqual(m.store.mutations(), []);

  key(m.field("Cutting diameter"), "Enter");
  assert.deepEqual(m.named("updateTool").map((c) => c.args), [["lib-shop", "tool-em6", { diameter: 7, flutes: null }]]);
  assert.deepEqual(m.store.events, ["before tool.update", "after tool.update"]);
  const saved = shopTool(m.store, "tool-em6");
  assert.equal(saved.diameter, 7);
  assert.equal("flutes" in saved, false);
  assert.match(m.status(), /Saved T1 6 mm end mill\. Saved in this browser\./);
  assert.equal(findAll(m.details(), "span", "Unsaved changes").length, 0);
  assert.doesNotMatch(text(m.details()), /Saved value/);
  assert.equal(m.field("Cutting diameter").value, "7");

  // Escape puts a field back to the saved value and leaves no draft behind.
  type(m.field("Spindle speed"), "9000");
  key(m.field("Spindle speed"), "Escape");
  assert.equal(m.field("Spindle speed").value, "10000");
  assert.equal(findAll(m.details(), "span", "Unsaved changes").length, 0);
  assert.equal(find(m.details(), "button", "Save tool").disabled, true);
});

test("the store's refusal keeps the draft, marks the field and reports nothing as saved", () => {
  const m = mount();
  m.openTool("T1");
  type(m.field("Stickout"), "200");
  press(m.details(), "Save tool");
  assert.deepEqual(m.named("updateTool").map((c) => c.args), [["lib-shop", "tool-em6", { stickout: 200 }]]);
  assert.match(m.status(), /Tool not saved\./);
  assert.match(m.status(), /Stickout: Stickout exceeds overall tool length/);
  assert.doesNotMatch(m.status(), /Saved in this browser/);
  assert.match(text(m.fieldRow("Stickout")), /Stickout exceeds overall tool length/);
  assert.equal(m.field("Stickout").getAttribute("aria-invalid"), "true");
  assert.equal(m.field("Stickout").value, "200", "the draft is kept");
  assert.equal(shopTool(m.store, "tool-em6").stickout, 50);
  assert.deepEqual(m.store.events, [], "no before/after: the store refused before writing");

  type(m.field("Stickout"), "70");
  assert.equal(m.field("Stickout").getAttribute("aria-invalid"), null);
  press(m.details(), "Save tool");
  assert.equal(shopTool(m.store, "tool-em6").stickout, 70);
  assert.match(m.status(), /Saved T1/);
});

test("values the descriptors rule out are caught before the store is asked", () => {
  const m = mount();
  m.openTool("T1");
  type(m.field("Cutting diameter"), "abc");
  assert.match(text(m.fieldRow("Cutting diameter")), /Type a number/);
  type(m.field("Flutes"), "2.5");
  assert.match(text(m.fieldRow("Flutes")), /A whole number/);
  type(m.field("Feed"), "");
  assert.match(text(m.fieldRow("Feed")), /Required/);
  type(m.field("Stepover"), "0");
  assert.match(text(m.fieldRow("Stepover")), /More than 0 mm/);
  press(m.details(), "Save tool");
  assert.deepEqual(m.named("updateTool"), []);
  assert.match(m.status(), /Not saved: fix the marked fields\./);
  assert.match(m.status(), /Cutting diameter: Type a number/);
});

test("a storage failure is reported as not saved and keeps the edit", () => {
  const m = mount();
  m.openTool("T1");
  m.store.failWrite("quota exceeded");
  type(m.field("Name"), "Roughing 6");
  press(m.details(), "Save tool");
  assert.match(m.status(), /could not store the change, so nothing was changed/);
  assert.match(m.status(), /Cannot save browser profiles: quota exceeded/);
  assert.equal(shopTool(m.store, "tool-em6").name, "6 mm end mill");
  assert.equal(m.field("Name").value, "Roughing 6");
  assert.ok(findAll(m.details(), "span", "Unsaved changes").length);

  press(m.details(), "Save tool");
  assert.equal(shopTool(m.store, "tool-em6").name, "Roughing 6");
});

test("without browser storage the manager says changes last only for the page", () => {
  const m = mount({ store: createContractStore({ persistence: { available: false, key: "chipwise.profiles.v1" } }) });
  assert.match(text(m.libraries()), /Browser storage is unavailable/);
  m.openTool("T1");
  type(m.field("Feed"), "650");
  press(m.details(), "Save tool");
  assert.match(m.status(), /Kept for this page only/);
  assert.doesNotMatch(m.status(), /Saved in this browser/);
});

test("a new tool starts from the store's template as an editable example and is created through the store", () => {
  const m = mount();
  choose(control(m.tools(), "Cutter type"), "drill");
  press(m.tools(), "New tool");
  assert.deepEqual(m.named("toolTemplate").map((c) => c.args), [["drill"]]);
  assert.match(text(m.details()), /New drill/);
  assert.match(text(m.details()), /Not saved yet/);
  assert.match(text(m.details()), /not a measured or verified tool/);
  assert.equal(m.field("Stable tool ID").value, "Assigned when saved");
  assert.equal(m.field("Controller tool number (T)").value, "4", "the next free T number in this library");
  assert.equal(m.doc.activeElement, m.field("Name"));
  assert.match(text(m.tools()), /New drill Not saved yet/);
  assert.equal(m.store.state.libraries[0].tools.length, 3);

  type(m.field("Cutting diameter"), "6.8");
  press(m.details(), "Create tool");
  const [[libraryId, row]] = m.named("createTool").map((c) => c.args);
  assert.equal(libraryId, "lib-shop");
  assert.equal(row.type, "drill");
  assert.equal(row.number, 4);
  assert.equal(row.diameter, 6.8);
  assert.equal(row.name, "New drill (example values)");
  assert.ok(!("id" in row) && !("revision" in row));
  const allowed = new Set([...COMMON, ...GEOMETRY.drill].map((s) => s.key));
  assert.deepEqual(Object.keys(row).filter((k) => !allowed.has(k)), []);
  assert.match(m.status(), /Created T4 New drill \(example values\)\. Saved in this browser\./);
  assert.match(text(m.details()), /T4 New drill/);
  assert.match(text(m.doc.activeElement), /T4/);
});

test("a new chamfer mill keeps the template's fixed angle; a second new tool waits for the first", () => {
  const m = mount();
  choose(control(m.tools(), "Cutter type"), "chamfer_mill");
  press(m.tools(), "New tool");
  assert.equal(m.field("Included chamfer angle").readOnly, true);
  choose(control(m.tools(), "Cutter type"), "end_mill");
  press(m.tools(), "New tool");
  assert.match(m.status(), /Create or discard the new chamfer mill first/);
  assert.match(text(m.details()), /New chamfer mill/);
  press(m.details(), "Create tool");
  const [[, row]] = m.named("createTool").map((c) => c.args);
  assert.equal(row.type, "chamfer_mill");
  assert.equal(row.angle, 90);
});

test("copying a tool asks the store, shows the new tool, and leaves the original and the job's reference alone", () => {
  const context = JOB();
  const before = structuredClone(context);
  const m = mount({ context });
  m.openTool("T1");
  press(m.details(), "Copy tool");
  assert.deepEqual(m.named("copyTool").map((c) => c.args.slice(0, 2)), [["lib-shop", "tool-em6"]]);
  assert.match(text(m.details()), /T4 6 mm end mill copy/);
  assert.match(m.status(), /Copied T1 as T4/);
  assert.match(m.status(), /Operations that use the original keep the original/);
  assert.ok(shopTool(m.store, "tool-em6"));
  assert.deepEqual(context, before);
});

test("deleting a tool the job uses names the operations and leaves the references for the job to resolve", () => {
  const context = JOB();
  const before = structuredClone(context);
  const m = mount({ context });
  assert.match(text(find(m.tools(), "button", "T1")), /In job/);
  m.openTool("T1");
  assert.match(text(m.details()), /Used by the current job: Operation top-1-roughing \(setup Top\)/);

  press(m.details(), "Delete tool…");
  const confirm = m.details().querySelector(".tlm-confirm");
  assert.match(text(confirm), /Delete T1 6 mm end mill\?/);
  assert.match(text(confirm), /Operation top-1-roughing \(setup Top\)/);
  assert.match(text(confirm), /choose replacement tools in the job/);
  assert.equal(text(m.doc.activeElement), "Cancel");
  key(m.doc.activeElement, "Escape");
  assert.equal(m.details().querySelector(".tlm-confirm"), null);
  assert.equal(text(m.doc.activeElement), "Delete tool…");
  assert.deepEqual(m.named("removeTool"), []);

  press(m.details(), "Delete tool…");
  press(m.details(), "Delete tool");
  assert.deepEqual(m.named("removeTool").map((c) => c.args), [["lib-shop", "tool-em6"]]);
  assert.equal(shopTool(m.store, "tool-em6"), undefined);
  assert.deepEqual(context, before, "the job's references are not cleared or retargeted");
  assert.deepEqual(m.named("select"), []);
  assert.match(m.status(), /still refers to it for 1 operation/);
  assert.match(text(m.libraries()), /1 operation in the job uses a tool that is no longer here/);
  assert.match(text(m.libraries()), /Operation top-1-roughing \(setup Top\)/);
  assert.doesNotMatch(text(m.tools()), /6 mm end mill/);
});

test("the job's own choices are shown apart from the default, and Use as default changes only the default", () => {
  const context = JOB();
  const before = structuredClone(context);
  const m = mount({ context });
  const job = m.libraries().querySelector(".tlm-job");
  assert.match(text(job), /Job library Shop tools/);
  assert.match(text(job), /Setup Top Shop tools/);
  assert.match(text(job), /Setup Bottom Spare tools/);
  assert.match(text(find(m.libraries(), "button", "Spare tools")), /Current job/);

  m.openLibrary("Spare tools");
  press(m.details(), "Use as default");
  assert.deepEqual(m.named("select").map((c) => c.args), [[{ libraryId: "lib-spare", machineId: "mill-1" }]]);
  assert.equal(m.store.state.selection.libraryId, "lib-spare");
  assert.match(text(find(m.libraries(), "button", "Spare tools")), /Default/);
  assert.match(m.status(), /“Spare tools” is now the default library/);
  // The job is the host's: still on the old default it follows; its own choices stay (F3 wording).
  assert.match(m.status(), /Where the open job still used the old default it follows this one and is planned again; a different library chosen for the job or a setup stays/);
  assert.deepEqual(context, before);
});

test("libraries are created, renamed, given defaults and copied through the store", () => {
  const m = mount();
  press(m.libraries(), "New library");
  assert.equal(m.doc.activeElement, m.field("Library name"));
  press(m.details(), "Create library");
  assert.deepEqual(m.named("createLibrary"), []);
  assert.match(text(m.fieldRow("Library name")), /Required/);

  type(m.field("Library name"), "Fixture tools");
  press(m.details(), "Create library");
  const [create] = m.named("createLibrary");
  assert.equal(create.args[0].name, "Fixture tools");
  const id = m.store.state.libraries.at(-1).id;
  assert.match(text(find(m.libraries(), "button", "Fixture tools")), /0 tools/);
  assert.equal(find(m.libraries(), "button", "Fixture tools").getAttribute("aria-current"), "true");
  assert.match(m.status(), /It has no tools yet/);
  assert.equal(m.store.state.selection.libraryId, "lib-shop", "a new library is not made the default");

  type(m.field("Library name"), "Fixture tools v2");
  type(m.field("Through-hole breakthrough"), "0.5");
  press(m.details(), "Save library");
  assert.deepEqual(m.named("updateLibrary").at(-1).args, [id, { name: "Fixture tools v2", defaults: { breakthrough_mm: 0.5 } }]);

  // Clearing an optional default removes it and leaves defaults the form does not show.
  m.openLibrary("Shop tools");
  assert.match(text(m.details()), /Roughing wall allowance/);
  assert.throws(() => m.field("Clearance"), /no control/);
  assert.match(text(m.details()), /Clearance and retract heights belong to the machine profile/);
  type(m.field("Through-hole breakthrough"), "");
  press(m.details(), "Save library");
  assert.deepEqual(m.named("updateLibrary").at(-1).args, ["lib-shop", { defaults: { breakthrough_mm: null } }]);
  assert.deepEqual(m.store.state.libraries[0].defaults, { plan: { second_side: true } });

  press(m.details(), "Copy library");
  assert.deepEqual(m.named("copyLibrary").map((c) => c.args[0]), ["lib-shop"]);
  const copy = m.store.state.libraries.at(-1);
  assert.equal(copy.name, "Shop tools copy");
  assert.equal(find(m.libraries(), "button", "Shop tools copy").getAttribute("aria-current"), "true");
  assert.match(text(m.tools()), /T1 6 mm end mill/);
  assert.equal(m.store.state.selection.libraryId, "lib-shop");
});

test("deleting the default library leaves the default unresolved until the user picks one", () => {
  const m = mount({ context: JOB() });
  type(m.field("Library name"), "Shop tools (edited)");
  press(m.details(), "Delete library…");
  const confirm = text(m.details().querySelector(".tlm-confirm"));
  assert.match(confirm, /Its 3 tools are deleted with it/);
  assert.match(confirm, /It is the default library/);
  assert.match(confirm, /The current job uses it \(the job’s library, setup Top\)/);
  assert.match(confirm, /1 operation in the current job uses its tools/);
  assert.match(confirm, /Your unsaved changes in it will be lost/);
  press(m.details(), "Delete library");
  assert.deepEqual(m.named("removeLibrary").map((c) => c.args), [["lib-shop"]]);
  assert.equal(m.store.state.selection.libraryId, "lib-shop", "the store keeps the missing ID; nothing picks another");
  assert.deepEqual(m.named("select"), []);
  assert.match(text(m.libraries()), /No default library/);
  assert.doesNotMatch(text(find(m.libraries(), "button", "Spare tools")), /Default/);
  assert.match(text(m.tools()), /Choose a library/);
  assert.match(text(m.libraries().querySelector(".tlm-job")), /Job library no longer here/);
  assert.match(m.status(), /No library is the default now/);

  m.openLibrary("Spare tools");
  press(m.details(), "Use as default");
  assert.deepEqual(m.named("select").map((c) => c.args), [[{ libraryId: "lib-spare", machineId: "mill-1" }]]);
});

test("Use as default reports the store's refusal when the default machine profile is missing", () => {
  const state = seedState();
  state.selection.machineId = "mill-gone";
  const m = mount({ store: createContractStore({ state }) });
  m.openLibrary("Spare tools");
  press(m.details(), "Use as default");
  assert.deepEqual(m.named("select").map((c) => c.args), [[{ libraryId: "lib-spare", machineId: "mill-gone" }]]);
  assert.match(m.status(), /The default library was not changed: the default machine profile is missing too/);
  assert.match(m.status(), /Selected profile no longer exists/);
  assert.equal(m.store.state.selection.libraryId, "lib-shop");
  assert.doesNotMatch(text(find(m.libraries(), "button", "Spare tools")), /Default/);
});

test("a change made elsewhere refreshes the manager without losing or replaying the draft", () => {
  const m = mount();
  m.openTool("T1");
  type(m.field("Cutting diameter"), "7");
  m.store.elsewhere.updateTool("lib-shop", "tool-em6", { spindle_rpm: 12000 });
  assert.equal(m.field("Spindle speed").value, "12000");
  assert.equal(m.field("Cutting diameter").value, "7");
  assert.match(text(m.details()), /saved values changed since you began editing/);
  press(m.details(), "Save tool");
  assert.deepEqual(m.named("updateTool").map((c) => c.args), [["lib-shop", "tool-em6", { diameter: 7 }]]);
  assert.equal(shopTool(m.store, "tool-em6").spindle_rpm, 12000);
});

test("drafts survive moving between tools, and Discard is the only thing that drops them", () => {
  const m = mount();
  m.openTool("T1");
  type(m.field("Feed"), "700");
  m.openTool("T3");
  assert.match(text(find(m.tools(), "button", "T1")), /Unsaved/);
  m.openTool("T1");
  assert.equal(m.field("Feed").value, "700");
  press(m.details(), "Discard changes");
  assert.equal(m.field("Feed").value, "600");
  assert.doesNotMatch(text(find(m.tools(), "button", "T1")), /Unsaved/);
  assert.deepEqual(m.store.mutations(), []);
});

test("Close asks about unsaved changes and otherwise just calls onClose", () => {
  const m = mount();
  press(m.root, "Close");
  assert.deepEqual(m.closes, ["close"]);

  m.openTool("T1");
  type(m.field("Feed"), "700");
  press(m.root, "Close");
  assert.deepEqual(m.closes, ["close"]);
  assert.match(text(m.root.querySelector(".tlm-notice")), /unsaved changes in 1 form/);
  assert.equal(text(m.doc.activeElement), "Keep editing");
  press(m.root, "Keep editing");
  assert.equal(m.field("Feed").value, "700");
  press(m.root, "Close");
  press(m.root, "Close without saving");
  assert.deepEqual(m.closes, ["close", "close"]);
  assert.deepEqual(m.store.mutations(), []);
});
