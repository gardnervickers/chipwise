/** Local STEP import panel: a native-DOM view of host-owned import state.
 *
 * The panel renders the plain state a host passes to update() and emits intents (file, body
 * choice, prepare, cancel, retry, ...). It owns no import client, ProjectStore, worker or source
 * bytes. Every intent carries the host epoch and source identity it was made against; the host
 * accepts or refuses it. Contract: apps/web/STEP_IMPORT_PANEL_API.md.
 */

const SVG = "http://www.w3.org/2000/svg";
const PHASES = new Set(["empty", "working", "choose_body", "extracted", "ready", "unplannable", "error", "cancelled", "reselect"]);
const STAGE_LABEL = {
  hashing: "Reading the file", parts: "Listing bodies", checking: "Checking the file",
  extracting: "Recognizing features", planning: "Planning setup and operations",
};
const STAGE_STEP = { hashing: 0, parts: 0, checking: 0, extracting: 1, planning: 2 };
const STEPS = ["Open", "Inspect", "Prepare"];
const HASH = /^sha256:[0-9a-f]{64}$/i;
const STEP_FILE = /\.(step|stp)$/i;
const ATTENTION = /refus|fail|block|skip|unsupported|uncertain/i;
// The approved workspace's 16px stroke icons (apps/web/src/ui/icons.js), as shape lists.
const dot = (cx, cy) => ["circle", { cx, cy, r: ".4", fill: "currentColor" }];
const ICONS = {
  file: [["path", { d: "M4 2.5h5.5L12.5 5.5v8H4z" }], ["path", { d: "M9.5 2.5v3h3" }]],
  alert: [["path", { d: "M8 2.5 14 13H2z" }], ["path", { d: "M8 6.5v3" }], dot("8", "11.3")],
  stop: [["circle", { cx: "8", cy: "8", r: "5.8" }], ["path", { d: "m5.5 5.5 5 5" }]],
  info: [["circle", { cx: "8", cy: "8", r: "5.8" }], ["path", { d: "M8 7.2v3.6" }], dot("8", "5.2")],
  check: [["path", { d: "m3.5 8.5 3 3 6-7" }]],
};
let instances = 0;

const copy = (value) => (value == null ? value : structuredClone(value));
const lower = (hash) => (hash == null ? null : String(hash).toLowerCase());
const count = (n) => Number(n ?? 0).toLocaleString("en-US");
const plural = (n, one, many = `${one}s`) => `${count(n)} ${Number(n) === 1 ? one : many}`;
const stem = (name) => String(name ?? "").replace(STEP_FILE, "");
const bodyLabel = (body) => (body?.name ? body.name : `Body ${body?.part}`);
const bytesLabel = (n) => (!Number.isFinite(n) ? null : n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(0)} KB` : `${(n / 1048576).toFixed(1)} MB`);

/** First and last hex digits of a sha256 identity, for display. The full value goes in a tooltip. */
export const shortHash = (hash) => {
  const hex = String(hash ?? "").replace(/^sha256:/i, "");
  return hex.length > 12 ? `${hex.slice(0, 8)}…${hex.slice(-4)}` : hex;
};

/** Opaque source-qualified body identity: the source SHA-256 and the backend part ID, never a name. */
export const stepBodyKey = (contentHash, part) => `${lower(contentHash)}#${String(part)}`;

/** One STEP file, by extension (case-insensitive), not empty. Returns {ok, file} or {ok:false, reason, message}. */
export function classifyStepFiles(files) {
  const list = files ? Array.from(files) : [];
  if (!list.length) return { ok: false, reason: "none", message: "Nothing to open. Choose a .step or .stp file." };
  if (list.length > 1) return { ok: false, reason: "multiple", message: `${list.length} files were dropped. Open one STEP file at a time.` };
  const [file] = list;
  const name = String(file?.name ?? "");
  if (!STEP_FILE.test(name)) return { ok: false, reason: "extension", message: `${name || "This file"} isn’t a STEP file. Choose a .step or .stp file.` };
  if (file.size === 0) return { ok: false, reason: "empty", message: `${name} is empty.` };
  return { ok: true, file };
}

/** Display slices of a createStepImportClient result: plain data, no bytes, buffers, stores or handles.
 * The host merges them into its panel state. `libraryId` names the host library option that was used. */
export function summarizeStepImportResult(result, { libraryId = null } = {}) {
  const status = result?.status;
  if (!["choose_part", "extracted", "ready", "unplannable"].includes(status)) throw new TypeError(`Not a STEP import result: ${status}`);
  const held = result.source;
  const parts = status === "choose_part" || status === "extracted" ? result.parts : result.detection?.parts;
  const source = { filename: held.filename, contentHash: lower(held.contentHash),
    byteLength: held.bytes?.byteLength ?? null, selectedPart: held.selectedPart == null ? null : String(held.selectedPart) };
  const bodies = (parts ?? []).map((part) => ({ part: String(part.part),
    name: typeof part.name === "string" && part.name.trim() ? part.name : null, faces: Number.isFinite(part.faces) ? part.faces : null }));
  const out = { source, bodies };
  if (status === "choose_part") return out;
  out.extraction = extractionSummary(result.catalog);
  if (status === "unplannable") out.error = { code: result.error?.code ?? "PLANNING_FAILED", message: String(result.error?.message ?? "Planning failed"), stage: "planning" };
  if (status === "ready") {
    const document = result.store.document;
    const profile = document.snapshots.profiles.find((entry) => entry.id === "cam-library")?.values ?? {};
    const outcomes = new Map();
    for (const outcome of result.planning?.operationOutcomes ?? []) outcomes.set(String(outcome.status), (outcomes.get(String(outcome.status)) ?? 0) + 1);
    const metadata = result.bindings?.metadata ?? {};
    out.prepared = { sourceHash: lower(document.source.contentHash), part: String(document.source.selectedPart), libraryId,
      machine: typeof profile.machine?.name === "string" ? profile.machine.name : null, tools: document.snapshots.tools.length,
      setups: document.setups.length, operations: document.operations.length,
      fixtures: document.setups.reduce((sum, setup) => sum + (setup.fixtures?.length ?? 0), 0),
      outcomes: [...outcomes].map(([key, n]) => ({ status: key, count: n })),
      skipped: Array.isArray(metadata.skipped) ? metadata.skipped.length : 0,
      warnings: Array.isArray(metadata.warnings) ? metadata.warnings.length : 0, adopted: false };
  }
  return out;
}

function extractionSummary(catalog) {
  const families = new Map();
  for (const feature of catalog.features) families.set(feature.family, (families.get(feature.family) ?? 0) + 1);
  return { faces: catalog.accounting.suppliedFaces, features: catalog.accounting.recognizedFeatures,
    families: [...families].map(([family, n]) => ({ family, count: n })).sort((a, b) => b.count - a.count || a.family.localeCompare(b.family)),
    unclaimedFaces: catalog.accounting.unclaimedFaceIds.length,
    missingMeshFaces: Array.isArray(catalog.meshEvidence?.missing) ? catalog.meshEvidence.missing.length : 0,
    issues: catalog.issues.length, bindingStrength: catalog.bindingStrength,
    reportsSupplied: ["refused", "unexplained", "unproved"].filter((name) => catalog.reports?.[name]?.availability === "supplied") };
}

function invalid(next) {
  if (!next || typeof next !== "object") return "state must be an object";
  if (!Number.isSafeInteger(next.epoch) || next.epoch < 0) return "epoch must be a non-negative integer";
  if (!PHASES.has(next.phase)) return `unknown phase ${next.phase}`;
  const source = next.source ?? null;
  if (source && (typeof source.filename !== "string" || !source.filename)) return "source.filename is required";
  if (source?.contentHash != null && !HASH.test(source.contentHash)) return "source.contentHash must be sha256:<64 hex>";
  const bodies = next.bodies ?? [];
  if (!Array.isArray(bodies)) return "bodies must be an array";
  const parts = bodies.map((body) => (body?.part == null ? "" : String(body.part)));
  if (parts.some((part) => !part)) return "every body needs its source part ID";
  if (new Set(parts).size !== parts.length) return "body part IDs are ambiguous";
  if (bodies.length && !source?.contentHash) return "bodies need a hashed source";
  if (["choose_body", "extracted", "unplannable", "ready"].includes(next.phase) && !source?.contentHash) return `${next.phase} needs source.contentHash`;
  if (next.phase === "choose_body" && bodies.length < 2) return "choose_body needs at least two bodies";
  const selected = source?.selectedPart ?? null;
  if (next.phase === "choose_body" && selected != null) return "choose_body cannot already have a selected part";
  if (["extracted", "unplannable", "ready"].includes(next.phase) && selected == null) return `${next.phase} needs source.selectedPart`;
  if (selected != null && bodies.length && !parts.includes(String(selected))) return "source.selectedPart is not one of the bodies";
  if (next.phase === "ready" && (lower(next.prepared?.sourceHash) !== lower(source.contentHash) || String(next.prepared?.part) !== String(selected))) {
    return "prepared result belongs to a different source or body";
  }
  if (next.phase === "working" && !STAGE_LABEL[next.progress?.stage]) return "working needs a known progress.stage";
  if (next.phase === "reselect" && !HASH.test(next.reopen?.expected?.contentHash ?? "")) return "reselect needs reopen.expected.contentHash";
  if (next.phase === "reselect" && next.reopen.status === "mismatch" && !next.reopen.offered?.filename) return "a reselect mismatch needs reopen.offered";
  return null;
}

/** Create one panel. The host appends `element`, calls update(state) and handles onIntent(intent). */
export function createStepImportPanel({ onIntent, document: doc = globalThis.document, label = "STEP part" } = {}) {
  if (typeof onIntent !== "function") throw new TypeError("createStepImportPanel needs an onIntent(intent) callback");
  if (!doc?.createElement) throw new TypeError("createStepImportPanel needs a DOM document");
  const uid = `sip-${++instances}`;
  let state = null;
  let destroyed = false;
  let regionKey = null;
  let optionsKey = null;
  let dragDepth = 0;
  const guard = new Set();
  const focusables = new Map();
  const refs = {};
  // Source-bound drafts (body choice, name) clear on source replacement; the library choice is not
  // source-bound and survives until the host stops offering it.
  const drafts = { sourceHash: null, bodyKey: null, nameKey: null, displayName: "", libraryId: null };

  function h(tag, props = {}, children = []) {
    const node = doc.createElement(tag);
    for (const [key, value] of Object.entries(props)) {
      if (value == null || value === false) continue;
      if (key === "class") node.className = value;
      else if (key === "text") node.textContent = value;
      else if (key === "on") for (const [type, fn] of Object.entries(value)) node.addEventListener(type, fn);
      else if (key === "focusKey") { node.dataset.focusKey = value; focusables.set(value, node); }
      else if (key === "data") Object.assign(node.dataset, value);
      else if (["type", "value", "checked", "disabled", "hidden", "name"].includes(key)) node[key] = value;
      else node.setAttribute(key, value === true ? "" : String(value));
    }
    for (const child of [children].flat(Infinity)) if (child != null && child !== false) node.append(child);
    return node;
  }
  function icon(name) {
    if (!doc.createElementNS) return null;
    const svg = doc.createElementNS(SVG, "svg");
    svg.setAttribute("class", "sip-i");
    svg.setAttribute("viewBox", "0 0 16 16");
    svg.setAttribute("aria-hidden", "true");
    for (const [tag, attrs] of ICONS[name] ?? []) {
      const shape = doc.createElementNS(SVG, tag);
      for (const [k, v] of Object.entries(attrs)) shape.setAttribute(k, v);
      svg.append(shape);
    }
    return svg;
  }
  const button = (text, onClick, { kind = "", focusKey, ...rest } = {}) =>
    h("button", { type: "button", class: `sip-btn ${kind}`.trim(), focusKey, on: { click: onClick }, ...rest }, [text]);
  const section = (title, children, cls = "") => h("section", { class: `sip-section ${cls}`.trim() },
    [title ? h("h3", { class: "sip-section-title", text: title }) : null, ...children]);
  const notice = (tone, title, children = []) => h("div", { class: `sip-notice ${tone}`.trim() },
    [icon(tone === "bad" ? "stop" : tone === "warn" ? "alert" : "info"), h("div", { class: "sip-notice-main" },
      [title ? h("p", { class: "sip-notice-title", text: title }) : null, ...children])]);
  const para = (text, cls = "sip-para") => h("p", { class: cls, text });
  const actions = (children) => h("div", { class: "sip-actions" }, children);

  // ---------------------------------------------------------------- persistent nodes
  const fileInput = h("input", { type: "file", class: "sip-file", accept: ".step,.stp", tabindex: "-1", "aria-hidden": "true",
    on: { change: () => { const files = fileInput.files; acceptFiles(files, "picker"); fileInput.value = ""; } } });
  const steps = h("ol", { class: "sip-steps", "aria-label": "Import steps" });
  const title = h("h2", { class: "sip-title", id: `${uid}-title`, tabindex: "-1" });
  const sub = h("p", { class: "sip-sub", hidden: true });
  const tags = h("div", { class: "sip-tags" });
  const live = h("div", { class: "sip-sr", role: "status", "aria-live": "polite" });
  const feedback = h("div", { class: "sip-feedback", role: "alert", hidden: true });
  const region = h("div", { class: "sip-region" });
  const nameInput = h("input", { type: "text", class: "sip-input", id: `${uid}-name`, autocomplete: "off", spellcheck: "false", maxlength: "120",
    "aria-describedby": `${uid}-name-hint`, focusKey: "name",
    on: { input: () => { if (!state || !["extracted", "unplannable"].includes(state.phase)) return; drafts.displayName = nameInput.value; renderHeader(); } } });
  const librarySelect = h("select", { class: "sip-select", id: `${uid}-library`, focusKey: "library",
    on: { change: () => chooseLibrary(librarySelect.value) } });
  const root = h("section", { class: "sip", "aria-label": label, data: { phase: "none" } }, [
    h("header", { class: "sip-head" }, [steps, title, sub, tags]),
    live, feedback, region, fileInput]);
  const permanent = new Map(focusables);

  const listeners = {
    dragenter: (event) => { if (!carriesFiles(event)) return; event.preventDefault(); dragDepth += 1; root.classList.add("is-dragover"); },
    dragover: (event) => { if (!carriesFiles(event)) return; event.preventDefault(); if (event.dataTransfer) event.dataTransfer.dropEffect = "copy"; },
    dragleave: (event) => { if (!carriesFiles(event)) return; dragDepth = Math.max(0, dragDepth - 1); if (!dragDepth) root.classList.remove("is-dragover"); },
    drop: (event) => {
      if (!carriesFiles(event)) return;
      event.preventDefault();
      dragDepth = 0;
      root.classList.remove("is-dragover");
      acceptFiles(event.dataTransfer.files, "drop");
    },
    keydown: (event) => { if (event.key === "Escape" && busy()) { event.preventDefault(); cancel(); } },
  };
  for (const [type, fn] of Object.entries(listeners)) root.addEventListener(type, fn);
  const carriesFiles = (event) => Array.from(event.dataTransfer?.types ?? []).includes("Files");

  // ---------------------------------------------------------------- state
  function update(next) {
    if (destroyed) return { accepted: false, reason: "destroyed" };
    const problem = invalid(next);
    if (problem) return { accepted: false, reason: "invalid-state", detail: problem };
    if (state && next.epoch < state.epoch) return { accepted: false, reason: "stale-epoch" };
    let snapshot;
    try { snapshot = copy(next); } catch { return { accepted: false, reason: "invalid-state", detail: "state must be plain data" }; }
    if (snapshot.source?.contentHash) snapshot.source.contentHash = lower(snapshot.source.contentHash);
    if (snapshot.source?.selectedPart != null) snapshot.source.selectedPart = String(snapshot.source.selectedPart);
    snapshot.bodies = (snapshot.bodies ?? []).map((body) => ({ ...body, part: String(body.part) }));
    const previous = state;
    state = snapshot;
    guard.clear();
    reconcileDrafts();
    if (previous?.phase !== state.phase || previous?.source?.contentHash !== state.source?.contentHash) setFeedback("");
    render(previous);
    return { accepted: true };
  }

  function reconcileDrafts() {
    const hash = state.source?.contentHash ?? null;
    if (state.phase === "empty" || !state.source || (hash && hash !== drafts.sourceHash)) {
      drafts.bodyKey = null; drafts.nameKey = null; drafts.displayName = "";
      drafts.sourceHash = hash;
    }
    if (drafts.bodyKey && !bodies().some((body) => body.key === drafts.bodyKey)) drafts.bodyKey = null;
    const nameKey = hash && state.source.selectedPart != null ? stepBodyKey(hash, state.source.selectedPart) : null;
    if (nameKey && drafts.nameKey && nameKey !== drafts.nameKey) drafts.displayName = "";
    if (nameKey) drafts.nameKey = nameKey;
    // A cleared name also clears a focused field; sync() otherwise leaves the field being typed in alone.
    if (!drafts.displayName) nameInput.value = "";
    const library = state.library;
    if (drafts.libraryId && (!library || library.status === "unavailable"
      || (library.status === "available" && !(library.options ?? []).some((option) => option.id === drafts.libraryId)))) drafts.libraryId = null;
  }

  const bodies = () => (state?.source?.contentHash ? state.bodies.map((body) => ({ ...body, key: stepBodyKey(state.source.contentHash, body.part) })) : []);
  const selectedBody = () => bodies().find((body) => body.part === state.source?.selectedPart) ?? null;
  const busy = () => Boolean(state && !destroyed && (state.phase === "working" || (state.phase === "reselect" && state.reopen?.status === "checking")));
  function library() {
    const declared = state?.library;
    if (declared?.status !== "available" || drafts.libraryId == null) return null;
    return (declared.options ?? []).find((option) => option.id === drafts.libraryId) ?? null;
  }
  function prepareBlock() {
    if (!state || !["extracted", "unplannable"].includes(state.phase)) return "Nothing is ready to prepare.";
    const declared = state.library;
    if (!declared || declared.status === "unavailable") return declared?.reason ? `No machine and tool library: ${declared.reason}` : "The host has not declared a machine and tool library.";
    if (declared.status === "loading") return "Loading machine and tool libraries…";
    if (!(declared.options ?? []).length) return "No machine and tool library is available.";
    if (!library()) return "Choose a machine and tool library to prepare.";
    return null;
  }
  const defaultName = () => {
    const base = stem(state?.source?.filename ?? "");
    const body = selectedBody();
    return body && state.bodies.length > 1 ? `${base} · ${bodyLabel(body)}` : base;
  };

  // ---------------------------------------------------------------- intents
  function emit(intent) {
    if (destroyed) return false;
    onIntent(Object.freeze(intent));
    return true;
  }
  // One command per kind per accepted state: double activation cannot queue two prepares.
  function command(type, extra = {}) {
    const key = `${type}:${state.epoch}`;
    if (guard.has(key)) return false;
    guard.add(key);
    return emit({ type, epoch: state.epoch, ...extra });
  }
  function acceptFiles(files, via) {
    if (destroyed || !state) return;
    const verdict = classifyStepFiles(files);
    if (!verdict.ok) { if (!(via === "picker" && verdict.reason === "none")) setFeedback(verdict.message); return; }
    setFeedback("");
    const reselect = state.phase === "reselect";
    emit({ type: "file", epoch: state.epoch, purpose: reselect ? "reselect" : "import", via, file: verdict.file,
      expected: reselect ? { filename: state.reopen.expected.filename ?? null, contentHash: lower(state.reopen.expected.contentHash),
        selectedPart: state.reopen.expected.selectedPart == null ? null : String(state.reopen.expected.selectedPart) } : null });
  }
  function openPicker() { if (!destroyed) fileInput.click(); }
  function chooseBodyDraft(key) {
    // A radio rendered for an earlier source or body list is refused here, not trusted.
    if (state?.phase !== "choose_body" || !bodies().some((body) => body.key === key)) { sync(); return; }
    drafts.bodyKey = key;
    sync();
  }
  function chooseBody() {
    if (state?.phase !== "choose_body") return;
    const body = bodies().find((entry) => entry.key === drafts.bodyKey);
    if (body) command("choose-body", { sourceHash: state.source.contentHash, part: body.part, bodyKey: body.key });
  }
  function chooseLibrary(id) {
    if (!state || state.library?.status !== "available") return;
    drafts.libraryId = (state.library.options ?? []).some((option) => option.id === id) ? id : null;
    sync();
  }
  function prepare() {
    if (prepareBlock()) return;
    const { contentHash, selectedPart } = state.source;
    command("prepare", { sourceHash: contentHash, part: selectedPart, bodyKey: stepBodyKey(contentHash, selectedPart),
      libraryId: library().id, displayName: drafts.displayName.trim() || null });
  }
  function cancel() { if (busy()) command("cancel", { stage: state.progress?.stage ?? null }); }
  function retry() {
    if (["error", "cancelled"].includes(state?.phase) && state.retry?.available) {
      command("retry", { sourceHash: state.source?.contentHash ?? null, part: state.source?.selectedPart ?? null });
    }
  }
  function changeBody() {
    if (["extracted", "unplannable"].includes(state?.phase) && state.bodies.length > 1) command("change-body", { sourceHash: state.source.contentHash });
  }
  function openPrepared() {
    if (state?.phase === "ready" && !state.prepared.adopted) command("open-prepared", { sourceHash: state.source.contentHash, part: state.source.selectedPart });
  }
  function startOver() {
    if (state?.phase === "reselect") command("start-over", { expectedHash: lower(state.reopen.expected.contentHash) });
  }

  // ---------------------------------------------------------------- render
  function setFeedback(text) {
    feedback.textContent = text;
    feedback.hidden = !text;
  }

  function render(previous) {
    root.dataset.phase = state.phase;
    const key = JSON.stringify({ ...state, epoch: undefined, progress: state.progress?.stage ?? null });
    if (key !== regionKey) {
      regionKey = key;
      const active = doc.activeElement;
      const hadFocus = Boolean(active && active !== root && root.contains(active));
      const focusKey = hadFocus ? active.dataset?.focusKey : null;
      const caret = active === nameInput ? [nameInput.selectionStart, nameInput.selectionEnd] : null;
      focusables.clear();
      for (const [k, node] of permanent) focusables.set(k, node);
      for (const k of Object.keys(refs)) delete refs[k];
      region.replaceChildren(...build().filter(Boolean));
      const target = focusKey ? focusables.get(focusKey) : null;
      if (target && root.contains(target) && !target.disabled) {
        target.focus();
        if (caret && Number.isInteger(caret[0])) nameInput.setSelectionRange?.(caret[0], caret[1]);
      }
      else if (hadFocus && !(doc.activeElement?.isConnected && root.contains(doc.activeElement))) title.focus();
    }
    if (previous?.phase !== state.phase) live.textContent = announcement();
    sync();
  }

  function sync() {
    if (!state) return;
    renderHeader();
    for (const [key, radio] of refs.radios ?? []) {
      radio.checked = key === drafts.bodyKey;
      radio.parentNode?.classList.toggle("is-selected", radio.checked);
    }
    if (refs.extract) refs.extract.disabled = !drafts.bodyKey;
    if (root.contains(nameInput)) {
      nameInput.placeholder = defaultName();
      if (doc.activeElement !== nameInput && nameInput.value !== drafts.displayName) nameInput.value = drafts.displayName;
    }
    syncLibrary();
    if (refs.prepare) {
      const block = prepareBlock();
      refs.prepare.disabled = Boolean(block);
      refs.prepareReason.textContent = block ?? "";
      refs.prepareReason.hidden = !block;
    }
    if (refs.bar) {
      const { completed, total } = state.progress ?? {};
      const known = Number.isFinite(completed) && Number.isFinite(total) && total > 0;
      refs.bar.classList.toggle("is-indeterminate", !known);
      if (known) {
        const fraction = Math.min(1, Math.max(0, completed / total));
        refs.bar.setAttribute("aria-valuenow", String(Math.round(fraction * 100)));
        refs.fill.style.width = `${(fraction * 100).toFixed(1)}%`;
        refs.count.textContent = `${count(Math.min(completed, total))} of ${count(total)}`;
      } else {
        refs.bar.removeAttribute("aria-valuenow");
        refs.fill.style.width = "";
        refs.count.textContent = "";
      }
    }
  }

  function syncLibrary() {
    if (!root.contains(librarySelect) || state.library?.status !== "available") return;
    const options = state.library.options ?? [];
    const key = JSON.stringify(options.map((option) => [option.id, option.label, option.sample === true]));
    if (key !== optionsKey) {
      optionsKey = key;
      librarySelect.replaceChildren(h("option", { value: "", text: "Choose a library…" }),
        ...options.map((option) => h("option", { value: option.id, text: option.sample ? `${option.label} (sample)` : option.label })));
    }
    const chosen = library();
    librarySelect.value = chosen?.id ?? "";
    librarySelect.classList.toggle("is-empty", !chosen);
    if (refs.libraryMeta) {
      refs.libraryMeta.textContent = chosen ? [chosen.machine, chosen.tools == null ? null : plural(chosen.tools, "tool")].filter(Boolean).join(" · ") : "";
      refs.libraryMeta.hidden = !chosen;
      refs.sampleNote.hidden = !chosen?.sample;
    }
  }

  function stepModel() {
    const phase = state.phase;
    const at = phase === "empty" || phase === "reselect" ? 0
      : phase === "working" ? STAGE_STEP[state.progress.stage]
        : phase === "choose_body" || phase === "extracted" ? 1
          : phase === "ready" || phase === "unplannable" ? 2
            : STAGE_STEP[state.error?.stage] ?? (state.source?.contentHash ? 1 : 0);
    return STEPS.map((name, index) => ({ name, status: index < at ? "done" : index > at ? "todo"
      : phase === "ready" ? "done" : phase === "unplannable" || phase === "error" ? "attention" : "current" }));
  }

  function renderHeader() {
    steps.replaceChildren(...stepModel().map(({ name, status }, index) => h("li", { class: `sip-step ${status}`, "aria-current": status === "current" || status === "attention" ? "step" : null },
      [h("span", { class: "sip-step-mark", "aria-hidden": "true" }, [status === "done" ? icon("check") : String(index + 1)]),
        h("span", { class: "sip-step-name", text: name }),
        h("span", { class: "sip-sr", text: { done: " (done)", todo: "", current: " (current)", attention: " (needs attention)" }[status] })])));
    const source = state.source;
    title.textContent = state.phase === "empty" ? "Open a STEP part"
      : state.phase === "reselect" ? "Reselect the STEP file"
        : source ? (drafts.displayName.trim() || defaultName() || source.filename) : "Opening a STEP file";
    const body = selectedBody();
    const facts = state.phase === "empty" || state.phase === "reselect" || !source ? []
      : [source.filename, body && (state.bodies.length > 1 || body.name) ? `${bodyLabel(body)} (body ${body.part})` : null,
        source.contentHash ? `SHA-256 ${shortHash(source.contentHash)}` : bytesLabel(source.byteLength)].filter(Boolean);
    sub.textContent = facts.join(" · ");
    sub.hidden = !facts.length;
    if (source?.contentHash) sub.setAttribute("title", source.contentHash); else sub.removeAttribute("title");
    const list = [];
    if (state.phase === "extracted") list.push(["", "Inspected"]);
    if (state.phase === "ready") list.push(["ok", "Prepared"], ["", "Not generated"]);
    if (state.phase === "unplannable") list.push(["warn", "Needs correction"]);
    if (state.reopen?.status === "matched" && lower(state.reopen.expected?.contentHash) === source?.contentHash) list.push(["ok", "Matches saved project"]);
    tags.replaceChildren(...list.map(([tone, text]) => h("span", { class: `sip-tag ${tone}`.trim(), text })));
    tags.hidden = !list.length;
  }

  function announcement() {
    const name = title.textContent;
    switch (state.phase) {
      case "working": return `${STAGE_LABEL[state.progress.stage]}…`;
      case "choose_body": return `${state.source.filename} has ${state.bodies.length} bodies. Choose one.`;
      case "extracted": return `${name} inspected. Choose a library and prepare.`;
      case "ready": return `${name} prepared. Toolpaths are not generated.`;
      case "unplannable": return "Operations couldn’t be planned. The recognized features are kept.";
      case "error": return `Import failed. ${state.error?.message ?? ""}`.trim();
      case "cancelled": return "Import cancelled.";
      case "reselect": return state.reopen?.status === "mismatch" ? "That file doesn’t match the saved project." : "Choose the original STEP file again.";
      default: return "";
    }
  }

  function build() {
    switch (state.phase) {
      case "empty": return [dropZone("Drop a .step or .stp file", "Choose STEP file…"), sessionNote()];
      case "working": return buildWorking();
      case "choose_body": return buildChooseBody();
      case "extracted": case "unplannable": return buildInspected();
      case "ready": return buildReady();
      case "error": return buildFailed();
      case "cancelled": return buildFailed();
      case "reselect": return buildReselect();
      default: return [];
    }
  }

  function sessionNote() {
    return para("The file stays in this browser session. A saved project keeps its SHA-256 and body, not the file.", "sip-note");
  }
  function dropZone(heading, label) {
    return h("div", { class: "sip-drop" }, [icon("file"), h("p", { class: "sip-drop-title", text: heading }),
      button(label, openPicker, { kind: "primary", focusKey: "choose-file" })]);
  }
  function progress(text, context) {
    refs.fill = h("span", { class: "sip-bar-fill" });
    refs.bar = h("div", { class: "sip-bar", role: "progressbar", "aria-valuemin": "0", "aria-valuemax": "100", "aria-label": text }, [refs.fill]);
    refs.count = h("span", { class: "sip-progress-count" });
    return h("div", { class: "sip-progress" }, [
      h("div", { class: "sip-progress-row" }, [h("span", { class: "sip-progress-label", text: `${text}…` }), refs.count]),
      context ? para(context, "sip-progress-context") : null, refs.bar]);
  }

  function buildWorking() {
    const stage = state.progress.stage;
    const body = selectedBody();
    const context = stage === "extracting" && body ? bodyLabel(body)
      : stage === "planning" ? library()?.label ?? null : state.source?.filename ?? null;
    return [section(null, [progress(STAGE_LABEL[stage], context),
      actions([button("Cancel", cancel, { focusKey: "cancel", "aria-keyshortcuts": "Escape" })])]),
    stage === "planning" ? para("Prepare plans setups and operations only. Toolpaths come later from Generate.", "sip-note") : null];
  }

  function buildChooseBody() {
    const list = bodies();
    const names = list.map((body) => body.name);
    const shared = names.some((name, index) => name && names.indexOf(name) !== index);
    refs.radios = new Map();
    const rows = list.map((body) => {
      const radio = h("input", { type: "radio", name: `${uid}-body`, value: body.key, focusKey: `body:${body.key}`,
        on: { change: () => chooseBodyDraft(body.key) } });
      refs.radios.set(body.key, radio);
      return h("label", { class: "sip-body" }, [radio, h("span", { class: "sip-body-main" }, [
        h("span", { class: "sip-body-name", text: bodyLabel(body) }),
        h("span", { class: "sip-body-sub", text: [`body ${body.part}`, body.faces == null ? null : plural(body.faces, "face")].filter(Boolean).join(" · ") })])]);
    });
    refs.extract = button("Inspect this body", chooseBody, { kind: "primary", focusKey: "extract", disabled: true });
    return [h("fieldset", { class: "sip-bodies" }, [
      h("legend", { class: "sip-legend", text: `This file has ${list.length} bodies. Choose the one to machine.` }), ...rows]),
    shared ? para("Some bodies share a name; the body number tells them apart.", "sip-note") : null,
    actions([refs.extract, button("Choose another file", openPicker, { kind: "quiet", focusKey: "choose-file" })])];
  }

  function buildInspected() {
    const unplannable = state.phase === "unplannable";
    const attempt = !unplannable ? state.attempt : null;
    const multi = state.bodies.length > 1;
    const out = [];
    if (unplannable) {
      const error = state.error ?? {};
      out.push(notice("warn", "Operations couldn’t be planned", [
        h("p", { class: "sip-notice-text" }, [error.message ?? "The planner refused this part.", error.code ? h("code", { class: "sip-code", text: ` ${error.code}` }) : null]),
        para("The recognized features are kept. To correct this:", "sip-notice-text"),
        h("ul", { class: "sip-fixes" }, [h("li", { text: "Choose another machine and tool library, then prepare again." }),
          multi ? h("li", { text: "Choose another body." }) : null, h("li", { text: "Open a corrected STEP file." })])]));
    } else if (attempt?.status === "cancelled") {
      out.push(notice("", "Preparation was cancelled", [para("The inspected part is still current. You can prepare again.", "sip-notice-text")]));
    } else if (attempt?.status === "failed") {
      out.push(notice("bad", "Preparation failed", [h("p", { class: "sip-notice-text" },
        [attempt.message ?? "", attempt.code ? h("code", { class: "sip-code", text: ` ${attempt.code}` }) : null])]));
    }
    out.push(h("div", { class: "sip-field" }, [h("label", { for: nameInput.id, text: "Name" }), nameInput,
      h("p", { class: "sip-hint", id: `${uid}-name-hint`, text: "Shown in the project. The file and body identify the part." })]));
    out.push(recognized(), librarySection());
    refs.prepareReason = h("p", { class: "sip-reason", id: `${uid}-prepare-reason`, hidden: true });
    refs.prepare = button(unplannable || attempt ? "Prepare again" : "Prepare setup", prepare,
      { kind: "primary", focusKey: "prepare", "aria-describedby": `${uid}-prepare-reason` });
    out.push(h("div", { class: "sip-foot" }, [actions([refs.prepare,
      multi ? button("Choose another body", changeBody, { kind: "quiet", focusKey: "change-body" }) : null,
      button("Choose another file", openPicker, { kind: "quiet", focusKey: "choose-file" })]), refs.prepareReason,
    para("Prepare plans setups and operations. Toolpaths come later from Generate.", "sip-note")]));
    return out;
  }

  function recognized() {
    const x = state.extraction;
    if (!x) return section("Recognized", [para("The host supplied no recognition summary.", "sip-para muted")]);
    const strength = { recorded_artifact_identity: "Recorded extractor build", recorded_build_identity: "Recorded build ID",
      declared_loader_version_only: "Declared loader version only", source_identity_only: "Source file only" }[x.bindingStrength] ?? String(x.bindingStrength ?? "Unknown");
    const rows = [["Faces without a feature", count(x.unclaimedFaces)], ["Recognition issues", count(x.issues)],
      ["Refusal reports", x.reportsSupplied?.length ? x.reportsSupplied.join(", ") : "Not supplied"], ["Extractor identity", strength]];
    return section("Recognized", [
      para(`${plural(x.faces, "face")} · ${plural(x.features, "feature")}`, "sip-lead"),
      x.families?.length ? h("ul", { class: "sip-chips", "aria-label": "Feature families" },
        x.families.map(({ family, count: n }) => h("li", { class: "sip-chip" }, [family, h("span", { class: "sip-n", text: ` ${count(n)}` })]))) : null,
      !x.features ? h("p", { class: "sip-line warn" }, [icon("alert"), "No features were recognized."]) : null,
      x.missingMeshFaces ? h("p", { class: "sip-line warn" }, [icon("alert"), `${plural(x.missingMeshFaces, "face")} couldn’t be tessellated and won’t show in the view.`]) : null,
      h("details", { class: "sip-details" }, [h("summary", { text: "Details" }),
        h("dl", { class: "sip-props" }, rows.flatMap(([k, v]) => [h("dt", { text: k }), h("dd", { text: v })])),
        para("Recognition is the extractor’s reading of the file, not proof that a feature can be machined.", "sip-hint")])]);
  }

  function librarySection() {
    const declared = state.library;
    if (!declared || declared.status === "unavailable") {
      return section("Machine and tools", [notice("warn", "No machine and tool library",
        [para(declared?.reason ?? "The host has not declared a machine and tool library.", "sip-notice-text")]), fixturesLine()]);
    }
    if (declared.status === "loading") return section("Machine and tools", [para("Loading libraries…", "sip-para muted"), fixturesLine()]);
    if (!(declared.options ?? []).length) return section("Machine and tools", [notice("warn", "No machine and tool library", [para("The host offers none.", "sip-notice-text")]), fixturesLine()]);
    refs.libraryMeta = para("", "sip-hint");
    refs.sampleNote = h("p", { class: "sip-line warn", hidden: true }, [icon("alert"), "Sample library: example tools, not your machine."]);
    optionsKey = null;
    return section("Machine and tools", [h("div", { class: "sip-field" }, [h("label", { for: librarySelect.id, text: "Library" }),
      h("div", { class: "sip-select-wrap" }, [librarySelect]), refs.libraryMeta, refs.sampleNote]), fixturesLine()]);
  }
  const fixturesLine = () => para("No vise or fixtures are added; the setup starts empty.", "sip-hint");

  function buildReady() {
    const p = state.prepared;
    const chosen = (state.library?.options ?? []).find((option) => option.id === p.libraryId) ?? null;
    const attention = (p.outcomes ?? []).filter((outcome) => ATTENTION.test(outcome.status));
    const rows = [["Library", chosen ? `${chosen.label}${chosen.sample ? " (sample)" : ""}` : p.libraryId ?? "Unknown"],
      ["Machine", [p.machine, p.tools == null ? null : plural(p.tools, "tool")].filter(Boolean).join(" · ") || "Unknown"],
      ["Fixtures", p.fixtures ? count(p.fixtures) : "None"], ["Toolpaths", "Not generated"]];
    const lines = [
      ...attention.map(({ status, count: n }) => `${plural(n, "operation")} ${String(status).replace(/_/g, " ")} while planning.`),
      p.skipped ? `${plural(p.skipped, "feature")} skipped by the planner.` : null,
      p.warnings ? `${plural(p.warnings, "planner warning")}.` : null].filter(Boolean);
    return [
      !p.operations ? notice("warn", "No operations were planned", [para("Check the recognized features and the library before generating.", "sip-notice-text")]) : null,
      section("Prepared", [para(`${plural(p.setups, "setup")} · ${plural(p.operations, "operation")}`, "sip-lead"),
        h("dl", { class: "sip-props" }, rows.flatMap(([k, v]) => [h("dt", { text: k }), h("dd", { text: v })])),
        ...lines.map((text) => h("p", { class: "sip-line warn" }, [icon("alert"), text]))]),
      h("div", { class: "sip-foot" }, [actions([
        p.adopted ? h("p", { class: "sip-line", text: "Open in the workspace." }) : button("Open in workspace", openPrepared, { kind: "primary", focusKey: "open" }),
        button("Choose another file", openPicker, { kind: "quiet", focusKey: "choose-file" })]),
      para("Generate in the workspace creates and checks toolpaths. There is no program to export until then.", "sip-note")])];
  }

  function buildFailed() {
    const failed = state.phase === "error";
    const error = state.error ?? {};
    const name = state.source?.filename;
    const heading = !failed ? "Import cancelled"
      : ["hashing", "parts"].includes(error.stage) ? `Couldn’t read ${name ?? "the file"}`
        : error.stage === "extracting" ? "Couldn’t recognize this body" : error.stage === "planning" ? "Couldn’t prepare this part" : "Import failed";
    const canRetry = Boolean(state.retry?.available);
    return [
      notice(failed ? "bad" : "", heading, failed
        ? [h("p", { class: "sip-notice-text" }, [error.message ?? "", error.code ? h("code", { class: "sip-code", text: ` ${error.code}` }) : null])]
        : [para("Nothing was opened.", "sip-notice-text")]),
      actions([canRetry ? button("Try again", retry, { kind: "primary", focusKey: "retry" }) : null,
        button("Choose another file", openPicker, { kind: canRetry ? "quiet" : "primary", focusKey: "choose-file" })]),
      !canRetry && state.retry?.reason ? para(state.retry.reason, "sip-note") : null];
  }

  function buildReselect() {
    const reopen = state.reopen;
    const expected = reopen.expected;
    if (reopen.status === "checking") {
      return [section(null, [progress(STAGE_LABEL.checking, reopen.offered?.filename ?? null),
        actions([button("Cancel", cancel, { focusKey: "cancel", "aria-keyshortcuts": "Escape" })])])];
    }
    const facts = h("dl", { class: "sip-props" }, [
      h("dt", { text: "File" }), h("dd", { text: expected.filename ?? "Unknown" }),
      h("dt", { text: "Body" }), h("dd", { text: expected.selectedPart == null ? "Unknown" : String(expected.selectedPart) }),
      h("dt", { text: "SHA-256" }), h("dd", { class: "sip-mono", title: expected.contentHash, text: shortHash(expected.contentHash) })]);
    return [
      reopen.status === "mismatch"
        ? notice("warn", `${reopen.offered.filename} is a different file`, [para(reopen.offered.contentHash
          ? `Its SHA-256 is ${shortHash(reopen.offered.contentHash)}; this project needs ${shortHash(expected.contentHash)}.`
          : `It doesn’t match the SHA-256 this project needs (${shortHash(expected.contentHash)}).`, "sip-notice-text")])
        : notice("accent", "Choose the original file again", [para("Saved projects keep the file’s SHA-256 and body, not the file itself.", "sip-notice-text")]),
      section("Saved project needs", [facts]),
      dropZone("Drop the original file here", expected.filename ? `Choose ${expected.filename}…` : "Choose STEP file…"),
      actions([button("Start a new import instead", startOver, { kind: "quiet", focusKey: "start-over" })])];
  }

  return Object.freeze({
    element: root,
    update,
    get state() { return copy(state); },
    get drafts() { return { bodyKey: drafts.bodyKey, displayName: drafts.displayName, libraryId: drafts.libraryId }; },
    destroy() {
      if (destroyed) return;
      destroyed = true;
      guard.clear();
      for (const [type, fn] of Object.entries(listeners)) root.removeEventListener(type, fn);
      root.remove();
    },
  });
}
