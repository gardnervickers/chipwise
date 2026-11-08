// Machine profiles and setup parameters: a panel the host mounts over the page.
//
// Two different things are edited here, and the panel keeps them apart:
// - the profile store (profile-store.js): named machine profiles and the global defaults. Every
//   change goes through the store's own methods; nothing here is written anywhere else.
// - the current job's selection, owned by the host: which library, machine and work offset each
//   setup of the open part uses. Changes go to the host through onContextChange; the panel shows
//   them as applied only once the host hands back a new context through updateContext.
//
// Everything is built with textContent and setAttribute: names, file names and error messages
// from imports are shown as text, never parsed as HTML.

/**
 * @typedef {object} MachineProfileContext
 * @property {{id: string, label?: string}[]} setups The current plan's setup ids, as the engine
 *   names them.
 * @property {HostSelection} selection The host's whole job selection. The panel changes only the
 *   field the user changed and passes every other field, including unknown ones, back untouched.
 *
 * @typedef {object} HostSelection
 * @property {string|null} [libraryId] The job's library.
 * @property {string|null} [machineId] The job's machine profile.
 * @property {Object<string, {libraryId?: string, machineId?: string, work_offset?: number}>} [setups]
 *   Per-setup choices. A missing key means the setup uses the job's choice.
 * @property {{operationId: string, setupId: string, libraryId: string, toolId: string}[]} [toolRefs]
 *   Tool picks; kept as they are.
 */

/**
 * Mount the machine profile manager into `container`. The panel adds one element to the
 * container and removes it on destroy(); the container's other children are left alone.
 *
 * @param {Element} container
 * @param {object} options
 * @param {object} options.store A profile store (createProfileStore). Read through `state`,
 *   `machineFields()`, `machineTemplate()`; changed only through createMachine, copyMachine,
 *   updateMachine, removeMachine, select, importJSON. exportJSON for the export. subscribe() for
 *   changes made elsewhere; a returned function is called on destroy().
 * @param {() => void} [options.onClose] Called by the Close button and the Escape key; with
 *   unsaved profile changes open, only after the user confirms discarding them. Without it there
 *   is no Close button. destroy() itself discards unsaved changes without asking: a host that
 *   leaves the panel any other way asks requestClose first.
 * @param {MachineProfileContext|null} [options.context] The open part's setups and the host's
 *   selection, or null with no part open: profiles can still be edited, setup choices cannot.
 * @param {(nextSelection: HostSelection) => void} [options.onContextChange] Called synchronously
 *   with a whole new selection when the user changes the job's or a setup's library, machine or
 *   work offset. The host invalidates, persists and re-resolves, then calls updateContext. If it
 *   throws, the change is reported as not taken. Without it the job's choices are read-only.
 * @returns {{updateContext(context: MachineProfileContext|null): void,
 *   requestClose(proceed: () => void): boolean, destroy(): void}}
 *   requestClose(proceed) is the same question the Close button asks, for the host's own ways
 *   out (back, another page or panel): with no unsaved profile changes it calls `proceed` at once
 *   and returns true. Otherwise it shows the "unsaved changes" question and returns false;
 *   `proceed` is called only if the user then chooses "Close and discard". "Keep editing" or
 *   Escape forgets it and keeps every draft; a later request, the Close button's included,
 *   replaces it. The panel does not remove itself: `proceed` is the host's to close it.
 */
export function mountMachineProfileManager(container, { store, onClose, context = null, onContextChange } = {}) {
  if (!container) throw new TypeError("mountMachineProfileManager needs a container element");
  if (!store) throw new TypeError("mountMachineProfileManager needs a profile store");
  const doc = container.ownerDocument || globalThis.document;
  const h = builder(doc);

  let destroyed = false;
  let job = readContext(context);
  let pending = null;            // a selection sent to the host and not yet handed back
  let snap = readState();
  let fields = [];
  let fieldsError = null;
  try { fields = [...store.machineFields()]; } catch (err) { fieldsError = err; }
  const byKey = new Map(fields.map((f) => [f.key, f]));

  // What the editor shows: a saved profile by id, the new-profile form, or nothing.
  let target = initialTarget();
  const drafts = new Map();      // machine id -> { base, baseRevision, values, errors, general }
  let creating = null;           // the new-profile draft, same shape, base = the store's template
  let copying = null;            // { id, name, error }
  let confirming = null;         // id of the profile whose deletion is being confirmed
  let closing = null;            // leaving was asked for with unsaved changes open: { proceed }
  let notice = null;             // { level, text, issues }
  let reading = null;            // name of the file being imported
  let intents = 0;               // bumped by every user action, so a slow import can tell
  let imports = 0;
  let importMode = "merge";
  const urls = new Set();
  const timers = new Set();
  let listSection = null;        // the rendered profile list, refreshed alone while typing
  let bar = null;                // the rendered save bar of a saved profile: { state, save, discard }

  const root = h("section", { class: "mpm", "aria-label": "Machines and setups" });
  const view = h("div", { class: "mpm-view" });
  const picker = h("input", { type: "file", accept: ".json,application/json", class: "mpm-file", tabindex: "-1", "aria-hidden": "true", hidden: true });
  picker.addEventListener("change", () => importFile(picker.files?.[0] ?? null));
  root.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || event.defaultPrevented) return;
    if (confirming || copying || closing) { confirming = null; copying = null; closing = null; render(); return; }
    if (onClose) requestClose(onClose);
  });
  root.append(view, picker);
  container.append(root);

  const unsubscribe = typeof store.subscribe === "function"
    ? store.subscribe((event) => { if (!destroyed && event?.phase === "after") { snap = readState(); render(); } })
    : null;

  render();

  return {
    /** Replace the job context: the host's answer to onContextChange, or a new part/plan. */
    updateContext(next) {
      if (destroyed) return;
      job = readContext(next);
      pending = null;
      render();
    },
    /** Ask to leave, as the Close button does, then `proceed` (see above). */
    requestClose(proceed) {
      return typeof proceed === "function" ? requestClose(proceed) : false;
    },
    /** Remove the panel, stop listening to the store and ignore reads still in flight. */
    destroy() {
      if (destroyed) return;
      destroyed = true;
      if (typeof unsubscribe === "function") unsubscribe();
      for (const t of timers) clearTimeout(t);
      for (const url of urls) URL.revokeObjectURL(url);
      root.remove();
    },
  };

  // ----------------------------------------------------------------------------------------
  // Reading
  // ----------------------------------------------------------------------------------------

  function readState() {
    const s = store.state || {};
    return { revision: s.revision, libraries: s.libraries || [], machines: s.machines || [], selection: s.selection || {} };
  }
  function readContext(ctx) {
    if (!ctx || !ctx.selection || typeof ctx.selection !== "object") return null;
    return { setups: Array.isArray(ctx.setups) ? ctx.setups.map((s) => ({ id: String(s.id), label: s.label })) : [], selection: structuredClone(ctx.selection) };
  }
  function initialTarget() {
    const id = snap.selection.machineId;
    if (snap.machines.some((m) => m.id === id)) return { kind: "machine", id };
    return snap.machines[0] ? { kind: "machine", id: snap.machines[0].id } : null;
  }
  function machineById(id) { return snap.machines.find((m) => m.id === id) || null; }
  function libraryById(id) { return snap.libraries.find((l) => l.id === id) || null; }
  // The selection as the user last asked for it: a change still with the host counts.
  function selection() { return pending ?? job?.selection ?? null; }
  function intent() { return ++intents; }

  // ----------------------------------------------------------------------------------------
  // Rendering
  // ----------------------------------------------------------------------------------------

  function render() {
    if (destroyed) return;
    const active = doc.activeElement;
    const focusKey = active && root.contains(active) ? active.getAttribute("data-mpm-focus") : null;
    if (target?.kind === "machine" && !machineById(target.id) && !drafts.has(target.id)) target = initialTarget();
    bar = null;
    listSection = renderList();
    view.replaceChildren(...[
      h("header", { class: "mpm-head" },
        h("div", {}, h("h2", { text: "Machines and setups" }),
          h("div", { class: "mpm-sub", text: "Machine profiles are kept in this browser. The current job's setups choose among them." })),
        onClose ? h("button", { type: "button", class: "btn", "data-mpm-focus": "close", on: { click: () => requestClose(onClose) } }, "Close") : null),
      closing ? renderCloseConfirm() : null,
      renderNotice(),
      h("div", { class: "mpm-body" },
        h("div", { class: "mpm-col mpm-left" }, listSection, renderDefaults(), renderTransfer()),
        h("div", { class: "mpm-col mpm-main" }, renderEditor()),
        h("div", { class: "mpm-col mpm-right" }, renderJob())),
    ].filter(Boolean));
    if (focusKey) focusOn(focusKey);
  }

  // After a keystroke only the parts that show the draft change: the row, the save bar and the
  // list. The input keeps its caret, and a click on Save that blurs it still lands on Save.
  function live() {
    if (destroyed) return;
    const fresh = renderList();
    listSection?.replaceWith(fresh);
    listSection = fresh;
    if (!bar) return;
    const n = target?.kind === "machine" ? Object.keys(drafts.get(target.id)?.values || {}).length : 0;
    if (target?.kind === "machine") {
      bar.state.textContent = changeCount(n);
      bar.save.disabled = !n;
      bar.discard.hidden = !n;
    }
  }

  // Leaving drops unsaved drafts, so with any open it asks first; only "Close and discard" goes on,
  // with the latest way out asked for. `proceed` is onClose for the Close button and Escape, or
  // the host's own way out (requestClose on the handle).
  function requestClose(proceed) {
    if (destroyed) return false;
    if (!drafts.size && !creating) { closing = null; proceed(); return true; }
    const asking = closing;
    closing = { proceed };
    if (!asking) render();
    focusOn("close-keep");
    return false;
  }

  function closeAndDiscard() {
    const proceed = closing?.proceed;
    closing = null;
    proceed?.();
    if (!destroyed) render();
  }

  function renderCloseConfirm() {
    const n = drafts.size + (creating ? 1 : 0);
    return h("div", { class: "note warn mpm-notice", role: "alertdialog", "aria-label": "Close with unsaved changes" },
      h("span", { text: `${n === 1 ? "1 profile has" : `${n} profiles have`} unsaved changes. Closing discards them.` }),
      h("span", { class: "mpm-actions" },
        h("button", { type: "button", class: "btn", "data-mpm-focus": "close-keep", on: { click: () => { closing = null; render(); } } }, "Keep editing"),
        h("button", { type: "button", class: "btn mpm-danger", "data-mpm-focus": "close-discard", on: { click: closeAndDiscard } }, "Close and discard")));
  }

  function renderNotice() {
    if (!notice) return null;
    const list = (notice.issues || []).map((issue) => h("li", {},
      h("span", { text: issue.message || issue.code || "Not valid" }),
      issue.path ? h("span", { class: "mpm-path", text: ` (${pathText(issue.path)})` }) : null));
    return h("div", { class: `note mpm-notice ${notice.level || ""}`, role: notice.level === "bad" ? "alert" : "status" },
      h("span", { text: notice.text }),
      list.length ? h("ul", { class: "mpm-issues" }, list) : null,
      h("button", { type: "button", class: "link", "data-mpm-focus": "dismiss", on: { click: () => { notice = null; render(); } } }, "Dismiss"));
  }

  // The profile list: which one the editor shows, and what each is used for.
  function renderList() {
    const rows = snap.machines.map((m) => {
      const tags = [];
      if (snap.selection.machineId === m.id) tags.push("default");
      if (usesInJob(m.id).length) tags.push("this job");
      if (drafts.has(m.id)) tags.push("unsaved");
      const current = target?.kind === "machine" && target.id === m.id;
      return h("li", {}, h("button", {
        type: "button", class: `row mpm-row${current ? " is-current" : ""}`, "aria-current": current ? "true" : null,
        "data-mpm-focus": `machine:${m.id}`, on: { click: () => { target = { kind: "machine", id: m.id }; copying = null; confirming = null; render(); } },
      }, h("span", { class: "grow" }, h("span", { class: "name", text: m.name || "Unnamed profile" })),
      ...tags.map((t) => h("span", { class: `mpm-tag${t === "unsaved" ? " warn" : ""}`, text: t }))));
    });
    // Unsaved changes to a profile that is gone stay listed until they are kept or discarded.
    for (const [id, d] of drafts) {
      if (machineById(id)) continue;
      const current = target?.kind === "machine" && target.id === id;
      rows.push(h("li", {}, h("button", {
        type: "button", class: `row mpm-row${current ? " is-current" : ""}`, "aria-current": current ? "true" : null,
        "data-mpm-focus": `machine:${id}`, on: { click: () => { target = { kind: "machine", id }; render(); } },
      }, h("span", { class: "grow" }, h("span", { class: "name", text: d.base?.name || "Unnamed profile" }),
        h("span", { class: "detail", text: "Profile removed; changes not saved" })),
      h("span", { class: "mpm-tag bad", text: "missing" }))));
    }
    const titleId = `mpm-t-${uid()}`;
    return h("section", { class: "mpm-section", "aria-labelledby": titleId },
      h("h3", { id: titleId }, h("span", { text: "Machine profiles" }), h("span", { class: "src", text: String(snap.machines.length) })),
      rows.length ? h("ul", { class: "mpm-list" }, rows) : h("div", { class: "empty", text: "No machine profiles yet." }),
      h("div", { class: "mpm-actions" },
        h("button", { type: "button", class: "btn", "data-mpm-focus": "new", disabled: fieldsError ? true : null, on: { click: startCreate } }, "New profile")));
  }

  function renderDefaults() {
    const sel = snap.selection;
    return h("section", { class: "mpm-section" },
      h("h3", {}, h("span", { text: "Global defaults" }), h("span", { class: "src", text: "this browser" })),
      h("p", { class: "mpm-hint", text: "Stored with the profiles. Where the current job still uses the default, it follows a new one and is planned again; a different choice for the job or a setup stays." }),
      choice({ label: "Default library", focus: "default-library", value: sel.libraryId, records: snap.libraries, describe: libraryName,
        onPick: (id) => selectDefaults({ libraryId: id, machineId: sel.machineId }) }),
      choice({ label: "Default machine", focus: "default-machine", value: sel.machineId, records: snap.machines, describe: (m) => m.name,
        onPick: (id) => selectDefaults({ libraryId: sel.libraryId, machineId: id }) }),
      missingNote(sel.libraryId, "default library", libraryById), missingNote(sel.machineId, "default machine", machineById));
  }

  function renderTransfer() {
    return h("section", { class: "mpm-section" },
      h("h3", {}, h("span", { text: "Import and export" })),
      h("p", { class: "mpm-hint", text: "A profile file holds every tool library, machine profile and the global defaults in this browser. It does not hold the current job's setup choices." }),
      h("div", { class: "mpm-actions" },
        h("button", { type: "button", class: "btn", "data-mpm-focus": "export", on: { click: exportAll } }, "Export all profiles"),
        h("button", { type: "button", class: "btn", "data-mpm-focus": "import-merge", on: { click: () => pickImport("merge") } }, "Import and merge…"),
        h("button", { type: "button", class: "btn", "data-mpm-focus": "import-replace", on: { click: () => pickImport("replace") } }, "Import and replace all…")),
      reading ? h("div", { class: "mpm-hint", role: "status", text: `Reading ${reading}…` }) : null);
  }

  // ----------------------------------------------------------------------------------------
  // The profile editor
  // ----------------------------------------------------------------------------------------

  function renderEditor() {
    if (fieldsError) return h("div", { class: "note bad", role: "alert", text: `Machine settings are unavailable: ${messageOf(fieldsError)}` });
    if (target?.kind === "new" && creating) return renderForm(null, creating);
    if (target?.kind !== "machine") {
      return h("div", { class: "empty", text: snap.machines.length ? "Choose a profile to see its settings." : "Create a profile to describe your machine." });
    }
    const machine = machineById(target.id);
    const draft = drafts.get(target.id) || null;
    if (!machine) return renderOrphan(target.id, draft);
    return renderForm(machine, draft);
  }

  function renderOrphan(id, draft) {
    return h("div", { class: "mpm-editor", "aria-label": `Machine profile ${draft?.base?.name || ""} (removed)` },
      h("div", { class: "ins-head" }, h("h2", { text: draft?.base?.name || "Removed profile" })),
      h("div", { class: "note bad", role: "alert", text: "This profile no longer exists, so your unsaved changes to it cannot be saved. Keep them as a new profile, or discard them." }),
      h("div", { class: "mpm-actions" },
        h("button", { type: "button", class: "btn primary", "data-mpm-focus": "keep-new", on: { click: () => keepAsNew(id) } }, "Keep as new profile…"),
        h("button", { type: "button", class: "btn", "data-mpm-focus": "discard", on: { click: () => discard(id) } }, "Discard changes")));
  }

  // One form for a saved profile (machine) or the new one (machine null).
  function renderForm(machine, draft) {
    const isNew = !machine;
    const base = isNew ? creating.base : machine;
    const values = draft?.values || {};
    const changed = Object.keys(values).length;
    const uses = isNew ? [] : usesInJob(machine.id);
    const stale = draft && !isNew && draft.baseRevision !== machine.revision;
    const title = isNew ? "New machine profile" : machine.name || "Unnamed profile";
    const sub = isNew
      ? "Not saved yet. It starts from the store's template: check every value against your machine."
      : [snap.selection.machineId === machine.id ? "Global default machine" : null,
        uses.length ? `Current job: ${uses.join(", ")}` : null].filter(Boolean).join(" · ") || "Saved profile";

    const head = h("div", { class: "ins-head" }, h("h2", { text: title }), h("div", { class: "sub", text: sub }));
    const state = h("span", { class: "mpm-state", role: "status", text: isNew ? "Unsaved new profile" : changeCount(changed) });
    const save = isNew
      ? h("button", { type: "button", class: "btn primary", "data-mpm-focus": "create", on: { click: commitCreate } }, "Create profile")
      : h("button", { type: "button", class: "btn primary", "data-mpm-focus": "save", disabled: changed ? null : true, on: { click: () => saveDraft(machine.id) } }, "Save changes");
    const drop = h("button", { type: "button", class: "btn", "data-mpm-focus": "discard", hidden: isNew || changed ? null : true, on: { click: () => (isNew ? cancelCreate() : discard(machine.id)) } }, isNew ? "Cancel" : "Discard changes");
    const saveBar = h("div", { class: "mpm-savebar", role: "group", "aria-label": "Profile changes" }, state, save, drop);
    if (!isNew) bar = { state, save, discard: drop };

    const tools = isNew ? null : h("div", { class: "mpm-actions" },
      h("button", { type: "button", class: "btn", "data-mpm-focus": "copy", on: { click: () => { intent(); copying = { id: machine.id, name: `${machine.name || "Profile"} copy`, error: null }; confirming = null; render(); } } }, "Copy…"),
      snap.selection.machineId === machine.id ? null
        : h("button", { type: "button", class: "btn", "data-mpm-focus": "make-default", on: { click: () => selectDefaults({ libraryId: snap.selection.libraryId, machineId: machine.id }) } }, "Make global default"),
      h("button", { type: "button", class: "btn mpm-danger", "data-mpm-focus": "delete", on: { click: () => { confirming = machine.id; copying = null; render(); } } }, "Delete…"));

    const notes = [];
    if (stale) notes.push(h("div", { class: "note warn", text: "The saved profile changed since you started editing. Saving writes only the fields you changed; the saved values are shown beside them." }));
    if (uses.length) notes.push(h("div", { class: "note", text: "Saving changes to this profile changes what the current job is planned with; it is planned again before G-code can be saved." }));
    for (const issue of draft?.general || []) notes.push(h("div", { class: "note bad", role: "alert" }, h("span", { text: issue.message || "Not valid" }), issue.path ? h("span", { class: "mpm-path", text: ` (${pathText(issue.path)})` }) : null));

    const groups = groupFields().map(([title, list]) => h("fieldset", { class: "mpm-group" },
      h("legend", { text: title }),
      list.map((desc) => fieldRow(desc, base, draft, isNew))));

    return h("div", { class: "mpm-editor", "aria-label": isNew ? "New machine profile" : `Machine profile ${machine.name || ""}` },
      head, tools, copying && !isNew && copying.id === machine.id ? renderCopy(machine) : null,
      confirming && !isNew && confirming === machine.id ? renderConfirm(machine) : null,
      saveBar, ...notes, ...groups, renderUnsupported());
  }

  function renderCopy(machine) {
    const input = h("input", { type: "text", value: copying.name, "aria-label": "Name of the copy", "data-mpm-focus": "copy-name", autocomplete: "off" });
    input.addEventListener("input", () => { copying.name = input.value; });
    const form = h("form", { class: "mpm-inline", "aria-label": `Copy ${machine.name || "profile"}` },
      h("label", { class: "mpm-label" }, h("span", { text: "Name of the copy" }), input),
      h("div", { class: "mpm-hint", text: drafts.has(machine.id) ? "Copies the saved values; your unsaved changes stay on this profile." : "Copies every setting into a new profile." }),
      copying.error ? h("div", { class: "note bad", role: "alert", text: copying.error }) : null,
      h("div", { class: "mpm-actions" },
        h("button", { type: "submit", class: "btn primary", "data-mpm-focus": "copy-go" }, "Make copy"),
        h("button", { type: "button", class: "btn", "data-mpm-focus": "copy-cancel", on: { click: () => { copying = null; render(); } } }, "Cancel")));
    form.addEventListener("submit", (event) => { event.preventDefault(); commitCopy(machine.id); });
    return form;
  }

  function renderConfirm(machine) {
    const refs = [];
    if (snap.selection.machineId === machine.id) refs.push("the global default machine");
    const uses = usesInJob(machine.id);
    if (uses.length) refs.push(`the current job's machine for ${uses.join(", ")}`);
    return h("div", { class: "note warn mpm-confirm", role: "alertdialog", "aria-label": `Delete ${machine.name || "profile"}` },
      h("p", { text: `Delete ${machine.name || "this profile"}?` }),
      refs.length ? h("p", { text: `It is ${refs.join(" and ")}. They will show it as missing until you choose another machine; nothing is switched for you.` }) : null,
      drafts.has(machine.id) ? h("p", { text: "Your unsaved changes to it are discarded too." }) : null,
      h("div", { class: "mpm-actions" },
        h("button", { type: "button", class: "btn mpm-danger", "data-mpm-focus": "delete-go", on: { click: () => commitDelete(machine.id) } }, "Delete profile"),
        h("button", { type: "button", class: "btn", "data-mpm-focus": "delete-cancel", on: { click: () => { confirming = null; render(); } } }, "Keep it")));
  }

  function renderUnsupported() {
    return h("details", { class: "mpm-section mpm-scope" },
      h("summary", { text: "What a profile does not cover" }),
      h("p", { text: "Spindle torque and power, axis acceleration, probing, rotary axes and machine kinematics, absolute machine coordinates (reach from home or from a work offset), and tool holder stacks are not modelled. Nothing here checks them." }),
      h("p", { text: "A profile is not proof that a program is safe on the machine: simulate, dry-run above the part and single-block the first run." }));
  }

  // The fields in the store's order, gathered under headings people look for.
  function groupFields() {
    const out = new Map(SECTIONS.map(([title]) => [title, []]));
    const other = [];
    for (const desc of fields) {
      const section = SECTIONS.find(([, keys]) => keys.includes(desc.key));
      (section ? out.get(section[0]) : other).push(desc);
    }
    if (other.length) out.set("Other settings", other);
    return [...out].filter(([, list]) => list.length);
  }

  function fieldRow(desc, base, draft, isNew) {
    const saved = getPath(base, desc.key);
    const id = `mpm-f-${uid()}`;
    const label = desc.label || desc.key;
    const help = HELP[desc.key] || (desc.scope === "estimate" ? "An estimate, used for run times only; it is not a machine limit." : null);
    const helpId = help ? `${id}-help` : null;
    if (desc.readonly) {
      return h("div", { class: "mpm-field is-fixed" },
        h("span", { class: "mpm-label", id, text: label }),
        h("span", { class: "mpm-value", "aria-labelledby": id, text: display(desc, saved) }),
        h("span", { class: "src", text: "fixed" }),
        help ? h("div", { class: "mpm-help", text: help }) : null);
    }
    const has = !!draft && Object.hasOwn(draft.values, desc.key);
    const raw = has ? draft.values[desc.key] : toRaw(desc, saved);
    const errors = draft?.errors?.[desc.key] || [];
    const errId = `${id}-err`;
    const described = [helpId, errId].join(" ").trim();
    const source = h("span", { class: "src" });
    const error = h("div", { class: "mpm-error", id: errId, role: "alert" });
    // Typing updates this row in place; a choice re-renders the panel.
    const edit = (value, typed) => {
      editDraft(desc, value);
      if (typed) { sync(); live(); } else render();
    };
    const control = controlFor(desc, raw, id, label, described, edit);
    const row = h("div", { class: "mpm-field" },
      desc.type === "vector2" || desc.type === "vector3" || desc.type === "enum-list"
        ? h("span", { class: "mpm-label", id: `${id}-label`, text: label })
        : h("label", { class: "mpm-label", for: id, text: label }),
      h("span", { class: "mpm-value" }, control, desc.unit ? h("span", { class: "unit", text: desc.unit }) : null),
      source,
      help ? h("div", { class: "mpm-help", id: helpId, text: help }) : null,
      error);
    function sync() {
      const d = isNew ? creating : drafts.get(target?.id);
      const changed = !isNew && !!d && Object.hasOwn(d.values, desc.key);
      const errs = d?.errors?.[desc.key] || [];
      row.classList.toggle("is-draft", changed);
      row.classList.toggle("is-invalid", errs.length > 0);
      source.textContent = changed ? `saved: ${display(desc, saved)}` : desc.required ? "" : "optional";
      source.classList.toggle("mpm-was", changed);
      error.textContent = errs.join(" ");
      error.hidden = !errs.length;
      for (const c of row.querySelectorAll("input, select")) if (errs.length) c.setAttribute("aria-invalid", "true"); else c.removeAttribute("aria-invalid");
    }
    sync();
    return row;
  }

  function controlFor(desc, raw, id, label, described, edit) {
    const common = { "aria-describedby": described };
    switch (desc.type) {
      case "boolean": {
        const box = h("input", { type: "checkbox", id, checked: raw ? true : null, ...common, "data-mpm-focus": `f:${desc.key}` });
        box.addEventListener("change", () => edit(box.checked));
        return box;
      }
      case "enum": {
        const options = choicesOf(desc).map((c) => h("option", { value: c.value, selected: c.value === raw ? true : null, text: c.label }));
        if (!choicesOf(desc).some((c) => c.value === raw)) options.unshift(h("option", { value: "", selected: true, disabled: true, text: raw ? `${raw} (not a choice)` : "Choose…" }));
        const select = h("select", { id, ...common, "data-mpm-focus": `f:${desc.key}` }, options);
        select.addEventListener("change", () => edit(select.value));
        return select;
      }
      case "enum-list": {
        const picked = new Set(Array.isArray(raw) ? raw : []);
        const boxes = choicesOf(desc).map((c) => {
          const box = h("input", { type: "checkbox", checked: picked.has(c.value) ? true : null, "data-mpm-focus": `f:${desc.key}:${c.value}` });
          box.addEventListener("change", () => {
            const now = new Set(picked);
            if (box.checked) now.add(c.value); else now.delete(c.value);
            edit(choicesOf(desc).map((x) => x.value).filter((v) => now.has(v)));
          });
          return h("label", { class: "mpm-check" }, box, h("span", { text: c.label }));
        });
        return h("span", { class: "mpm-multi", role: "group", "aria-labelledby": `${id}-label`, ...common }, boxes);
      }
      case "vector2":
      case "vector3": {
        const n = desc.type === "vector2" ? 2 : 3;
        const parts = Array.from({ length: n }, (_, i) => (Array.isArray(raw) ? raw[i] ?? "" : ""));
        const inputs = parts.map((v, i) => {
          const input = h("input", { type: "text", inputmode: "decimal", value: v, "aria-label": `${label} ${AXES[i]}`, placeholder: AXES[i], ...common, "data-mpm-focus": `f:${desc.key}:${i}` });
          input.addEventListener("input", () => { parts[i] = input.value; edit([...parts], true); });
          return input;
        });
        return h("span", { class: "mpm-vector", role: "group", "aria-labelledby": `${id}-label` }, inputs);
      }
      case "text":
      case "number":
      case "integer": {
        const input = h("input", {
          type: "text", id, value: raw ?? "", autocomplete: "off", ...common, "data-mpm-focus": `f:${desc.key}`,
          inputmode: desc.type === "text" ? null : desc.type === "integer" ? "numeric" : "decimal",
          placeholder: desc.required ? null : "not set", class: desc.type === "text" ? "mpm-text" : null,
        });
        input.addEventListener("input", () => edit(input.value, true));
        return input;
      }
      default:
        return h("span", { id, class: "mpm-readonly", text: `${display(desc, raw)} (not editable here)` });
    }
  }

  // ----------------------------------------------------------------------------------------
  // The current job: library, machine and work offset per setup
  // ----------------------------------------------------------------------------------------

  function renderJob() {
    const headTitle = h("h3", {}, h("span", { text: "Current job" }), h("span", { class: "src", text: "this part only" }));
    if (!job) {
      return h("section", { class: "mpm-section", "aria-label": "Current job" }, headTitle,
        h("div", { class: "empty", text: "No part is open. Open a STEP file to choose the machine, library and work offset for its setups." }));
    }
    const sel = selection();
    const editable = typeof onContextChange === "function";
    const setups = sel.setups || {};
    const rows = [];
    rows.push(h("fieldset", { class: "mpm-group mpm-setup" },
      h("legend", { text: "Whole job" }),
      choice({ label: "Library", focus: "job-library", value: sel.libraryId, records: snap.libraries, describe: libraryName, disabled: !editable,
        onPick: (id) => changeJob((next) => { next.libraryId = id; }) }),
      choice({ label: "Machine", focus: "job-machine", value: sel.machineId, records: snap.machines, describe: (m) => m.name, disabled: !editable,
        onPick: (id) => changeJob((next) => { next.machineId = id; }) }),
      missingNote(sel.libraryId, "job's library", libraryById), missingNote(sel.machineId, "job's machine", machineById)));

    for (const setup of job.setups) {
      const own = setups[setup.id] || {};
      const name = setupName(setup);
      const effLibrary = own.libraryId ?? sel.libraryId;
      const refs = (sel.toolRefs || []).filter((r) => r.setupId === setup.id && effLibrary != null && r.libraryId !== effLibrary);
      rows.push(h("fieldset", { class: "mpm-group mpm-setup" },
        h("legend", { text: name }),
        choice({ label: "Library", focus: `setup:${setup.id}:library`, value: own.libraryId, records: snap.libraries, describe: libraryName, disabled: !editable,
          inherit: `Same as job (${bindingName(sel.libraryId, libraryById, libraryName)})`,
          onPick: (id) => changeJob((next) => setSetup(next, setup.id, "libraryId", id)) }),
        choice({ label: "Machine", focus: `setup:${setup.id}:machine`, value: own.machineId, records: snap.machines, describe: (m) => m.name, disabled: !editable,
          inherit: `Same as job (${bindingName(sel.machineId, machineById, (m) => m.name)})`,
          onPick: (id) => changeJob((next) => setSetup(next, setup.id, "machineId", id)) }),
        offsetChoice(setup, own, editable),
        missingNote(own.libraryId, `${name} library`, libraryById), missingNote(own.machineId, `${name} machine`, machineById),
        refs.length ? h("div", { class: "note", text: `${refs.length === 1 ? "1 tool pick" : `${refs.length} tool picks`} in ${name} still name tools from another library. They are kept as they are; planning waits until you choose that library again, or pick tools again from the notice on the page.` }) : null));
    }
    if (!job.setups.length) rows.push(h("div", { class: "empty", text: "The current plan has no setups yet." }));

    return h("section", { class: "mpm-section", "aria-label": "Current job" }, headTitle,
      h("p", { class: "mpm-hint", text: "What this part's setups use. A setup left on “Same as job” follows the whole-job choice. Changes here need a new plan before G-code can be saved; they do not change the global defaults." }),
      editable ? null : h("div", { class: "note", text: "The page does not accept changes to the job from here; the choices are shown read-only." }),
      pending ? h("div", { class: "note", role: "status", text: "Applying your change to the job…" }) : null,
      ...rows,
      h("p", { class: "mpm-hint", text: "A work offset picks one of G54 to G59 that is already set on the machine. Nothing here probes, measures or sets an offset." }));
  }

  function offsetChoice(setup, own, editable) {
    const id = `mpm-o-${uid()}`;
    const value = own.work_offset;
    const options = [h("option", { value: "", selected: value == null ? true : null, text: "Not set" })];
    for (let n = 1; n <= 6; n++) options.push(h("option", { value: String(n), selected: value === n ? true : null, text: `G${53 + n}` }));
    if (value != null && !(Number.isInteger(value) && value >= 1 && value <= 6)) options.push(h("option", { value: "", selected: true, disabled: true, text: `${value} (not G54–G59)` }));
    const select = h("select", { id, disabled: editable ? null : true, "data-mpm-focus": `setup:${setup.id}:offset` }, options);
    select.addEventListener("change", () => changeJob((next) => setSetup(next, setup.id, "work_offset", select.value === "" ? null : Number(select.value))));
    return h("div", { class: "mpm-field" }, h("label", { class: "mpm-label", for: id, text: "Work offset" }), h("span", { class: "mpm-value" }, select), h("span", { class: "src", text: "" }));
  }

  // A select of saved records. `inherit` adds the explicit "same as job" choice (empty value); a
  // binding to a record that no longer exists stays selected as missing until the user picks.
  function choice({ label, focus, value, records, describe, onPick, inherit = null, disabled = false }) {
    const id = `mpm-c-${uid()}`;
    const options = [];
    if (inherit) options.push(h("option", { value: "", selected: value == null ? true : null, text: inherit }));
    else if (value == null) options.push(h("option", { value: "", selected: true, disabled: true, text: "Not chosen" }));
    for (const r of records) options.push(h("option", { value: r.id, selected: r.id === value ? true : null, text: describe(r) || "Unnamed" }));
    if (value != null && !records.some((r) => r.id === value)) options.push(h("option", { value: value, selected: true, disabled: true, text: "Missing profile (deleted or not imported)" }));
    const select = h("select", { id, disabled: disabled ? true : null, "data-mpm-focus": focus }, options);
    select.addEventListener("change", () => onPick(select.value === "" ? null : select.value));
    return h("div", { class: "mpm-field" }, h("label", { class: "mpm-label", for: id, text: label }), h("span", { class: "mpm-value" }, select), h("span", { class: "src", text: "" }));
  }

  function missingNote(value, what, find) {
    if (value == null || find(value)) return null;
    return h("div", { class: "note bad", text: `The ${what} is missing: it was deleted or never imported. Choose another; nothing is chosen for you.` });
  }

  function setupName(setup) { return setup.label ? String(setup.label) : `Setup ${setup.id}`; }
  function libraryName(l) {
    const n = Array.isArray(l.tools) ? l.tools.length : 0;
    return `${l.name || "Unnamed library"} (${n ? `${n} ${n === 1 ? "tool" : "tools"}` : "no tools"})`;
  }
  function bindingName(value, find, describe) {
    if (value == null) return "not chosen";
    const r = find(value);
    return r ? describe(r) || "Unnamed" : "missing profile";
  }
  // Where the current job uses a machine profile: the whole job and each setup that names it.
  function usesInJob(id) {
    const sel = selection();
    if (!sel) return [];
    const out = [];
    if (sel.machineId === id) out.push("the whole job");
    for (const setup of job.setups) if (sel.setups?.[setup.id]?.machineId === id) out.push(setupName(setup));
    return out;
  }

  // ----------------------------------------------------------------------------------------
  // Actions
  // ----------------------------------------------------------------------------------------

  // Records a form value in the draft. A value equal to the saved one is no change at all.
  function editDraft(desc, raw) {
    intent();
    if (target?.kind === "new" && creating) {
      creating.values[desc.key] = raw;
      delete creating.errors[desc.key];
      return;
    }
    const machine = target?.kind === "machine" ? machineById(target.id) : null;
    if (!machine) return;
    let draft = drafts.get(machine.id);
    if (!draft) {
      draft = { base: structuredClone(machine), baseRevision: machine.revision, values: {}, errors: {}, general: [] };
      drafts.set(machine.id, draft);
    }
    if (same(raw, toRaw(desc, getPath(machine, desc.key)))) delete draft.values[desc.key];
    else draft.values[desc.key] = raw;
    delete draft.errors[desc.key];
    if (!Object.keys(draft.values).length) drafts.delete(machine.id);
  }

  function saveDraft(id) {
    intent();
    const draft = drafts.get(id);
    const machine = machineById(id);
    if (!draft || !machine) return;
    const { patch, errors } = buildPatch(draft.values);
    draft.errors = errors;
    draft.general = [];
    if (Object.keys(errors).length) {
      notice = { level: "bad", text: "Not saved: fix the marked fields." };
      return render();
    }
    try {
      store.updateMachine(id, patch);
    } catch (err) {
      failDraft(draft, err, "Not saved");
      return render();
    }
    drafts.delete(id);
    snap = readState();
    notice = { level: "good", text: `Saved ${machineById(id)?.name || "the profile"}.` };
    render();
  }

  function startCreate() {
    intent();
    let base;
    try { base = structuredClone(store.machineTemplate()); } catch (err) { notice = errorNotice(err, "Could not start a new profile"); return render(); }
    delete base.id; delete base.revision;
    creating = { base, values: { name: "" }, errors: {}, general: [] };
    target = { kind: "new" };
    copying = null; confirming = null;
    render();
    focusOn("f:name");
  }

  function keepAsNew(id) {
    intent();
    const draft = drafts.get(id);
    if (!draft) return;
    const base = structuredClone(draft.base);
    delete base.id; delete base.revision;
    creating = { base, values: { ...draft.values }, errors: {}, general: [] };
    drafts.delete(id);
    target = { kind: "new" };
    render();
  }

  function commitCreate() {
    intent();
    if (!creating) return;
    const row = structuredClone(creating.base);
    const errors = {};
    for (const [key, raw] of Object.entries(creating.values)) {
      const desc = byKey.get(key);
      if (!desc || desc.readonly) continue;
      const r = parse(desc, raw);
      if (r.error) errors[key] = [r.error];
      else if (r.value === null) deletePath(row, key);
      else setPath(row, key, r.value);
    }
    creating.errors = errors;
    creating.general = [];
    if (Object.keys(errors).length) { notice = { level: "bad", text: "Not created: fix the marked fields." }; return render(); }
    let made;
    try { made = store.createMachine(row); } catch (err) { failDraft(creating, err, "Not created"); return render(); }
    creating = null;
    snap = readState();
    target = made?.id ? { kind: "machine", id: made.id } : initialTarget();
    notice = { level: "good", text: `Created ${made?.name || row.name}. It is not used anywhere until you choose it.` };
    render();
    if (target) focusOn(`machine:${target.id}`);
  }

  function cancelCreate() {
    intent();
    creating = null;
    target = initialTarget();
    render();
  }

  function discard(id) {
    intent();
    drafts.delete(id);
    if (!machineById(id)) target = initialTarget();
    render();
  }

  function commitCopy(id) {
    intent();
    const name = (copying?.name || "").trim();
    if (!name) { copying.error = "Name the copy."; return render(); }
    let made;
    try { made = store.copyMachine(id, { name }); } catch (err) { copying.error = errorText(err, "Not copied"); return render(); }
    copying = null;
    snap = readState();
    if (made?.id) target = { kind: "machine", id: made.id };
    notice = { level: "good", text: `Copied to ${made?.name || name}.` };
    render();
    if (made?.id) focusOn(`machine:${made.id}`);
  }

  function commitDelete(id) {
    intent();
    const name = machineById(id)?.name || "the profile";
    try { store.removeMachine(id); } catch (err) { confirming = null; notice = errorNotice(err, "Not deleted"); return render(); }
    confirming = null;
    drafts.delete(id);
    snap = readState();
    if (target?.kind === "machine" && target.id === id) target = initialTarget();
    notice = { level: "good", text: `Deleted ${name}.` };
    render();
    focusOn(target ? `machine:${target.id}` : "new");
  }

  function selectDefaults(next) {
    intent();
    try { store.select(next); } catch (err) { notice = errorNotice(err, "Global defaults not changed"); return render(); }
    snap = readState();
    notice = null;
    render();
  }

  // The host owns the job selection: hand it a whole new one and wait for updateContext.
  function changeJob(mutate) {
    if (!job || typeof onContextChange !== "function") return;
    intent();
    const next = structuredClone(selection());
    mutate(next);
    pending = next;
    try {
      onContextChange(structuredClone(next));
    } catch (err) {
      pending = null;
      notice = errorNotice(err, "The job did not take the change");
    }
    render();
  }

  function pickImport(mode) {
    importMode = mode;
    picker.value = "";
    picker.click();
  }

  // Only the latest chosen file may import, and only if nothing changed while it was read.
  async function importFile(file) {
    if (!file || destroyed) return;            // the picker was cancelled
    const mode = importMode;
    const mine = ++imports;
    const at = intent();
    const revision = readState().revision;
    reading = file.name || "the file";
    notice = null;
    render();
    let text;
    try {
      text = await file.text();
    } catch (err) {
      if (destroyed || mine !== imports) return;
      reading = null;
      notice = errorNotice(err, `Could not read ${file.name || "the file"}`);
      return render();
    }
    if (destroyed || mine !== imports) return;   // a newer file was chosen; it reports itself
    reading = null;
    if (intents !== at || readState().revision !== revision) {
      notice = { level: "warn", text: `${file.name || "The file"} was not imported: profiles or choices changed while it was being read. Choose the file again to import it.` };
      return render();
    }
    intent();
    try {
      store.importJSON(text, { mode });
    } catch (err) {
      notice = errorNotice(err, `${file.name || "The file"} was not imported; nothing was changed`);
      return render();
    }
    snap = readState();
    notice = { level: "good", text: mode === "replace" ? `Replaced all profiles with ${file.name || "the file"}.` : `Merged ${file.name || "the file"} into your profiles.` };
    render();
  }

  function exportAll() {
    let text;
    try { text = store.exportJSON(); } catch (err) { notice = errorNotice(err, "Not exported"); return render(); }
    const link = doc.createElement("a");
    link.href = URL.createObjectURL(new Blob([text], { type: "application/json" }));
    link.download = "chipwise-profiles.json";
    urls.add(link.href);
    link.click();
    const t = setTimeout(() => { URL.revokeObjectURL(link.href); urls.delete(link.href); timers.delete(t); }, 1000);
    timers.add(t);
  }

  // ----------------------------------------------------------------------------------------
  // Drafts, values and errors
  // ----------------------------------------------------------------------------------------

  function buildPatch(values) {
    const patch = {}, errors = {};
    for (const [key, raw] of Object.entries(values)) {
      const desc = byKey.get(key);
      if (!desc || desc.readonly) continue;
      const r = parse(desc, raw);
      if (r.error) errors[key] = [r.error];
      else setPath(patch, key, r.value);
    }
    return { patch, errors };
  }

  // A store error lands on the fields its issues name; issues naming no field are listed.
  function failDraft(draft, err, prefix) {
    notice = errorNotice(err, prefix);
    const loose = [];
    for (const issue of issuesOf(err)) {
      const key = fieldFor(issue.path);
      if (key) (draft.errors[key] ||= []).push(issue.message || "Not valid");
      else loose.push(issue);
    }
    draft.general = loose;
    notice.issues = [];
  }

  function fieldFor(path) {
    const p = pathText(path);
    if (!p) return null;
    let best = null;
    for (const f of fields) if ((p === f.key || p.endsWith(`.${f.key}`)) && (!best || f.key.length > best.length)) best = f.key;
    return best;
  }

  function focusOn(key) {
    const el = [...view.querySelectorAll("[data-mpm-focus]")].find((e) => e.getAttribute("data-mpm-focus") === key);
    el?.focus();
  }
}

const changeCount = (n) => (n ? `${n === 1 ? "1 unsaved change" : `${n} unsaved changes`}` : "All changes saved");

// ------------------------------------------------------------------------------------------
// Helpers
// ------------------------------------------------------------------------------------------

const AXES = ["X", "Y", "Z"];

// Where each known setting is shown. Settings the store adds later go under "Other settings".
const SECTIONS = [
  ["Profile", ["name"]],
  ["Controller and post", ["dialect", "output_units", "decimals", "tolerance_mm", "arcs", "helices", "planes", "max_sweep_rad"]],
  ["Feeds, speeds and travel", ["max_feed_mm_min", "rapid_mm_min", "min_spindle_rpm", "max_spindle_rpm", "travel_mm"]],
  ["Tool changes and coolant", ["tool_changes", "tool_change_position_mode", "max_tool_number", "max_length_register", "flood", "mist"]],
  ["Setup heights and tool-change pose", ["job.clearance_mm", "job.retract_mm", "job.tool_change_gauge_z_mm", "job.tool_change_xy_mm"]],
];

const HELP = {
  name: "Your name for the machine, for example the model on the shop floor.",
  travel_mm: "Bounds how far the tool tip moves along each axis within one program. It is not checked against home, a work offset or the machine's absolute reach.",
  "job.tool_change_gauge_z_mm": "Nominal tool position after a tool change, in the setup's work frame. The tool-change move itself and homing are not modelled.",
  "job.tool_change_xy_mm": "Nominal tool position after a tool change, in the setup's work frame. The tool-change move itself and homing are not modelled.",
};

const ERROR_LIMIT = 20;

function builder(doc) {
  return function h(tag, props = {}, ...children) {
    const el = doc.createElement(tag);
    for (const [k, v] of Object.entries(props || {})) {
      if (v == null || v === false) continue;
      if (k === "text") el.textContent = String(v);
      else if (k === "class") el.className = v;
      else if (k === "on") for (const [type, fn] of Object.entries(v)) el.addEventListener(type, fn);
      else if (k === "value") el.value = String(v);
      else if (k === "checked" || k === "selected" || k === "disabled" || k === "hidden") { el[k] = true; el.setAttribute(k, ""); }
      else if (k === "for") el.setAttribute("for", v);
      else el.setAttribute(k, String(v));
    }
    const add = (c) => {
      if (c == null || c === false) return;
      if (Array.isArray(c)) return c.forEach(add);
      el.append(typeof c === "string" ? doc.createTextNode(c) : c);
    };
    children.forEach(add);
    return el;
  };
}

let uidCounter = 0;
const uid = () => (++uidCounter).toString(36);

function getPath(obj, key) {
  let cur = obj;
  for (const part of key.split(".")) { if (cur == null || typeof cur !== "object") return undefined; cur = cur[part]; }
  return cur;
}
function setPath(obj, key, value) {
  const parts = key.split(".");
  let cur = obj;
  for (const part of parts.slice(0, -1)) { if (cur[part] == null || typeof cur[part] !== "object") cur[part] = {}; cur = cur[part]; }
  cur[parts.at(-1)] = value;
}
function deletePath(obj, key) {
  const parts = key.split(".");
  let cur = obj;
  for (const part of parts.slice(0, -1)) { if (cur[part] == null || typeof cur[part] !== "object") return; cur = cur[part]; }
  delete cur[parts.at(-1)];
}

// Sets one per-setup field, or removes it (null) so the setup follows the job again. Every other
// field of the selection, and of the setup's own entry, is left as it was.
function setSetup(next, setupId, key, value) {
  if (value == null) {
    const own = next.setups?.[setupId];
    if (!own) return;
    delete own[key];
    if (!Object.keys(own).length) delete next.setups[setupId];
    return;
  }
  if (!next.setups || typeof next.setups !== "object") next.setups = {};
  next.setups[setupId] = { ...(next.setups[setupId] || {}), [key]: value };
}

function choicesOf(desc) {
  return (desc.choices || []).map((c) => (c && typeof c === "object" ? { value: String(c.value), label: String(c.label ?? c.value) } : { value: String(c), label: String(c) }));
}

// The form value for a saved value: strings for text boxes, arrays for vectors and lists.
function toRaw(desc, v) {
  switch (desc.type) {
    case "boolean": return v === true;
    case "enum-list": return Array.isArray(v) ? v.map(String) : [];
    case "vector2": case "vector3": return Array.isArray(v) ? v.map((x) => (x == null ? "" : String(x))) : [];
    case "enum": return v == null ? "" : String(v);
    default: return v == null ? "" : String(v);
  }
}

function display(desc, v) {
  if (v == null || (Array.isArray(v) && !v.length && desc.type !== "enum-list")) return "not set";
  if (desc.type === "boolean") return v ? "yes" : "no";
  if (desc.type === "enum") return choicesOf(desc).find((c) => c.value === String(v))?.label ?? String(v);
  if (desc.type === "enum-list") return v.length ? v.map((x) => choicesOf(desc).find((c) => c.value === String(x))?.label ?? String(x)).join(", ") : "none";
  if (Array.isArray(v)) return v.map((x) => (x == null ? "–" : String(x))).join(" × ");
  return `${v}${desc.unit ? ` ${desc.unit}` : ""}`;
}

const same = (a, b) => (Array.isArray(a) || Array.isArray(b)
  ? Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((x, i) => x === b[i])
  : a === b);

// A form value as the store expects it, or the reason it is not one. The store checks again and
// has the last word; this only catches what cannot be sent at all and the descriptor's ranges.
function parse(desc, raw) {
  const optional = !desc.required;
  switch (desc.type) {
    case "boolean": return { value: raw === true };
    case "enum": {
      if (raw === "" || raw == null) return optional ? { value: null } : { error: "Choose one." };
      return choicesOf(desc).some((c) => c.value === raw) ? { value: raw } : { error: "Choose one of the listed values." };
    }
    case "enum-list": return { value: Array.isArray(raw) ? [...raw] : [] };
    case "vector2": case "vector3": {
      const n = desc.type === "vector2" ? 2 : 3;
      const parts = Array.from({ length: n }, (_, i) => String((Array.isArray(raw) ? raw[i] : "") ?? "").trim());
      if (parts.every((p) => p === "")) return optional ? { value: null } : { error: "Required." };
      if (parts.some((p) => p === "")) return { error: `Fill ${AXES.slice(0, n).join(", ").replace(/, ([^,]*)$/, " and $1")}, or leave all empty.` };
      const out = [];
      for (let i = 0; i < n; i++) {
        const r = number(desc, parts[i], false);
        if (r.error) return { error: `${AXES[i]}: ${r.error}` };
        out.push(r.value);
      }
      return { value: out };
    }
    case "number": case "integer": return number(desc, String(raw ?? "").trim(), desc.type === "integer");
    case "text": default: {
      const s = String(raw ?? "").trim();
      if (!s) return optional && desc.key !== "name" ? { value: null } : { error: "Required." };
      return { value: s };
    }
  }
}

function number(desc, s, integer) {
  if (s === "") return desc.required ? { error: "Required." } : { value: null };
  const v = Number(s);
  if (!Number.isFinite(v)) return { error: "Enter a number." };
  if (integer && !Number.isInteger(v)) return { error: "Enter a whole number." };
  if (desc.min != null && (desc.exclusiveMin ? v <= desc.min : v < desc.min)) return { error: desc.exclusiveMin ? `Must be more than ${desc.min}.` : `Must be at least ${desc.min}.` };
  if (desc.max != null && v > desc.max) return { error: `Must be at most ${desc.max}.` };
  return { value: v };
}

function issuesOf(err) {
  return Array.isArray(err?.issues) ? err.issues.slice(0, ERROR_LIMIT) : [];
}
function pathText(path) {
  if (Array.isArray(path)) return path.join(".");
  return path == null ? "" : String(path).replace(/\[(\w+)\]/g, ".$1").replace(/^\./, "");
}
function messageOf(err) { return err?.message ? String(err.message) : String(err); }
function errorText(err, prefix) { return `${prefix}: ${messageOf(err)}`; }
function errorNotice(err, prefix) {
  return { level: "bad", text: errorText(err, prefix), issues: issuesOf(err) };
}
