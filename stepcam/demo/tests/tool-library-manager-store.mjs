// A stand-in for the profile store (profile-store.js), built from the agreed backend contract:
// detached state clones, descriptors and templates, CRUD that validates the whole next state
// before telling subscribers "before", writing storage and telling them "after", atomic imports,
// and ProfileError {code, message, issues:[{path, code, message}]}. It records every call so the
// tests can check exactly what the component asked for. It is a test double, not a second store.

const clone = (v) => structuredClone(v);
const TYPES = ["end_mill", "drill", "thread_mill", "chamfer_mill"];

export class ProfileError extends Error {
  constructor(code, message, issues = [{ path: "", code, message }]) { super(message); this.name = "ProfileError"; this.code = code; this.issues = issues; }
}
const bad = (path, message, code = "PROFILE_INVALID") => { throw new ProfileError(code, message, [{ path, code, message }]); };

const field = (key, label, type, extra = {}) => ({ key, label, type, required: true, scope: "native", ...extra });
const number = (key, label, unit, extra = {}) => field(key, label, "number", { unit, min: 0, exclusiveMin: true, max: 1e6, ...extra });
const integer = (key, label, extra = {}) => field(key, label, "integer", { min: 1, max: 4294967295, ...extra });
export const COMMON = [
  field("id", "Stable tool ID", "text", { readonly: true }), integer("revision", "Revision", { readonly: true }),
  field("name", "Name", "text", { required: false, scope: "metadata" }), field("type", "Cutter type", "enum", { choices: TYPES }),
  integer("number", "Controller tool number (T)"), integer("length_register", "Length-register override (default H = T)", { required: false }),
  number("diameter", "Cutting diameter", "mm"), number("overall_length", "Overall length", "mm"), number("stickout", "Stickout", "mm"),
  number("holder_length", "Holder length above stickout", "mm"), number("holder_diameter", "Holder diameter", "mm"),
  number("shank_diameter", "Shank diameter", "mm", { required: false }), integer("flutes", "Flutes", { required: false, max: 128 }),
  field("tool_material", "Tool material", "enum", { choices: ["carbide", "hss"], required: false }),
  number("feed_mm_min", "Feed", "mm/min"), number("spindle_rpm", "Spindle speed", "rpm"),
  field("coolant", "Coolant", "enum", { choices: ["off", "flood", "mist"] }),
];
export const GEOMETRY = {
  end_mill: [number("flute_length", "Cutting length", "mm"), number("plunge_mm_min", "Plunge feed", "mm/min"), number("stepdown_mm", "Stepdown", "mm"), number("stepover_mm", "Stepover", "mm")],
  drill: [number("flute_length", "Flute length", "mm"), number("point_angle", "Included point angle", "deg", { max: 180 }), number("peck_mm", "Peck depth (0 disables)", "mm", { required: false, exclusiveMin: false }), number("retract_feed_mm_min", "Feed retract", "mm/min", { required: false })],
  thread_mill: [number("tooth_height", "Tooth height", "mm"), number("neck_diameter", "Neck diameter", "mm"), number("neck_length", "Neck length", "mm"), number("plunge_mm_min", "Plunge feed", "mm/min")],
  chamfer_mill: [number("flute_length", "Cutting length", "mm"), field("angle", "Included chamfer angle", "enum", { choices: [90], readonly: true, unit: "deg" }), number("tip_diameter", "Tip diameter", "mm", { exclusiveMin: false }), number("plunge_mm_min", "Plunge feed", "mm/min")],
};
export const LIBRARY_FIELDS = [
  field("id", "Stable library ID", "text", { readonly: true }), integer("revision", "Revision", { readonly: true }), field("name", "Library name", "text", { scope: "metadata" }),
  number("breakthrough_mm", "Through-hole breakthrough", "mm", { required: false, exclusiveMin: false }),
  number("radial_allowance_mm", "Roughing wall allowance", "mm", { required: false, exclusiveMin: false }),
];
const DEFAULT_KEYS = ["breakthrough_mm", "drill_tolerance_mm", "radial_allowance_mm", "bottom_allowance_mm", "cell_size_mm", "facing_tool", "roughing_tool", "plan"];

export const EM6 = { id: "tool-em6", revision: 2, name: "6 mm end mill", type: "end_mill", number: 1, diameter: 6, overall_length: 80, stickout: 50,
  holder_length: 40, holder_diameter: 20, flutes: 3, tool_material: "carbide", feed_mm_min: 600, spindle_rpm: 10000, coolant: "flood",
  flute_length: 40, plunge_mm_min: 150, stepdown_mm: 1.5, stepover_mm: 2.5 };
export const DRILL5 = { id: "tool-drill5", revision: 1, type: "drill", number: 3, diameter: 5, overall_length: 85, stickout: 60,
  holder_length: 40, holder_diameter: 16, feed_mm_min: 180, spindle_rpm: 3200, coolant: "flood", flute_length: 50, point_angle: 118, peck_mm: 3 };
export const CM6 = { id: "tool-cm6", revision: 1, type: "chamfer_mill", number: 2, diameter: 6, overall_length: 50, stickout: 20,
  holder_length: 40, holder_diameter: 20, feed_mm_min: 300, spindle_rpm: 8000, coolant: "flood", flute_length: 4, angle: 90, tip_diameter: 0.5, plunge_mm_min: 100 };

export function seedState() {
  return {
    format: "chipwise-browser-profiles", version: 1, revision: 7,
    libraries: [
      { id: "lib-shop", name: "Shop tools", revision: 4, defaults: { breakthrough_mm: 1, plan: { second_side: true } }, tools: [clone(EM6), clone(DRILL5), clone(CM6)] },
      { id: "lib-spare", name: "Spare tools", revision: 1, defaults: {}, tools: [] },
    ],
    machines: [{ id: "mill-1", name: "Mill", revision: 1, job: { clearance_mm: 10, retract_mm: 2 } }],
    selection: { libraryId: "lib-shop", machineId: "mill-1" },
  };
}

function checkFields(row, fields, path) {
  const known = new Set(fields.map((s) => s.key));
  for (const key of Object.keys(row)) if (!known.has(key)) bad(`${path}.${key}`, "Unsupported field");
  for (const spec of fields) {
    const v = row[spec.key], at = `${path}.${spec.key}`;
    if (v === undefined) { if (spec.required) bad(at, "Required field is missing"); continue; }
    if (spec.type === "text" && (typeof v !== "string" || !v.trim())) bad(at, "Expected nonempty text of at most 200 characters");
    if (spec.type === "number" || spec.type === "integer") {
      if (typeof v !== "number" || !Number.isFinite(v) || (spec.type === "integer" && !Number.isInteger(v))) bad(at, `Expected a finite ${spec.type}`);
      if (spec.min !== undefined && (spec.exclusiveMin ? v <= spec.min : v < spec.min)) bad(at, `Value must be ${spec.exclusiveMin ? "greater than" : "at least"} ${spec.min}`);
      if (spec.max !== undefined && v > spec.max) bad(at, `Value must be at most ${spec.max}`);
    }
    if (spec.type === "enum" && !spec.choices.includes(v)) bad(at, `Expected one of ${spec.choices.join(", ")}`);
  }
}

export function validate(state) {
  if (state?.format !== "chipwise-browser-profiles" || state.version !== 1) bad("format", "Unsupported browser profile format");
  const seen = new Set();
  const unique = (id, path) => { if (seen.has(id)) bad(path, "Profile and tool IDs must be globally unique"); seen.add(id); };
  state.libraries.forEach((lib, i) => {
    const p = `libraries.${i}`;
    checkFields({ id: lib.id, revision: lib.revision, name: lib.name }, LIBRARY_FIELDS.filter((s) => ["id", "revision", "name"].includes(s.key)), p);
    for (const key of Object.keys(lib.defaults)) if (!DEFAULT_KEYS.includes(key)) bad(`${p}.defaults.${key}`, "Unsupported field");
    checkFields(Object.fromEntries(Object.entries(lib.defaults).filter(([k]) => LIBRARY_FIELDS.some((s) => s.key === k))), LIBRARY_FIELDS.filter((s) => !s.required), `${p}.defaults`);
    unique(lib.id, "libraries");
    const numbers = new Set();
    lib.tools.forEach((tool, j) => {
      const tp = `${p}.tools.${j}`;
      if (!TYPES.includes(tool.type)) bad(`${tp}.type`, "Unsupported cutter type");
      checkFields(tool, [...COMMON, ...GEOMETRY[tool.type]], tp);
      if (tool.stickout > tool.overall_length) bad(`${tp}.stickout`, "Stickout exceeds overall tool length");
      if (numbers.has(tool.number)) bad(`${tp}.number`, "Each library must map a T number to one tool geometry");
      numbers.add(tool.number);
      unique(tool.id, "libraries");
    });
  });
  for (const m of state.machines) unique(m.id, "machines");
  return state;
}

// `fields`: replace toolFields(type) to test descriptor-driven rendering. `persistence`: what
// store.persistence says. failWrite(message): the next write throws as a full browser storage
// would, after "before" and with no change.
export function createContractStore({ state = seedState(), fields = null, persistence = { available: true, key: "chipwise.profiles.v1" } } = {}) {
  let current = validate(clone(state));
  const listeners = new Set();
  const calls = [];
  const events = [];
  let ids = 0, writeFailure = null;
  const uid = (prefix) => `${prefix}-new${++ids}`;
  const log = (name, ...args) => calls.push({ name, args: clone(args) });
  const lookup = (kind, id) => current[kind].find((r) => r.id === id) ?? bad(`${kind}.${id}`, "Selected profile no longer exists", "PROFILE_MISSING");
  function commit(kind, edit) {
    const next = clone(current);
    const result = edit(next);
    next.revision = current.revision + 1;
    validate(next);
    for (const fn of [...listeners]) fn({ phase: "before", kind, revision: next.revision, state: clone(current) });
    events.push(`before ${kind}`);
    if (writeFailure) { const message = writeFailure; writeFailure = null; bad("storage", `Cannot save browser profiles: ${message}`, "PROFILE_STORAGE_FAILED"); }
    current = next;
    events.push(`after ${kind}`);
    for (const fn of [...listeners]) fn({ phase: "after", kind, revision: current.revision, state: clone(current) });
    return clone(result ?? current);
  }
  const changeLibrary = (id, kind, edit) => { lookup("libraries", id); return commit(kind, (next) => { const lib = next.libraries.find((l) => l.id === id); const r = edit(lib); lib.revision += 1; return r ?? lib; }); };
  const immutable = (patch) => { for (const k of ["id", "revision"]) if (Object.hasOwn(patch, k)) bad(k, "Stable identity/revision cannot be edited"); };
  const apply = (row, patch) => { for (const [k, v] of Object.entries(patch)) { if (v === null) delete row[k]; else row[k] = clone(v); } };
  const findTool = (lib, toolId) => lib.tools.find((t) => t.id === toolId) ?? bad("toolId", "Tool no longer exists", "PROFILE_MISSING");

  return {
    calls, events,
    mutations: () => calls.filter((c) => !["toolFields", "libraryFields", "toolTemplate", "exportJSON"].includes(c.name)),
    listenerCount: () => listeners.size,
    failWrite(message) { writeFailure = message; },
    get state() { return clone(current); },
    get toolTypes() { return [...TYPES]; },
    get persistence() { return clone(persistence); },
    subscribe(fn) { listeners.add(fn); return () => listeners.delete(fn); },
    toolFields(type) { log("toolFields", type); if (!TYPES.includes(type)) bad("type", "Unsupported cutter type"); return clone(fields?.(type) ?? [...COMMON, ...GEOMETRY[type]]); },
    libraryFields() { log("libraryFields"); return clone(LIBRARY_FIELDS); },
    toolTemplate(type) {
      log("toolTemplate", type);
      const row = current.libraries.flatMap((l) => l.tools).find((t) => t.type === type) ?? bad("type", "No example template exists for this cutter type");
      const out = clone(row); delete out.id; delete out.revision; out.name = `New ${type.replaceAll("_", " ")} (example values)`;
      return out;
    },
    createLibrary({ name, defaults = {}, tools = [] }) {
      log("createLibrary", { name, defaults, tools });
      return commit("library.create", (next) => { const row = { id: uid("library"), name, revision: 1, defaults: clone(defaults), tools: [] }; next.libraries.push(row); return row; });
    },
    copyLibrary(id, { name } = {}) {
      log("copyLibrary", id, { name });
      const original = lookup("libraries", id);
      return commit("library.copy", (next) => { const row = clone(original); row.id = uid("library"); row.name = name ?? `${row.name} copy`; row.revision = 1; row.tools.forEach((t) => { t.id = uid("tool"); t.revision = 1; }); next.libraries.push(row); return row; });
    },
    updateLibrary(id, patch) {
      log("updateLibrary", id, patch);
      immutable(patch);
      return changeLibrary(id, "library.update", (lib) => { const { defaults, ...rest } = patch; apply(lib, rest); if (defaults) apply(lib.defaults, defaults); });
    },
    removeLibrary(id) { log("removeLibrary", id); lookup("libraries", id); return commit("library.remove", (next) => next.libraries.splice(next.libraries.findIndex((l) => l.id === id), 1)[0]); },
    createTool(libraryId, tool) { log("createTool", libraryId, tool); immutable(tool); return changeLibrary(libraryId, "tool.create", (lib) => { const row = { ...clone(tool), id: uid("tool"), revision: 1 }; lib.tools.push(row); return row; }); },
    copyTool(libraryId, toolId, { name } = {}) {
      log("copyTool", libraryId, toolId, { name });
      return changeLibrary(libraryId, "tool.copy", (lib) => {
        const source = findTool(lib, toolId);
        const used = new Set(lib.tools.map((t) => t.number));
        let n = 1; while (used.has(n)) n += 1;
        const row = { ...clone(source), id: uid("tool"), revision: 1, name: name ?? `${source.name ?? source.id} copy`, number: n };
        lib.tools.push(row);
        return row;
      });
    },
    updateTool(libraryId, toolId, patch) {
      log("updateTool", libraryId, toolId, patch);
      immutable(patch);
      return changeLibrary(libraryId, "tool.update", (lib) => { const row = findTool(lib, toolId); if (patch.type !== undefined && patch.type !== row.type) bad("type", "Create a new tool to change cutter type"); apply(row, patch); row.revision += 1; return row; });
    },
    removeTool(libraryId, toolId) {
      log("removeTool", libraryId, toolId);
      return changeLibrary(libraryId, "tool.remove", (lib) => { findTool(lib, toolId); return lib.tools.splice(lib.tools.findIndex((t) => t.id === toolId), 1)[0]; });
    },
    select(selection) {
      log("select", selection);
      if (Object.keys(selection).sort().join() !== "libraryId,machineId") bad("selection", "Unsupported field");
      lookup("libraries", selection.libraryId); lookup("machines", selection.machineId);
      return commit("selection.update", (next) => { next.selection = clone(selection); });
    },
    exportJSON() { log("exportJSON"); return `${JSON.stringify(current, null, 2)}\n`; },
    importJSON(text, { mode = "replace" } = {}) {
      log("importJSON", text, { mode });
      let imported;
      try { imported = validate(JSON.parse(text)); } catch (error) { if (error instanceof ProfileError) throw error; bad("import", "Import is not valid JSON", "PROFILE_IMPORT_INVALID"); }
      return commit("profiles.import", (next) => {
        if (mode === "replace") Object.assign(next, { libraries: imported.libraries, machines: imported.machines, selection: imported.selection });
        else { next.libraries.push(...imported.libraries); next.machines.push(...imported.machines); }
      });
    },
    // Another part of the page changing the store, as the machine manager or an import would.
    elsewhere: {
      updateTool(libraryId, toolId, patch) { return changeLibrary(libraryId, "tool.update", (lib) => { const row = findTool(lib, toolId); apply(row, patch); row.revision += 1; return row; }); },
    },
  };
}

// A file whose text arrives only when the test says: release() or fail(error).
export function heldFile(name, content) {
  let release, fail;
  const gate = new Promise((resolve, reject) => { release = resolve; fail = reject; });
  return { file: { name, text: () => gate.then(() => content) }, release: () => release(), fail: (error) => fail(error) };
}
export const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
export async function settle() { for (let i = 0; i < 5; i++) await tick(); }
