// The workspace: one project store, the UI's selection and modes, and the jobs that check the
// project and sketch previews. Pure JavaScript with injected timers and storage, so the whole
// correction loop can be tested without a browser.
//
// Authority: the project document (in P.ProjectStore) holds all user intent. Everything here
// is derived or view state: selections, modes, display toggles, region visibility, job
// bookkeeping, the last check result kept for display once it goes stale, and preview sketches.
//
// Two modes, never mixed:
//   real  the store comes from the real-engine session (src/real/session.js). Edits are tool
//         corrections through that session; generation, verification and export are the
//         session's, gated by the store. The demo rules and sketches do not run.
//   demo  the illustrative fixture shell: demo rules and sketches over a demo document. Demo
//         checks keep their own revision binding and never touch the store's generation gate,
//         so they can never stand for a generated, fixture-clear or exportable result.
import { P, context, createDemoProject, detectionFor, regionDef, operationLabel } from "./model.js";
import { applyAction } from "./actions.js";
import { previewInputKey } from "./preview.js";

export const STORAGE_KEY = "chipwise.web.project.v1";
export const REAL_STORAGE_KEY = "chipwise.web.real-project.v1";
export const VIEW_KEY = "chipwise.web.view.v1";
const MAX_JOBS = 40;

export class Workspace {
  constructor({ part, compute = null, real = null, storage = null, timers = globalThis, now = () => Date.now(), debounce = { check: 450, preview: 250 } }) {
    this.part = part;
    this.real = real;
    this.compute = compute;
    this.storage = storage;
    this.timers = timers;
    this.now = now;
    this.debounce = debounce;
    this.listeners = new Set();
    this.jobs = [];
    this.notices = [];
    this.previewCache = new Map();
    this.view = { display: { stock: true, edges: true, regions: true, previews: "selected", xray: false, colorBy: "coverage" }, autoCheck: true, autoPreview: true, hidden: {} };
    this._loadView();
    if (real) {
      // The session's store is the one authority; it is never replaced, only reopened.
      this.view.autoCheck = false;
      this.view.autoPreview = false;
      this.store = real.store;
      this._resetUi({ origin: "detected" });
      real.subscribe(() => this.emit("change", { cause: "generation" }));
    } else {
      this._load(createDemoProject(part), { origin: "new" });
    }
  }

  get storageKey() { return this.real ? REAL_STORAGE_KEY : STORAGE_KEY; }

  // ---- subscription ----------------------------------------------------------------------

  subscribe(fn) { this.listeners.add(fn); return () => this.listeners.delete(fn); }
  emit(type, detail = {}) { for (const fn of this.listeners) fn({ type, ...detail }); }

  // ---- the document ----------------------------------------------------------------------

  get doc() { return this.store.document; }
  get revision() { return this.store.revision; }
  get fingerprint() {
    if (this._fpRev !== this.store.revision) { this._fp = this.store.fingerprint; this._fpRev = this.store.revision; }
    return this._fp;
  }
  get ctx() {
    if (!this._ctx || this._ctxRev !== this.store.revision) { this._ctx = context(this.store.document, this.part); this._ctxRev = this.store.revision; }
    return this._ctx;
  }
  get dirty() { return this.savedFingerprint !== this.fingerprint; }
  get canUndo() { return this.store.canUndo; }
  get canRedo() { return this.store.canRedo; }
  get undoLabel() { return this.undoLabels.at(-1) ?? null; }
  get redoLabel() { return this.redoLabels.at(-1) ?? null; }

  _load(doc, { origin, saved = false, savedAt = null }) {
    this._cancelAll(origin === "new" ? "New project" : "Project reopened");
    this.store = new P.ProjectStore(doc);
    this._resetUi({ origin, saved, savedAt });
  }

  _resetUi({ origin, saved = false, savedAt = null }) {
    this._ctx = null; this._fpRev = -1;
    this.undoLabels = []; this.redoLabels = [];
    this.savedFingerprint = saved ? this.fingerprint : null;
    this.savedAt = savedAt;
    this.selection = null; this.hover = null; this.focusedIssue = null;
    this.mode = { type: "select" }; this.drag = null;
    this.check = { status: "never", job: null, last: null, diff: null, failure: null };
    this.applied = new Map();
    this.previews = new Map();
    this.loadedFrom = origin;
    this._afterChange("load");
  }

  // Applies an action (see actions.js) as one undoable transaction. Returns { changed, created }.
  do(action) {
    if (this.real) return this._doReal(action);
    const a = structuredClone(action);
    let label = null;
    let changed;
    try {
      changed = this.store.transact(a.type, (draft) => {
        const l = applyAction(draft, a, this.part);
        if (l !== false) label = l;
      });
    } catch (error) {
      this.notify("error", `Edit not applied: ${error.message}`);
      return { changed: false, error };
    }
    if (changed) {
      this.undoLabels.push(label || a.type);
      this.redoLabels = [];
      this._afterChange("edit", label);
    }
    return { changed, created: a.created ?? null, createdOperation: a.createdOperation ?? null, label };
  }

  // Real mode offers exactly the tool correction (and its reset), each one user-origin
  // transaction on the session's store.
  _doReal(a) {
    let changed;
    const op = this.doc.operations.find((o) => o.id === a.opId);
    const kind = op ? P.effectiveValue(op, "kind")?.value : null;
    const label = a.type === "setTool" ? `Select ${a.toolId} for ${kind}` : a.type === "resetTool" ? `Reset the ${kind} tool` : a.type;
    try {
      if (a.type === "setTool") changed = this.real.setTool(a.opId, a.toolId);
      else if (a.type === "resetTool") changed = this.real.resetTool(a.opId);
      else throw new Error(`“${a.type}” is not available on the real-engine project`);
    } catch (error) {
      this.notify("error", `Edit not applied: ${error.message}`);
      return { changed: false, error };
    }
    if (changed) {
      this.undoLabels.push(label);
      this.redoLabels = [];
      this._afterChange("edit", label);
    }
    return { changed, label };
  }

  undo() {
    if (!this.store.canUndo) return false;
    this.store.undo();
    const label = this.undoLabels.pop() ?? "edit";
    this.redoLabels.push(label);
    this._afterChange("undo", label);
    this.notify("info", `Undid: ${label}`);
    return true;
  }

  redo() {
    if (!this.store.canRedo) return false;
    this.store.redo();
    const label = this.redoLabels.pop() ?? "edit";
    this.undoLabels.push(label);
    this._afterChange("redo", label);
    this.notify("info", `Redid: ${label}`);
    return true;
  }

  // Re-runs the fixture detection through the model's reconciliation: ids, overrides,
  // regions and assignments must survive it.
  redetect() {
    if (this.real) { this.notify("warning", "Redetection with the real engine is not offered in this build."); return false; }
    let changed;
    try {
      changed = this.store.transact("redetect", (draft) => { P.reconcileDetection(draft, detectionFor(this.part)); });
    } catch (error) {
      this.notify("error", `Detection not applied: ${error.message}`);
      return false;
    }
    if (changed) { this.undoLabels.push("Re-run fixture detection"); this.redoLabels = []; this._afterChange("edit", "Re-run fixture detection"); }
    this.notify("info", changed ? "Sample detection reconciled. Ids, overrides and regions were kept." : "Sample detection reconciled: nothing changed. Ids, overrides and regions were kept.");
    return changed;
  }

  _afterChange(cause, label = null) {
    const ctx = this.ctx;
    const exists = (sel) => !sel || (sel.kind === "operation" ? ctx.operations.has(sel.id)
      : sel.kind === "region" ? ctx.regions.has(sel.id)
        : sel.kind === "feature" ? ctx.features.has(sel.id)
          : sel.kind === "setup" ? ctx.setups.has(sel.id) : true);
    if (!exists(this.selection)) this.selection = null;
    if (!exists(this.hover)) this.hover = null;
    if (this.mode.type === "pick" && !ctx.operations.has(this.mode.opId)) this.mode = { type: "select" };
    if (this.mode.type === "draw" && !ctx.setups.has(this.mode.setupId)) this.mode = { type: "select" };

    // The check result belongs to the revision it was accepted for; any change makes it stale.
    if (cause !== "load" && this.check.last && this.check.status !== "running") this.check.status = "stale";
    if (cause !== "load" && this.check.status === "never" && this.check.job) this.check.status = "running";

    if (this.real) { this.emit("change", { cause, label }); return; }

    // Previews: each operation's sketch is bound to its own input key.
    const live = new Set();
    for (const op of this.doc.operations) {
      live.add(op.id);
      const key = previewInputKey(ctx, op);
      const entry = this.previews.get(op.id) || { status: "idle", inputKey: null, result: null, job: null };
      if (entry.inputKey !== key) {
        if (entry.job) { entry.job.cancel("Inputs changed"); }
        const cached = this.previewCache.get(key);
        if (cached) Object.assign(entry, { status: cached.ok ? "current" : "failed", result: cached, inputKey: key, job: null, fromCache: true });
        else Object.assign(entry, { status: entry.result ? "stale" : "idle", inputKey: key, job: null, fromCache: false });
      }
      this.previews.set(op.id, entry);
    }
    for (const [id, entry] of this.previews) {
      if (live.has(id)) continue;
      entry.job?.cancel("Operation deleted");
      this.previews.delete(id);
    }

    if (this.view.autoCheck && cause !== "load-quiet") this._schedule("check", () => this.runCheck("auto"));
    if (this.view.autoPreview) this._schedule("preview", () => this.runWantedPreviews());
    this.emit("change", { cause, label });
  }

  // ---- checks ----------------------------------------------------------------------------

  // Demo checks are bound to the document object they ran on (any edit, undo, redo or reopen
  // replaces it). They do not use the store's generation gate: that gate holds only real
  // engine outcomes, which alone can make a project generated or exportable.
  runCheck(reason = "manual") {
    this._unschedule("check");
    if (this.real) return null;
    if (this.check.job) {
      this.check.job.cancel("Superseded by a newer check");
    }
    const document = this.store.document;
    const stamp = { requestId: `check-${this.now()}`, projectRevision: this.revision, projectFingerprint: this.fingerprint, document };
    const job = this.compute.submit({ kind: "check", document, stamp: { requestId: stamp.requestId, projectRevision: stamp.projectRevision, projectFingerprint: stamp.projectFingerprint } });
    const entry = this._log({ id: job.id, kind: "check", label: `Check (${reason})`, revision: stamp.projectRevision, fingerprint: stamp.projectFingerprint });
    this.check.job = job;
    this.check.status = "running";
    this.emit("change", { cause: "check-start" });
    job.result.then((res) => this._finishCheck(job, stamp, entry, res));
    return job;
  }

  _finishCheck(job, stamp, entry, res) {
    if (this.check.job === job) this.check.job = null;
    if (res.status === "cancelled") {
      this._settle(entry, "cancelled", res.error);
      if (!this.check.job) this.check.status = this.check.last ? "stale" : "never";
      this.emit("change", { cause: "check-cancel" });
      return;
    }
    const accepted = stamp.document === this.store.document && stamp.projectRevision === this.revision;
    if (!accepted) {
      this._settle(entry, "rejected", `Stale: computed for revision ${stamp.projectRevision}, project is at ${this.revision}`);
      if (!this.check.job) this.check.status = this.check.last ? "stale" : "never";
      this.emit("change", { cause: "check-reject" });
      return;
    }
    if (res.status !== "ok") {
      this._settle(entry, "failed", res.error);
      this.check.failure = { message: res.error, revision: stamp.projectRevision };
      this.check.status = "failed";
      this.notify("error", `Check failed: ${res.error} The last result is kept and marked stale.`);
      this.emit("change", { cause: "check-fail" });
      return;
    }
    this._settle(entry, "accepted", `${res.issues.length} issue${res.issues.length === 1 ? "" : "s"}`);
    const before = this.check.last ? new Map(this.check.last.issues.map((i) => [i.key, i])) : null;
    const after = new Map(res.issues.map((i) => [i.key, i]));
    const diff = before ? {
      resolved: [...before.values()].filter((i) => !after.has(i.key)),
      added: [...after.values()].filter((i) => !before.has(i.key)),
      fromRevision: this.check.last.revision,
    } : null;
    this.check.last = { issues: res.issues, coverage: res.coverage, rules: res.rules, provenance: res.provenance, revision: stamp.projectRevision, fingerprint: stamp.projectFingerprint, jobId: job.id, elapsedMs: res.elapsedMs, at: this.now() };
    this.check.diff = diff;
    this.check.failure = null;
    this.check.status = "current";
    this.applied.clear();
    if (this.focusedIssue && !after.has(this.focusedIssue)) this.focusedIssue = null;
    this.emit("change", { cause: "check-accept" });
  }

  get issues() { return this.check.last?.issues ?? []; }
  issue(key) { return this.issues.find((i) => i.key === key) || null; }
  get checkIsCurrent() { return this.check.status === "current" && this.check.last?.fingerprint === this.fingerprint && this.check.last?.revision === this.revision; }

  issuesFor(kind, id) {
    return this.issues.filter((i) => (i.target.kind === kind && i.target.id === id)
      || (kind === "feature" && i.related.featureIds?.includes(id))
      || (kind === "region" && i.related.regionIds?.includes(id))
      || (kind === "operation" && i.related.operationIds?.includes(id)));
  }

  applySuggestion(issueKey, suggestionId) {
    const issue = this.issue(issueKey);
    const suggestion = issue?.suggestions.find((s) => s.id === suggestionId);
    if (!suggestion) return { changed: false };
    // A suggestion is an edit computed against one revision: apply it only while that check is
    // current, its target still exists, and only once.
    const ctx = this.ctx;
    const t = issue.target;
    const present = !t.id || (t.kind === "operation" ? ctx.operations.has(t.id) : t.kind === "region" ? ctx.regions.has(t.id)
      : t.kind === "feature" ? ctx.features.has(t.id) : t.kind === "setup" ? ctx.setups.has(t.id) : true);
    if (!present) { this.notify("warning", "That suggestion's target no longer exists. Recheck to refresh the list."); return { changed: false, refused: "missing-target" }; }
    if (this.applied.has(issueKey)) { this.notify("info", "That suggestion was already applied. Recheck to confirm it."); return { changed: false, refused: "already-applied" }; }
    if (!suggestion.ui && !this.checkIsCurrent) {
      this.notify("warning", `That suggestion comes from the check of r${this.check.last?.revision ?? "?"}; the project is at r${this.revision}. Recheck before applying it.`);
      return { changed: false, refused: "stale" };
    }
    if (suggestion.ui) {
      const a = suggestion.action;
      if (a.type === "pickGeometry") this.startPick(a.opId);
      if (a.type === "editBoundary") this.select({ kind: "region", id: a.regionId }, { frame: true, keepIssue: true });
      return { changed: false, ui: true };
    }
    const result = this.do(suggestion.action);
    if (result.changed) {
      this.applied.set(issueKey, { label: suggestion.label, revision: this.revision, checkRevision: this.check.last?.revision });
      const created = result.createdOperation || result.created;
      if (created) {
        const kind = this.ctx.operations.has(created) ? "operation" : this.ctx.regions.has(created) ? "region" : null;
        if (kind) this.select({ kind, id: created }, { frame: true, keepIssue: true });
      }
      this.emit("change", { cause: "suggestion" });
    } else if (!result.error) {
      this.notify("info", "That suggestion changes nothing now. Recheck to refresh the list.");
    }
    return result;
  }

  focusIssue(key) {
    const issue = this.issue(key);
    if (!issue) return;
    this.focusedIssue = key;
    const t = issue.target;
    this.selection = t.id ? { kind: t.kind, id: t.id } : null;
    this.frameRequest = { anchor: issue.anchor, related: issue.related, at: this.now() };
    this.emit("change", { cause: "focus-issue" });
    this.emit("frame", this.frameRequest);
  }

  // ---- previews --------------------------------------------------------------------------

  wantedPreviewOps() {
    const mode = this.view.display.previews;
    if (this.real || mode === "none") return [];
    if (mode === "all") return this.doc.operations.filter((o) => o.enabled).map((o) => o.id);
    const ids = new Set();
    if (this.selection?.kind === "operation") ids.add(this.selection.id);
    if (this.mode.type === "pick") ids.add(this.mode.opId);
    const focus = this.focusedIssue && this.issue(this.focusedIssue);
    for (const id of focus?.related.operationIds || []) ids.add(id);
    return [...ids].filter((id) => this.ctx.operations.has(id));
  }

  runWantedPreviews() {
    this._unschedule("preview");
    for (const id of this.wantedPreviewOps()) {
      const entry = this.previews.get(id);
      if (entry && (entry.status === "idle" || entry.status === "stale")) this.requestPreview(id);
    }
  }

  requestPreview(opId) {
    const op = this.ctx.operations.get(opId);
    if (!op || this.real) return null;
    const entry = this.previews.get(opId);
    entry.job?.cancel("Superseded");
    const inputKey = previewInputKey(this.ctx, op);
    const job = this.compute.submit({ kind: "preview", document: this.store.document, opId, inputKey });
    const log = this._log({ id: job.id, kind: "preview", label: `Sketch ${operationLabel(this.ctx, op)}`, revision: this.revision, opId });
    Object.assign(entry, { status: "running", job, inputKey });
    this.emit("change", { cause: "preview-start" });
    job.result.then((res) => this._finishPreview(opId, job, log, res));
    return job;
  }

  _finishPreview(opId, job, log, res) {
    const entry = this.previews.get(opId);
    if (entry?.job === job) entry.job = null;
    if (res.status === "cancelled") { this._settle(log, "cancelled", res.error); this._restoreIdle(entry, job); this.emit("change", { cause: "preview-cancel" }); return; }
    const op = this.ctx.operations.get(opId);
    const current = op ? previewInputKey(this.ctx, op) : null;
    if (!op || res.inputKey !== current) {
      this._settle(log, "rejected", op ? "Stale: the operation's inputs changed while it ran" : "The operation was deleted");
      this._restoreIdle(entry, job);
      this.emit("change", { cause: "preview-reject" });
      return;
    }
    if (res.status !== "ok") {
      Object.assign(entry, { status: "failed", result: { ok: false, error: res.error, polylines: [] } });
      this._settle(log, "failed", res.error);
    } else {
      this.previewCache.set(res.inputKey, res.preview);
      if (this.previewCache.size > 80) this.previewCache.delete(this.previewCache.keys().next().value);
      Object.assign(entry, { status: res.preview.ok ? "current" : "failed", result: res.preview, fromCache: false });
      this._settle(log, res.preview.ok ? "accepted" : "failed", res.preview.ok ? `${res.preview.stats.segments} segments (illustrative)` : res.preview.error);
    }
    this.emit("change", { cause: "preview-accept" });
  }

  _restoreIdle(entry, job) {
    if (entry && entry.status === "running" && !entry.job) entry.status = entry.result ? "stale" : "idle";
  }

  // ---- selection and modes ---------------------------------------------------------------

  select(sel, { frame = false, keepIssue = false } = {}) {
    this.selection = sel;
    if (!keepIssue) this.focusedIssue = null;
    if (frame && sel) {
      this.frameRequest = { target: sel, at: this.now() };
      this.emit("frame", this.frameRequest);
    }
    if (this.view.autoPreview) this._schedule("preview", () => this.runWantedPreviews(), 0);
    this.emit("change", { cause: "select" });
  }

  setHover(h) {
    const same = (a, b) => (a?.kind === b?.kind && a?.id === b?.id);
    if (same(this.hover, h)) return;
    this.hover = h;
    this.emit("hover", { hover: h });
  }

  startDraw(setupId = null) {
    if (this.real) return;
    const ctx = this.ctx;
    const sel = this.selection;
    const fromSel = sel?.kind === "setup" ? sel.id : sel?.kind === "operation" ? ctx.operations.get(sel.id)?.setupId
      : sel?.kind === "region" ? regionDef(ctx.regions.get(sel.id))?.setupId : null;
    const id = setupId || fromSel || this.doc.setups[0]?.id;
    if (!id) return;
    this.mode = { type: "draw", setupId: id, points: [], regionMode: "machine", cursor: null };
    this.emit("change", { cause: "mode" });
  }

  drawPoint(p) {
    if (this.mode.type !== "draw") return;
    this.mode.points.push([Math.round(p[0] * 100) / 100, Math.round(p[1] * 100) / 100]);
    this.emit("change", { cause: "draw" });
  }

  drawUndoPoint() {
    if (this.mode.type !== "draw" || !this.mode.points.length) return;
    this.mode.points.pop();
    this.emit("change", { cause: "draw" });
  }

  finishDraw() {
    if (this.mode.type !== "draw") return null;
    const { setupId, points, regionMode } = this.mode;
    if (points.length < 3) { this.notify("warning", "A region needs at least three points. Keep clicking, or press Esc to cancel."); return null; }
    this.mode = { type: "select" };
    const res = this.do({ type: "addRegion", setupId, points, mode: regionMode, top: 0, floor: -3 });
    if (res.created) this.select({ kind: "region", id: res.created });
    return res.created;
  }

  startPick(opId) {
    if (this.real || !this.ctx.operations.has(opId)) return;
    this.mode = { type: "pick", opId };
    this.selection = { kind: "operation", id: opId };
    this.emit("change", { cause: "mode" });
    if (this.view.autoPreview) this._schedule("preview", () => this.runWantedPreviews(), 0);
  }

  togglePick(featureId) {
    if (this.mode.type !== "pick") return;
    const op = this.ctx.operations.get(this.mode.opId);
    if (!op) return;
    this.do({ type: op.featureIds.includes(featureId) ? "unassignFeature" : "assignFeature", opId: op.id, featureId });
  }

  cancelMode() {
    if (this.mode.type === "select") return false;
    this.mode = { type: "select" };
    this.emit("change", { cause: "mode" });
    return true;
  }

  setDrag(drag) { this.drag = drag; this.emit("drag", { drag }); }
  endDrag() {
    const d = this.drag;
    this.drag = null;
    if (d && d.moved) this.do({ type: "moveVertex", regionId: d.regionId, index: d.index, point: d.point });
    else this.emit("drag", { drag: null });
  }

  // ---- view state (not part of the document) ---------------------------------------------

  setDisplay(patch) {
    Object.assign(this.view.display, patch);
    this._saveView();
    if (this.view.autoPreview) this._schedule("preview", () => this.runWantedPreviews(), 0);
    this.emit("change", { cause: "display" });
  }

  setAuto(patch) {
    Object.assign(this.view, patch);
    this._saveView();
    if (patch.autoCheck && this.check.status !== "current" && this.check.status !== "running") this._schedule("check", () => this.runCheck("auto"), 0);
    if (patch.autoPreview) this._schedule("preview", () => this.runWantedPreviews(), 0);
    this.emit("change", { cause: "auto" });
  }

  regionVisible(id) { return !(this.view.hidden[this.doc.id] || []).includes(id); }
  toggleRegionVisible(id) {
    const list = new Set(this.view.hidden[this.doc.id] || []);
    if (list.has(id)) list.delete(id); else list.add(id);
    this.view.hidden[this.doc.id] = [...list];
    this._saveView();
    this.emit("change", { cause: "visibility" });
  }

  _loadView() {
    try {
      const saved = JSON.parse(this.storage?.getItem(VIEW_KEY) || "null");
      if (saved) {
        Object.assign(this.view.display, saved.display || {});
        for (const k of ["autoCheck", "autoPreview"]) if (typeof saved[k] === "boolean") this.view[k] = saved[k];
        this.view.hidden = saved.hidden || {};
      }
    } catch { /* view state is optional */ }
  }

  _saveView() {
    // Real mode forces the demo automation off; that is not the user's demo preference.
    const view = this.real ? { display: this.view.display, hidden: this.view.hidden } : this.view;
    try { this.storage?.setItem(VIEW_KEY, JSON.stringify(view)); } catch { /* optional */ }
  }

  // ---- saving and opening ----------------------------------------------------------------

  // Saves the store's project JSON only: generated outcomes are never part of it.
  save() {
    const text = this.store.save();
    const savedAt = new Date(this.now()).toISOString();
    try {
      this.storage?.setItem(this.storageKey, JSON.stringify({ savedAt, text }));
    } catch (error) {
      this.notify("error", `Could not save in this browser: ${error.message}. Use Download instead.`);
      return text;
    }
    this.savedFingerprint = this.fingerprint;
    this.savedAt = savedAt;
    this.notify("success", "Saved in this browser. Reopen restores it.");
    this.emit("change", { cause: "save" });
    return text;
  }

  savedInfo() {
    try {
      const s = JSON.parse(this.storage?.getItem(this.storageKey) || "null");
      return s?.text ? { savedAt: s.savedAt, text: s.text } : null;
    } catch { return null; }
  }

  reopenSaved() {
    const s = this.savedInfo();
    if (!s) { this.notify("warning", "Nothing has been saved in this browser yet."); return false; }
    return this.openText(s.text, { saved: true, savedAt: s.savedAt, origin: "saved" });
  }

  openText(text, { saved = false, savedAt = null, origin = "file" } = {}) {
    if (this.real) {
      // Reopen in the session's own store: same project id, ids, overrides and fixtures from the
      // JSON; the store clears any generated result and the session cancels pending work.
      try { this.real.reopen(text); } catch (error) {
        this.notify("error", `Could not open the project: ${error.message}`);
        return false;
      }
      this._resetUi({ origin, saved, savedAt });
      this.notify("success", `${origin === "saved" ? "Reopened the saved project" : origin === "detected" ? "Reverted to the detected project" : "Opened the project file"}. Generate again to export.`);
      return true;
    }
    let doc;
    try {
      doc = P.openProject(text);
      if (doc.source.contentHash !== this.part.id) {
        throw new Error(`it refers to source “${doc.source.filename || doc.source.contentHash}”, and this demo only has the built-in fixture part`);
      }
    } catch (error) {
      this.notify("error", `Could not open the project: ${error.message}`);
      return false;
    }
    this._load(doc, { origin, saved, savedAt });
    this.notify("success", origin === "saved" ? "Reopened the project saved in this browser." : "Opened the project file.");
    return true;
  }

  newDemo() {
    if (this.real) return this.openText(this.real.adoptedJson, { origin: "detected" });
    this._load(createDemoProject(this.part), { origin: "new" });
    this.notify("info", "Started a fresh demo project.");
  }

  // ---- jobs, timers, notices -------------------------------------------------------------

  _log(entry) {
    const e = { status: "running", note: "", started: this.now(), ended: null, ...entry };
    this.jobs.unshift(e);
    if (this.jobs.length > MAX_JOBS) this.jobs.length = MAX_JOBS;
    return e;
  }

  _settle(entry, status, note = "") {
    entry.status = status;
    entry.note = note || "";
    entry.ended = this.now();
  }

  _cancelAll(reason) {
    this._unschedule("check");
    this._unschedule("preview");
    if (this.check?.job) this.check.job.cancel(reason);
    for (const entry of this.previews?.values() || []) entry.job?.cancel(reason);
  }

  _schedule(name, fn, delay = this.debounce[name]) {
    this._timers = this._timers || {};
    if (this._timers[name]) this.timers.clearTimeout(this._timers[name]);
    this._timers[name] = this.timers.setTimeout(() => { this._timers[name] = null; fn(); }, delay);
  }

  _unschedule(name) {
    if (this._timers?.[name]) { this.timers.clearTimeout(this._timers[name]); this._timers[name] = null; }
  }

  notify(tone, text) {
    const n = { id: `${this.now()}-${Math.random().toString(36).slice(2, 6)}`, tone, text };
    this.notices.push(n);
    if (this.notices.length > 4) this.notices.shift();
    this.emit("notice", { notice: n });
    return n;
  }

  dismiss(id) {
    this.notices = this.notices.filter((n) => n.id !== id);
    this.emit("notice", {});
  }
}
