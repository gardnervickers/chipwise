// The UI's view of the canonical project model (packages/project, served as ./project/index.js).
// The project document is the only authority for user intent; this module only reads it and
// writes it through the model's own helpers inside ProjectStore.transact().
//
// How this UI uses the document:
//   document.values.name           project name               {auto} or {user}
//   snapshots.tools / profiles     frozen demo tool library and machine profile
//   features[]                     detected fixture features; geometry.entityKeys[0] names the
//                                  fixture feature that supplies outline and dimensions
//   setups[]                       frame (work coordinates), values.name
//   operations[]                   setupId, featureIds, regionIds, enabled (array order is
//                                  program order); values.kind / tool / strategy and cutting
//                                  data, each with auto and user layers
//   regions[]                      user-authored: geometry.selection "manual" with definition
//                                  { kind: "polygon", setupId, points: [[x, y]] (setup XY, mm),
//                                  top, floor (setup Z, mm) }; values.name, values.mode
//
// Automatic cutting data is not stored: it is derived from the selected tool's snapshot by the
// demo feeds rule (tools.js). Only user overrides are stored. values.overrideBasis records the
// tool an override was entered for, so a later tool change can be pointed out.
import * as P from "../../project/index.js";
import { DEMO_MACHINE, DEMO_TOOLS, KINDS, KIND_PARAMS, autoCuttingData } from "./tools.js";
import { frameSide, toModel, toSetup } from "./fixture-part.js";

export { P };

const own = (o, k) => o != null && Object.prototype.hasOwnProperty.call(o, k);

export function fixtureSource(part) {
  return { filename: part.filename, contentHash: part.id, selectedPart: part.partId };
}

// The fixture's detection as project-model candidates. Candidate ids are transient; sourceKey
// is the stable key reconciliation matches on.
export function detectionFor(part) {
  const source = fixtureSource(part);
  return {
    features: [...part.features.values()].map((f) => ({
      id: f.id, sourceKey: `fixture:${f.id}`,
      geometry: P.createGeometryReference(source, { entityKeys: [f.id], signature: `fixture:${f.id}` }),
      automatic: { family: f.family, label: f.label },
    })),
    setups: part.detection.setups.map((s) => ({
      id: s.id, sourceKey: `fixture:${s.id}`, frame: structuredClone(part.frames[s.frame]),
      fixtures: structuredClone(s.fixtures || []),
      automatic: { name: s.name, note: s.note },
    })),
    operations: part.detection.operations.map((o) => ({
      id: o.id, sourceKey: `fixture:${o.id}`, setupId: o.setup, featureIds: [...o.features],
      automatic: { kind: o.kind, ...o.auto },
    })),
  };
}

export function createDemoProject(part) {
  const doc = P.createProject({ source: fixtureSource(part), snapshots: { profiles: [structuredClone(DEMO_MACHINE)], tools: structuredClone(DEMO_TOOLS), material: null } });
  doc.values.name = { auto: part.projectName || "Demo bracket" };
  doc.values.part = { auto: { min: [...part.bbox[0]], max: [...part.bbox[1]] } };
  doc.values.stock = { auto: { min: [...part.stock.min], max: [...part.stock.max] } };
  P.reconcileDetection(doc, detectionFor(part));
  return P.validateProject(doc);
}

// ------------------------------------------------------------------------------------------
// Reading values
// ------------------------------------------------------------------------------------------

export function val(entity, field) {
  const r = P.effectiveValue(entity, field);
  return r ? r.value : null;
}

export const opKind = (op) => val(op, "kind");
export const setupName = (s) => val(s, "name") || "Setup";
export const regionName = (r) => val(r, "name") || "Region";
export const regionMode = (r) => val(r, "mode") || "machine";
export const regionDef = (r) => r.geometry?.definition ?? null;
export const projectName = (doc) => val(doc, "name") || "Untitled project";
export const setupSide = (setup) => frameSide(setup.frame);

// Stock as the current document holds it, in a setup's coordinates: the setup's own stock value
// (setup coordinates, as the detector writes it) or else the project's (model coordinates).
// Drawing and checks read stock only from here, never from the sample or part assets.
export function stockInSetupOf(doc, setup) {
  const own = val(setup, "stock");
  if (own?.min && own?.max) return { min: [...own.min], max: [...own.max] };
  const s = val(doc, "stock");
  if (!s?.min || !s?.max) return null;
  const corners = [];
  for (const x of [s.min[0], s.max[0]]) for (const y of [s.min[1], s.max[1]]) for (const z of [s.min[2], s.max[2]]) corners.push(toSetup(setup.frame, [x, y, z]));
  return { min: [0, 1, 2].map((k) => Math.min(...corners.map((c) => c[k]))), max: [0, 1, 2].map((k) => Math.max(...corners.map((c) => c[k]))) };
}

// The stock's eight corners in model coordinates, for the first setup that has stock.
export function stockCornersModel(doc) {
  for (const setup of doc.setups) {
    const b = stockInSetupOf(doc, setup);
    if (!b) continue;
    const corners = [];
    for (const x of [b.min[0], b.max[0]]) for (const y of [b.min[1], b.max[1]]) for (const z of [b.min[2], b.max[2]]) corners.push(toModel(setup.frame, [x, y, z]));
    return corners;
  }
  return null;
}

// A parameter's value and where it came from. origin is "user" or "tool" for an override (the
// model's override layers), "auto" for a detection suggestion and "derived" for the demo feeds
// rule. auto is what the value would be without an override.
export function param(ctx, op, key) {
  const layers = op.values[key];
  const effective = P.effectiveValue(op, key);
  let auto = null, autoOrigin = null;
  if (own(layers, "auto")) { auto = layers.auto; autoOrigin = "auto"; }
  else if (key !== "tool" && key !== "strategy" && KIND_PARAMS[opKind(op)]?.includes(key)) {
    const tool = ctx.tool(param(ctx, op, "tool").value);
    const derived = autoCuttingData(opKind(op), param(ctx, op, "strategy").value, tool)[key];
    if (derived !== undefined) { auto = derived; autoOrigin = "derived"; }
  }
  if (key === "strategy" && auto == null) { auto = Object.keys(KINDS[opKind(op)]?.strategies || {})[0] ?? null; autoOrigin = "derived"; }
  const overridden = Boolean(effective && effective.origin !== "auto");
  return {
    key, overridden,
    value: overridden ? effective.value : auto,
    origin: overridden ? effective.origin : autoOrigin,
    auto, autoOrigin,
    basis: overridden ? op.values.overrideBasis?.user?.[key] ?? null : null,
  };
}

// Inside a transaction: set a user override, noting the tool it was set for.
export function setParam(ctx, op, key, value) {
  P.setOverride(op, key, value);
  if (key === "tool" || key === "strategy") return;
  const basis = { ...(op.values.overrideBasis?.user || {}), [key]: param(ctx, op, "tool").value };
  P.setOverride(op, "overrideBasis", basis);
}

export function resetParam(op, key) {
  P.resetOverride(op, key);
  const basis = { ...(op.values.overrideBasis?.user || {}) };
  delete basis[key];
  if (Object.keys(basis).length) P.setOverride(op, "overrideBasis", basis);
  else delete op.values.overrideBasis;
}

export function overriddenKeys(ctx, op) {
  return ["tool", "strategy", ...(KIND_PARAMS[opKind(op)] || [])].filter((k) => param(ctx, op, k).overridden);
}

// ------------------------------------------------------------------------------------------
// The context: lookups over one document revision
// ------------------------------------------------------------------------------------------

export function context(doc, part) {
  const tools = new Map(doc.snapshots.tools.map((t) => [t.id, t]));
  const features = new Map();
  for (const entity of doc.features) {
    const g = entity.geometry;
    const key = g?.resolution?.status === "resolved" ? g.resolution.entityKeys[0] : null;
    const fx = key ? part.features.get(key) : null;
    const label = val(entity, "label") || fx?.label || entity.id;
    features.set(entity.id, fx
      ? { ...fx, id: entity.id, fixtureId: fx.id, label, family: val(entity, "family") || fx.family, entity, missing: false }
      : { id: entity.id, label, family: val(entity, "family"), entity, missing: true, status: entity.detectionStatus });
  }
  const setups = new Map(doc.setups.map((s) => [s.id, s]));
  const regions = new Map(doc.regions.map((r) => [r.id, r]));
  const operations = new Map(doc.operations.map((o) => [o.id, o]));
  const ctx = {
    doc, part, features, setups, regions, operations,
    machine: doc.snapshots.profiles[0] || DEMO_MACHINE,
    tools: doc.snapshots.tools,
    tool: (id) => tools.get(id) || null,
    feature: (id) => features.get(id) || null,
    featureByFixture: (fixtureId) => [...features.values()].find((f) => f.fixtureId === fixtureId) || null,
    opsOf: (setupId) => doc.operations.filter((o) => o.setupId === setupId),
    regionsOf: (setupId) => doc.regions.filter((r) => regionDef(r)?.setupId === setupId),
    regionSetup: (r) => setups.get(regionDef(r)?.setupId) || null,
  };
  return ctx;
}

export function operationLabel(ctx, op) {
  const name = val(op, "name");
  if (name) return name;
  const kind = KINDS[opKind(op)]?.label || opKind(op) || "Operation";
  const features = op.featureIds.map((id) => ctx.feature(id)).filter(Boolean);
  if (op.regionIds.length && !features.length) {
    const r = ctx.regions.get(op.regionIds[0]);
    return op.regionIds.length === 1 && r ? `${kind} · ${regionName(r)}` : `${kind} · ${op.regionIds.length} regions`;
  }
  if (!features.length) return kind;
  if (features.length === 1) return `${kind} · ${features[0].label.replace(/^(Hole|Tapped hole|Counterbore) \d+ /, "$1 ")}`;
  const d = features[0].dims?.diameter;
  if (d && features.every((f) => f.family === features[0].family && f.dims?.diameter === d)) return `${kind} · ${features.length}× ⌀${d}`;
  return `${kind} · ${features.length} features`;
}

// A short handle for a durable id, for display only: "op·3f2a".
export function shortId(id) {
  const m = /^([a-z]+)-(.*)$/.exec(id || "");
  if (!m) return id;
  const prefix = { operation: "op", feature: "ft", region: "rg", setup: "su", project: "pr" }[m[1]] || m[1].slice(0, 2);
  return `${prefix}·${m[2].replace(/[^0-9a-z]/gi, "").slice(0, 4)}`;
}

// ------------------------------------------------------------------------------------------
// Fingerprints for UI-side job keys
// ------------------------------------------------------------------------------------------

export function hashString(s) {
  let h1 = 0x811c9dc5, h2 = 0x5bd1e995;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    h1 = Math.imul(h1 ^ c, 0x01000193);
    h2 = Math.imul(h2 ^ c, 0x5bd1e995) ^ (h2 >>> 13);
  }
  return (h1 >>> 0).toString(16).padStart(8, "0") + (h2 >>> 0).toString(16).padStart(8, "0");
}

export const keyOf = (value) => hashString(P.canonicalJson(value));
