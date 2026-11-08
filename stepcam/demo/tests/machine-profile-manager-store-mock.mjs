// An in-memory stand-in for profile-store.js, following the agreed backend contract
// (backend-component-contract.txt): detached state clones, descriptor-driven validation with
// ProfileError issues, store-made ids and revisions, before/after events, no fallback on
// deletion, atomic import. It records every call so tests can check what the panel asked for.

export class ProfileError extends Error {
  constructor(code, message, issues = []) {
    super(message);
    this.name = "ProfileError";
    this.code = code;
    this.issues = issues;
  }
}

const positive = { min: 0, exclusiveMin: true };
export const MACHINE_FIELDS = [
  { key: "name", label: "Name", type: "text", required: true, scope: "metadata" },
  { key: "dialect", label: "Dialect", type: "enum", required: true, readonly: true, choices: ["linuxcnc"], scope: "native" },
  { key: "output_units", label: "Output units", type: "enum", required: true, readonly: true, choices: ["mm"], scope: "native" },
  { key: "tool_change_position_mode", label: "Tool-change position", type: "enum", required: true, readonly: true, choices: ["table"], scope: "native" },
  { key: "decimals", label: "Decimals", type: "integer", required: true, min: 0, max: 6, scope: "native" },
  { key: "tolerance_mm", label: "Arc tolerance", type: "number", unit: "mm", required: true, ...positive, scope: "native" },
  { key: "arcs", label: "Arcs", type: "boolean", required: true, scope: "native" },
  { key: "helices", label: "Helices", type: "boolean", required: true, scope: "native" },
  { key: "planes", label: "Arc planes", type: "enum-list", required: true, choices: ["xy", "xz", "yz"], scope: "native" },
  { key: "max_sweep_rad", label: "Largest arc sweep", type: "number", unit: "rad", required: false, ...positive, scope: "native" },
  { key: "max_feed_mm_min", label: "Maximum feed", type: "number", unit: "mm/min", required: true, ...positive, scope: "native" },
  { key: "rapid_mm_min", label: "Rapid rate", type: "number", unit: "mm/min", required: true, ...positive, scope: "estimate" },
  { key: "min_spindle_rpm", label: "Minimum spindle speed", type: "number", unit: "rpm", required: false, min: 0, scope: "native" },
  { key: "max_spindle_rpm", label: "Maximum spindle speed", type: "number", unit: "rpm", required: true, ...positive, scope: "native" },
  { key: "travel_mm", label: "Travel", type: "vector3", unit: "mm", required: false, ...positive, scope: "native" },
  { key: "tool_changes", label: "Tool changes", type: "boolean", required: true, scope: "native" },
  { key: "max_tool_number", label: "Highest tool number", type: "integer", required: false, min: 1, scope: "native" },
  { key: "max_length_register", label: "Highest length register", type: "integer", required: false, min: 1, scope: "native" },
  { key: "flood", label: "Flood coolant", type: "boolean", required: true, scope: "native" },
  { key: "mist", label: "Mist coolant", type: "boolean", required: true, scope: "native" },
  { key: "job.clearance_mm", label: "Clearance height", type: "number", unit: "mm", required: true, ...positive, scope: "native" },
  { key: "job.retract_mm", label: "Retract height", type: "number", unit: "mm", required: true, ...positive, scope: "native" },
  { key: "job.tool_change_gauge_z_mm", label: "Tool-change gauge Z", type: "number", unit: "mm", required: false, scope: "native" },
  { key: "job.tool_change_xy_mm", label: "Tool-change XY", type: "vector2", unit: "mm", required: false, scope: "native" },
];

// A neutral example for the template, as the contract allows: not any real machine's numbers.
export function exampleMachine(name = "Example LinuxCNC mill") {
  return {
    name, dialect: "linuxcnc", output_units: "mm", tool_change_position_mode: "table", decimals: 3, tolerance_mm: 0.002,
    arcs: true, helices: true, planes: ["xy", "xz", "yz"], max_sweep_rad: 6.283185307179586,
    max_feed_mm_min: 5000, rapid_mm_min: 5000, max_spindle_rpm: 24000, max_tool_number: 99, max_length_register: 99,
    tool_changes: true, flood: true, mist: false, job: { clearance_mm: 10, retract_mm: 2 },
  };
}

const getPath = (o, key) => key.split(".").reduce((c, k) => (c == null ? undefined : c[k]), o);

function machineIssues(m, at) {
  const issues = [];
  for (const f of MACHINE_FIELDS) {
    const v = getPath(m, f.key);
    const path = `${at}.${f.key}`;
    const bad = (code, message) => issues.push({ path, code, message });
    if (v == null) { if (f.required) bad("required", `${f.label} is required.`); continue; }
    if (f.readonly && !f.choices.includes(v)) { bad("readonly", `${f.label} must be ${f.choices[0]}.`); continue; }
    if (f.type === "text" && (typeof v !== "string" || !v.trim())) bad("type", `${f.label} must be text.`);
    if (f.type === "boolean" && typeof v !== "boolean") bad("type", `${f.label} must be yes or no.`);
    if (f.type === "enum-list" && (!Array.isArray(v) || v.some((x) => !f.choices.includes(x)))) bad("choice", `${f.label} has an unknown choice.`);
    const nums = f.type === "number" || f.type === "integer" ? [v] : f.type.startsWith("vector") ? v : null;
    if (nums) {
      const n = f.type === "vector2" ? 2 : f.type === "vector3" ? 3 : 1;
      if (!Array.isArray(nums) || nums.length !== n || nums.some((x) => typeof x !== "number" || !Number.isFinite(x))) { bad("type", `${f.label} must be a number.`); continue; }
      for (const x of nums) {
        if (f.type === "integer" && !Number.isInteger(x)) bad("integer", `${f.label} must be whole.`);
        if (f.min != null && (f.exclusiveMin ? x <= f.min : x < f.min)) bad("range", `${f.label} must be above ${f.min}.`);
        if (f.max != null && x > f.max) bad("range", `${f.label} must be at most ${f.max}.`);
      }
    }
  }
  if (m.job && typeof m.job.retract_mm === "number" && typeof m.job.clearance_mm === "number" && m.job.retract_mm > m.job.clearance_mm) {
    issues.push({ path: `${at}.job.retract_mm`, code: "order", message: "Retract must not be above clearance." });
  }
  return issues;
}

export function createContractStore({ machines = [], libraries = [], selection = {} } = {}) {
  let state = { format: "chipwise-browser-profiles", version: 1, revision: 1, libraries, machines, selection: { libraryId: null, machineId: null, ...selection } };
  let ids = 0;
  const calls = [];
  const listeners = new Set();
  const failures = new Map();
  const events = [];

  const find = (id) => {
    const i = state.machines.findIndex((m) => m.id === id);
    if (i < 0) throw new ProfileError("not_found", "No such machine profile.", [{ path: `machines.${id}`, code: "not_found", message: "No such machine profile." }]);
    return i;
  };
  const check = (list) => { const issues = list.flatMap((m, i) => machineIssues(m, `machines.${i}`)); if (issues.length) throw new ProfileError("invalid", "The profile is not valid.", issues); };
  const emit = (event) => { events.push(event); for (const cb of [...listeners]) cb(event); };
  function commit(kind, mutate) {
    const next = structuredClone(state);
    const result = mutate(next);
    next.revision = state.revision + 1;
    emit({ phase: "before", kind, revision: next.revision, state: structuredClone(state) });
    const fail = failures.get(kind);
    if (fail) { failures.delete(kind); throw fail; }
    state = next;
    emit({ phase: "after", kind, revision: next.revision, state: structuredClone(state) });
    return structuredClone(result);
  }
  const record = (method, fn) => (...args) => {
    calls.push({ method, args: args.map((a) => (typeof a === "function" ? a : structuredClone(a))) });
    return fn(...args);
  };

  const store = {
    calls, events, ProfileError,
    get state() { return structuredClone(state); },
    get listeners() { return listeners.size; },
    // The next write of this kind fails as storage would, after the before event.
    failNext(kind, error = new ProfileError("storage", "Browser storage is full.")) { failures.set(kind, error); },
    machineFields: record("machineFields", () => structuredClone(MACHINE_FIELDS)),
    machineTemplate: record("machineTemplate", () => {
      const m = state.machines.find((x) => x.id === state.selection.machineId);
      if (!m) return exampleMachine();
      const { id, revision, ...row } = structuredClone(m);
      return row;
    }),
    createMachine: record("createMachine", (row) => commit("createMachine", (next) => {
      if ("id" in row || "revision" in row) throw new ProfileError("invalid", "Ids are made by the store.", [{ path: "machines.new.id", code: "readonly", message: "Ids are made by the store." }]);
      const m = { ...structuredClone(row), id: `m-new-${++ids}`, revision: 1 };
      next.machines.push(m);
      check(next.machines);
      return m;
    })),
    copyMachine: record("copyMachine", (id, { name } = {}) => commit("copyMachine", (next) => {
      const src = next.machines[find(id)];
      const m = { ...structuredClone(src), name: name ?? `${src.name} copy`, id: `m-new-${++ids}`, revision: 1 };
      next.machines.push(m);
      check(next.machines);
      return m;
    })),
    updateMachine: record("updateMachine", (id, patch) => commit("updateMachine", (next) => {
      const i = find(id);
      const m = next.machines[i];
      for (const [k, v] of Object.entries(patch)) {
        if (k === "id" || k === "revision") throw new ProfileError("readonly", "Ids and revisions cannot change.");
        if (k === "job") { for (const [jk, jv] of Object.entries(v)) { if (jv === null) delete m.job[jk]; else m.job[jk] = jv; } }
        else if (v === null) delete m[k];
        else m[k] = v;
      }
      m.revision += 1;
      check(next.machines);
      return m;
    })),
    removeMachine: record("removeMachine", (id) => commit("removeMachine", (next) => {
      const [m] = next.machines.splice(find(id), 1);
      return m;  // the selection keeps naming it: no fallback
    })),
    select: record("select", ({ libraryId, machineId }) => commit("select", (next) => {
      const issues = [];
      if (!next.libraries.some((l) => l.id === libraryId)) issues.push({ path: "selection.libraryId", code: "unresolved", message: "No such library." });
      if (!next.machines.some((m) => m.id === machineId)) issues.push({ path: "selection.machineId", code: "unresolved", message: "No such machine profile." });
      if (issues.length) throw new ProfileError("unresolved", "The defaults name profiles that do not exist.", issues);
      next.selection = { libraryId, machineId };
      return next.selection;
    })),
    importJSON: record("importJSON", (text, { mode = "replace" } = {}) => commit("importJSON", (next) => {
      let bundle;
      try { bundle = JSON.parse(text); } catch (err) { throw new ProfileError("parse", `Not a profile file: ${err.message}`); }
      if (bundle?.format !== "chipwise-browser-profiles") throw new ProfileError("format", "Not a profile file.", [{ path: "format", code: "format", message: "Not a Chipwise profile file." }]);
      check(bundle.machines || []);
      if (mode === "replace") {
        next.libraries = bundle.libraries || []; next.machines = bundle.machines || []; next.selection = bundle.selection || {};
      } else {
        for (const m of bundle.machines || []) {
          if (next.machines.some((x) => x.id === m.id)) throw new ProfileError("collision", "A profile in the file has the id of one you have.", [{ path: `machines.${m.id}`, code: "collision", message: `${m.name} is already here.` }]);
          next.machines.push(m);
        }
        next.libraries.push(...(bundle.libraries || []));
      }
    })),
    exportJSON: record("exportJSON", () => JSON.stringify(state)),
    subscribe: record("subscribe", (cb) => { listeners.add(cb); return () => listeners.delete(cb); }),
  };
  return store;
}

// Calls that change the store, in order.
export const writes = (store) => store.calls.filter((c) => ["createMachine", "copyMachine", "updateMachine", "removeMachine", "select", "importJSON"].includes(c.method));
