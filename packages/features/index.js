// Read-only recognition evidence over Specify's current JSON boundary. Durable
// authoring IDs and reconciliation remain owned by packages/project.
import { canonicalJson, effectiveValue } from '../project/index.js';

const copy = (value) => structuredClone(value);
const object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
const digest = (value) => String(value ?? '').replace(/^sha256:/i, '').toLowerCase();
const validId = (value) => (typeof value === 'string' && value.length > 0) || (Number.isSafeInteger(value) && value >= 0);
const idKey = (value) => `${typeof value}:${String(value)}`;
const unique = (values) => [...new Map(values.map((value) => [idKey(value), value])).values()];
const equal = (a, b) => canonicalJson(a) === canonicalJson(b);
const completeDigest = (value) => typeof value === 'string' && /^[0-9a-f]{64}$/i.test(value);

export class FeatureDataError extends Error {
  constructor(message, code = 'INVALID_RECOGNITION_DATA') { super(message); this.name = 'FeatureDataError'; this.code = code; }
}
function require(condition, message, code) { if (!condition) throw new FeatureDataError(message, code); }
function freeze(value, seen = new Set()) {
  if (!value || typeof value !== 'object' || seen.has(value)) return value;
  seen.add(value); Object.values(value).forEach((child) => freeze(child, seen));
  return Object.freeze(value);
}

function sourceBinding(binding) {
  require(object(binding) && /^[0-9a-f]{64}$/.test(digest(binding.source_sha256)), 'Recognition requires a complete source SHA-256 binding');
  require(validId(binding.part), 'Recognition requires an explicit selected source part');
  require(binding.loader_version == null || (Number.isSafeInteger(binding.loader_version) && binding.loader_version >= 0), 'Invalid declared loader version');
  require(binding.face_count == null || (Number.isSafeInteger(binding.face_count) && binding.face_count >= 0), 'Invalid declared face count');
  return { sourceHash:`sha256:${digest(binding.source_sha256)}`, partId:String(binding.part),
    loaderVersion:binding.loader_version ?? null, declaredFaceCount:binding.face_count ?? null };
}
function bindingMetadata(binding) {
  return { ...copy(binding), source_sha256:digest(binding.source_sha256), part:String(binding.part) };
}

function group(items) {
  const map = new Map();
  for (const item of items) { const key = idKey(item.id); if (!map.has(key)) map.set(key, []); map.get(key).push(item); }
  return map;
}
function lookup(items, id) {
  const found = items.filter((item) => idKey(item.id) === idKey(id));
  return { status:found.length === 1 ? 'resolved' : found.length ? 'ambiguous' : 'missing', candidates:found };
}

const FACE_ARRAYS = new Set(['faces', 'face_ids', 'defining_faces', 'constituent_faces', 'supporting_faces']);
function faceReferences(value, path = [], result = []) {
  if (Array.isArray(value)) { value.forEach((child, index) => faceReferences(child, [...path, index], result)); return result; }
  if (!object(value)) return result;
  for (const [key, child] of Object.entries(value)) {
    const at = [...path, key];
    if (FACE_ARRAYS.has(key) && Array.isArray(child)) {
      child.forEach((id, index) => { require(validId(id), `Invalid explicit source face reference at ${at.join('.')}.${index}`); result.push({ faceId:id, role:key, path:[...at, index] }); });
    } else if (key === 'face' && validId(child)) result.push({ faceId:child, role:key, path:at });
    else faceReferences(child, at, result);
  }
  return result;
}

function explicitTopology(analysis, kind, scopeKey, faceGroups, issues) {
  const source = analysis[kind];
  if (source === undefined) return { availability:'not_supplied', items:[] };
  require(Array.isArray(source), `Recognition ${kind} must be an array when supplied`);
  const items = [];
  for (const raw of source) {
    if (!object(raw) || !validId(raw.id)) { issues.push({ code:'topology_id_missing', kind, record:copy(raw) }); continue; }
    const refs = faceReferences(raw);
    const unresolved = refs.filter(({ faceId }) => faceGroups.get(idKey(faceId))?.length !== 1);
    items.push({ id:raw.id, key:canonicalJson([scopeKey, kind, raw.id]), descriptor:raw,
      origin:'extractor_topology_record', faceIds:unique(refs.map((reference) => reference.faceId)),
      references:refs, unresolvedFaceIds:unique(unresolved.map((reference) => reference.faceId)) });
  }
  const groups = group(items);
  for (const item of items) if (groups.get(idKey(item.id)).length !== 1) issues.push({ code:'duplicate_topology_id', kind, id:item.id });
  return { availability:'supplied', items };
}

/**
 * Index one immutable, explicitly source-bound extraction. Recognition records
 * and source surface descriptors are extractor assertions, not independent
 * machining/proof results. A tessellation never supplies missing analytic data.
 */
export function createFeatureCatalog({ analysis, mesh = null, extractionIdentity = null, reports = {} } = {}) {
  require(analysis?.schema === 1 && Array.isArray(analysis.faces) && Array.isArray(analysis.features), 'Expected Specify recognition schema 1 with faces and features');
  require(extractionIdentity === null || object(extractionIdentity), 'Extraction identity must be recorded data or null');
  require(object(reports), 'Recognition reports must be an object');
  const raw = copy(analysis); const binding = sourceBinding(raw.binding); const identity = copy(extractionIdentity);
  const scopeKey = canonicalJson({ binding, bindingMetadata:bindingMetadata(raw.binding), extractionIdentity:identity });
  const issues = [];
  const faces = raw.faces.map((descriptor) => {
    require(object(descriptor) && validId(descriptor.id), 'A source face needs its explicit ID; array position is not an ID');
    return { id:descriptor.id, key:canonicalJson([scopeKey, 'faces', descriptor.id]), descriptor,
      origin:'extractor_surface_descriptor', independentProof:'not_established', featureIds:[], featureReferences:[] };
  });
  const faceGroups = group(faces);
  for (const face of faces) if (faceGroups.get(idKey(face.id)).length !== 1) issues.push({ code:'duplicate_face_id', faceId:face.id });
  if (binding.declaredFaceCount !== null && binding.declaredFaceCount !== faces.length) issues.push({ code:'declared_face_count_differs', declared:binding.declaredFaceCount, supplied:faces.length });
  const features = raw.features.map((descriptor) => {
    require(object(descriptor) && typeof descriptor.id === 'string' && descriptor.id.length && typeof descriptor.family === 'string' && object(descriptor.record), 'Recognized features require explicit ID, family and full record');
    const refs = faceReferences(descriptor);
    const unresolved = refs.filter(({ faceId }) => faceGroups.get(idKey(faceId))?.length !== 1);
    const members = Array.isArray(descriptor.members) ? copy(descriptor.members) : [];
    const feature = { id:descriptor.id, family:descriptor.family, key:canonicalJson([scopeKey, 'features', descriptor.id]),
      descriptor, record:descriptor.record, origin:'extractor_recognition_record', independentProof:'not_established',
      references:refs, faceIds:unique(refs.map((reference) => reference.faceId)), members,
      unresolvedFaceIds:unique(unresolved.map((reference) => reference.faceId)) };
    unresolved.forEach((reference) => issues.push({ code:faceGroups.has(idKey(reference.faceId)) ? 'ambiguous_face_reference' : 'missing_face_reference', featureId:feature.id, ...reference }));
    return feature;
  });
  const featureGroups = group(features);
  for (const feature of features) {
    const ambiguous = featureGroups.get(idKey(feature.id)).length !== 1;
    if (ambiguous) issues.push({ code:'duplicate_feature_id', featureId:feature.id });
    for (const member of feature.members) if (typeof member !== 'string' || featureGroups.get(idKey(member))?.length !== 1) issues.push({ code:'unresolved_feature_member', featureId:feature.id, member:copy(member) });
    for (const reference of feature.references) {
      const matches = faceGroups.get(idKey(reference.faceId));
      if (matches?.length !== 1) continue;
      const face = matches[0];
      face.featureIds = unique([...face.featureIds, feature.id]);
      face.featureReferences.push({ featureId:feature.id, status:ambiguous ? 'ambiguous' : 'resolved', role:reference.role, path:reference.path });
    }
  }
  const report = (name) => Object.hasOwn(reports, name) ? { availability:'supplied', value:copy(reports[name]) }
    : Object.hasOwn(raw, name) ? { availability:'supplied', value:raw[name] } : { availability:'not_supplied', value:null };
  const suppliedReports = Object.fromEntries(['refused', 'unexplained', 'unproved'].map((name) => [name, report(name)]));
  let meshEvidence = { availability:'not_supplied', representation:'tessellated_approximation', faceMapping:'not_supplied' };
  if (mesh) {
    const meshBinding = sourceBinding(mesh.binding);
    const matching = equal(binding, meshBinding);
    meshEvidence = { availability:matching ? 'source_bound' : 'foreign_binding', representation:'tessellated_approximation',
      binding:meshBinding, format:mesh.format ?? null, version:mesh.version ?? null,
      missing:copy(mesh.missing ?? null), faceMapping:'not_inferred_from_row_order' };
    if (!matching) issues.push({ code:'mesh_source_mismatch' });
  }
  return freeze({ schemaVersion:1, binding, rawBinding:raw.binding, extractionIdentity:identity,
    bindingStrength:completeDigest(identity?.wasmSha256) && completeDigest(identity?.bindingsSha256) ? 'recorded_artifact_identity'
      : completeDigest(identity?.buildId) ? 'recorded_build_identity' : binding.loaderVersion !== null ? 'declared_loader_version_only' : 'source_identity_only',
    scopeKey, faces, features, loops:explicitTopology(raw, 'loops', scopeKey, faceGroups, issues),
    regions:explicitTopology(raw, 'regions', scopeKey, faceGroups, issues),
    sourceExistingAnnotations:copy(raw.existing ?? []), meshEvidence, reports:suppliedReports, issues,
    accounting:{ suppliedFaces:faces.length, recognizedFeatures:features.length,
      unclaimedFaceIds:faces.filter((face) => !face.featureIds.length).map((face) => face.id),
      unresolvedFaceReferences:issues.filter((issue) => ['missing_face_reference', 'ambiguous_face_reference'].includes(issue.code)),
      recognitionIsIndependentProof:false, unclaimedMeaning:'no supplied feature-to-face relation; recognition and machinability are not established by this count' },
    rawAnalysis:raw });
}

export function featureById(catalog, id) { return freeze(copy(lookup(catalog.features, id))); }
export function faceById(catalog, id) { return freeze(copy(lookup(catalog.faces, id))); }
export function featuresForFaces(catalog, faceIds) {
  require(Array.isArray(faceIds), 'Face selection must be an array of explicit IDs');
  const selected = faceIds.map((id) => lookup(catalog.faces, id));
  const ambiguousFeatureIds = unique(selected.flatMap((item) => item.candidates.flatMap((face) => face.featureReferences.filter((reference) => reference.status === 'ambiguous').map((reference) => reference.featureId))));
  return freeze({ status:selected.every((item) => item.status === 'resolved') && !ambiguousFeatureIds.length ? 'resolved' : 'unresolved',
    faces:copy(selected), featureIds:unique(selected.filter((item) => item.status === 'resolved').flatMap((item) => item.candidates[0].featureIds)), ambiguousFeatureIds });
}
export function facesForFeatures(catalog, featureIds) {
  require(Array.isArray(featureIds), 'Feature selection must be an array of explicit IDs');
  const selected = featureIds.map((id) => lookup(catalog.features, id));
  const unresolvedFaceIds = unique(selected.flatMap((item) => item.candidates.flatMap((feature) => feature.unresolvedFaceIds)));
  return freeze({ status:selected.every((item) => item.status === 'resolved') && !unresolvedFaceIds.length ? 'resolved' : 'unresolved',
    features:copy(selected), faceIds:unique(selected.filter((item) => item.status === 'resolved').flatMap((item) => item.candidates[0].faceIds)), unresolvedFaceIds });
}

function selectionItems(catalog, kind) {
  if (kind === 'faces' || kind === 'features') return catalog[kind];
  require(kind === 'loops' || kind === 'regions', 'Selection kind must be faces, features, loops or regions');
  require(catalog[kind].availability === 'supplied', `Source ${kind} were not supplied by the extractor`, 'TOPOLOGY_NOT_SUPPLIED');
  return catalog[kind].items;
}
function selectionEvidence(item) {
  return { independentProof:false, unresolvedReferencedFaceIds:copy(item.unresolvedFaceIds ?? []),
    referencedFaceStatus:item.unresolvedFaceIds?.length ? 'incomplete' : item.faceIds?.length ? 'declared_references_resolved' : 'not_supplied' };
}
function selectionResult(catalog, status, items = []) {
  return freeze({ status, items, bindingStrength:catalog.bindingStrength,
    meaning:'source_identity_correspondence_only', independentProof:false,
    unresolvedReferencedFaceIds:unique(items.flatMap((item) => item.evidence?.unresolvedReferencedFaceIds ?? [])) });
}
export function createSelection(catalog, { kind = 'faces', ids } = {}) {
  require(Array.isArray(ids) && ids.length && ids.every(validId), 'A selection needs explicit source IDs');
  const items = selectionItems(catalog, kind);
  const selected = unique(ids).map((id) => {
    const match = lookup(items, id);
    require(match.status === 'resolved', `Source ${kind} ID ${String(id)} is ${match.status}`, 'UNRESOLVED_SELECTION');
    return { id, descriptor:copy(match.candidates[0].descriptor), evidence:selectionEvidence(match.candidates[0]) };
  });
  return freeze({ format:'chipwise-source-selection', version:1, kind, binding:copy(catalog.binding), rawBinding:copy(catalog.rawBinding),
    extractionIdentity:copy(catalog.extractionIdentity), bindingStrength:catalog.bindingStrength, items:selected });
}
export function resolveSelection(catalog, selection) {
  require(selection?.format === 'chipwise-source-selection' && selection.version === 1 && Array.isArray(selection.items), 'Unsupported source selection');
  if (!equal(selection.binding, catalog.binding)) return selectionResult(catalog, 'source_changed');
  if (selection.rawBinding && !equal(bindingMetadata(selection.rawBinding), bindingMetadata(catalog.rawBinding))) return selectionResult(catalog, 'source_metadata_changed');
  if (!equal(selection.extractionIdentity ?? null, catalog.extractionIdentity)) return selectionResult(catalog, 'extractor_changed');
  let items;
  try { items = selectionItems(catalog, selection.kind); }
  catch (error) { if (error.code === 'TOPOLOGY_NOT_SUPPLIED') return selectionResult(catalog, 'missing'); throw error; }
  const resolved = selection.items.map((item) => {
    const match = lookup(items, item.id);
    let status = match.status;
    if (status === 'resolved') status = item.descriptor == null ? 'same_source_id_only'
      : equal(item.descriptor, match.candidates[0].descriptor) ? 'resolved' : 'descriptor_changed';
    return { id:item.id, status, candidates:copy(match.candidates),
      evidence:match.candidates.length === 1 ? selectionEvidence(match.candidates[0]) : null };
  });
  const invalid = resolved.find((item) => !['resolved', 'same_source_id_only'].includes(item.status));
  return selectionResult(catalog, invalid ? invalid.status : resolved.some((item) => item.status === 'same_source_id_only') ? 'same_source_id_only' : 'resolved', resolved);
}

/** The currently verified IntentEngine interface extracts one whole selected
 * part. A requested subset is kept as intent, never reported as executed work. */
export function planReextraction(catalog, { selection = null, reason = 'recognition_review' } = {}) {
  if (selection) require(['resolved', 'same_source_id_only'].includes(resolveSelection(catalog, selection).status), 'Re-extraction selection is stale or ambiguous', 'UNRESOLVED_SELECTION');
  return freeze({ executionScope:'full_selected_part', source:copy(catalog.binding), requestedSelection:copy(selection),
    reason, subsetExtractionSupported:false, extractorMethod:'IntentEngine.openPart(...).snapshot()',
    reconcile:'existing_project_detector_adapter', preserveAuthoredIntent:true });
}

/** Read-only overlay of durable project intent. This does not adopt candidates
 * or remap topology; existing project transactions/reconciliation own that. */
export function projectFeatureEvidence(document, catalog) {
  require(digest(document?.source?.contentHash) === digest(catalog.binding.sourceHash)
    && document?.source?.selectedPart === catalog.binding.partId, 'Project evidence belongs to a different source or selected part');
  return freeze((document.features ?? []).map((entity) => {
    const geometry = entity.geometry;
    const sameSource = geometry?.resolution?.sourceHash === document.source.contentHash && geometry?.resolution?.partId === document.source.selectedPart;
    const ids = sameSource ? geometry.resolution.entityKeys ?? [] : [];
    const sourceFeatures = ids.map((id) => ({ id, ...lookup(catalog.features, id) }));
    const fields = Object.fromEntries(Object.keys(entity.values ?? {}).map((field) => [field, copy(effectiveValue(entity, field))]));
    return { id:entity.id, origin:entity.origin, sourceKey:entity.sourceKey, detectionStatus:entity.detectionStatus,
      authoredGeometry:geometry?.selection === 'manual' && geometry.definition != null ? copy(geometry.definition) : null,
      sourceFeatures:copy(sourceFeatures), bindingStatus:!sameSource ? 'source_changed' : geometry.resolution.status,
      fields, sourceExistingAnnotationsAreSeparate:true };
  }));
}
