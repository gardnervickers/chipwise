/** Qualified Specify source-face indices over one host-owned immutable mesh incarnation.
 * The recorded artifact identity selects a documented format contract; it does not
 * authenticate loaded code. The host must replace the mesh object for ANY triangle
 * layout change and pass its current displayed object to every lookup. This pure
 * utility does not observe the host, retire itself, or remap faces across sources.
 */
import { canonicalJson } from '../project/index.js';
import { FeatureDataError } from './index.js';

// specify-core v0.1.12, source 70f0496286b3a7c5c4cd435588a5490bd1b97a75:
// src/mesh.rs defines faces[explicitFaceId] as [startTriangle, triangleCount].
// WASM Session::open checks that ordered faces preserve STEP entity identity.
export const SPECIFY_FACE_RANGE_CONTRACT = Object.freeze({
  id: 'specify-core-0.1.12-mesh-v2',
  wasmSha256: 'd206ee191edcadb60746ebbf2e4d4bfc4e8f7e66ae9a64e12cf7595408ed17e6',
  bindingsSha256: '85679a0288aaea12198f8ffbb6750b24c5c24cfaa4728762c66960f2c6c48b85',
});

// The separate source-built unit-qualified loader retains mesh-v2/source-face
// semantics. Actual source-entity/range probes cover its exact pair; byte-for-
// byte tessellation equality with the downloadable release is not required.
export const SPECIFY_UNIT_QUALIFIED_FACE_RANGE_CONTRACT = Object.freeze({
  id: 'specify-uniform-file-units-v1-mesh-v2',
  wasmSha256: '30968f0100adb9ea97043a0d9fd29e48bc2d15666c0abe3980c903e6334a3eb8',
  bindingsSha256: '1864bc4ae0fc7a95d48c17953e25877a851e9256dd07f1d28911e1e240319832',
});
export const SPECIFY_FACE_RANGE_CONTRACTS = Object.freeze([
  SPECIFY_FACE_RANGE_CONTRACT, SPECIFY_UNIT_QUALIFIED_FACE_RANGE_CONTRACT,
]);

const owners = new WeakMap();
const object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
const integer = (value) => Number.isSafeInteger(value) && value >= 0;
const array = (value) => Array.isArray(value) || (ArrayBuffer.isView(value) && integer(value.length));
const digest = (value) => typeof value === 'string' ? value.toLowerCase() : '';
const unavailable = (reason, scopeKey = null) => Object.freeze({ status: 'unavailable', reason, scopeKey });
function require(condition, message) {
  if (!condition) throw new FeatureDataError(message, 'INVALID_FACE_MESH_MAPPING');
}

/** The generic feature catalog does not infer this relationship. This adapter
 * recognizes explicit qualified native pairs and validates their complete
 * layout before supplying source selection IDs. Unknown extractors stay viewable
 * by the host, while source-face lookup is unavailable.
 */
export function createSourceFaceMeshMap({ catalog, mesh } = {}) {
  const identity = catalog?.extractionIdentity;
  const contract = SPECIFY_FACE_RANGE_CONTRACTS.find(candidate =>
    digest(identity?.wasmSha256) === candidate.wasmSha256
      && digest(identity?.bindingsSha256) === candidate.bindingsSha256);
  if (!contract) {
    return unavailable('unqualified_extractor', catalog?.scopeKey ?? null);
  }
  require(object(mesh) && mesh.format === 'pmi-assist-mesh' && mesh.version === 2,
    'Qualified face ranges require Specify mesh version 2');
  require(catalog?.schemaVersion === 1 && catalog.rawAnalysis?.schema === 1
    && typeof catalog.scopeKey === 'string' && object(catalog.rawBinding)
    && catalog.rawBinding.loader_version === 2 && catalog.binding?.loaderVersion === 2,
  'Qualified face ranges require recognition schema 1 and loader version 2');
  require(canonicalJson(catalog.rawBinding) === canonicalJson(mesh.binding),
    'Face range mesh and catalog require identical complete source bindings');
  const count = catalog.rawBinding.face_count;
  require(integer(count) && Array.isArray(catalog.faces) && catalog.faces.length === count
    && Array.isArray(mesh.faces) && mesh.faces.length === count,
  'Face descriptors and ranges must match the declared face count');
  const ids = new Set();
  for (const face of catalog.faces) {
    require(integer(face.id) && face.id < count && !ids.has(face.id),
      'Qualified face ranges require unique explicit numeric descriptor IDs in the declared domain');
    ids.add(face.id);
  }
  require(array(mesh.positions) && mesh.positions.length % 3 === 0
    && array(mesh.indices) && mesh.indices.length % 3 === 0,
  'Face range geometry requires complete xyz and triangle triples');
  for (const value of mesh.positions) require(Number.isFinite(value), 'Face range positions must be finite');
  for (const index of mesh.indices) require(integer(index) && index < mesh.positions.length / 3, 'Face range indices must name valid vertices');
  const triangles = mesh.indices.length / 3;
  const ranges = new Array(count), populated = [], missing = [];
  let next = 0;
  for (let faceId = 0; faceId < count; faceId++) {
    require(ids.has(faceId), 'A declared source face has no explicit descriptor');
    // Native contract indexes by the explicit ID, never analysis descriptor row.
    const value = mesh.faces[faceId];
    require(Array.isArray(value) && value.length === 2, 'Each native face range requires two values');
    const [startTriangle, triangleCount] = value;
    require(integer(startTriangle) && integer(triangleCount), 'Native face range values must be nonnegative safe integers');
    const end = startTriangle + triangleCount;
    require(integer(end) && startTriangle === next && end <= triangles,
    'Native face ranges must safely partition the triangle buffer in order');
    next = end;
    const range = Object.freeze({ faceId, startTriangle, triangleCount });
    ranges[faceId] = range;
    if (triangleCount) populated.push(range); else missing.push(faceId);
  }
  require(next === triangles, 'Native face ranges do not cover the complete triangle buffer');
  require(Array.isArray(mesh.missing) && mesh.missing.length === missing.length,
    'Missing faces must exactly match empty native ranges');
  const absent = new Set();
  for (const faceId of mesh.missing) {
    require(integer(faceId) && faceId < count && !absent.has(faceId) && ranges[faceId].triangleCount === 0,
      'Missing faces must exactly match unique empty native ranges');
    absent.add(faceId);
  }
  const mapping = Object.freeze({ status: 'qualified', contract: contract.id,
    qualification: 'recorded_artifact_contract', scopeKey: catalog.scopeKey,
    triangleCount: triangles, ranges: Object.freeze(ranges), unmeshedFaceIds: Object.freeze(missing) });
  owners.set(mapping, { mesh, populated: Object.freeze(populated) });
  return mapping;
}

function current(mapping, currentMesh) {
  const owner = owners.get(mapping);
  if (!owner) return unavailable(mapping?.reason ?? 'unrecognized_mapping', mapping?.scopeKey ?? null);
  if (owner.mesh !== currentMesh) return unavailable('stale_mesh_incarnation', mapping.scopeKey);
  return owner;
}

/** Pass the CURRENT host-displayed immutable mesh object, not an old captured
 * callback's object. Replacing a mesh with byte-identical layout still replaces
 * its incarnation. In-place layout mutation violates the host ownership contract.
 */
export function sourceFaceForTriangle(mapping, triangleIndex, currentMesh) {
  const owner = current(mapping, currentMesh);
  if (owner.status === 'unavailable') return owner;
  if (!integer(triangleIndex) || triangleIndex >= mapping.triangleCount) return unavailable('triangle_out_of_range', mapping.scopeKey);
  let low = 0, high = owner.populated.length;
  while (low < high) {
    const mid = low + Math.floor((high - low) / 2);
    if (owner.populated[mid].startTriangle <= triangleIndex) low = mid + 1; else high = mid;
  }
  const range = owner.populated[low - 1];
  if (!range || triangleIndex >= range.startTriangle + range.triangleCount) return unavailable('triangle_unmapped', mapping.scopeKey);
  return Object.freeze({ status: 'resolved', faceId: range.faceId, scopeKey: mapping.scopeKey });
}

export function trianglesForSourceFace(mapping, explicitFaceId, currentMesh) {
  const owner = current(mapping, currentMesh);
  if (owner.status === 'unavailable') return owner;
  if (!integer(explicitFaceId) || explicitFaceId >= mapping.ranges.length) return unavailable('face_unmapped', mapping.scopeKey);
  const range = mapping.ranges[explicitFaceId];
  if (!range.triangleCount) return unavailable('face_not_meshed', mapping.scopeKey);
  return Object.freeze({ status: 'resolved', ...range, scopeKey: mapping.scopeKey });
}
