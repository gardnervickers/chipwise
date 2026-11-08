import test from "node:test";
import assert from "node:assert/strict";
import { installStepImportDom } from "./step-import-dom-fixture.mjs";
import { createStepImportPanel, stepBodyKey, summarizeStepImportResult } from "../src/ui/step-import-panel.js";

const A = `sha256:${"a1".repeat(32)}`;
const B = `sha256:${"b2".repeat(32)}`;
const libraries = (options = [{ id: "shop", label: "Shop mill", machine: "VMC 1100", tools: 14 }, { id: "sample", label: "Example tools", machine: "Sample mill", tools: 6, sample: true }]) =>
  ({ status: "available", options });
const extraction = { faces: 24, features: 6, families: [{ family: "holes", count: 4 }, { family: "pockets", count: 2 }], unclaimedFaces: 3, missingMeshFaces: 0, issues: 0, bindingStrength: "declared_loader_version_only", reportsSupplied: [] };
const source = (hash = A, selectedPart = "0", filename = "bracket.step") => ({ filename, contentHash: hash, byteLength: 4096, selectedPart });
const bodies = [{ part: "0", name: "Plate", faces: 24 }, { part: "2", name: "Plate", faces: 40 }, { part: "5", name: null, faces: 6 }];
const extracted = (epoch, extra = {}) => ({ epoch, phase: "extracted", source: source(), bodies: [], extraction, library: libraries(), ...extra });
const prepared = (extra = {}) => ({ sourceHash: A, part: "0", libraryId: "shop", machine: "VMC 1100", tools: 14, setups: 1, operations: 5, fixtures: 0, outcomes: [{ status: "requested", count: 5 }], skipped: 0, warnings: 0, adopted: false, ...extra });

function mount() {
  const dom = installStepImportDom();
  const intents = [];
  const panel = createStepImportPanel({ document: dom.document, onIntent: (intent) => intents.push(intent) });
  dom.document.body.append(panel.element);
  const root = panel.element;
  const fileInput = dom.find(root, (n) => n.tagName === "INPUT" && n.type === "file");
  const pick = (...files) => { fileInput.files = files; fileInput.dispatchEvent(dom.event("change")); };
  const radios = () => dom.all(root, (n) => n.tagName === "INPUT" && n.type === "radio");
  const select = () => dom.find(root, (n) => n.tagName === "SELECT");
  const nameInput = () => dom.find(root, (n) => n.tagName === "INPUT" && n.type === "text");
  const choose = (node, value) => { node.value = value; node.dispatchEvent(dom.event("change")); };
  return { dom, panel, root, intents, fileInput, pick, radios, select, nameInput, choose, text: () => dom.text(root) };
}

test("one .step/.stp file by picker or drop becomes a file intent; multiple, foreign and empty files get feedback instead", () => {
  const { dom, panel, root, intents, fileInput, pick } = mount();
  panel.update({ epoch: 1, phase: "empty", library: libraries() });
  const alert = dom.find(root, (n) => n.getAttribute?.("role") === "alert");

  dom.button(root, "Choose STEP file…").click();
  assert.equal(fileInput.clicks, 1);
  pick(dom.file("BRACKET.STP"));
  assert.deepEqual(intents.map(({ type, epoch, purpose, via, file }) => [type, epoch, purpose, via, file.name]), [["file", 1, "import", "picker", "BRACKET.STP"]]);
  assert.equal(fileInput.value, "", "the picker resets so the same file can be chosen again");
  pick();
  assert.equal(alert.hidden, true, "a dismissed picker is not an error");

  const enter = dom.drag("dragenter", []);
  root.dispatchEvent(enter);
  assert.equal(enter.defaultPrevented, true);
  assert.ok(root.classList.contains("is-dragover"));
  const over = dom.drag("dragover", []);
  root.dispatchEvent(over);
  assert.equal(over.dataTransfer.dropEffect, "copy");
  const textDrag = dom.drag("dragover", [], ["text/plain"]);
  root.dispatchEvent(textDrag);
  assert.equal(textDrag.defaultPrevented, false, "non-file drags are left alone");

  for (const [files, message] of [[[dom.file("a.step"), dom.file("b.stp")], /2 files were dropped/], [[dom.file("notes.txt")], /notes\.txt isn’t a STEP file/],
    [[dom.file("hollow.step", 0)], /hollow\.step is empty/], [[], /Nothing to open/]]) {
    root.dispatchEvent(dom.drag("drop", files));
    assert.equal(alert.hidden, false);
    assert.match(dom.text(alert), message);
  }
  assert.equal(root.classList.contains("is-dragover"), false);
  assert.equal(intents.length, 1);

  root.dispatchEvent(dom.drag("drop", [dom.file("Part.Step")]));
  assert.equal(intents.at(-1).via, "drop");
  assert.equal(intents.at(-1).file.name, "Part.Step");
  assert.equal(alert.hidden, true, "a valid file clears earlier feedback");
});

test("native controls, Escape cancels only while busy, and focus lands on the title when its control disappears", () => {
  const { dom, panel, root, intents } = mount();
  panel.update({ epoch: 4, phase: "working", progress: { stage: "planning", completed: 2, total: 5 }, source: source(), bodies: [], library: libraries() });
  const bar = dom.find(root, (n) => n.getAttribute?.("role") === "progressbar");
  assert.equal(bar.getAttribute("aria-valuenow"), "40");
  const cancel = dom.button(root, "Cancel");
  assert.equal(cancel.type, "button");
  cancel.focus();
  const escape = dom.event("keydown", { key: "Escape" });
  cancel.dispatchEvent(escape);
  cancel.dispatchEvent(dom.event("keydown", { key: "Escape" }));
  cancel.click();
  assert.equal(escape.defaultPrevented, true);
  assert.deepEqual(intents, [{ type: "cancel", epoch: 4, stage: "planning" }], "one cancel per accepted state");

  panel.update({ epoch: 4, phase: "working", progress: { stage: "planning", completed: 3, total: 5 }, source: source(), bodies: [], library: libraries() });
  assert.equal(dom.button(root, "Cancel"), cancel, "a progress tick updates in place");
  assert.equal(bar.getAttribute("aria-valuenow"), "60");
  assert.equal(dom.document.activeElement, cancel);

  panel.update(extracted(5, { attempt: { status: "cancelled" } }));
  const title = dom.find(root, (n) => n.tagName === "H2");
  assert.equal(dom.document.activeElement, title);
  root.dispatchEvent(dom.event("keydown", { key: "Escape" }));
  assert.equal(intents.length, 1, "Escape does nothing once nothing is running");
});

test("multiple bodies need an explicit choice qualified by the source; stale body events are refused", () => {
  const { dom, panel, root, intents, radios } = mount();
  assert.equal(panel.update({ epoch: 1, phase: "choose_body", source: source(A, null), bodies: [bodies[0]], library: libraries() }).reason, "invalid-state");
  assert.equal(panel.update({ epoch: 1, phase: "choose_body", source: source(A, null), bodies: [bodies[0], { ...bodies[1], part: 0 }], library: libraries() }).detail, "body part IDs are ambiguous");
  assert.equal(panel.update({ epoch: 1, phase: "choose_body", source: source(A, null), bodies, library: libraries() }).accepted, true);

  const extract = dom.button(root, "Inspect this body");
  assert.equal(radios().some((radio) => radio.checked), false, "no body is guessed");
  assert.equal(extract.disabled, true);
  extract.dispatchEvent(dom.event("click"));
  assert.equal(intents.length, 0);
  assert.match(dom.text(root), /share a name; the body number tells them apart/);

  const [first, second] = radios();
  second.click();
  assert.equal(extract.disabled, false);
  extract.click();
  extract.click();
  assert.deepEqual(intents, [{ type: "choose-body", epoch: 1, sourceHash: A, part: "2", bodyKey: stepBodyKey(A, "2") }]);
  assert.notEqual(stepBodyKey(A, "0"), stepBodyKey(B, "0"));

  panel.update({ epoch: 2, phase: "choose_body", source: source(B, null), bodies: [{ part: "0", name: "Plate", faces: 9 }, { part: "1", name: "Lid", faces: 4 }], library: libraries() });
  assert.equal(panel.drafts.bodyKey, null, "a new source clears the body draft");
  first.checked = true;
  first.dispatchEvent(dom.event("change"));
  assert.equal(panel.drafts.bodyKey, null, "a radio from source A cannot select body 0 of source B");
  assert.equal(radios().some((radio) => radio.checked), false);
  assert.equal(dom.button(root, "Inspect this body").disabled, true);
  extract.click();
  assert.equal(intents.length, 1, "the detached extract button of source A emits nothing");
  assert.equal(panel.update(extracted(1)).reason, "stale-epoch");
  assert.equal(panel.state.source.contentHash, B);
});

test("cancelled or retired completions cannot show a false ready, and retry carries only the current epoch and source", () => {
  const { dom, panel, root, intents, select, choose } = mount();
  panel.update(extracted(3));
  choose(select(), "shop");
  dom.button(root, "Prepare setup").click();
  assert.deepEqual(intents.at(-1), { type: "prepare", epoch: 3, sourceHash: A, part: "0", bodyKey: stepBodyKey(A, "0"), libraryId: "shop", displayName: null });

  panel.update({ ...extracted(4), phase: "working", progress: { stage: "planning" } });
  assert.ok(dom.find(root, (n) => n.getAttribute?.("role") === "progressbar").classList.contains("is-indeterminate"));
  dom.button(root, "Cancel").click();
  assert.deepEqual(intents.at(-1), { type: "cancel", epoch: 4, stage: "planning" });
  panel.update(extracted(5, { attempt: { status: "cancelled" } }));
  assert.match(dom.text(root), /Preparation was cancelled.*still current/);
  assert.ok(dom.button(root, "Prepare again"));
  assert.equal(panel.drafts.libraryId, "shop", "cancelling keeps the library choice");

  assert.equal(panel.update({ ...extracted(4), phase: "ready", prepared: prepared() }).reason, "stale-epoch");
  assert.equal(panel.update({ ...extracted(5), phase: "ready", prepared: prepared({ sourceHash: B }) }).detail, "prepared result belongs to a different source or body");
  assert.equal(panel.update({ ...extracted(5), phase: "ready", prepared: prepared({ part: "2" }) }).reason, "invalid-state");
  assert.doesNotMatch(dom.text(root), /Prepared/);
  assert.equal(root.dataset.phase, "extracted");

  panel.update({ epoch: 6, phase: "error", source: source(A, null), bodies: [], error: { stage: "extracting", code: "INVALID_GEOMETRY", message: "Unsupported mesh version" }, retry: { available: true }, library: libraries() });
  assert.match(dom.text(root), /Couldn’t recognize this body.*Unsupported mesh version.*INVALID_GEOMETRY/);
  const again = dom.button(root, "Try again");
  again.click();
  again.click();
  assert.deepEqual(intents.at(-1), { type: "retry", epoch: 6, sourceHash: A, part: null });
  assert.equal(intents.filter((intent) => intent.type === "retry").length, 1);
  panel.update({ epoch: 7, phase: "working", progress: { stage: "parts" }, source: source(A, null), bodies: [], library: libraries() });
  again.click();
  assert.equal(intents.filter((intent) => intent.type === "retry").length, 1, "a retired retry button emits nothing");

  panel.update({ epoch: 8, phase: "cancelled", source: { filename: "bracket.step", byteLength: 4096 }, bodies: [], retry: { available: false, reason: "The file is no longer held; choose it again." }, library: libraries() });
  assert.equal(dom.button(root, "Try again"), null);
  assert.match(dom.text(root), /Import cancelled.*Nothing was opened.*choose it again/);
});

test("edit drafts survive harmless renders; source-bound drafts clear on replacement while the library choice stays", () => {
  const { dom, panel, root, select, nameInput, choose } = mount();
  panel.update(extracted(1, { bodies: bodies.slice(0, 2) }));
  const name = nameInput();
  assert.equal(name.placeholder, "bracket · Plate");
  name.focus();
  name.value = "Bracket rev B";
  name.selectionStart = name.selectionEnd = 7;
  name.dispatchEvent(dom.event("input"));
  assert.equal(dom.text(dom.find(root, (n) => n.tagName === "H2")), "Bracket rev B");
  choose(select(), "sample");

  name.focus();
  panel.update(extracted(1, { bodies: bodies.slice(0, 2) }));
  panel.update(extracted(2, { bodies: bodies.slice(0, 2), library: libraries([{ id: "sample", label: "Example tools", machine: "Sample mill", tools: 6, sample: true },
    { id: "shop", label: "Shop mill", machine: "VMC 1100", tools: 14 }, { id: "new", label: "New", machine: "M", tools: 1 }]) }));
  assert.equal(nameInput(), name, "the name field is the same node");
  assert.equal(dom.document.activeElement, name, "and keeps focus and caret through a rebuild");
  assert.equal(name.selectionStart, 7);
  assert.deepEqual(panel.drafts, { bodyKey: null, displayName: "Bracket rev B", libraryId: "sample" });
  assert.equal(select().value, "sample");

  panel.update(extracted(3, { source: source(A, "2"), bodies: bodies.slice(0, 2) }));
  assert.equal(panel.drafts.displayName, "", "another body of the same file is another part name");
  assert.equal(name.value, "");
  assert.equal(panel.drafts.libraryId, "sample");

  name.value = "Second";
  name.dispatchEvent(dom.event("input"));
  panel.update({ epoch: 4, phase: "working", progress: { stage: "hashing" }, source: { filename: "other.step", byteLength: 10 }, bodies: [], library: libraries() });
  panel.update(extracted(5, { source: source(B, "0", "other.step") }));
  assert.deepEqual(panel.drafts, { bodyKey: null, displayName: "", libraryId: "sample" });
  assert.equal(nameInput().value, "");

  panel.update(extracted(6, { source: source(B, "0", "other.step"), library: libraries([{ id: "shop", label: "Shop mill", machine: "VMC 1100", tools: 14 }]) }));
  assert.equal(panel.drafts.libraryId, null, "a library the host no longer offers is dropped");

  nameInput().value = "Third";
  nameInput().dispatchEvent(dom.event("input"));
  panel.update({ epoch: 7, phase: "empty", library: libraries() });
  panel.update(extracted(8, { source: source(B, "0", "other.step") }));
  assert.equal(panel.drafts.displayName, "", "starting over forgets the name even when the same file returns");
});

test("library readiness is explicit: no default pick, the host's unavailable reason, sample libraries labelled", () => {
  const { dom, panel, root, intents, select, choose } = mount();
  panel.update(extracted(1, { library: { status: "unavailable", reason: "This browser session has no tool library loaded." } }));
  const prepare = dom.button(root, "Prepare setup");
  assert.equal(prepare.disabled, true);
  assert.equal(select(), null);
  assert.match(dom.text(root), /No machine and tool library.*This browser session has no tool library loaded\./);
  assert.match(dom.text(root), /No vise or fixtures are added/);
  prepare.dispatchEvent(dom.event("click"));
  assert.equal(intents.length, 0);

  panel.update(extracted(2, { library: libraries([{ id: "sample", label: "Example tools", machine: "Sample mill", tools: 6, sample: true }]) }));
  assert.equal(select().value, "", "a single offered library is still not chosen for the user");
  assert.equal(dom.button(root, "Prepare setup").disabled, true);
  assert.match(dom.text(root), /Choose a machine and tool library to prepare\./);
  const sampleNote = dom.find(root, (n) => /^Sample library: example tools, not your machine\.$/.test(dom.text(n)) && n.tagName === "P");
  assert.equal(sampleNote.hidden, true);
  choose(select(), "sample");
  assert.equal(sampleNote.hidden, false);
  assert.match(dom.text(root), /Sample mill · 6 tools/);
  dom.button(root, "Prepare setup").click();
  assert.equal(intents.at(-1).libraryId, "sample");

  panel.update(extracted(3, { library: { status: "loading" } }));
  assert.equal(dom.button(root, "Prepare setup").disabled, true);
  assert.equal(panel.drafts.libraryId, "sample", "a reload keeps the choice");
  panel.update(extracted(4));
  assert.equal(panel.drafts.libraryId, "sample");
  panel.update(extracted(5, { library: undefined }));
  assert.equal(panel.drafts.libraryId, null, "an undeclared library is not remembered as ready");
  assert.match(dom.text(root), /The host has not declared a machine and tool library\./);
});

test("prepared is not generated; an unplannable part keeps its features and names what can be corrected", () => {
  const { dom, panel, root, intents, select, choose } = mount();
  panel.update({ ...extracted(1), phase: "ready", prepared: prepared() });
  const text = dom.text(root);
  assert.match(text, /Prepared.*Not generated/);
  assert.match(text, /1 setup · 5 operations.*Library\s*Shop mill.*Fixtures\s*None.*Toolpaths\s*Not generated/);
  assert.doesNotMatch(dom.buttons(root).join("|"), /export|download|generate|save/i);
  dom.button(root, "Open in workspace").click();
  assert.deepEqual(intents.at(-1), { type: "open-prepared", epoch: 1, sourceHash: A, part: "0" });
  panel.update({ ...extracted(2), phase: "ready", prepared: prepared({ adopted: true }) });
  assert.equal(dom.button(root, "Open in workspace"), null);

  panel.update({ ...extracted(3), phase: "ready", prepared: prepared({ operations: 0, outcomes: [{ status: "refused", count: 2 }], skipped: 1 }) });
  assert.match(dom.text(root), /No operations were planned.*2 operations refused while planning.*1 feature skipped by the planner/);

  panel.update({ ...extracted(4, { source: source(A, "2"), bodies: bodies.slice(0, 2) }), phase: "unplannable", error: { code: "PLANNING_FAILED", message: "No tool fits the 4.2 mm holes" } });
  const correction = dom.text(root);
  assert.match(correction, /Needs correction/);
  assert.doesNotMatch(correction, /Prepared|Inspected/);
  assert.match(correction, /Operations couldn’t be planned.*No tool fits the 4\.2 mm holes.*PLANNING_FAILED.*recognized features are kept/);
  assert.match(correction, /Choose another machine and tool library.*Choose another body\..*Open a corrected STEP file\./);
  assert.match(correction, /24 faces · 6 features/);
  choose(select(), "shop");
  dom.button(root, "Prepare again").click();
  assert.deepEqual(intents.at(-1), { type: "prepare", epoch: 4, sourceHash: A, part: "2", bodyKey: stepBodyKey(A, "2"), libraryId: "shop", displayName: null });
  dom.button(root, "Choose another body").click();
  assert.deepEqual(intents.at(-1), { type: "change-body", epoch: 4, sourceHash: A });
});

test("reopening needs the matching STEP again: reselect, mismatch, checking and matched states", () => {
  const { dom, panel, root, intents, pick } = mount();
  const reopen = (status, extra = {}) => ({ expected: { filename: "bracket.step", contentHash: A, selectedPart: "2" }, status, ...extra });
  panel.update({ epoch: 1, phase: "reselect", reopen: reopen("needed"), bodies: [], library: libraries() });
  assert.match(dom.text(root), /Reselect the STEP file.*keep the file’s SHA-256 and body, not the file itself.*bracket\.step.*a1a1a1a1…a1a1/);
  dom.button(root, "Choose bracket.step…").click();
  pick(dom.file("bracket.step"));
  assert.deepEqual({ ...intents.at(-1), file: intents.at(-1).file.name },
    { type: "file", epoch: 1, purpose: "reselect", via: "picker", file: "bracket.step", expected: { filename: "bracket.step", contentHash: A, selectedPart: "2" } });

  panel.update({ epoch: 2, phase: "reselect", reopen: reopen("checking", { offered: { filename: "bracket.step" } }), bodies: [], library: libraries() });
  root.dispatchEvent(dom.event("keydown", { key: "Escape" }));
  assert.deepEqual(intents.at(-1), { type: "cancel", epoch: 2, stage: null });

  panel.update({ epoch: 3, phase: "reselect", reopen: reopen("mismatch", { offered: { filename: "other.step", contentHash: B } }), bodies: [], library: libraries() });
  assert.match(dom.text(root), /other\.step is a different file.*b2b2b2b2…b2b2.*a1a1a1a1…a1a1/);
  dom.button(root, "Start a new import instead").click();
  assert.deepEqual(intents.at(-1), { type: "start-over", epoch: 3, expectedHash: A });

  panel.update(extracted(4, { source: source(A, "2"), bodies: bodies.slice(0, 2), reopen: reopen("matched") }));
  assert.match(dom.text(root), /Matches saved project/);
  panel.update(extracted(5, { source: source(B, "0"), reopen: reopen("matched") }));
  assert.doesNotMatch(dom.text(root), /Matches saved project/, "a different source never borrows the match");
});

test("backend results reduce to plain display slices with source-qualified bodies", () => {
  const bytes = new Uint8Array([1, 2, 3]).buffer;
  const parts = [{ part: 0, name: "Plate", faces: 24 }, { part: 2, name: " ", faces: 40 }];
  const choice = summarizeStepImportResult({ status: "choose_part", source: { filename: "bracket.step", contentHash: A.toUpperCase().replace("SHA256", "sha256"), selectedPart: null, bytes }, parts });
  assert.deepEqual(choice, { source: { filename: "bracket.step", contentHash: A, byteLength: 3, selectedPart: null },
    bodies: [{ part: "0", name: "Plate", faces: 24 }, { part: "2", name: null, faces: 40 }] });

  const catalog = { features: [{ family: "holes" }, { family: "holes" }, { family: "pockets" }], issues: [{ code: "missing_face_reference" }],
    accounting: { suppliedFaces: 24, recognizedFeatures: 3, unclaimedFaceIds: [7, 8] }, meshEvidence: { missing: [10] },
    reports: { refused: { availability: "not_supplied" }, unexplained: { availability: "supplied" }, unproved: { availability: "not_supplied" } }, bindingStrength: "declared_loader_version_only" };
  const document = { source: { contentHash: A, selectedPart: "2" }, snapshots: { profiles: [{ id: "cam-library", values: { machine: { name: "VMC 1100" } } }], tools: [{}, {}] },
    setups: [{ fixtures: [] }], operations: [{}, {}, {}] };
  const ready = summarizeStepImportResult({ status: "ready", source: { filename: "bracket.step", contentHash: A, selectedPart: "2", bytes },
    detection: { parts, selectedPart: 2 }, catalog, store: { document, generated: null }, bindings: { metadata: { skipped: [{ feature: "f" }] } },
    planning: { operationOutcomes: [{ id: "a", status: "requested" }, { id: "b", status: "requested" }, { id: "c", status: "refused" }] } }, { libraryId: "shop" });
  assert.deepEqual(ready.extraction, { faces: 24, features: 3, families: [{ family: "holes", count: 2 }, { family: "pockets", count: 1 }], unclaimedFaces: 2,
    missingMeshFaces: 1, issues: 1, bindingStrength: "declared_loader_version_only", reportsSupplied: ["unexplained"] });
  assert.deepEqual(ready.prepared, { sourceHash: A, part: "2", libraryId: "shop", machine: "VMC 1100", tools: 2, setups: 1, operations: 3, fixtures: 0,
    outcomes: [{ status: "requested", count: 2 }, { status: "refused", count: 1 }], skipped: 1, warnings: 0, adopted: false });
  assert.equal(JSON.stringify(ready).includes("bytes"), false);

  const { panel } = mount();
  assert.deepEqual(panel.update({ epoch: 1, phase: "ready", ...ready, library: libraries() }), { accepted: true });
  assert.throws(() => summarizeStepImportResult({ status: "cancelled" }), /Not a STEP import result/);
});
