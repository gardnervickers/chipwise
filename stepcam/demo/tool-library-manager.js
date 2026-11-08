// The Tool Library manager: the named tool libraries kept in this browser, their tools, the
// default library, and the profiles file. It owns no profile data. Every change is a call on the
// profile store (profile-store.js), which validates it, tells its subscribers before and after,
// and saves it; this component keeps only what is on screen and the user's unsaved drafts, and
// shows those apart from the saved values. Fields come from the store's descriptors and
// templates, so the cutter types, geometry, holder and cutting fields are the store's, not ours.

const TYPE_LABELS = { end_mill: "End mill", drill: "Drill", thread_mill: "Thread mill", chamfer_mill: "Chamfer mill" };
const CHOICE_LABELS = { off: "Off", flood: "Flood", mist: "Mist", carbide: "Carbide", hss: "HSS" };

// How the tool form groups the store's fields. A field the store adds that is not listed here
// still shows, under "Other".
const TOOL_GROUPS = [
  ["Tool", ["name", "type", "number", "length_register"]],
  ["Cutter", ["diameter", "flute_length", "flutes", "tool_material", "point_angle", "angle", "tip_diameter",
    "tooth_height", "neck_diameter", "neck_length", "min_pitch_mm", "max_pitch_mm"]],
  ["Holder and reach", ["overall_length", "stickout", "shank_diameter", "holder_length", "holder_diameter"]],
  ["Cutting data", ["spindle_rpm", "feed_mm_min", "plunge_mm_min", "retract_feed_mm_min", "stepdown_mm", "stepover_mm",
    "peck_mm", "radial_passes", "spring_passes", "coolant"]],
];
const RECORD_KEYS = ["id", "revision"];
const LIBRARY_OWN_KEYS = new Set(["id", "revision", "name"]);  // the rest of libraryFields() live in defaults
const EDITABLE_TYPES = new Set(["text", "number", "integer", "enum", "boolean"]);
const NEW_LIBRARY = "new-library";
const EXPORT_NAME = "chipwise-profiles.json";

const typeLabel = (type) => TYPE_LABELS[type] ?? String(type).replaceAll("_", " ");
const choiceLabel = (choice) => CHOICE_LABELS[choice] ?? String(choice);
const count = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
const toolName = (tool) => (typeof tool.name === "string" && tool.name.trim()) || `${typeLabel(tool.type)} ⌀${tool.diameter} mm`;
const editable = (spec) => !spec.readonly && !RECORD_KEYS.includes(spec.key) && spec.key !== "type" && EDITABLE_TYPES.has(spec.type);

// A value as the form shows it.
function shown(spec, value) {
  if (spec.type === "boolean") return value === true;
  if (value === undefined || value === null) return "";
  return Array.isArray(value) ? value.join(" / ") : String(value);
}

// What the user typed, as the value to send: { value }, { absent } (an empty optional field) or
// { error }. These are the descriptor's own limits; the store still checks everything.
function read(spec, raw) {
  if (spec.type === "boolean") return { value: raw === true };
  const text = String(raw ?? "").trim();
  if (text === "") return spec.required ? { error: "Required" } : { absent: true };
  if (spec.type === "text") return { value: text };
  if (spec.type === "enum") {
    const choice = (spec.choices ?? []).find((c) => String(c) === text);
    return choice === undefined ? { error: "Choose one of the listed values" } : { value: choice };
  }
  const value = Number(text.replace(",", "."));
  if (!Number.isFinite(value)) return { error: "Type a number" };
  if (spec.type === "integer" && !Number.isInteger(value)) return { error: "A whole number" };
  const unit = spec.unit ? ` ${spec.unit}` : "";
  if (spec.min !== undefined && (spec.exclusiveMin ? value <= spec.min : value < spec.min)) {
    return { error: spec.exclusiveMin ? `More than ${spec.min}${unit}` : `${spec.min}${unit} or more` };
  }
  if (spec.max !== undefined && value > spec.max) return { error: `${spec.max}${unit} at most` };
  return { value };
}

let mounts = 0;

/**
 * @typedef {{operationId: string, setupId: string, libraryId: string, toolId: string}} ToolRef
 * @typedef {object} JobContext  The open job, as the host knows it. Read on every render; the
 *   component never changes it. Optional: without it no job references are shown.
 * @property {{id: string, label?: string}[]} [setups]  The job's setups, to name them.
 * @property {{libraryId?: string, machineId?: string,
 *   setups?: Object<string, {libraryId?: string, machineId?: string}>,
 *   toolRefs?: ToolRef[]}} [selection]  The job's own choices (not the store's global defaults).
 */

/**
 * Shows the Tool Library manager in `container` and keeps it in step with the profile store.
 *
 * The component calls only the store's documented methods: state, toolTypes, persistence,
 * subscribe, toolFields, libraryFields, toolTemplate, createLibrary, copyLibrary, updateLibrary,
 * removeLibrary, createTool, copyTool, updateTool, removeTool, select, exportJSON and importJSON.
 * It re-renders on the store's "after" events and does nothing on "before" events, which the host
 * uses to drop results made with the old profiles. "Use as default" calls store.select with the
 * current default machine kept as it is; the job's own selection is never changed from here.
 * Deleting a tool or library the job uses is allowed after a confirmation that names the job's
 * references; the references are left for the job to resolve.
 *
 * Host stylesheet: tool-library-manager.css (everything under the .tlm class, using the page's
 * colour variables from style.css).
 *
 * @param {HTMLElement} container  Element to append the manager to; its other children are kept.
 * @param {object} options
 * @param {object} options.store  The profile store (createProfileStore in profile-store.js).
 * @param {() => void} [options.onClose]  Called when the user closes the manager. The host
 *   removes it with destroy(); unsaved drafts are asked about before this is called.
 * @param {JobContext} [options.context]  The open job, for reference warnings.
 * @returns {{requestClose(proceed: () => void): boolean, destroy(): void}}
 *   requestClose(proceed) asks what Close asks, for the host's own ways out (back, another page
 *   or screen): with no unsaved drafts it calls `proceed` at once and returns true. Otherwise it
 *   shows the "unsaved changes" question and returns false; `proceed` is called only if the user
 *   then presses "Close without saving". "Keep editing", Escape or moving elsewhere in the manager
 *   forgets it and keeps every draft; a later request, Close's included, replaces it. The manager
 *   does not remove itself: `proceed` is the host's to close it.
 *   destroy() unsubscribes, abandons any file still being read and removes the manager's element,
 *   unsaved drafts and all, without asking. It may be called more than once.
 */
export function mountToolLibraryManager(container, { store, onClose, context } = {}) {
  if (!container || typeof container.append !== "function") throw new TypeError("mountToolLibraryManager needs a container element");
  if (!store || typeof store.subscribe !== "function") throw new TypeError("mountToolLibraryManager needs the profile store");
  const doc = container.ownerDocument ?? globalThis.document;
  const uid = `tlm${++mounts}`;
  let ids = 0;
  const nextId = () => `${uid}-${++ids}`;

  // Elements from tag, properties and children. Text is always set as text, never parsed.
  const PROPS = new Set(["value", "checked", "disabled", "readOnly", "hidden", "selected"]);
  function h(tag, props = {}, ...kids) {
    const el = doc.createElement(tag);
    for (const [k, v] of Object.entries(props)) {
      if (v === null || v === undefined || v === false) continue;
      if (k === "class") el.className = v;
      else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
      else if (PROPS.has(k)) el[k] = v;
      else el.setAttribute(k, v === true ? "" : String(v));
    }
    for (const kid of kids.flat()) {
      if (kid === null || kid === undefined || kid === false) continue;
      el.append(typeof kid === "string" ? doc.createTextNode(kid) : kid);
    }
    return el;
  }

  // What is on screen. libraryId is the library being looked at, which is not the default
  // library (that is the store's selection, changed only by "Use as default").
  const ui = { libraryId: null, pane: null, toolId: null, newType: null, importMode: "merge", confirm: null, status: null };
  // Unsaved work, by record: "library <id>", "tool <library> <tool>", "new-tool <library>" and
  // NEW_LIBRARY. For saved records only the fields the user changed are kept, so a change made
  // elsewhere to another field is neither shown stale nor written back.
  const drafts = new Map();
  const fieldCache = new Map();
  let libraryFieldCache = null;
  let snap = store.state;
  let live = null, focusNext = null, destroyed = false;
  // Every change the user asks for counts up `intents`; a file read that finishes after a newer
  // one is dropped, so a slow or failed import can never land on top of later work.
  let intents = 0, reading = null;

  const types = (store.toolTypes ?? []).filter((t) => Object.hasOwn(TYPE_LABELS, t));
  ui.newType = types[0] ?? null;
  if (snap.libraries.some((l) => l.id === snap.selection?.libraryId)) { ui.libraryId = snap.selection.libraryId; ui.pane = "library"; }

  const status = h("div", { class: "tlm-status", role: "status", "aria-live": "polite", hidden: true });
  const notice = h("div", { class: "tlm-notice" });
  const body = h("div", { class: "tlm-body" });
  const footer = h("div", { class: "tlm-file" });
  const root = h("section", { class: "tlm", "aria-labelledby": `${uid}-title`, onkeydown: onRootKey },
    h("header", { class: "tlm-head" },
      h("div", {},
        h("h2", { id: `${uid}-title` }, "Tool libraries"),
        h("p", { class: "tlm-sub" }, "Tool libraries saved in this browser. The default library is this browser’s standing choice; an open job still on the default follows a new one and is planned again, and a different library chosen for the job or a setup stays.")),
      h("button", { type: "button", class: "btn", "data-tlm-focus": "close", onclick: () => requestClose(() => onClose?.()) }, "Close")),
    notice, status, body, footer);
  let unsubscribe = null;  // set at the end, once every helper below exists

  function destroy() {
    if (destroyed) return;
    destroyed = true;
    intents += 1;
    reading = null;
    unsubscribe?.();
    root.remove();
  }

  // ----------------------------------------------------------------------------------------
  // Store access
  // ----------------------------------------------------------------------------------------

  function toolFields(type) {
    if (!fieldCache.has(type)) fieldCache.set(type, store.toolFields(type));
    return fieldCache.get(type);
  }
  function libraryFields() { return (libraryFieldCache ??= store.libraryFields()); }
  const library = (id) => snap.libraries.find((l) => l.id === id) ?? null;
  const kept = () => (store.persistence?.available === false ? "Kept for this page only: browser storage is unavailable." : "Saved in this browser.");

  function intend() {
    intents += 1;
    if (reading) {
      setStatus("warn", `Stopped importing “${reading.name}”: you made a change while it was being read. Nothing was imported.`, ["Choose the file again to import it."]);
      reading = null;
    }
  }

  // Runs one store call. On success `done` gets its result; on failure the store's message and
  // issues are shown, the draft is kept, and nothing is reported as saved.
  function attempt(action, { draftKey = null, fields = null, title, locate = false, done }) {
    let result;
    try { result = action(); } catch (error) { fail(error, { draftKey, fields, title, locate }); render(); return; }
    done?.(result);
    render();
  }

  function fail(error, { draftKey = null, fields = null, title, locate = false }) {
    const issues = Array.isArray(error?.issues) && error.issues.length ? error.issues : [{ path: "", message: error?.message ?? String(error) }];
    const byKey = new Map((fields ?? []).map((spec) => [spec.key, spec]));
    const draft = draftKey ? drafts.get(draftKey) : null;
    if (draft) draft.issues = [];
    const items = [];
    for (const issue of issues) {
      const message = String(issue?.message ?? "");
      const key = String(issue?.path ?? "").split(".").pop();
      const spec = byKey.get(key);
      if (draft && spec && editable(spec)) draft.errors[key] = message;
      else if (draft) draft.issues.push(message);
      const where = spec ? spec.label : locate ? place(issue?.path) : "";
      items.push(where ? `${where}: ${message}` : message);
    }
    const storage = /^PROFILE_STORAGE/.test(String(error?.code ?? ""));
    setStatus("bad", storage ? `${title} The browser could not store the change, so nothing was changed.` : title, items);
  }

  // Where an issue in a profiles file is, in words: "Library 2, tool 3, Stickout".
  function place(path) {
    const parts = String(path ?? "").split(".").filter(Boolean);
    const out = [];
    const index = (word, label) => {
      if (parts[0] === word && /^\d+$/.test(parts[1] ?? "")) { out.push(`${label} ${Number(parts[1]) + 1}`); parts.splice(0, 2); }
    };
    index("libraries", "Library");
    index("tools", "tool");
    index("machines", "Machine profile");
    const label = parts.length ? labelOf(parts.at(-1)) : null;
    if (label) out.push(label);
    return out.join(", ");
  }
  function labelOf(key) {
    try {
      for (const spec of [...libraryFields(), ...types.flatMap((t) => toolFields(t))]) if (spec.key === key) return spec.label;
    } catch { /* labels are a nicety */ }
    return null;
  }

  function setStatus(level, title, items = []) { ui.status = { level, title, items }; renderStatus(); }
  function renderStatus() {
    const s = ui.status;
    status.replaceChildren();
    status.hidden = !s;
    if (!s) return;
    status.className = `tlm-status ${s.level}`;
    status.append(
      h("div", { class: "tlm-status-text" }, h("strong", {}, s.title),
        s.items.length ? h("ul", {}, s.items.map((item) => h("li", {}, item))) : null),
      h("button", { type: "button", class: "link", onclick: () => { ui.status = null; renderStatus(); } }, "Dismiss"));
  }

  // ----------------------------------------------------------------------------------------
  // The open job (context), read only
  // ----------------------------------------------------------------------------------------

  const job = () => context?.selection ?? null;
  const setupName = (id) => context?.setups?.find((s) => s.id === id)?.label || id;
  const refsTo = (libraryId, toolId) => (job()?.toolRefs ?? []).filter((r) => r.libraryId === libraryId && (toolId === undefined || r.toolId === toolId));
  const refText = (r) => `Operation ${r.operationId} (setup ${setupName(r.setupId)})`;
  function jobUses(libraryId) {
    const sel = job();
    if (!sel) return [];
    const out = sel.libraryId === libraryId ? ["the job’s library"] : [];
    for (const [setupId, choice] of Object.entries(sel.setups ?? {})) if (choice?.libraryId === libraryId) out.push(`setup ${setupName(setupId)}`);
    return out;
  }

  // ----------------------------------------------------------------------------------------
  // Rendering
  // ----------------------------------------------------------------------------------------

  function render() {
    if (destroyed) return;
    const active = doc.activeElement;
    const keep = active && active !== root && root.contains(active) ? active.getAttribute("data-tlm-focus") : null;
    let caret = null;
    try { if (keep && typeof active.selectionStart === "number") caret = [active.selectionStart, active.selectionEnd]; } catch { /* not a text field */ }
    snap = store.state;
    live = { fields: new Map(), markers: [], badge: null, save: null, discard: null };
    notice.replaceChildren(...(ui.confirm?.kind === "close" ? [closeConfirm()] : []));
    body.replaceChildren(librariesColumn(), toolsColumn(), detailsColumn());
    footer.replaceChildren(...fileSection());
    renderStatus();
    const want = focusNext ?? keep;
    focusNext = null;
    if (!want) return;
    const el = [...root.querySelectorAll("[data-tlm-focus]")].find((e) => e.getAttribute("data-tlm-focus") === want);
    if (!el) return;
    el.focus();
    if (caret && want === keep) try { el.setSelectionRange(...caret); } catch { /* not a text field */ }
  }

  const note = (level, ...text) => h("p", { class: `tlm-note ${level}` }, ...text);
  const button = (label, onclick, props = {}) => h("button", { type: "button", class: "btn", onclick, ...props }, label);

  function librariesColumn() {
    const { libraries, selection } = snap;
    const col = h("section", { class: "tlm-col tlm-libraries", "aria-labelledby": `${uid}-libs` },
      h("div", { class: "tlm-col-head" }, h("h3", { id: `${uid}-libs` }, "Libraries"),
        button("New library", startNewLibrary, { "data-tlm-focus": "new-library" })));
    if (!libraries.some((l) => l.id === selection?.libraryId)) {
      col.append(note("warn", "No default library: the one chosen before is no longer here. Open a library and press “Use as default”."));
    }
    if (store.persistence?.available === false) col.append(note("warn", "Browser storage is unavailable: changes last only until this page closes."));
    const list = h("div", { class: "tlm-list", role: "group", "aria-label": "Libraries" });
    if (drafts.has(NEW_LIBRARY)) {
      list.append(h("button", { type: "button", class: `tlm-row${ui.pane === "new-library" ? " is-current" : ""}`, "aria-current": ui.pane === "new-library" ? "true" : null,
        "data-tlm-focus": "new-library-row", onclick: () => show({ pane: "new-library" }) },
      h("span", { class: "tlm-grow" }, h("span", { class: "tlm-name" }, "New library"), h("span", { class: "tlm-detail" }, "Not saved yet"))));
    }
    for (const lib of libraries) list.append(libraryRow(lib));
    if (!libraries.length) list.append(h("p", { class: "tlm-empty" }, "No tool libraries. Create one, or import a profiles file."));
    col.append(list);
    if (job()) col.append(jobSection());
    return col;
  }

  function libraryRow(lib) {
    const viewing = ui.libraryId === lib.id && ui.pane !== "new-library";
    const uses = jobUses(lib.id);
    return h("button", { type: "button", class: `tlm-row${viewing ? " is-current" : ""}`, "aria-current": viewing ? "true" : null,
      "data-tlm-focus": `lib:${lib.id}`, onclick: () => show({ libraryId: lib.id, pane: "library" }) },
    h("span", { class: "tlm-grow" }, h("span", { class: "tlm-name" }, lib.name), h("span", { class: "tlm-detail" }, count(lib.tools.length, "tool"))),
    lib.id === snap.selection?.libraryId ? h("span", { class: "tlm-tag default" }, "Default") : null,
    uses.length ? h("span", { class: "tlm-tag job", title: `Used by ${uses.join(", ")}` }, "Current job") : null,
    marker(() => hasDrafts(lib.id)));
  }

  // An "Unsaved" tag kept up to date while the user types.
  function marker(test) {
    const el = h("span", { class: "tlm-tag unsaved", hidden: !test() }, "Unsaved");
    live.markers.push([el, test]);
    return el;
  }
  const hasDrafts = (libraryId) => [...drafts.keys()].some((k) => k === `library ${libraryId}` || k === `new-tool ${libraryId}` || k.startsWith(`tool ${libraryId} `));

  function jobSection() {
    const sel = job();
    const box = h("section", { class: "tlm-job", "aria-labelledby": `${uid}-job` }, h("h4", { id: `${uid}-job` }, "Current job"));
    const line = (label, id) => h("div", { class: "tlm-kv" }, h("span", { class: "tlm-muted" }, label),
      id == null ? h("span", { class: "tlm-muted" }, "not chosen") : library(id) ? h("span", {}, library(id).name) : h("span", { class: "tlm-bad" }, "no longer here"));
    box.append(line("Job library", sel.libraryId));
    for (const setup of context.setups ?? []) {
      const own = sel.setups?.[setup.id]?.libraryId;
      if (own != null) box.append(line(`Setup ${setup.label || setup.id}`, own));
    }
    const missing = (sel.toolRefs ?? []).filter((r) => !library(r.libraryId)?.tools.some((t) => t.id === r.toolId));
    if (missing.length) {
      box.append(note("bad", `${count(missing.length, "operation")} in the job ${missing.length === 1 ? "uses" : "use"} a tool that is no longer here. Choose replacement tools in the job.`),
        h("ul", { class: "tlm-refs" }, missing.map((r) => h("li", {}, refText(r)))));
    }
    box.append(h("p", { class: "tlm-hint" }, "The job’s library and tool choices are changed in the job, not here."));
    return box;
  }

  function toolsColumn() {
    const lib = ui.pane === "new-library" ? null : library(ui.libraryId);
    const col = h("section", { class: "tlm-col tlm-tools", "aria-labelledby": `${uid}-tools` },
      h("div", { class: "tlm-col-head" }, h("h3", { id: `${uid}-tools` }, "Tools"), lib ? h("span", { class: "tlm-muted tlm-ellipsis" }, lib.name) : null));
    if (!lib) {
      col.append(h("p", { class: "tlm-empty" }, ui.libraryId && ui.pane !== "new-library" ? "This library is no longer here." : "Choose a library to see its tools."));
      return col;
    }
    const typeId = nextId();
    const select = h("select", { id: typeId, "data-tlm-focus": "new-type", onchange: (event) => { ui.newType = event.target.value; } },
      types.map((t) => h("option", { value: t, selected: t === ui.newType }, typeLabel(t))));
    select.value = ui.newType ?? "";
    col.append(h("div", { class: "tlm-new-tool" }, h("label", { for: typeId }, "Cutter type"), select,
      button("New tool", startNewTool, { "data-tlm-focus": "new-tool", disabled: !types.length })));
    const list = h("div", { class: "tlm-list", role: "group", "aria-label": `Tools in ${lib.name}` });
    const fresh = drafts.get(`new-tool ${lib.id}`);
    if (fresh) {
      const current = ui.pane === "new-tool";
      list.append(h("button", { type: "button", class: `tlm-row${current ? " is-current" : ""}`, "aria-current": current ? "true" : null,
        "data-tlm-focus": "new-tool-row", onclick: () => show({ pane: "new-tool" }) },
      h("span", { class: "tlm-num" }, "T?"),
      h("span", { class: "tlm-grow" }, h("span", { class: "tlm-name" }, `New ${typeLabel(fresh.type).toLowerCase()}`), h("span", { class: "tlm-detail" }, "Not saved yet"))));
    }
    for (const tool of [...lib.tools].sort((a, b) => a.number - b.number)) {
      const current = ui.pane === "tool" && ui.toolId === tool.id;
      const refs = refsTo(lib.id, tool.id);
      list.append(h("button", { type: "button", class: `tlm-row${current ? " is-current" : ""}`, "aria-current": current ? "true" : null,
        "data-tlm-focus": `tool:${tool.id}`, onclick: () => show({ pane: "tool", toolId: tool.id }) },
      h("span", { class: "tlm-num" }, `T${tool.number}`),
      h("span", { class: "tlm-grow" }, h("span", { class: "tlm-name" }, toolName(tool)), h("span", { class: "tlm-detail" }, `${typeLabel(tool.type)} · ⌀${tool.diameter} mm`)),
      refs.length ? h("span", { class: "tlm-tag job", title: refs.map(refText).join("\n") }, "In job") : null,
      marker(() => drafts.has(`tool ${lib.id} ${tool.id}`))));
    }
    if (!lib.tools.length && !fresh) list.append(h("p", { class: "tlm-empty" }, "No tools in this library yet. A job cannot use an empty library."));
    col.append(list);
    return col;
  }

  function detailsColumn() {
    const col = h("section", { class: "tlm-col tlm-details", "aria-label": "Details" });
    const lib = library(ui.libraryId);
    if (ui.pane === "new-library") col.append(newLibraryPane());
    else if (ui.pane === "library" && lib) col.append(libraryPane(lib));
    else if (ui.pane === "library" && ui.libraryId) col.append(goneLibraryPane());
    else if (ui.pane === "tool" && lib) {
      const tool = lib.tools.find((t) => t.id === ui.toolId);
      col.append(tool ? toolPane(lib, tool) : goneToolPane(lib));
    } else if (ui.pane === "new-tool" && lib && drafts.has(`new-tool ${lib.id}`)) col.append(newToolPane(lib));
    else col.append(h("p", { class: "tlm-empty" }, "Choose a library or a tool to see its details."));
    return col;
  }

  // ----------------------------------------------------------------------------------------
  // Forms. A form "model" says which record and draft it shows:
  //   { key, fields, isNew, revision, value(key) -> saved value, save() }
  // ----------------------------------------------------------------------------------------

  function paneHead(title, sub, model) {
    const draft = drafts.get(model.key);
    const badge = h("span", { class: "tlm-tag unsaved", hidden: !model.isNew && !draft }, model.isNew ? "Not saved yet" : "Unsaved changes");
    live.badge = badge;
    const out = [h("div", { class: "tlm-pane-head" }, h("h3", {}, title, " ", badge), sub ? h("p", { class: "tlm-sub" }, sub) : null)];
    if (draft && !model.isNew && draft.base !== model.revision) {
      out.push(note("warn", "The saved values changed since you began editing (another change or an import). Saving applies only the fields you changed."));
    }
    if (draft?.issues?.length) out.push(...draft.issues.map((message) => note("bad", message)));
    return out;
  }

  function fieldGroups(model, groups) {
    const byKey = new Map(model.fields.map((spec) => [spec.key, spec]));
    const placed = new Set(groups.flatMap(([, keys]) => keys));
    const all = [...groups, ["Other", model.fields.map((s) => s.key).filter((k) => !placed.has(k) && !RECORD_KEYS.includes(k))], ["Record", RECORD_KEYS]];
    const out = [];
    for (const [title, keys] of all) {
      const specs = keys.map((k) => byKey.get(k)).filter(Boolean);
      if (!specs.length) continue;
      out.push(h("div", { class: "tlm-section" }, h("h4", {}, title), specs.map((spec) => fieldRow(model, spec))));
    }
    return out;
  }

  function fieldRow(model, spec) {
    const draft = drafts.get(model.key);
    const id = nextId();
    const errorId = nextId();
    const saved = model.isNew ? undefined : shown(spec, model.value(spec.key));
    const canEdit = editable(spec);
    const raw = canEdit && draft && Object.hasOwn(draft.values, spec.key) ? draft.values[spec.key] : model.isNew && canEdit ? shown(spec, undefined) : saved;
    const focusKey = `field:${model.key}:${spec.key}`;
    let control;
    if (!canEdit) {
      let text = spec.key === "type" ? typeLabel(model.value("type")) : shown(spec, model.value(spec.key));
      if (model.isNew && RECORD_KEYS.includes(spec.key)) text = "Assigned when saved";
      control = h("input", { id, type: "text", readOnly: true, value: text, "aria-readonly": "true", "data-tlm-focus": focusKey });
    } else if (spec.type === "enum") {
      control = h("select", { id, "data-tlm-focus": focusKey, "aria-describedby": errorId, onchange: (e) => onEdit(model, spec, e.target.value) },
        spec.required ? null : h("option", { value: "" }, "Not set"),
        (spec.choices ?? []).map((c) => h("option", { value: String(c) }, choiceLabel(c))));
      control.value = raw;
    } else if (spec.type === "boolean") {
      control = h("input", { id, type: "checkbox", checked: raw === true, "data-tlm-focus": focusKey, "aria-describedby": errorId, onchange: (e) => onEdit(model, spec, e.target.checked) });
    } else {
      control = h("input", { id, type: "text", value: raw, inputmode: spec.type === "text" ? null : spec.type === "integer" ? "numeric" : "decimal",
        autocomplete: "off", "data-tlm-focus": focusKey, "aria-describedby": errorId, oninput: (e) => onEdit(model, spec, e.target.value) });
    }
    if (canEdit) {
      control.addEventListener("keydown", (event) => {
        if (event.key === "Enter" && spec.type !== "boolean") { event.preventDefault(); model.save(); }
        if (event.key === "Escape" && !model.isNew) {
          event.stopPropagation();
          if (spec.type === "boolean") control.checked = saved; else control.value = saved;
          onEdit(model, spec, saved);
        }
      });
    }
    const scope = !canEdit ? "fixed" : spec.scope === "metadata" ? "label only" : spec.scope === "estimate" ? "estimate" : "";
    const errorEl = h("span", { class: "tlm-error", id: errorId, hidden: true });
    const savedEl = h("span", { class: "tlm-saved", hidden: true });
    const row = h("div", { class: "tlm-field" },
      h("label", { for: id, class: "tlm-label" }, spec.label, !spec.required && canEdit ? h("span", { class: "tlm-muted" }, " (optional)") : null),
      h("span", { class: "tlm-value" }, control, spec.unit ? h("span", { class: "tlm-unit" }, spec.unit) : null),
      h("span", { class: "tlm-src" }, scope), savedEl, errorEl);
    if (canEdit) live.fields.set(spec.key, { row, control, errorEl, savedEl, saved });
    refreshField(model, spec.key);
    return row;
  }

  function refreshField(model, key) {
    const f = live.fields.get(key);
    if (!f) return;
    const draft = drafts.get(model.key);
    const raw = draft && Object.hasOwn(draft.values, key) ? draft.values[key] : f.saved;
    const error = draft?.errors?.[key] ?? null;
    const changed = !model.isNew && raw !== f.saved;
    f.row.classList.toggle("tlm-changed", changed);
    f.row.classList.toggle("tlm-invalid", Boolean(error));
    if (error) f.control.setAttribute("aria-invalid", "true"); else f.control.removeAttribute("aria-invalid");
    f.errorEl.textContent = error ?? "";
    f.errorEl.hidden = !error;
    f.savedEl.textContent = changed ? `Saved value: ${f.saved === "" ? "not set" : f.saved === true ? "on" : f.saved === false ? "off" : f.saved}` : "";
    f.savedEl.hidden = !changed;
  }

  function onEdit(model, spec, raw) {
    intend();
    let draft = drafts.get(model.key);
    if (!draft) { draft = { values: {}, base: model.revision, errors: {}, issues: [] }; drafts.set(model.key, draft); }
    draft.values[spec.key] = raw;
    const result = read(spec, raw);
    if (result.error) draft.errors[spec.key] = result.error; else delete draft.errors[spec.key];
    if (!model.isNew && !Object.keys(draft.errors).length && Object.entries(draft.values).every(([k, v]) => v === live.fields.get(k)?.saved)) drafts.delete(model.key);
    refreshField(model, spec.key);
    const dirty = drafts.has(model.key);
    if (live.badge) live.badge.hidden = !model.isNew && !dirty;
    if (live.save) live.save.disabled = !model.isNew && !dirty;
    if (live.discard) live.discard.disabled = !model.isNew && !dirty;
    for (const [el, test] of live.markers) el.hidden = !test();
  }

  function saveRow(model, saveLabel) {
    const dirty = model.isNew || drafts.has(model.key);
    live.save = button(saveLabel, model.save, { class: "btn primary", "data-tlm-focus": "save", disabled: !dirty });
    live.discard = button(model.isNew ? "Discard" : "Discard changes", () => discard(model), { "data-tlm-focus": "discard", disabled: !dirty });
    return h("div", { class: "tlm-actions tlm-save" }, live.save, live.discard);
  }

  // The values to send: a patch of the changed fields for a saved record (an emptied optional
  // field is null, which the store removes), or the full row for a new one.
  function collect(model) {
    const draft = drafts.get(model.key);
    const errors = {}, out = {};
    for (const spec of model.fields) {
      if (!editable(spec)) continue;
      if (!model.isNew && !Object.hasOwn(draft?.values ?? {}, spec.key)) continue;
      const result = read(spec, draft?.values?.[spec.key]);
      if (result.error) { errors[spec.key] = result.error; continue; }
      const before = model.isNew ? undefined : model.value(spec.key);
      if (result.absent) { if (before !== undefined && before !== null) out[spec.key] = null; continue; }
      if (result.value !== before) out[spec.key] = result.value;
    }
    if (Object.keys(errors).length && draft) {
      draft.errors = { ...draft.errors, ...errors };
      setStatus("bad", "Not saved: fix the marked fields.", Object.entries(errors).map(([k, m]) => `${model.fields.find((s) => s.key === k).label}: ${m}`));
      render();
      return null;
    }
    return out;
  }

  function discard(model) {
    drafts.delete(model.key);
    if (model.key === NEW_LIBRARY) show({ pane: ui.libraryId ? "library" : null }, { focus: "new-library" });
    else if (model.key.startsWith("new-tool ")) show({ pane: "library" }, { focus: "new-tool" });
    else render();
    setStatus("info", "Unsaved changes discarded.");
  }

  // Moves what is on screen. Never a store change: the default library stays as it is.
  function show({ libraryId = ui.libraryId, pane, toolId = null }, { focus = null } = {}) {
    Object.assign(ui, { libraryId, pane, toolId, confirm: null });
    focusNext = focus;
    render();
  }

  function confirmBlock(title, lines, confirmLabel, onConfirm) {
    return h("div", { class: "tlm-confirm", role: "group", "aria-labelledby": `${uid}-confirm` },
      h("p", { class: "tlm-confirm-title", id: `${uid}-confirm` }, title),
      lines.length ? h("ul", {}, lines.map((line) => h("li", {}, line))) : null,
      h("div", { class: "tlm-actions" },
        button(confirmLabel, onConfirm, { class: "btn tlm-danger", "data-tlm-focus": "confirm-yes" }),
        button("Cancel", () => { ui.confirm = null; focusNext = "confirm-from"; render(); }, { "data-tlm-focus": "confirm-cancel" })));
  }

  // ----------------------------------------------------------------------------------------
  // Libraries
  // ----------------------------------------------------------------------------------------

  function libraryModel(lib) {
    return { key: `library ${lib.id}`, fields: libraryFields(), isNew: false, revision: lib.revision,
      value: (k) => (LIBRARY_OWN_KEYS.has(k) ? lib[k] : lib.defaults?.[k]), save: () => saveLibrary(lib.id) };
  }

  function libraryPane(lib) {
    const isDefault = snap.selection?.libraryId === lib.id;
    let model;
    try { model = libraryModel(lib); } catch (error) { return note("bad", `Library fields are unavailable: ${error?.message ?? error}`); }
    const pane = h("div", { class: "tlm-pane" }, paneHead(lib.name, `${isDefault ? "Default library" : "Library"} · ${count(lib.tools.length, "tool")}`, model));
    pane.append(h("div", { class: "tlm-actions" },
      button(isDefault ? "Default library" : "Use as default", () => makeDefault(lib.id), { class: "btn", disabled: isDefault, "data-tlm-focus": "default",
        title: "Makes this the browser’s default library. An open job still on the old default follows it; a different library chosen for the job or a setup stays." }),
      button("Copy library", () => copyLibrary(lib.id), { "data-tlm-focus": "copy-library" }),
      button("Delete library…", () => { ui.confirm = { kind: "library", libraryId: lib.id }; focusNext = "confirm-cancel"; render(); },
        { class: "btn tlm-danger", "data-tlm-focus": "confirm-from" })));
    if (ui.confirm?.kind === "library" && ui.confirm.libraryId === lib.id) pane.append(libraryDeleteConfirm(lib, isDefault));
    const uses = jobUses(lib.id);
    if (uses.length) pane.append(note("info", `The current job uses this library (${uses.join(", ")}).`));
    const defaults = libraryFields().filter((s) => !LIBRARY_OWN_KEYS.has(s.key)).map((s) => s.key);
    pane.append(...fieldGroups(model, [["Library", ["name"]], ["Planning defaults", defaults]]));
    if (defaults.length && !defaults.includes("clearance_mm")) pane.append(h("p", { class: "tlm-hint" }, "Clearance and retract heights belong to the machine profile."));
    pane.append(saveRow(model, "Save library"));
    return pane;
  }

  function libraryDeleteConfirm(lib, isDefault) {
    const lines = [lib.tools.length ? `Its ${count(lib.tools.length, "tool")} are deleted with it.` : "It has no tools."];
    if (isDefault) lines.push("It is the default library. No library will be the default until you choose one.");
    const uses = jobUses(lib.id);
    if (uses.length) lines.push(`The current job uses it (${uses.join(", ")}). Choose another library in the job.`);
    const refs = refsTo(lib.id);
    if (refs.length) lines.push(`${count(refs.length, "operation")} in the current job ${refs.length === 1 ? "uses" : "use"} its tools and will need replacement tools chosen in the job.`);
    if (hasDrafts(lib.id)) lines.push("Your unsaved changes in it will be lost.");
    return confirmBlock(`Delete library “${lib.name}”?`, lines, "Delete library", () => removeLibrary(lib.id));
  }

  function goneLibraryPane() {
    const key = `library ${ui.libraryId}`;
    const pane = h("div", { class: "tlm-pane" }, note("bad", "This library is no longer here: it was deleted or replaced by an import."));
    if (drafts.has(key)) pane.append(h("p", {}, "Your unsaved changes to it cannot be saved."), button("Discard changes", () => discard({ key }), { "data-tlm-focus": "discard" }));
    return pane;
  }

  function startNewLibrary() {
    if (!drafts.has(NEW_LIBRARY)) drafts.set(NEW_LIBRARY, { values: {}, base: null, errors: {}, issues: [] });
    show({ pane: "new-library" }, { focus: `field:${NEW_LIBRARY}:name` });
  }

  function newLibraryModel() {
    const fields = libraryFields().filter((s) => s.key === "name");
    return { key: NEW_LIBRARY, fields, isNew: true, revision: null, value: () => undefined, save: createLibrary };
  }

  function newLibraryPane() {
    let model;
    try { model = newLibraryModel(); } catch (error) { return note("bad", `Library fields are unavailable: ${error?.message ?? error}`); }
    return h("div", { class: "tlm-pane" }, paneHead("New library", "Name it, create it, then add tools.", model),
      model.fields.map((spec) => fieldRow(model, spec)), saveRow(model, "Create library"));
  }

  function createLibrary() {
    intend();
    const model = newLibraryModel();
    const values = collect(model);
    if (!values) return;
    attempt(() => store.createLibrary({ name: values.name }), { draftKey: NEW_LIBRARY, fields: model.fields, title: "Library not created.",
      done: (row) => {
        drafts.delete(NEW_LIBRARY);
        Object.assign(ui, { libraryId: row.id, pane: "library", toolId: null, confirm: null });
        focusNext = `lib:${row.id}`;
        setStatus("good", `Created library “${row.name}”. ${kept()}`, ["It has no tools yet. Add tools before a job uses it."]);
      } });
  }

  function saveLibrary(id) {
    intend();
    const lib = library(id);
    if (!lib) return;
    const model = libraryModel(lib);
    const values = collect(model);
    if (!values) return;
    if (!Object.keys(values).length) { drafts.delete(model.key); render(); return; }
    const patch = {};
    for (const [k, v] of Object.entries(values)) {
      if (k === "name") patch.name = v;
      else (patch.defaults ??= {})[k] = v;
    }
    attempt(() => store.updateLibrary(id, patch), { draftKey: model.key, fields: model.fields, title: "Library not saved.",
      done: (row) => { drafts.delete(model.key); setStatus("good", `Saved library “${row?.name ?? lib.name}”. ${kept()}`); } });
  }

  function copyLibrary(id) {
    intend();
    const lib = library(id);
    attempt(() => store.copyLibrary(id), { title: "Library not copied.",
      done: (row) => {
        Object.assign(ui, { libraryId: row.id, pane: "library", toolId: null, confirm: null });
        focusNext = `lib:${row.id}`;
        setStatus("good", `Copied “${lib?.name ?? id}” as “${row.name}”. ${kept()}`,
          [hasDrafts(id) ? "The copy has the saved values; your unsaved changes stay with the original." : "The copy has its own new tools; jobs that use the original keep using the original."]);
      } });
  }

  function removeLibrary(id) {
    intend();
    const lib = library(id);
    const wasDefault = snap.selection?.libraryId === id;
    const uses = jobUses(id), refs = refsTo(id);
    attempt(() => store.removeLibrary(id), { title: "Library not deleted.",
      done: () => {
        for (const key of [...drafts.keys()]) if (key === `library ${id}` || key === `new-tool ${id}` || key.startsWith(`tool ${id} `)) drafts.delete(key);
        Object.assign(ui, { libraryId: null, pane: null, toolId: null, confirm: null });
        focusNext = "new-library";
        const items = [];
        if (wasDefault) items.push("No library is the default now. Open one and press “Use as default”.");
        if (uses.length || refs.length) items.push("The current job still names it; choose another library and tools in the job.");
        setStatus("good", `Deleted library “${lib?.name ?? id}”. ${kept()}`, items);
      } });
  }

  function makeDefault(id) {
    intend();
    const lib = library(id);
    const machineId = store.state.selection?.machineId;
    const machineGone = !snap.machines.some((m) => m.id === machineId);
    attempt(() => store.select({ libraryId: id, machineId }), {
      title: machineGone ? "The default library was not changed: the default machine profile is missing too. Choose one in Machine profiles first." : "The default library was not changed.",
      done: () => setStatus("good", `“${lib?.name ?? id}” is now the default library. ${kept()}`, job() ? ["Where the open job still used the old default it follows this one and is planned again; a different library chosen for the job or a setup stays."] : []) });
  }

  // ----------------------------------------------------------------------------------------
  // Tools
  // ----------------------------------------------------------------------------------------

  function toolModel(lib, tool) {
    return { key: `tool ${lib.id} ${tool.id}`, fields: toolFields(tool.type), isNew: false, revision: tool.revision,
      value: (k) => tool[k], save: () => saveTool(lib.id, tool.id) };
  }

  function toolPane(lib, tool) {
    let model;
    try { model = toolModel(lib, tool); } catch (error) { return note("bad", `The fields for this cutter type are unavailable: ${error?.message ?? error}`); }
    const pane = h("div", { class: "tlm-pane" }, paneHead(`T${tool.number} ${toolName(tool)}`, `${typeLabel(tool.type)} in “${lib.name}”`, model));
    pane.append(h("div", { class: "tlm-actions" },
      button("Copy tool", () => copyTool(lib.id, tool.id), { "data-tlm-focus": "copy-tool", title: "A new tool with the saved values, its own ID and the next free T number." }),
      button("Delete tool…", () => { ui.confirm = { kind: "tool", libraryId: lib.id, toolId: tool.id }; focusNext = "confirm-cancel"; render(); },
        { class: "btn tlm-danger", "data-tlm-focus": "confirm-from" })));
    const refs = refsTo(lib.id, tool.id);
    if (ui.confirm?.kind === "tool" && ui.confirm.toolId === tool.id) pane.append(toolDeleteConfirm(lib, tool, refs));
    if (refs.length) pane.append(note("info", `Used by the current job: ${refs.map(refText).join("; ")}.`));
    pane.append(...fieldGroups(model, TOOL_GROUPS), saveRow(model, "Save tool"));
    return pane;
  }

  function toolDeleteConfirm(lib, tool, refs) {
    const lines = [];
    if (refs.length) {
      lines.push(`The current job uses it for ${count(refs.length, "operation")}: ${refs.map(refText).join("; ")}.`,
        "Those operations keep pointing at the deleted tool until you choose replacement tools in the job; the job cannot be planned until then.");
    }
    if (drafts.has(`tool ${lib.id} ${tool.id}`)) lines.push("Your unsaved changes to it will be lost.");
    return confirmBlock(`Delete T${tool.number} ${toolName(tool)}?`, lines, "Delete tool", () => removeTool(lib.id, tool.id));
  }

  function goneToolPane(lib) {
    const key = `tool ${lib.id} ${ui.toolId}`;
    const pane = h("div", { class: "tlm-pane" }, note("bad", "This tool is no longer in the library: it was deleted or replaced by an import."));
    if (drafts.has(key)) pane.append(h("p", {}, "Your unsaved changes to it cannot be saved."), button("Discard changes", () => discard({ key }), { "data-tlm-focus": "discard" }));
    return pane;
  }

  function startNewTool() {
    const lib = library(ui.libraryId);
    if (!lib) return;
    const key = `new-tool ${lib.id}`;
    const existing = drafts.get(key);
    if (existing) {
      show({ pane: "new-tool" }, { focus: `field:${key}:name` });
      if (existing.type !== ui.newType) setStatus("warn", `Create or discard the new ${typeLabel(existing.type).toLowerCase()} first.`);
      return;
    }
    const type = ui.newType;
    let template, fields;
    try { fields = toolFields(type); template = store.toolTemplate(type); } catch (error) { fail(error, { title: "Could not start a new tool." }); return; }
    const values = {};
    for (const spec of fields) if (editable(spec)) values[spec.key] = shown(spec, template[spec.key]);
    // The template is copied from an existing tool, so its T number is usually taken.
    if (Object.hasOwn(values, "number")) {
      const used = new Set(lib.tools.map((t) => t.number));
      let n = 1;
      while (used.has(n)) n += 1;
      values.number = String(n);
    }
    drafts.set(key, { values, base: null, errors: {}, issues: [], type, template });
    show({ pane: "new-tool" }, { focus: `field:${key}:name` });
  }

  function newToolModel(lib) {
    const key = `new-tool ${lib.id}`;
    const draft = drafts.get(key);
    return { key, fields: toolFields(draft.type), isNew: true, revision: null,
      value: (k) => (k === "type" ? draft.type : draft.template?.[k]), save: () => createTool(lib.id) };
  }

  function newToolPane(lib) {
    let model;
    try { model = newToolModel(lib); } catch (error) { return note("bad", `The fields for this cutter type are unavailable: ${error?.message ?? error}`); }
    const draft = drafts.get(model.key);
    return h("div", { class: "tlm-pane" },
      paneHead(`New ${typeLabel(draft.type).toLowerCase()}`, `In “${lib.name}”`, model),
      note("warn", "The starting values are an example to edit, not a measured or verified tool. Enter your tool’s real dimensions, holder and cutting data."),
      fieldGroups(model, TOOL_GROUPS), saveRow(model, "Create tool"));
  }

  function createTool(libraryId) {
    intend();
    const lib = library(libraryId);
    if (!lib) return;
    const model = newToolModel(lib);
    const values = collect(model);
    if (!values) return;
    const draft = drafts.get(model.key);
    const row = { ...values, type: draft.type };
    // Fixed fields (the chamfer angle) come from the template as they are.
    for (const spec of model.fields) {
      if (!editable(spec) && !RECORD_KEYS.includes(spec.key) && spec.key !== "type" && draft.template?.[spec.key] !== undefined) row[spec.key] = draft.template[spec.key];
    }
    attempt(() => store.createTool(libraryId, row), { draftKey: model.key, fields: model.fields, title: "Tool not created.",
      done: (tool) => {
        drafts.delete(model.key);
        Object.assign(ui, { pane: "tool", toolId: tool.id, confirm: null });
        focusNext = `tool:${tool.id}`;
        setStatus("good", `Created T${tool.number} ${toolName(tool)}. ${kept()}`, ["Its values started from an example; check them against the real tool."]);
      } });
  }

  function saveTool(libraryId, toolId) {
    intend();
    const lib = library(libraryId);
    const tool = lib?.tools.find((t) => t.id === toolId);
    if (!tool) { setStatus("bad", "Not saved: this tool is no longer in the library."); render(); return; }
    const model = toolModel(lib, tool);
    const patch = collect(model);
    if (!patch) return;
    if (!Object.keys(patch).length) { drafts.delete(model.key); render(); return; }
    attempt(() => store.updateTool(libraryId, toolId, patch), { draftKey: model.key, fields: model.fields, title: "Tool not saved.",
      done: (row) => { drafts.delete(model.key); setStatus("good", `Saved T${row?.number ?? tool.number} ${toolName(row ?? tool)}. ${kept()}`); } });
  }

  function copyTool(libraryId, toolId) {
    intend();
    const original = library(libraryId)?.tools.find((t) => t.id === toolId);
    attempt(() => store.copyTool(libraryId, toolId), { title: "Tool not copied.",
      done: (row) => {
        Object.assign(ui, { pane: "tool", toolId: row.id, confirm: null });
        focusNext = `tool:${row.id}`;
        const items = ["The copy is a new tool. Operations that use the original keep the original."];
        if (drafts.has(`tool ${libraryId} ${toolId}`)) items.push("The copy has the saved values; your unsaved changes stay with the original.");
        setStatus("good", `Copied ${original ? `T${original.number}` : "the tool"} as T${row.number} ${toolName(row)}. ${kept()}`, items);
      } });
  }

  function removeTool(libraryId, toolId) {
    intend();
    const tool = library(libraryId)?.tools.find((t) => t.id === toolId);
    const refs = refsTo(libraryId, toolId);
    attempt(() => store.removeTool(libraryId, toolId), { title: "Tool not deleted.",
      done: () => {
        drafts.delete(`tool ${libraryId} ${toolId}`);
        Object.assign(ui, { pane: "library", toolId: null, confirm: null });
        focusNext = "new-tool";
        setStatus("good", `Deleted ${tool ? `T${tool.number} ${toolName(tool)}` : "the tool"}. ${kept()}`,
          refs.length ? [`The current job still refers to it for ${count(refs.length, "operation")}; choose replacement tools in the job.`] : []);
      } });
  }

  // ----------------------------------------------------------------------------------------
  // The profiles file and closing
  // ----------------------------------------------------------------------------------------

  function fileSection() {
    const modeId = nextId();
    const mode = h("select", { id: modeId, "data-tlm-focus": "import-mode", onchange: (e) => { ui.importMode = e.target.value; } },
      h("option", { value: "merge" }, "Add to the libraries and machine profiles here"),
      h("option", { value: "replace" }, "Replace all libraries and machine profiles here"));
    mode.value = ui.importMode;
    const input = h("input", { type: "file", accept: ".json,application/json", "data-tlm-focus": "import", onchange: (e) => importFile(e.target) });
    return [
      h("div", { class: "tlm-file-text" }, h("h4", {}, "Profiles file"),
        h("p", { class: "tlm-hint" }, "One file holds every tool library and machine profile in this browser, with the default choices; not just the library on screen.")),
      h("div", { class: "tlm-actions" },
        button("Export profiles file", exportFile, { "data-tlm-focus": "export" }),
        h("label", { for: modeId, class: "tlm-muted" }, "On import"), mode,
        h("label", { class: "btn tlm-open" }, "Import profiles file…", input)),
    ];
  }

  function exportFile() {
    let text;
    try { text = store.exportJSON(); } catch (error) { fail(error, { title: "Nothing was exported." }); return; }
    const link = doc.createElement("a");
    link.href = URL.createObjectURL(new Blob([text], { type: "application/json" }));
    link.download = EXPORT_NAME;
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 1000);
    setStatus("good", `Exported ${EXPORT_NAME}: every tool library and machine profile in this browser, with the default choices.`,
      drafts.size ? ["Unsaved changes are not in the file."] : []);
  }

  async function importFile(input) {
    const file = input.files?.[0];
    if (!file) return;  // a cancelled picker changes nothing
    intend();
    const token = intents, mode = ui.importMode, name = file.name || "the file";
    try { input.value = ""; } catch { /* lets the same file be chosen again where allowed */ }
    reading = { token, name };
    setStatus("info", `Reading “${name}”…`);
    let text;
    try {
      text = await file.text();
    } catch (error) {
      if (destroyed || token !== intents) return;
      reading = null;
      setStatus("bad", `Could not read “${name}”. Nothing was imported.`, [error?.message ?? String(error)]);
      return;
    }
    if (destroyed || token !== intents) return;  // a newer file or change came first
    reading = null;
    attempt(() => store.importJSON(text, { mode }), { title: `Nothing was imported from “${name}”.`, locate: true,
      done: () => setStatus("good", `Imported “${name}”. ${kept()}`, [
        mode === "replace" ? "Every tool library and machine profile here was replaced by the file’s, with its default choices." : "The file’s tool libraries and machine profiles were added to the ones here.",
        ...(drafts.size ? ["Your unsaved changes are kept; check them against the imported values."] : []),
      ]) });
  }

  // Leaving drops unsaved drafts, so with any open it asks first; only "Close without saving" goes
  // on, with the latest way out asked for. `proceed` is onClose for Close, or the host's own way
  // out (requestClose on the handle). It lives in ui.confirm, so whatever replaces that forgets it.
  function requestClose(proceed) {
    if (destroyed) return false;
    if (!drafts.size) { proceed(); return true; }
    ui.confirm = { kind: "close", proceed };
    focusNext = "close-keep";
    render();
    return false;
  }

  function closeConfirm() {
    return h("div", { class: "tlm-confirm", role: "group", "aria-labelledby": `${uid}-close` },
      h("p", { class: "tlm-confirm-title", id: `${uid}-close` }, `You have unsaved changes in ${count(drafts.size, "form")}.`),
      h("div", { class: "tlm-actions" },
        button("Keep editing", () => { ui.confirm = null; focusNext = "close"; render(); }, { class: "btn primary", "data-tlm-focus": "close-keep" }),
        button("Close without saving", () => { const { proceed } = ui.confirm ?? {}; ui.confirm = null; render(); proceed?.(); }, { class: "btn tlm-danger", "data-tlm-focus": "close-anyway" })));
  }

  function onRootKey(event) {
    if (event.key !== "Escape" || !ui.confirm) return;
    event.stopPropagation();
    focusNext = ui.confirm.kind === "close" ? "close" : "confirm-from";
    ui.confirm = null;
    render();
  }

  unsubscribe = store.subscribe((event) => {
    if (event?.phase !== "after") return;
    // A throw here would surface from the store call that already saved; keep it to ourselves.
    try { render(); } catch (error) { console.error(error); }
  });
  container.append(root);
  render();
  return { requestClose: (proceed) => (typeof proceed === "function" ? requestClose(proceed) : false), destroy };
}
