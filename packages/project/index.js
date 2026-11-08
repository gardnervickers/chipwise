/** Editable Chipwise intent. Generated meshes, jobs, and toolpaths never belong here. */
export const SCHEMA_VERSION = 1;
const COLLECTIONS = ["features", "regions", "setups", "operations"];
const DOCUMENT_KEYS = new Set(["schemaVersion", "id", "revision", "source", "units", "frame", "snapshots", "values", ...COLLECTIONS]);
const GENERATED_FIELDS = new Set(["mesh", "triangles", "positions", "normals", "indices", "surface_error_mm", "toolpath", "toolpaths", "gcode", "generated", "results", "processed"]);
const DERIVED_OPERATION_FIELDS = new Set(["positions", "indices", "surface_error_mm"]);
const own = (value, key) => Object.prototype.hasOwnProperty.call(value, key);
const copy = (value) => structuredClone(value);
let sequence = 0;

export function newId(prefix = "id") {
  const token = globalThis.crypto?.randomUUID?.() ?? `${Date.now().toString(36)}-${(++sequence).toString(36)}-${Math.random().toString(36).slice(2)}`;
  return `${prefix}-${token}`;
}

export function identityFrame() {
  return { origin: [0, 0, 0], xAxis: [1, 0, 0], yAxis: [0, 1, 0], zAxis: [0, 0, 1] };
}

/** Work-coordinate basis vectors expressed in model coordinates. */
export function frameFromPlannerSetup(setup) {
  if (!setup.rotation || !setup.origin_model) return identityFrame();
  const frame = { origin: [...setup.origin_model], xAxis: [...setup.rotation[0]], yAxis: [...setup.rotation[1]], zAxis: [...setup.rotation[2]] };
  validateFrame(frame, "setup.frame");
  return frame;
}

export function createProject({ id = newId("project"), source, snapshots } = {}) {
  const document = {
    schemaVersion: SCHEMA_VERSION, id, revision: 0,
    source: { filename: "", contentHash: "", selectedPart: null, ...copy(source ?? {}) },
    units: "mm", frame: identityFrame(),
    snapshots: { profiles: [], tools: [], material: null, ...copy(snapshots ?? {}) }, values: {},
    features: [], regions: [], setups: [], operations: [],
  };
  validateProject(document);
  return document;
}

export function createGeometryReference(source, options = {}) {
  const { entityKeys = [], signature = null, selection = "automatic", definition = null } = options;
  return {
    sourceHash: source.contentHash, partId: source.selectedPart,
    entityKeys: [...entityKeys], signature, selection, definition: copy(definition),
    resolution: { status: "resolved", sourceHash: source.contentHash, partId: source.selectedPart, entityKeys: [...entityKeys], candidates: [] },
  };
}

function baseEntity(prefix, options) {
  return {
    id: options.id ?? newId(prefix), origin: options.origin ?? "manual",
    sourceKey: options.sourceKey ?? null, detectionStatus: options.detectionStatus ?? "current",
    values: copy(options.values ?? {}),
  };
}

export function createFeature(options = {}) {
  return { ...baseEntity("feature", options), geometry: copy(options.geometry ?? null) };
}

export function createRegion(options = {}) {
  return { ...baseEntity("region", options), featureIds: [...(options.featureIds ?? [])], geometry: copy(options.geometry ?? null) };
}

export function createSetup(options = {}) {
  const entity = baseEntity("setup", options);
  return { ...entity, frame: copy(options.frame ?? frameFromPlannerSetup(options.automatic ?? resolvedValues(entity))), fixtures: copy(options.fixtures ?? []) };
}

/** Box full extents and centered pose, expressed in the setup's work coordinates. */
export function createFixture({ id = newId("fixture"), name = id, role = "fixture", size, frame = identityFrame() } = {}) {
  const fixture = { id, name, role, shape: { kind: "box", size: copy(size) }, frame: copy(frame) };
  validateFixture(fixture);
  return fixture;
}

export function createOperation(options = {}) {
  return {
    ...baseEntity("operation", options), setupId: options.setupId ?? null,
    featureIds: [...(options.featureIds ?? [])], regionIds: [...(options.regionIds ?? [])],
    enabled: options.enabled ?? true,
  };
}

/** Null is an explicit value; absence is represented by a missing layer. */
export function effectiveValue(entity, field) {
  const layers = entity.values[field];
  if (!layers) return null;
  for (const origin of ["user", "tool", "auto"]) {
    if (own(layers, origin)) return { value: copy(layers[origin]), origin };
  }
  return null;
}

export function resolvedValues(entity) {
  return Object.fromEntries(Object.keys(entity.values).flatMap((field) => {
    const resolved = effectiveValue(entity, field);
    return resolved ? [[field, resolved.value]] : [];
  }));
}

export function fieldOrigins(entity) {
  return Object.fromEntries(Object.keys(entity.values).flatMap((field) => {
    const resolved = effectiveValue(entity, field);
    return resolved ? [[field, resolved.origin]] : [];
  }));
}

function validateValues(entity, path) {
  assert(entity.values && !Array.isArray(entity.values) && typeof entity.values === "object", `${path}.values must be an object`);
  for (const [field, layers] of Object.entries(entity.values)) {
    assert(!GENERATED_FIELDS.has(field), `${path}.values.${field} is generated output, not project intent`);
    assert(layers && !Array.isArray(layers) && typeof layers === "object" && Object.keys(layers).every((key) => ["auto", "tool", "user"].includes(key)), `${path}.values.${field} has invalid origins`);
  }
}

/** These helpers mutate an entity inside ProjectStore.transact(). */
export function setOverride(entity, field, value, origin = "user") {
  if (!["user", "tool"].includes(origin)) throw new Error("Overrides must have user or tool origin");
  assertJson(value, `values.${field}.${origin}`);
  if (!own(entity.values, field)) Object.defineProperty(entity.values, field, { value: {}, enumerable: true, configurable: true, writable: true });
  entity.values[field][origin] = copy(value);
}

export function clearOverride(entity, field, origin = "user") {
  if (!["user", "tool"].includes(origin)) throw new Error("Overrides must have user or tool origin");
  if (entity.values[field]) delete entity.values[field][origin];
}

export function resetOverride(entity, field) {
  clearOverride(entity, field, "user");
  clearOverride(entity, field, "tool");
}

export function setManualGeometry(entity, geometry) {
  entity.geometry = { ...copy(geometry), selection: "manual" };
}

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

function assertJson(value, path, seen = new Set()) {
  if (value === null || typeof value === "string" || typeof value === "boolean") return;
  if (typeof value === "number") {
    assert(Number.isFinite(value), `${path} must contain finite JSON numbers`);
    return;
  }
  assert(typeof value === "object" && value !== undefined, `${path} must be JSON`);
  assert(!seen.has(value), `${path} must not be cyclic`);
  assert(Array.isArray(value) || Object.getPrototypeOf(value) === Object.prototype || Object.getPrototypeOf(value) === null, `${path} must be plain JSON`);
  seen.add(value);
  for (const [key, child] of Object.entries(value)) assertJson(child, `${path}.${key}`, seen);
  seen.delete(value);
}

function validateFrame(frame, path) {
  assert(frame && Object.keys(frame).every((key) => ["origin", "xAxis", "yAxis", "zAxis"].includes(key)), `${path} has unknown frame fields`);
  for (const key of ["origin", "xAxis", "yAxis", "zAxis"]) {
    assert(Array.isArray(frame?.[key]) && frame[key].length === 3 && frame[key].every(Number.isFinite), `${path}.${key} must be a finite millimeter vector`);
  }
  const dot = (a, b) => a.reduce((sum, n, i) => sum + n * b[i], 0);
  const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
  const { xAxis: x, yAxis: y, zAxis: z } = frame;
  assert([x, y, z].every((axis) => Math.abs(dot(axis, axis) - 1) < 1e-6) && [dot(x, y), dot(y, z), dot(z, x)].every((n) => Math.abs(n) < 1e-6) && dot(cross(x, y), z) > 1 - 1e-6, `${path} must be an orthonormal right-handed frame`);
}

function validateGeometry(geometry, path) {
  if (geometry === null) return;
  assert(geometry && Object.keys(geometry).every((key) => ["sourceHash", "partId", "entityKeys", "signature", "selection", "definition", "resolution"].includes(key)), `${path} has unknown geometry fields`);
  assert(typeof geometry.sourceHash === "string" && geometry.sourceHash.length > 0, `${path}.sourceHash is required`);
  assert(geometry.partId === null || typeof geometry.partId === "string", `${path}.partId must be a string or null`);
  assert(Array.isArray(geometry.entityKeys) && geometry.entityKeys.every((key) => typeof key === "string"), `${path}.entityKeys must be strings`);
  assert(geometry.signature === null || typeof geometry.signature === "string", `${path}.signature must be a string or null`);
  assert(["automatic", "manual"].includes(geometry.selection), `${path}.selection is invalid`);
  assert(["resolved", "missing", "ambiguous"].includes(geometry.resolution?.status), `${path}.resolution is invalid`);
  assert(Object.keys(geometry.resolution).every((key) => ["status", "sourceHash", "partId", "entityKeys", "candidates"].includes(key)), `${path}.resolution has unknown binding fields`);
  assert(typeof geometry.resolution.sourceHash === "string" && geometry.resolution.sourceHash.length > 0, `${path}.resolution.sourceHash is required`);
  assert(geometry.resolution.partId === null || typeof geometry.resolution.partId === "string", `${path}.resolution.partId is invalid`);
  assert(Array.isArray(geometry.resolution.entityKeys) && geometry.resolution.entityKeys.every((key) => typeof key === "string"), `${path}.resolution.entityKeys must be strings`);
  assert(Array.isArray(geometry.resolution.candidates) && geometry.resolution.candidates.every((key) => typeof key === "string"), `${path}.resolution.candidates must be strings`);
}

function validateFixture(fixture) {
  assert(fixture && Object.keys(fixture).every((key) => ["id", "name", "role", "shape", "frame"].includes(key)), "Fixture has unknown fields");
  assert(typeof fixture.id === "string" && /^[A-Za-z0-9][A-Za-z0-9_.:-]*$/.test(fixture.id), "Fixture requires a durable ASCII id");
  assert(typeof fixture.name === "string" && ["jaw", "body", "fixture"].includes(fixture.role), `${fixture.id} requires a name and fixture role`);
  assert(fixture.shape?.kind === "box" && Array.isArray(fixture.shape.size) && fixture.shape.size.length === 3 && fixture.shape.size.every((dimension) => Number.isFinite(dimension) && dimension > 0), `${fixture.id} box requires three positive millimeter dimensions`);
  assert(Object.keys(fixture.shape).every((key) => ["kind", "size"].includes(key)), `${fixture.id} has unknown box fields`);
  validateFrame(fixture.frame, `${fixture.id}.frame`);
}

function supportedFixtureFrame(frame) {
  return Math.abs(frame.zAxis[0]) < 1e-6 && Math.abs(frame.zAxis[1]) < 1e-6 && Math.abs(Math.abs(frame.zAxis[2]) - 1) < 1e-6;
}

/** Saving unresolved references is allowed; generating their enabled operations is not. */
export function validateProject(document) {
  assertJson(document, "project");
  assert(document?.schemaVersion === SCHEMA_VERSION, `Unsupported project schema version: ${document?.schemaVersion}`);
  assert(Object.keys(document).every((key) => DOCUMENT_KEYS.has(key)), "Project contains non-authoritative fields");
  assert(typeof document.id === "string" && document.id.length > 0, "Project id is required");
  assert(Number.isSafeInteger(document.revision) && document.revision >= 0, "Project revision must be a nonnegative safe integer");
  assert(document.units === "mm", "Project coordinates must use millimeters");
  assert(typeof document.source?.filename === "string" && typeof document.source?.contentHash === "string" && document.source.contentHash.length > 0, "Source filename and contentHash are required");
  assert(Object.keys(document.source).every((key) => ["filename", "contentHash", "selectedPart"].includes(key)), "Source has unknown identity fields");
  assert(document.source.selectedPart === null || typeof document.source.selectedPart === "string", "Source selectedPart must be a string or null");
  validateFrame(document.frame, "frame");
  validateValues(document, "project");
  assert(Array.isArray(document.snapshots?.profiles) && Array.isArray(document.snapshots?.tools) && own(document.snapshots, "material"), "Profile, tool, and material snapshots are required");
  assert(Object.keys(document.snapshots).every((key) => ["profiles", "tools", "material"].includes(key)), "Snapshots have unknown fields");
  const ids = new Set();
  for (const collection of COLLECTIONS) {
    assert(Array.isArray(document[collection]), `${collection} must be an array`);
    for (const entity of document[collection]) {
      const fields = { features: ["geometry"], regions: ["geometry", "featureIds"], setups: ["frame", "fixtures"], operations: ["setupId", "featureIds", "regionIds", "enabled"] }[collection];
      assert(Object.keys(entity).every((key) => ["id", "origin", "sourceKey", "detectionStatus", "values", ...fields].includes(key)), `${collection} contains non-authoritative entity fields`);
      assert(typeof entity.id === "string" && entity.id.length > 0 && !ids.has(entity.id), `Duplicate or missing durable entity id: ${entity.id}`);
      ids.add(entity.id);
      assert(["manual", "detected"].includes(entity.origin), `${entity.id}.origin is invalid`);
      assert(entity.sourceKey === null || typeof entity.sourceKey === "string", `${entity.id}.sourceKey is invalid`);
      assert(["current", "missing", "ambiguous"].includes(entity.detectionStatus), `${entity.id}.detectionStatus is invalid`);
      validateValues(entity, entity.id);
      if (collection === "features" || collection === "regions") validateGeometry(entity.geometry, `${entity.id}.geometry`);
      if (collection === "setups") {
        validateFrame(entity.frame, `${entity.id}.frame`);
        assert(Array.isArray(entity.fixtures), `${entity.id}.fixtures must be an array`);
        for (const fixture of entity.fixtures) {
          validateFixture(fixture);
          assert(!ids.has(fixture.id), `Duplicate durable fixture id: ${fixture.id}`);
          ids.add(fixture.id);
        }
      }
    }
  }
  for (const entity of [...document.regions, ...document.operations]) {
    assert(Array.isArray(entity.featureIds) && entity.featureIds.every((id) => typeof id === "string" && id.length > 0), `${entity.id} has invalid feature references`);
    assert(new Set(entity.featureIds).size === entity.featureIds.length, `${entity.id} contains duplicate feature references`);
  }
  for (const operation of document.operations) {
    assert(operation.setupId === null || (typeof operation.setupId === "string" && operation.setupId.length > 0), `${operation.id} has an invalid setup reference`);
    assert(Array.isArray(operation.regionIds) && operation.regionIds.every((id) => typeof id === "string" && id.length > 0), `${operation.id} has invalid region references`);
    assert(new Set(operation.regionIds).size === operation.regionIds.length, `${operation.id} contains duplicate region references`);
    assert(typeof operation.enabled === "boolean", `${operation.id}.enabled must be boolean`);
  }
  return document;
}

function normalizeGeometrySource(document) {
  for (const entity of [...document.features, ...document.regions]) {
    const geometry = entity.geometry;
    if (geometry && (geometry.resolution.sourceHash !== document.source.contentHash || geometry.resolution.partId !== document.source.selectedPart)) {
      geometry.resolution.status = "missing";
      geometry.resolution.entityKeys = [];
      geometry.resolution.candidates = [];
    }
  }
}

/** v0 was the same intent shape, with source.hash rather than source.contentHash. */
export function migrateProject(input) {
  const document = copy(input);
  assert(document && [0, SCHEMA_VERSION].includes(document.schemaVersion), `Unsupported project schema version: ${document?.schemaVersion}`);
  if (document.schemaVersion === 0) {
    document.source.contentHash = document.source.contentHash ?? document.source.hash;
    delete document.source.hash;
    document.schemaVersion = 1;
    document.values ??= {};
    for (const collection of COLLECTIONS) {
      for (const entity of document[collection] ?? []) {
        entity.detectionStatus ??= "current";
        if (entity.geometry) {
          entity.geometry.resolution.sourceHash ??= entity.geometry.sourceHash;
          entity.geometry.resolution.partId ??= entity.geometry.partId;
        }
      }
    }
  }
  // The initial v1 editor made the scene optional; absence means no fixtures
  // were supplied, never that a fixture check proved clearance.
  for (const setup of document.setups ?? []) setup.fixtures ??= [];
  validateProject(document);
  normalizeGeometrySource(document);
  return document;
}

export function openProject(json) {
  return migrateProject(typeof json === "string" ? JSON.parse(json) : json);
}

export function serializeProject(document, space = 2) {
  validateProject(document);
  return JSON.stringify(document, null, space);
}

export function canonicalJson(value) {
  if (value === null || typeof value !== "object") return JSON.stringify(value);
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(",")}]`;
  return `{${Object.keys(value).sort().map((key) => `${JSON.stringify(key)}:${canonicalJson(value[key])}`).join(",")}}`;
}

function fingerprintText(value) {
  if (typeof value === "number") {
    const bytes = new DataView(new ArrayBuffer(8));
    bytes.setFloat64(0, value === 0 ? 0 : value);
    return `n${bytes.getBigUint64(0).toString(16).padStart(16, "0")}`;
  }
  if (value === null || typeof value !== "object") return JSON.stringify(value);
  if (Array.isArray(value)) return `[${value.map(fingerprintText).join(",")}]`;
  return `{${Object.keys(value).sort().map((key) => `${JSON.stringify(key)}:${fingerprintText(value[key])}`).join(",")}}`;
}

/** Deterministic invalidation checksum, not a cryptographic source-content hash. */
export function projectFingerprint(document) {
  validateProject(document);
  const { id, revision, ...semantic } = document;
  // Float bit tokens avoid JavaScript/Rust differences such as 1 vs 1.0.
  const bytes = new TextEncoder().encode(fingerprintText(semantic));
  let hash = 14695981039346656037n;
  for (const byte of bytes) hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 1099511628211n);
  return `fnv1a64:${hash.toString(16).padStart(16, "0")}`;
}

function unavailableGeometry(entity, document) {
  if (entity.detectionStatus !== "current") return entity.detectionStatus;
  const reference = entity.geometry;
  if (!reference) return "missing geometry";
  if (reference.resolution.sourceHash !== document.source.contentHash || reference.resolution.partId !== document.source.selectedPart) return "missing source geometry";
  return reference.resolution.status === "resolved" ? null : reference.resolution.status;
}

export function generationIssues(document) {
  validateProject(document);
  const issues = [];
  const features = new Map(document.features.map((entity) => [entity.id, entity]));
  const regions = new Map(document.regions.map((entity) => [entity.id, entity]));
  const setups = new Map(document.setups.map((entity) => [entity.id, entity]));
  for (const operation of document.operations.filter((entity) => entity.enabled)) {
    if (operation.detectionStatus !== "current") issues.push({ operationId: operation.id, entityId: operation.id, reason: operation.detectionStatus });
    if (!operation.setupId || setups.get(operation.setupId)?.detectionStatus !== "current") issues.push({ operationId: operation.id, entityId: operation.setupId, reason: "missing setup" });
    for (const fixture of setups.get(operation.setupId)?.fixtures ?? []) {
      if (!supportedFixtureFrame(fixture.frame)) issues.push({ operationId: operation.id, entityId: fixture.id, reason: "unsupported tilted fixture" });
    }
    const targets = [...operation.featureIds.map((id) => [id, features.get(id)]), ...operation.regionIds.flatMap((id) => {
      const region = regions.get(id);
      return [[id, region], ...(region?.featureIds ?? []).map((featureId) => [featureId, features.get(featureId)])];
    })];
    for (const [entityId, target] of targets) {
      const reason = target ? unavailableGeometry(target, document) : "missing target";
      if (reason) issues.push({ operationId: operation.id, entityId, reason });
    }
  }
  return issues;
}

export function assertReadyToGenerate(document) {
  const issues = generationIssues(document);
  assert(issues.length === 0, `Enabled operations have unresolved targets: ${issues.map((issue) => `${issue.operationId}/${issue.entityId}: ${issue.reason}`).join("; ")}`);
  return document;
}

/** Array order is authoritative: setup order, then operation order within a setup. */
export function resolvedPlan(document, { featureBindings = {}, operationInputs = {}, planMetadata = {}, inputStamp = null } = {}) {
  assertReadyToGenerate(document);
  for (const [featureId, keys] of Object.entries(featureBindings)) {
    assert(document.features.some((feature) => feature.id === featureId), `Derived binding references unknown feature ${featureId}`);
    assert(Array.isArray(keys) && keys.every((key) => typeof key === "string" && key.length > 0), `Derived binding for ${featureId} must be an array of source geometry keys`);
  }
  if (Object.keys(operationInputs).length || Object.keys(featureBindings).length || Object.keys(planMetadata).length) {
    assert(inputStamp?.projectId === document.id && inputStamp?.projectRevision === document.revision && inputStamp?.sourceHash === document.source.contentHash && inputStamp?.projectFingerprint === projectFingerprint(document), "Derived geometry does not match current project/source/part revision");
  }
  for (const [operationId, fields] of Object.entries(operationInputs)) {
      assert(document.operations.some((operation) => operation.id === operationId), `Derived geometry references unknown operation ${operationId}`);
      assert(fields && typeof fields === "object" && Object.keys(fields).every((key) => DERIVED_OPERATION_FIELDS.has(key)), `Derived inputs for ${operationId} may contain only positions, indices, and surface_error_mm`);
  }
  const features = new Map(document.features.map((feature) => [feature.id, feature]));
  const regionById = new Map(document.regions.map((region) => [region.id, region]));
  const binding = (id) => featureBindings[id] ?? features.get(id).geometry.resolution.entityKeys;
  const resolvedFeature = (feature) => ({ ...resolvedValues(feature), id: feature.id, sourceKey: feature.sourceKey, fieldOrigins: fieldOrigins(feature), geometry: copy(feature.geometry) });
  const resolvedRegion = (region) => ({ ...resolvedValues(region), id: region.id, featureIds: [...region.featureIds], fieldOrigins: fieldOrigins(region), geometry: copy(region.geometry) });
  const targetIds = (operation) => [...new Set([...operation.featureIds, ...operation.regionIds.flatMap((id) => regionById.get(id).featureIds)])];
  return {
    version: 1, covered_by_roughing: [], skipped: [], warnings: [],
    ...copy(planMetadata), ...resolvedValues(document), format: "specify-cam-plan", units: "mm",
    source: copy(document.source), frame: copy(document.frame),
    features: document.features.map(resolvedFeature),
    regions: document.regions.map(resolvedRegion),
    setups: document.setups.map((setup) => ({
      ...resolvedValues(setup), id: setup.id, frame: copy(setup.frame), fixtures: copy(setup.fixtures),
      operations: document.operations.filter((operation) => operation.enabled && operation.setupId === setup.id).map((operation) => ({
        ...copy(operationInputs[operation.id] ?? {}), ...resolvedValues(operation), id: operation.id,
        fieldOrigins: fieldOrigins(operation),
        featureIds: [...operation.featureIds],
        features: [...new Set(targetIds(operation).flatMap(binding))],
        featureDefinitions: targetIds(operation).map((id) => resolvedFeature(features.get(id))),
        regionIds: [...operation.regionIds], regions: operation.regionIds.map((id) => resolvedRegion(regionById.get(id))),
      })),
    })),
  };
}

function updateAutomatic(entity, automatic) {
  for (const layers of Object.values(entity.values)) delete layers.auto;
  for (const [field, value] of Object.entries(automatic ?? {})) {
    if (!own(entity.values, field)) Object.defineProperty(entity.values, field, { value: {}, enumerable: true, configurable: true, writable: true });
    entity.values[field].auto = copy(value);
  }
}

function referenceMatches(reference, candidate) {
  const other = candidate.geometry;
  if (!other) return false;
  if (reference.signature && reference.signature === other.signature) return true;
  return reference.sourceHash === other.sourceHash && reference.partId === other.partId && reference.entityKeys.length > 0 && reference.entityKeys.every((key) => other.entityKeys.includes(key));
}

function markGeometry(entity, status, matches = []) {
  if (!entity.geometry) return;
  entity.geometry.resolution = {
    sourceHash: status === "resolved" ? matches[0].geometry.sourceHash : entity.geometry.resolution.sourceHash,
    partId: status === "resolved" ? matches[0].geometry.partId : entity.geometry.resolution.partId,
    status, entityKeys: status === "resolved" ? [...matches[0].geometry.entityKeys] : [],
    candidates: status === "ambiguous" ? matches.map((candidate) => candidate.sourceKey) : [],
  };
}

/**
 * Apply extraction/planning candidates to a transaction draft. Candidate ids may be
 * transient; sourceKey must describe stable geometry/intent rather than row order.
 * Unmatched intent is retained and marked missing, so failures cannot erase edits.
 */
export function reconcileDetection(document, detection) {
  if (own(detection, "automatic")) updateAutomatic(document, detection.automatic);
  const idMaps = Object.fromEntries(COLLECTIONS.map((name) => [name, new Map()]));
  const adopted = new Set();
  for (const collection of COLLECTIONS) {
    if (!own(detection, collection)) continue;
    const candidates = copy(detection[collection]);
    assert(Array.isArray(candidates), `Detection ${collection} must be an array`);
    for (const candidate of candidates) {
      assert(typeof candidate.sourceKey === "string" && candidate.sourceKey.length > 0, "Detection candidates require stable sourceKey");
      if (candidate.geometry) {
        candidate.geometry = { ...createGeometryReference(document.source), ...candidate.geometry };
        candidate.geometry.resolution = { status: "resolved", sourceHash: candidate.geometry.sourceHash, partId: candidate.geometry.partId, entityKeys: [...candidate.geometry.entityKeys], candidates: [] };
      }
    }
    const existing = document[collection].filter((entity) => entity.origin === "detected");
    const matches = new Map(existing.map((entity) => {
      let found = candidates.filter((candidate) => candidate.sourceKey === entity.sourceKey);
      if (!found.length && entity.geometry?.signature) found = candidates.filter((candidate) => candidate.geometry?.signature === entity.geometry.signature);
      return [entity, found];
    }));
    const claimed = new Set();
    for (const entity of existing) {
      const found = matches.get(entity);
      if (found.length === 1 && [...matches.values()].filter((items) => items.includes(found[0])).length === 1) {
        const candidate = found[0];
        claimed.add(candidate);
        idMaps[collection].set(candidate.id ?? candidate.sourceKey, entity.id);
        idMaps[collection].set(candidate.sourceKey, entity.id);
        updateAutomatic(entity, candidate.automatic);
        entity.sourceKey = candidate.sourceKey;
        entity.detectionStatus = "current";
        if (candidate.geometry && entity.geometry?.selection !== "manual") entity.geometry = copy(candidate.geometry);
        // Relations, setup frames, and enablement are editable intent after the
        // first adoption, rather than another generated operation ordering.
      } else {
        entity.detectionStatus = found.length ? "ambiguous" : "missing";
        found.forEach((candidate) => claimed.add(candidate));
        for (const candidate of found) {
          if ([...matches.values()].filter((items) => items.includes(candidate)).length === 1) {
            idMaps[collection].set(candidate.id ?? candidate.sourceKey, entity.id);
            idMaps[collection].set(candidate.sourceKey, entity.id);
          }
        }
        markGeometry(entity, found.length ? "ambiguous" : "missing", found);
      }
    }
    for (const candidate of candidates.filter((item) => !claimed.has(item))) {
      const duplicates = candidates.filter((item) => item.sourceKey === candidate.sourceKey);
      if (claimed.has(candidate)) continue;
      duplicates.forEach((item) => claimed.add(item));
      const options = { ...candidate, id: newId(collection.slice(0, -1)), origin: "detected", values: {}, detectionStatus: duplicates.length > 1 ? "ambiguous" : "current" };
      const entity = ({ features: createFeature, regions: createRegion, setups: createSetup, operations: createOperation })[collection](options);
      updateAutomatic(entity, candidate.automatic);
      if (duplicates.length > 1) markGeometry(entity, "ambiguous", duplicates);
      document[collection].push(entity);
      adopted.add(entity);
      for (const duplicate of duplicates) {
        idMaps[collection].set(duplicate.id ?? duplicate.sourceKey, entity.id);
        idMaps[collection].set(duplicate.sourceKey, entity.id);
      }
    }
    for (const entity of document[collection].filter((item) => item.geometry?.selection === "manual")) {
      // Authored polygons/regions are valid without a recognized detector feature.
      // Selected source faces still require an unambiguous current binding.
      if (entity.geometry.definition !== null) {
        entity.detectionStatus = "current";
        continue;
      }
      const found = candidates.filter((candidate) => referenceMatches(entity.geometry, candidate));
      markGeometry(entity, found.length === 1 ? "resolved" : found.length ? "ambiguous" : "missing", found);
    }
  }
  // Candidate relationships may refer to extraction ids or stable keys. Existing
  // durable references remain untouched if no new candidate mapping exists.
  for (const entity of [...document.regions, ...document.operations]) {
    if (adopted.has(entity)) entity.featureIds = [...new Set(entity.featureIds.map((id) => idMaps.features.get(id) ?? id))];
  }
  for (const operation of document.operations) {
    if (adopted.has(operation)) {
      operation.regionIds = [...new Set(operation.regionIds.map((id) => idMaps.regions.get(id) ?? id))];
      operation.setupId = idMaps.setups.get(operation.setupId) ?? operation.setupId;
    }
    const covered = operation.values.coveredFeatureIds?.auto;
    if (Array.isArray(covered)) operation.values.coveredFeatureIds.auto = covered.map((id) => idMaps.features.get(id) ?? id);
  }
  normalizeGeometrySource(document);
  return validateProject(document);
}

function freeze(value) {
  // Generated geometry can contain typed buffers; its cloned views are separate
  // from authoring JSON and JavaScript cannot freeze nonempty typed arrays.
  if (ArrayBuffer.isView(value) || value instanceof ArrayBuffer) return value;
  if (value && typeof value === "object") {
    Object.freeze(value);
    Object.values(value).forEach(freeze);
  }
  return value;
}

/** Single writer with atomic edits and session-scoped asynchronous result stamps. */
export class ProjectStore {
  #document;
  #undo = [];
  #redo = [];
  #active = null;
  #generated = null;
  #listeners = new Set();

  constructor(document) {
    this.#document = freeze(openProject(document));
  }
  static open(json) { return new ProjectStore(openProject(json)); }
  get document() { return this.#document; }
  get revision() { return this.#document.revision; }
  get fingerprint() { return projectFingerprint(this.#document); }
  get canUndo() { return this.#undo.length > 0; }
  get canRedo() { return this.#redo.length > 0; }
  get generated() { return this.#generated; }
  subscribe(listener) { this.#listeners.add(listener); return () => this.#listeners.delete(listener); }
  #notify() { for (const listener of this.#listeners) listener(this); }
  #replace(document) {
    document.revision = this.revision + 1;
    normalizeGeometrySource(document);
    validateProject(document);
    this.#document = freeze(document);
    this.#active = null;
    this.#generated = null;
    this.#notify();
  }
  transact(label, edit) {
    const draft = copy(this.#document);
    const returned = edit(draft);
    assert(!(returned && typeof returned.then === "function"), "Project transactions must be synchronous");
    assert(draft.id === this.#document.id, "A transaction cannot replace project identity");
    draft.revision = this.revision;
    normalizeGeometrySource(draft);
    validateProject(draft);
    if (canonicalJson(draft) === canonicalJson(this.#document)) return false;
    assert(this.revision < Number.MAX_SAFE_INTEGER, "Project revision is exhausted");
    this.#undo.push({ label, document: copy(this.#document) });
    this.#redo = [];
    this.#replace(draft);
    return true;
  }
  undo() {
    if (!this.canUndo) return false;
    assert(this.revision < Number.MAX_SAFE_INTEGER, "Project revision is exhausted");
    const entry = this.#undo.pop();
    this.#redo.push({ label: entry.label, document: copy(this.#document) });
    this.#replace(copy(entry.document));
    return true;
  }
  redo() {
    if (!this.canRedo) return false;
    assert(this.revision < Number.MAX_SAFE_INTEGER, "Project revision is exhausted");
    const entry = this.#redo.pop();
    this.#undo.push({ label: entry.label, document: copy(this.#document) });
    this.#replace(copy(entry.document));
    return true;
  }
  save(space = 2) { return serializeProject(this.#document, space); }
  reopen(json) {
    const document = openProject(json);
    document.revision = Math.max(this.revision + 1, document.revision);
    validateProject(document);
    this.#document = freeze(document);
    this.#undo = [];
    this.#redo = [];
    this.#active = null;
    this.#generated = null;
    this.#notify();
  }
  beginGeneration(requestId = newId("request")) {
    assert(typeof requestId === "string" && requestId.length > 0, "Generation requestId must be a nonempty string");
    this.#active = freeze({
      requestId, generationId: newId("generation"), projectId: this.#document.id,
      projectRevision: this.revision, projectFingerprint: this.fingerprint,
      sourceHash: this.#document.source.contentHash,
    });
    this.#generated = null;
    this.#notify();
    return this.#active;
  }
  invalidateGeneration() { this.#active = null; this.#generated = null; this.#notify(); }
  acceptGeneration(stamp, outcome) {
    if (!this.#active || !stamp || Object.keys(this.#active).some((key) => stamp[key] !== this.#active[key])) return false;
    if (this.#active.projectRevision !== this.revision || this.#active.projectFingerprint !== this.fingerprint) return false;
    assert(["success", "failure"].includes(outcome?.status), "Generation outcome must be success or failure");
    this.#generated = freeze({ stamp: copy(this.#active), outcome: copy(outcome) });
    this.#active = null;
    this.#notify();
    return true;
  }
}
