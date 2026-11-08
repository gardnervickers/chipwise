// CONTRACT MOCK of stepcam/demo/profile-store.js, for host tests only. Written from
// PROFILE_CONTRACT-frozen.md and component-contract-frozen.txt; it is not the backend's store and
// proves nothing about it. It keeps the parts of the contract the host relies on: detached state,
// synchronous before/after events (before ahead of any write, no after when the write fails),
// strict errors that leave storage alone, unresolved snapshots for missing records or remembered
// tools, snapshot ids that leave out toolRefs, and retention from eligible results only.
// `profileHostMock` lets a test hold snapshot creation and finish it in any order.

const clone = (v) => (v === undefined ? undefined : structuredClone(v));
const object = (v) => v !== null && typeof v === "object" && !Array.isArray(v);

export class ProfileError extends Error {
  constructor(code, message, issues = []) { super(message); this.name = "ProfileError"; this.code = code; this.issues = issues; }
}
const bad = (code, message, path = "") => { throw new ProfileError(code, message, [{ path, code, message }]); };

export const profileHostMock = {
  holding: false,
  parked: [],       // snapshot creations waiting: {selection, revision, release(), fail(error)}
  snapshots: 0,     // createProfileSnapshot calls
  retained: [],     // retainToolReferences calls: {selection, result}
  stores: [],
  hold() { this.holding = true; },
  stopHolding() { this.holding = false; for (const p of this.parked.splice(0)) p.release(); },
  reset() { this.holding = false; this.parked = []; this.snapshots = 0; this.retained = []; this.stores = []; },
  get store() { return this.stores.at(-1); },
};

const NOT_DEFAULTS = new Set(["_comment", "tools", "machine", "clearance_mm", "retract_mm"]);
function seedState(seed) {
  if (!object(seed) || !Array.isArray(seed.tools) || !object(seed.machine)) bad("PROFILE_SEED_INVALID", "Expected the parsed tools.json", "seedLibrary");
  const defaults = Object.fromEntries(Object.entries(seed).filter(([k]) => !NOT_DEFAULTS.has(k)).map(([k, v]) => [k, clone(v)]));
  return {
    format: "chipwise-browser-profiles", version: 1, revision: 1,
    libraries: [{ id: "mock-library", name: "Example tools (mock)", revision: 1, defaults, tools: seed.tools.map((t) => ({ ...clone(t), revision: 1 })) }],
    machines: [{ id: "mock-machine", revision: 1, ...clone(seed.machine), job: { clearance_mm: seed.clearance_mm, retract_mm: seed.retract_mm } }],
    selection: { libraryId: "mock-library", machineId: "mock-machine" },
  };
}

let ids = 0;
const uid = (kind) => `mock-${kind}-${++ids}`;

export function createProfileStore({ seedLibrary, storage = globalThis.localStorage, storageKey = "chipwise.profiles.v1" } = {}) {
  let saved = null;
  if (storage) {
    try { saved = storage.getItem(storageKey); } catch (error) { bad("PROFILE_STORAGE_UNAVAILABLE", `Stored profiles could not be read: ${error.message}`, "storage"); }
  }
  let state;
  if (saved == null) state = seedState(seedLibrary);
  else {
    try { state = JSON.parse(saved); } catch { bad("PROFILE_STORAGE_INVALID", "Stored profiles are not valid JSON; original data was preserved", "storage"); }
    if (state?.format !== "chipwise-browser-profiles" || state.version !== 1) bad("PROFILE_STORAGE_INVALID", "Stored profiles are not a supported profile bundle; original data was preserved", "storage");
  }
  const listeners = new Set();
  const lookup = (list, id, what) => list.find((r) => r.id === id) ?? bad("PROFILE_NOT_FOUND", `No such ${what}`, id);
  function commit(kind, mutate) {
    const next = clone(state);
    const out = mutate(next);  // validation errors throw here, before any event
    next.revision = state.revision + 1;
    for (const l of [...listeners]) l({ phase: "before", kind, revision: next.revision, state: clone(state) });
    if (storage) {
      try { storage.setItem(storageKey, JSON.stringify(next)); } catch (error) { bad("PROFILE_STORAGE_WRITE", `The change could not be saved: ${error.message}`, "storage"); }
    }
    state = next;
    for (const l of [...listeners]) l({ phase: "after", kind, revision: state.revision, state: clone(state) });
    return clone(out);
  }
  const bump = (record) => { record.revision += 1; return record; };
  const library = (next, id) => lookup(next.libraries, id, "library");
  const api = {
    get state() { return clone(state); },
    get toolTypes() { return ["end_mill", "drill", "thread_mill", "chamfer_mill"]; },
    subscribe(fn) { listeners.add(fn); return () => listeners.delete(fn); },
    toolTemplate(type) { const row = clone(state.libraries.flatMap((l) => l.tools).find((t) => t.type === type)); if (row) { delete row.id; delete row.revision; } return row ?? null; },
    machineTemplate() { const row = clone(state.machines[0]); delete row.id; delete row.revision; return row; },
    toolFields: () => [], machineFields: () => [], libraryFields: () => [],
    createLibrary({ name, defaults = {}, tools = [] } = {}) {
      return commit("library.create", (next) => { const row = { id: uid("library"), name, revision: 1, defaults: clone(defaults), tools: tools.map((t) => ({ ...clone(t), id: uid("tool"), revision: 1 })) }; next.libraries.push(row); return row; });
    },
    copyLibrary(id, { name } = {}) {
      return commit("library.copy", (next) => { const row = clone(library(next, id)); row.id = uid("library"); row.name = name ?? `${row.name} copy`; row.revision = 1; for (const t of row.tools) { t.id = uid("tool"); t.revision = 1; } next.libraries.push(row); return row; });
    },
    updateLibrary(id, { name, defaults } = {}) {
      return commit("library.update", (next) => { const row = library(next, id); if (name !== undefined) row.name = name; if (defaults) Object.assign(row.defaults, defaults); return bump(row); });
    },
    removeLibrary(id) { return commit("library.remove", (next) => { library(next, id); return next.libraries.splice(next.libraries.findIndex((l) => l.id === id), 1)[0]; }); },
    createTool(libraryId, row) {
      return commit("tool.create", (next) => {
        const lib = library(next, libraryId);
        if (lib.tools.some((t) => t.number === row.number)) bad("PROFILE_INVALID", "Each T number maps to one tool in a library", "number");
        const tool = { ...clone(row), id: uid("tool"), revision: 1 }; lib.tools.push(tool); bump(lib); return tool;
      });
    },
    updateTool(libraryId, toolId, patch) {
      return commit("tool.update", (next) => {
        const lib = library(next, libraryId), tool = lookup(lib.tools, toolId, "tool");
        if (patch.type !== undefined && patch.type !== tool.type) bad("PROFILE_INVALID", "Tool type is fixed once made", "type");
        Object.assign(tool, clone(patch)); bump(tool); bump(lib); return tool;
      });
    },
    removeTool(libraryId, toolId) {
      return commit("tool.remove", (next) => { const lib = library(next, libraryId); lookup(lib.tools, toolId, "tool"); bump(lib); return lib.tools.splice(lib.tools.findIndex((t) => t.id === toolId), 1)[0]; });
    },
    createMachine(row) { return commit("machine.create", (next) => { const m = { ...clone(row), id: uid("machine"), revision: 1 }; next.machines.push(m); return m; }); },
    copyMachine(id, { name } = {}) { return commit("machine.copy", (next) => { const m = clone(lookup(next.machines, id, "machine")); m.id = uid("machine"); m.revision = 1; m.name = name ?? `${m.name} copy`; next.machines.push(m); return m; }); },
    updateMachine(id, patch) {
      return commit("machine.update", (next) => { const m = lookup(next.machines, id, "machine"); const { job, ...rest } = patch; Object.assign(m, clone(rest)); if (job) Object.assign(m.job, clone(job)); return bump(m); });
    },
    removeMachine(id) { return commit("machine.remove", (next) => { lookup(next.machines, id, "machine"); return next.machines.splice(next.machines.findIndex((m) => m.id === id), 1)[0]; }); },
    select({ libraryId, machineId }) {
      return commit("select", (next) => { library(next, libraryId); lookup(next.machines, machineId, "machine"); next.selection = { libraryId, machineId }; return next; });
    },
    exportJSON() { return JSON.stringify(state); },
    importJSON() { bad("PROFILE_IMPORT_INVALID", "The contract mock does not import"); },
  };
  profileHostMock.stores.push(api);
  return api;
}

const canonical = (v) => JSON.stringify(v, (_, x) => (object(x) ? Object.fromEntries(Object.keys(x).sort().map((k) => [k, x[k]])) : x));
async function digest(snapshot) {
  const body = clone(snapshot);
  delete body.selection.toolRefs;
  const bytes = await globalThis.crypto.subtle.digest("SHA-256", new TextEncoder().encode(canonical(body)));
  return [...new Uint8Array(bytes)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

function effective(state, choice, path, issues) {
  const library = state.libraries.find((l) => l.id === choice?.libraryId);
  const machine = state.machines.find((m) => m.id === choice?.machineId);
  if (!library) issues.push({ path: `${path}.libraryId`, code: "PROFILE_MISSING", message: "Selected tool library was removed; choose a library explicitly" });
  else if (!library.tools.length) issues.push({ path: `${path}.libraryId`, code: "PROFILE_EMPTY", message: "Selected library has no tools" });
  if (!machine) issues.push({ path: `${path}.machineId`, code: "PROFILE_MISSING", message: "Selected machine profile was removed; choose a profile explicitly" });
  if (!library || !machine) return null;
  for (const key of ["facing_tool", "roughing_tool"]) {
    if (library.defaults[key] && !library.tools.some((t) => t.id === library.defaults[key])) issues.push({ path: `${path}.${key}`, code: "PROFILE_MISSING", message: "A named clearing tool was removed" });
  }
  const { id, revision, job, ...native } = clone(machine);
  return {
    native: { ...clone(library.defaults), ...clone(job), tools: library.tools.map(({ revision: _, ...t }) => clone(t)), machine: native, work_offset: choice.work_offset ?? 1 },
    binding: { library: { id: library.id, revision: library.revision }, machine: { id, revision } },
  };
}

export async function createProfileSnapshot(state, selection = state.selection) {
  profileHostMock.snapshots += 1;
  if (!object(selection)) bad("PROFILE_INVALID", "Expected a selection", "selection");
  const issues = [];
  const main = effective(state, selection, "selection", issues);
  const setupProfiles = {}, setups = {};
  for (const [id, choice] of Object.entries(selection.setups ?? {})) {
    const r = effective(state, choice, `selection.setups.${id}`, issues);
    if (r) { setupProfiles[id] = r.native; setups[id] = r.binding; }
  }
  for (const [n, ref] of (selection.toolRefs ?? []).entries()) {
    const choice = selection.setups?.[ref.setupId] ?? selection;
    const library = state.libraries.find((l) => l.id === ref.libraryId);
    if (choice.libraryId !== ref.libraryId || !library?.tools.some((t) => t.id === ref.toolId)) {
      issues.push({ path: `selection.toolRefs.${n}`, code: "PROFILE_TOOL_UNRESOLVED", message: `Operation ${ref.operationId} references a removed tool or a different library` });
    }
  }
  let result;
  if (issues.length) result = { status: "unresolved", issues };
  else {
    const snapshot = { format: "chipwise-cam-profile-snapshot", version: 1, storeRevision: state.revision, selection: clone(selection), bindings: { ...main.binding, setups }, library: main.native, setupProfiles };
    snapshot.id = await digest(snapshot);
    result = { status: "ready", snapshot };
  }
  if (profileHostMock.holding) {
    await new Promise((release, fail) => profileHostMock.parked.push({ selection: clone(selection), revision: state.revision, release, fail }));
  }
  return result;
}

export function retainToolReferences(selection, result) {
  profileHostMock.retained.push({ selection: clone(selection), result });
  const next = clone(selection);
  if (result?.export?.eligible !== true) return next;
  next.toolRefs = [];
  for (const program of result.programs ?? []) {
    for (const row of program.settings ?? []) {
      if (row.tool) next.toolRefs.push({ operationId: row.id, setupId: program.setup, libraryId: selection.setups?.[program.setup]?.libraryId ?? selection.libraryId, toolId: row.tool });
    }
  }
  return next;
}
