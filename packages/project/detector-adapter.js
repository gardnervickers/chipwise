/** The small handoff from one immutable detector plan to editable project intent. */
import {
  ProjectStore, canonicalJson, createGeometryReference, createProject,
  effectiveValue, frameFromPlannerSetup, reconcileDetection, resolvedPlan,
} from "./index.js";
import { fixturesForSetup } from "./sample-vise.js";

const copy = (value) => structuredClone(value);
const geometryFields = new Set(["positions", "indices", "surface_error_mm"]);
const transientFields = new Set(["id", "features", "featureIds", "regionIds", "regions", "featureDefinitions", "fieldOrigins", "sourceKey", "enabled"]);
function require(condition, message) { if (!condition) throw new Error(message); }
const hashText = (value) => String(value ?? "").replace(/^sha256:/i, "").toLowerCase();

function stableKey(prefix, value) {
  let hash = 14695981039346656037n;
  for (const byte of new TextEncoder().encode(canonicalJson(value))) hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 1099511628211n);
  return `${prefix}:${hash.toString(16).padStart(16, "0")}`;
}

function geometryIdentity(value) {
  if (Array.isArray(value)) return value.map(geometryIdentity);
  if (value && typeof value === "object") return Object.fromEntries(Object.entries(value).filter(([key]) => !["id", "feature", "faces", "face", "body", "index"].includes(key)).map(([key, child]) => [key, geometryIdentity(child)]));
  return value;
}

function verifySource(document, analysis, plan, sample) {
  const binding = analysis?.binding;
  require(binding && typeof binding.source_sha256 === "string" && binding.part !== undefined, "Detection requires explicit source hash and selected part binding");
  require(hashText(document.source.contentHash) === hashText(binding.source_sha256), "Detection source hash differs from the project STEP bytes");
  require(document.source.selectedPart === String(binding.part), "Detection selected part differs from the project");
  require(plan?.format === "specify-cam-plan" && plan.units === "mm" && Array.isArray(plan.setups), "Detection requires a millimeter specify-cam-plan");
  require(hashText(plan.source?.source_sha256) === hashText(binding.source_sha256) && String(plan.source?.part) === String(binding.part), "Detector plan belongs to a different source file or selected part");
  require(plan.part && typeof plan.part === "object", "Detector plan requires part bounds");
  if (sample) {
    require(sample.units === "mm" && hashText(sample.source?.sha256) === hashText(binding.source_sha256), "Sample scene belongs to a different source file or units");
    require(sample.setup && plan.setups.some((setup) => setup.id === sample.setup.id), "Sample scene has no matching detector setup");
  }
}

function detectorCandidates(document, { analysis, plan, sample }) {
  verifySource(document, analysis, plan, sample);
  const features = (analysis.features ?? []).map((feature, index) => {
    require(typeof feature.family === "string" && feature.record && typeof feature.record === "object", "Detector feature requires a family and geometric record");
    const legacyId = feature.id;
    require(typeof legacyId === "string" && legacyId.length, "Detector feature needs its explicit source geometry id");
    const signature = stableKey("feature", { part: document.source.selectedPart, family: feature.family, record: geometryIdentity(feature.record) });
    const automatic = { kind: feature.family, record: copy(feature.record) };
    for (const field of ["diameter", "radius", "depth"]) if (Object.hasOwn(feature.record, field)) automatic[field] = copy(feature.record[field]);
    return { id: legacyId, sourceKey: signature, geometry: createGeometryReference(document.source, { entityKeys: [legacyId], signature }), automatic };
  });
  const byLegacy = new Map(features.map((feature) => [feature.id, feature]));
  const setups = [];
  const operations = [];
  const geometry = [];
  for (const setup of plan.setups) {
    require(typeof setup.id === "string" && setup.id.length && Array.isArray(setup.operations), "Detector setup needs an id and operations");
    const setupKey = `setup:${setup.id}`;
    const automatic = Object.fromEntries(Object.entries(setup).filter(([key]) => !["id", "operations", "fixtures", "frame"].includes(key)).map(([key, value]) => [key, copy(value)]));
    automatic.name ??= setup.id;
    const selectedSample = sample?.setup.id === setup.id ? sample.setup : null;
    if (selectedSample) {
      for (const field of ["stock", "rotation", "origin_model"]) require(canonicalJson(selectedSample[field]) === canonicalJson(setup[field]), `Sample ${field} differs from detector geometry; regenerate for that setup`);
    }
    const frame = frameFromPlannerSetup(setup);
    setups.push({ id: setup.id, sourceKey: setupKey, automatic, frame, fixtures: selectedSample ? fixturesForSetup(selectedSample) : copy(setup.fixtures ?? []) });
    for (const operation of setup.operations) {
      require(typeof operation.kind === "string" && operation.kind.length && !Object.hasOwn(operation, "featureDefinitions") && !Object.hasOwn(operation, "featureIds"), "Only fresh detector candidates may be adopted; generated authoring plans remain derived outcomes");
      const featureRefs = operation.features ?? [];
      require(Array.isArray(featureRefs) && featureRefs.every((id) => byLegacy.has(id)), "Detector operation references an unknown extracted feature");
      const sourceKey = stableKey("operation", { setup: setupKey, kind: operation.kind, features: featureRefs.map((id) => byLegacy.get(id).sourceKey).sort(), key: operation.sourceKey ?? null });
      const fields = Object.fromEntries(Object.entries(operation).filter(([key]) => !geometryFields.has(key) && !transientFields.has(key)).map(([key, value]) => [key, copy(value)]));
      fields.kind = operation.kind;
      const derived = Object.fromEntries(Object.entries(operation).filter(([key]) => geometryFields.has(key)).map(([key, value]) => [key, copy(value)]));
      operations.push({ id: operation.id ?? sourceKey, sourceKey, setupId: setup.id, featureIds: [...featureRefs], regionIds: [], automatic: fields });
      geometry.push({ sourceKey, setupKey, frame: copy(frame), derived });
    }
  }
  return {
    candidates: { automatic: { part: copy(plan.part) }, features, regions: [], setups, operations },
    bindings: {
      sourceHash: document.source.contentHash, selectedPart: document.source.selectedPart,
      geometry,
      metadata: Object.fromEntries(["version", "covered_by_roughing", "skipped", "warnings"].filter((key) => Object.hasOwn(plan, key)).map((key) => [key, copy(plan[key])])),
    },
  };
}

/** Adopt candidates as one undoable edit. The returned mesh bindings are unsaved. */
export function adoptDetectedPlan(store, detection) {
  if (store.revision > 0) {
    const stamp = detection.inputStamp;
    require(stamp?.projectId === store.document.id && stamp?.projectRevision === store.revision && stamp?.projectFingerprint === store.fingerprint && stamp?.sourceHash === store.document.source.contentHash, "Detection adoption requires the current project input stamp");
  }
  const { candidates, bindings } = detectorCandidates(store.document, detection);
  store.transact("Adopt detected plan", (draft) => reconcileDetection(draft, candidates));
  return bindings;
}

export function createDetectedProject({ source, analysis, plan, library, sample = null, id } = {}) {
  require(library && Array.isArray(library.tools) && library.machine, "Detection requires an explicit immutable machine/tool library snapshot");
  const { tools, ...profile } = copy(library);
  if (sample?.fixture_clearance_mm !== undefined) profile.fixture_clearance_mm = sample.fixture_clearance_mm;
  const store = new ProjectStore(createProject({
    ...(id ? { id } : {}), source,
    snapshots: { profiles: [{ id: "cam-library", values: profile }], tools, material: copy(library.material ?? null) },
  }));
  return { store, bindings: adoptDetectedPlan(store, { analysis, plan, sample }) };
}

export function libraryFromProject(document) {
  const library = document.snapshots.profiles.find((profile) => profile.id === "cam-library");
  require(library?.values?.machine, "Project has no saved CAM library profile snapshot");
  return { ...copy(library.values), tools: copy(document.snapshots.tools) };
}

/** Bind only source- and frame-matching geometry, then resolve current intent. */
export function resolveDetectedPlan(document, bindings, inputStamp) {
  require(bindings && hashText(bindings.sourceHash) === hashText(document.source.contentHash) && bindings.selectedPart === document.source.selectedPart, "Derived detector geometry belongs to a different source or selected part");
  const operationInputs = {};
  for (const operation of document.operations.filter((operation) => operation.enabled && operation.origin === "detected")) {
    const matches = bindings.geometry.filter((binding) => binding.sourceKey === operation.sourceKey);
    require(matches.length === 1, `Operation ${operation.id} has missing or ambiguous detector geometry`);
    const binding = matches[0];
    const setup = document.setups.find((setup) => setup.id === operation.setupId);
    require(setup?.sourceKey === binding.setupKey && canonicalJson(setup.frame) === canonicalJson(binding.frame), `Operation ${operation.id} setup frame changed; regenerate geometry`);
    if (effectiveValue(operation, "kind")?.value === "roughing") require(Array.isArray(binding.derived.positions) && Array.isArray(binding.derived.indices) && Number.isFinite(binding.derived.surface_error_mm), `Operation ${operation.id} needs a fresh roughing mesh`);
    if (Object.keys(binding.derived).length) operationInputs[operation.id] = copy(binding.derived);
  }
  const byLegacy = new Map();
  for (const feature of document.features) for (const key of feature.geometry?.resolution.entityKeys ?? []) {
    if (byLegacy.has(key)) byLegacy.set(key, null); else byLegacy.set(key, feature.id);
  }
  const durable = (id) => byLegacy.get(id) ?? id;
  const planMetadata = copy(bindings.metadata);
  if (Array.isArray(planMetadata.covered_by_roughing)) planMetadata.covered_by_roughing = planMetadata.covered_by_roughing.map(durable);
  if (Array.isArray(planMetadata.skipped)) planMetadata.skipped = planMetadata.skipped.map((entry) => ({ ...entry, feature: durable(entry.feature) }));
  return resolvedPlan(document, { operationInputs, planMetadata, inputStamp });
}
