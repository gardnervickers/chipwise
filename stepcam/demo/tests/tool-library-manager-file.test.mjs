// The Tool Library manager's profiles file: export, import through the store, file reads that
// finish out of order or fail, text from files shown as text, and clean-up on destroy.
import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { createDocument, text, find, press, control, type, choose, visible } from "./tool-library-manager-dom.mjs";
import { createContractStore, seedState, heldFile, settle, ProfileError } from "./tool-library-manager-store.mjs";
import { mountToolLibraryManager } from "../tool-library-manager.js";

const blobs = new Map();
beforeEach(() => {
  blobs.clear();
  URL.createObjectURL = (blob) => { const href = `blob:test/${blobs.size}`; blobs.set(href, blob); return href; };
  URL.revokeObjectURL = () => {};
});

function mount({ store = createContractStore(), context } = {}) {
  const doc = createDocument();
  const container = doc.createElement("div");
  doc.body.append(container);
  const handle = mountToolLibraryManager(container, { store, context, onClose: () => {} });
  const root = container.querySelector(".tlm");
  return {
    doc, container, root, store, handle,
    status: () => { const s = root.querySelector(".tlm-status"); return visible(s) ? text(s) : ""; },
    pick: (...files) => { const input = root.querySelector('input[type="file"]'); input.files = files; input.fire("change"); },
    imports: () => store.calls.filter((c) => c.name === "importJSON").map((c) => c.args),
  };
}

// A whole profiles file whose one library is called `name`.
function bundle(name, { libraryId = "lib-imported", toolName = "Imported end mill" } = {}) {
  const state = seedState();
  state.libraries = [{ ...state.libraries[0], id: libraryId, name, tools: state.libraries[0].tools.map((t, i) => ({ ...t, id: `${libraryId}-t${i}`, name: i === 0 ? toolName : t.name })) }];
  state.machines = [{ ...state.machines[0], id: `${libraryId}-mill` }];
  state.selection = { libraryId, machineId: `${libraryId}-mill` };
  return JSON.stringify(state);
}

test("export downloads the store's whole profile bundle and says it is every library and machine profile", async () => {
  const m = mount();
  assert.match(text(m.root.querySelector(".tlm-file")), /every tool library and machine profile in this browser, with the default choices; not just the library on screen/);
  press(m.root, "Export profiles file");
  assert.deepEqual(m.doc.downloads.map((d) => d.download), ["chipwise-profiles.json"]);
  assert.equal(await blobs.get(m.doc.downloads[0].href).text(), m.store.exportJSON());
  assert.match(m.status(), /Exported chipwise-profiles\.json: every tool library and machine profile/);

  m.root.querySelector(".tlm-tools").querySelectorAll("button").find((b) => text(b).startsWith("T1")).click();
  type(control(m.root.querySelector(".tlm-details"), "Feed"), "650");
  press(m.root, "Export profiles file");
  assert.match(m.status(), /Unsaved changes are not in the file/);
});

test("a cancelled picker changes nothing", async () => {
  const m = mount();
  m.pick();
  await settle();
  assert.deepEqual(m.imports(), []);
  assert.equal(m.status(), "");
});

test("an import goes to the store whole, with the mode chosen when the file was picked", async () => {
  const m = mount();
  const a = heldFile("tools.json", bundle("Imported tools"));
  choose(control(m.root, "On import"), "replace");
  m.pick(a.file);
  assert.match(m.status(), /Reading “tools\.json”…/);
  choose(control(m.root, "On import"), "merge");  // too late for the file already picked
  a.release();
  await settle();
  assert.deepEqual(m.imports(), [[bundle("Imported tools"), { mode: "replace" }]]);
  assert.match(m.status(), /Imported “tools\.json”\. Saved in this browser\./);
  assert.match(m.status(), /replaced by the file’s/);
  assert.deepEqual(m.store.state.libraries.map((l) => l.name), ["Imported tools"]);
  assert.match(text(find(m.root.querySelector(".tlm-libraries"), "button", "Imported tools")), /Default/);
  assert.match(text(m.root.querySelector(".tlm-tools")), /This library is no longer here/, "the library on screen went with the replace; nothing else is picked for the user");

  const b = heldFile("more.json", bundle("More tools", { libraryId: "lib-more" }));
  m.pick(b.file);
  b.release();
  await settle();
  assert.deepEqual(m.imports().at(-1)[1], { mode: "merge" });
  assert.deepEqual(m.store.state.libraries.map((l) => l.name), ["Imported tools", "More tools"]);
  assert.match(m.status(), /added to the ones here/);
});

test("a rejected import changes nothing and says where the problem is", async () => {
  const m = mount();
  const before = m.store.state;
  const broken = JSON.parse(bundle("Broken"));
  broken.libraries[0].tools[1].diameter = -1;
  for (const [name, content, why] of [
    ["broken.json", JSON.stringify(broken), /Library 1, tool 2, Cutting diameter: Value must be greater than 0/],
    ["notes.txt", "these are not profiles", /Import is not valid JSON/],
    ["again.json", m.store.exportJSON(), /must be globally unique/],
  ]) {
    const file = heldFile(name, content);
    m.pick(file.file);
    file.release();
    await settle();
    assert.match(m.status(), new RegExp(`Nothing was imported from “${name.replace(".", "\\.")}”`));
    assert.match(m.status(), why);
    assert.doesNotMatch(m.status(), /Saved in this browser/);
  }
  assert.equal(m.imports().length, 3);
  assert.deepEqual(m.store.state, before);
  assert.deepEqual(m.store.events, [], "no before or after events: nothing was written");
});

test("the newest file wins, whichever read finishes first", async () => {
  const m = mount();
  const a = heldFile("a.json", bundle("From A", { libraryId: "lib-a" }));
  const b = heldFile("b.json", bundle("From B", { libraryId: "lib-b" }));
  m.pick(a.file);
  m.pick(b.file);
  b.release();
  await settle();
  a.release();
  await settle();
  assert.deepEqual(m.imports().map(([text]) => JSON.parse(text).libraries[0].name), ["From B"]);

  const c = heldFile("c.json", bundle("From C", { libraryId: "lib-c" }));
  const d = heldFile("d.json", bundle("From D", { libraryId: "lib-d" }));
  m.pick(c.file);
  m.pick(d.file);
  c.release();
  await settle();
  assert.equal(m.imports().length, 1, "the older file finished first and was dropped");
  assert.match(m.status(), /Reading “d\.json”…/);
  d.release();
  await settle();
  assert.deepEqual(m.imports().map(([text]) => JSON.parse(text).libraries[0].name), ["From B", "From D"]);
  assert.match(m.status(), /Imported “d\.json”/);
});

test("an edit or a default change made while a file is read stops that import", async () => {
  const m = mount();
  const a = heldFile("a.json", bundle("From A", { libraryId: "lib-a" }));
  m.pick(a.file);
  type(control(m.root.querySelector(".tlm-details"), "Library name"), "Shop tools (renamed)");
  assert.match(m.status(), /Stopped importing “a\.json”: you made a change while it was being read\. Nothing was imported\./);
  a.release();
  await settle();
  assert.deepEqual(m.imports(), []);
  assert.equal(control(m.root.querySelector(".tlm-details"), "Library name").value, "Shop tools (renamed)");

  const b = heldFile("b.json", bundle("From B", { libraryId: "lib-b" }));
  m.pick(b.file);
  find(m.root.querySelector(".tlm-libraries"), "button", "Spare tools").click();
  press(m.root.querySelector(".tlm-details"), "Use as default");
  b.release();
  await settle();
  assert.deepEqual(m.imports(), []);
  assert.equal(m.store.state.selection.libraryId, "lib-spare");
});

test("a failed read imports nothing and says so; a stale failure says nothing", async () => {
  const m = mount();
  const a = heldFile("a.json", "{}");
  m.pick(a.file);
  a.fail(new Error("The file could not be read"));
  await settle();
  assert.match(m.status(), /Could not read “a\.json”\. Nothing was imported\./);
  assert.match(m.status(), /The file could not be read/);

  const b = heldFile("b.json", "{}");
  const c = heldFile("c.json", bundle("From C", { libraryId: "lib-c" }));
  m.pick(b.file);
  m.pick(c.file);
  b.fail(new Error("gone"));
  await settle();
  assert.match(m.status(), /Reading “c\.json”…/);
  c.release();
  await settle();
  assert.match(m.status(), /Imported “c\.json”/);
  assert.equal(m.imports().length, 1);
});

test("names and messages from files and the store are shown as text, never as markup", async () => {
  const store = createContractStore();
  const m = mount({ store });
  const file = heldFile("x.json", bundle('<img src=x onerror="alert(1)">', { libraryId: "lib-x", toolName: "<b>bold</b><script>alert(2)</script>" }));
  m.pick(file.file);
  file.release();
  await settle();
  find(m.root.querySelector(".tlm-libraries"), "button", '<img src=x onerror="alert(1)">').click();
  m.root.querySelector(".tlm-tools").querySelectorAll("button").find((b) => text(b).startsWith("T1")).click();
  assert.match(text(m.root), /<b>bold<\/b><script>alert\(2\)<\/script>/);
  assert.equal(control(m.root.querySelector(".tlm-details"), "Name").value, "<b>bold</b><script>alert(2)</script>");

  const original = store.importJSON;
  store.importJSON = () => { throw new ProfileError("PROFILE_INVALID", "<img src=y>", [{ path: "libraries.0.<i>", code: "PROFILE_INVALID", message: "<img src=z onerror=x>" }]); };
  const bad = heldFile("<svg onload=x>.json", "{}");
  m.pick(bad.file);
  bad.release();
  await settle();
  store.importJSON = original;
  assert.match(m.status(), /<img src=z onerror=x>/);
  assert.match(m.status(), /“<svg onload=x>\.json”/);
  for (const tag of ["img", "b", "script", "svg", "i"]) assert.equal(m.root.querySelectorAll(tag).length, 0, `no <${tag}> element`);
});

test("destroy unsubscribes, removes only the manager, and drops a read still in flight", async () => {
  const doc = createDocument();
  const container = doc.createElement("div");
  const neighbour = doc.createElement("p");
  container.append(neighbour);
  doc.body.append(container);
  const store = createContractStore();
  const handle = mountToolLibraryManager(container, { store, onClose: () => {} });
  assert.equal(store.listenerCount(), 1);
  const input = container.querySelector('input[type="file"]');
  const file = heldFile("late.json", bundle("Late", { libraryId: "lib-late" }));
  input.files = [file.file];
  input.fire("change");
  handle.destroy();
  handle.destroy();
  assert.equal(store.listenerCount(), 0);
  assert.deepEqual(container.children, [neighbour]);
  file.release();
  await settle();
  assert.equal(store.calls.filter((c) => c.name === "importJSON").length, 0);
  store.elsewhere.updateTool("lib-shop", "tool-em6", { feed_mm_min: 700 });
  assert.deepEqual(container.children, [neighbour]);
});
