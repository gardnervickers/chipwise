// STATE FIXTURE host for the STEP import panel. It plays the host's role (epochs, intent checks,
// state updates) with timers and invented results. There is no STEP parser, engine, worker,
// ProjectStore or Chipwise session here; the only real work is a local SHA-256 of a chosen file.
import { createStepImportPanel, shortHash } from "../src/ui/step-import-panel.js";

const $ = (id) => document.getElementById(id);
const FIXTURE_HASH = `sha256:${"5eed".repeat(16)}`;
const LIBRARIES = {
  available: { status: "available", options: [
    { id: "shop", label: "Shop VMC library", machine: "Fixture VMC", tools: 14 },
    { id: "sample", label: "Example tools", machine: "Sample mill", tools: 6, sample: true }] },
  loading: { status: "loading" },
  unavailable: { status: "unavailable", reason: "The fixture host has no machine/tool library loaded." },
};
const BODIES = {
  single: [{ part: "0", name: "Bracket", faces: 64 }],
  multi: [{ part: "1", name: "Plate", faces: 86 }, { part: "4", name: "Clamp pad", faces: 22 }, { part: "7", name: "Plate", faces: 12 }],
};
const EXTRACTION = {
  faces: 64, features: 9, families: [{ family: "holes", count: 6 }, { family: "pockets", count: 2 }, { family: "faces", count: 1 }],
  unclaimedFaces: 11, missingMeshFaces: 0, issues: 0, bindingStrength: "declared_loader_version_only", reportsSupplied: [],
};

let epoch = 0;
let timers = [];
let state = null;
let file = null; // { filename, byteLength, contentHash, script, bodies, selectedPart, blob }
let lastPrepared = null; // { expected: { filename, contentHash, selectedPart }, script, bodies }

const panel = createStepImportPanel({ onIntent: handle });
$("panel").append(panel.element);

function log(text, kind = "") {
  const item = document.createElement("li");
  item.className = kind;
  item.textContent = text;
  $("log").prepend(item);
}
function push(next, note = "") {
  state = { ...next, epoch, library: LIBRARIES[$("libraries").value] };
  const result = panel.update(state);
  $("epoch").textContent = `epoch ${epoch}`;
  $("state").textContent = JSON.stringify(state, null, 2);
  $("reopen").disabled = !lastPrepared;
  log(`update ${state.phase} @${epoch}${note ? ` (${note})` : ""} → ${result.accepted ? "accepted" : `refused: ${result.reason}${result.detail ? `, ${result.detail}` : ""}`}`, result.accepted ? "host" : "refused");
}
function advance() { epoch += 1; timers.forEach(clearTimeout); timers = []; return epoch; }
// Every scheduled completion re-checks its epoch, as a real host must for worker results.
function later(ms, mine, fn) { timers.push(setTimeout(() => { if (mine === epoch) fn(); else log(`retired completion @${mine} dropped by the host`, "host"); }, ms)); }
function refuse(intent, why) { log(`host refused ${intent.type} @${intent.epoch}: ${why}`, "refused"); }

const sourceOf = (selectedPart = file.selectedPart) => ({ filename: file.filename, byteLength: file.byteLength, contentHash: file.contentHash, selectedPart });
const bodiesOf = () => file.bodies;

async function sha256(blob) {
  if (blob.fixtureHash) return blob.fixtureHash;
  if (!globalThis.crypto?.subtle || !blob?.arrayBuffer) return FIXTURE_HASH;
  const digest = await crypto.subtle.digest("SHA-256", await blob.arrayBuffer());
  return `sha256:${[...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("")}`;
}

// The new file replaces the old one at once, so a cancel during hashing retries this file, never the last.
async function open(mine, blob, script) {
  file = { filename: blob.name, byteLength: blob.size, contentHash: null, script, bodies: BODIES[script === "multi" ? "multi" : "single"], selectedPart: null, blob };
  push({ phase: "working", progress: { stage: "hashing" }, source: { filename: blob.name, byteLength: blob.size }, bodies: [] });
  const hash = await sha256(blob);
  if (mine !== epoch) { log(`hash of ${blob.name} retired by a newer action`, "host"); return; }
  file.contentHash = hash;
  inspect(mine);
}
async function reselect(mine, blob, expected) {
  push({ phase: "reselect", reopen: { expected, status: "checking", offered: { filename: blob.name } }, bodies: [] });
  const hash = await sha256(blob);
  if (mine !== epoch) { log(`hash of ${blob.name} retired by a newer action`, "host"); return; }
  if (hash !== expected.contentHash) {
    push({ phase: "reselect", reopen: { expected, status: "mismatch", offered: { filename: blob.name, contentHash: hash } }, bodies: [] });
    return;
  }
  const known = lastPrepared?.expected.contentHash === hash ? lastPrepared : null;
  file = { filename: blob.name, byteLength: blob.size, contentHash: hash, script: known?.script ?? "multi", bodies: known?.bodies ?? BODIES.multi, selectedPart: null, blob };
  extract(mine, expected.selectedPart, { expected, status: "matched" });
}

function inspect(mine, selectedPart = null, reopen = null) {
  push({ phase: "working", progress: { stage: "parts" }, source: { filename: file.filename, byteLength: file.byteLength, contentHash: file.contentHash }, bodies: [], reopen });
  later(700, mine, () => {
    if (file.script === "unreadable") {
      push({ phase: "error", source: { filename: file.filename, byteLength: file.byteLength, contentHash: file.contentHash }, bodies: [],
        error: { stage: "parts", code: "INVALID_PARTS", message: "Fixture: STEP file contains no parts." }, retry: { available: true } });
      return;
    }
    if (file.bodies.length > 1 && selectedPart == null) { push({ phase: "choose_body", source: sourceOf(null), bodies: file.bodies, reopen }); return; }
    extract(mine, selectedPart ?? file.bodies[0].part, reopen);
  });
}
function extract(mine, part, reopen = null) {
  file.selectedPart = part;
  push({ phase: "working", progress: { stage: "extracting" }, source: sourceOf(part), bodies: bodiesOf(), reopen });
  later(900, mine, () => push({ phase: "extracted", source: sourceOf(part), bodies: bodiesOf(), reopen,
    extraction: { ...EXTRACTION, missingMeshFaces: file.script === "multi" ? 2 : 0 } }));
}
function plan(mine, libraryId) {
  const total = 4;
  const base = { source: sourceOf(), bodies: bodiesOf(), extraction: state.extraction, reopen: state.reopen ?? null };
  const tick = (completed) => {
    push({ ...base, phase: "working", progress: { stage: "planning", completed, total } }, `${completed}/${total}`);
    if (completed < total) { later(450, mine, () => tick(completed + 1)); return; }
    later(350, mine, () => {
      if (file.script === "correction" && libraryId !== "shop") {
        push({ ...base, phase: "unplannable", error: { code: "PLANNING_FAILED", message: "Fixture: the sample library has no drill for the 6.6 mm holes." } });
        return;
      }
      const library = LIBRARIES.available.options.find((option) => option.id === libraryId);
      lastPrepared = { expected: { filename: file.filename, contentHash: file.contentHash, selectedPart: file.selectedPart }, script: file.script, bodies: file.bodies };
      push({ ...base, phase: "ready", prepared: { sourceHash: file.contentHash, part: file.selectedPart, libraryId, machine: library.machine, tools: library.tools,
        setups: 1, operations: 5, fixtures: 0, outcomes: [{ status: "requested", count: 5 }], skipped: 0, warnings: 0, adopted: false } });
    });
  };
  tick(0);
}

function handle(intent) {
  log(`intent ${JSON.stringify({ ...intent, file: intent.file ? { name: intent.file.name, size: intent.file.size } : undefined })}`);
  // Host epoch check: anything made against an older state is refused, not acted on.
  if (intent.epoch !== epoch) { refuse(intent, `made at epoch ${intent.epoch}, host is at ${epoch}`); return; }
  if (intent.sourceHash && intent.sourceHash !== file?.contentHash) { refuse(intent, "different source"); return; }
  const mine = advance();
  switch (intent.type) {
    case "file":
      if (intent.purpose === "reselect") reselect(mine, intent.file, intent.expected);
      else open(mine, intent.file, $("script").value);
      return;
    case "choose-body": extract(mine, intent.part); return;
    case "change-body": push({ phase: "choose_body", source: sourceOf(null), bodies: file.bodies }); return;
    case "prepare": plan(mine, intent.libraryId); return;
    case "cancel":
      if (intent.stage === "planning") push({ phase: "extracted", source: sourceOf(), bodies: bodiesOf(), extraction: state.extraction, attempt: { status: "cancelled" } });
      else if (state.phase === "reselect") push({ phase: "reselect", reopen: { expected: state.reopen.expected, status: "needed" }, bodies: [] });
      else push({ phase: "cancelled", source: state.source, bodies: [], retry: file?.blob ? { available: true }
        : { available: false, reason: "Fixture: this jumped-to state holds no file. Choose one." } });
      return;
    case "retry":
      if (!file?.blob) { refuse(intent, "no file held"); return; }
      if (file.contentHash) inspect(mine, intent.part); else open(mine, file.blob, file.script);
      return;
    case "open-prepared": push({ ...state, prepared: { ...state.prepared, adopted: true } }, "fixture: no workspace exists here"); return;
    case "start-over": file = null; push({ phase: "empty", bodies: [] }); return;
    default: refuse(intent, "unknown intent");
  }
}

$("fixture-file").addEventListener("click", () => {
  const fixture = { name: "fixture-bracket.step", size: 48213, fixtureHash: FIXTURE_HASH };
  handle({ type: "file", epoch, purpose: state?.phase === "reselect" ? "reselect" : "import", via: "fixture", file: fixture,
    expected: state?.phase === "reselect" ? state.reopen.expected : null });
});
$("reopen").addEventListener("click", () => {
  advance();
  file = null;
  log("fixture: a new browser session opens the saved project JSON; the STEP bytes were not saved", "host");
  push({ phase: "reselect", reopen: { expected: lastPrepared.expected, status: "needed" }, bodies: [] });
});
// A worker completion that arrives after the host moved on. Sent straight to the panel to show its
// own epoch refusal; a real host drops these before they reach the panel.
$("stale").addEventListener("click", () => {
  if (epoch === 0) { advance(); push({ ...state }, "host moved on"); }
  const hash = file?.contentHash ?? FIXTURE_HASH;
  const part = file?.selectedPart ?? "0";
  const late = { epoch: epoch - 1, phase: "ready", library: LIBRARIES.available, bodies: [],
    source: { filename: file?.filename ?? "fixture-bracket.step", contentHash: hash, selectedPart: part },
    prepared: { sourceHash: hash, part, libraryId: "shop", machine: "Fixture VMC", tools: 14, setups: 1, operations: 5, fixtures: 0, outcomes: [], skipped: 0, warnings: 0 } };
  const result = panel.update(late);
  log(`late ready @${late.epoch} → ${result.accepted ? "ACCEPTED" : `refused: ${result.reason}`}`, result.accepted ? "host" : "refused");
});
$("libraries").addEventListener("change", () => { if (state) push({ ...state }, "library availability changed"); });

// Direct fixtures for every state, for review without walking the script.
const fixtureFile = (script = "multi") => ({ filename: "fixture-bracket.step", byteLength: 48213, contentHash: FIXTURE_HASH, script, bodies: BODIES[script === "multi" ? "multi" : "single"],
  selectedPart: null, blob: { name: "fixture-bracket.step", size: 48213, fixtureHash: FIXTURE_HASH } });
const JUMPS = {
  Empty: () => { file = null; return { phase: "empty", bodies: [] }; },
  Reading: () => { file = fixtureFile(); return { phase: "working", progress: { stage: "hashing" }, source: { filename: file.filename, byteLength: file.byteLength }, bodies: [] }; },
  "Choose body": () => { file = fixtureFile(); return { phase: "choose_body", source: sourceOf(null), bodies: file.bodies }; },
  Inspected: () => { file = fixtureFile(); file.selectedPart = "1"; return { phase: "extracted", source: sourceOf(), bodies: file.bodies, extraction: { ...EXTRACTION, missingMeshFaces: 2 } }; },
  Preparing: () => { file = fixtureFile(); file.selectedPart = "1"; return { phase: "working", progress: { stage: "planning", completed: 2, total: 4 }, source: sourceOf(), bodies: file.bodies, extraction: EXTRACTION }; },
  Prepared: () => { file = fixtureFile("single"); file.selectedPart = "0"; return { phase: "ready", source: sourceOf(), bodies: file.bodies, extraction: EXTRACTION,
    prepared: { sourceHash: FIXTURE_HASH, part: "0", libraryId: "shop", machine: "Fixture VMC", tools: 14, setups: 1, operations: 5, fixtures: 0, outcomes: [], skipped: 0, warnings: 0, adopted: false } }; },
  "Nothing planned": () => { file = fixtureFile("single"); file.selectedPart = "0"; return { phase: "ready", source: sourceOf(), bodies: file.bodies, extraction: EXTRACTION,
    prepared: { sourceHash: FIXTURE_HASH, part: "0", libraryId: "sample", machine: "Sample mill", tools: 6, setups: 1, operations: 0, fixtures: 0, outcomes: [{ status: "refused", count: 2 }], skipped: 3, warnings: 1, adopted: false } }; },
  "Needs correction": () => { file = fixtureFile("correction"); file.bodies = BODIES.multi; file.selectedPart = "1"; return { phase: "unplannable", source: sourceOf(), bodies: file.bodies, extraction: EXTRACTION,
    error: { code: "PLANNING_FAILED", message: "Fixture: the sample library has no drill for the 6.6 mm holes." } }; },
  "Read error": () => { file = fixtureFile("unreadable"); return { phase: "error", source: { filename: file.filename, byteLength: file.byteLength, contentHash: FIXTURE_HASH }, bodies: [],
    error: { stage: "parts", code: "INVALID_PARTS", message: "Fixture: STEP file contains no parts." }, retry: { available: true } }; },
  Cancelled: () => { file = fixtureFile(); return { phase: "cancelled", source: { filename: file.filename, byteLength: file.byteLength }, bodies: [], retry: { available: true } }; },
  Reselect: () => { file = null; return { phase: "reselect", reopen: { expected: { filename: "fixture-bracket.step", contentHash: FIXTURE_HASH, selectedPart: "1" }, status: "needed" }, bodies: [] }; },
  "Reselect mismatch": () => { file = null; return { phase: "reselect", bodies: [], reopen: { expected: { filename: "fixture-bracket.step", contentHash: FIXTURE_HASH, selectedPart: "1" }, status: "mismatch",
    offered: { filename: "bracket-rev-c.step", contentHash: `sha256:${"0bad".repeat(16)}` } } }; },
};
for (const [label, make] of Object.entries(JUMPS)) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = label;
  button.addEventListener("click", () => { advance(); push(make(), `jump: ${label}`); });
  $("jumps").append(button);
}

// Outside the panel a dropped file would make the browser navigate away from the demo.
for (const type of ["dragover", "drop"]) window.addEventListener(type, (event) => event.preventDefault());
log(`fixture host ready; fixture file SHA-256 ${shortHash(FIXTURE_HASH)}`, "host");
push({ phase: "empty", bodies: [] });
