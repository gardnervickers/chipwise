import test from 'node:test';
import assert from 'node:assert/strict';
import { createFeatureCatalog, createSelection, featuresForFaces } from '../index.js';
import { createSourceFaceMeshMap, sourceFaceForTriangle, trianglesForSourceFace, SPECIFY_FACE_RANGE_CONTRACT, SPECIFY_UNIT_QUALIFIED_FACE_RANGE_CONTRACT } from '../mesh-face-map.js';

const clone = (value) => structuredClone(value);
const identity = () => ({ wasmSha256: SPECIFY_FACE_RANGE_CONTRACT.wasmSha256, bindingsSha256: SPECIFY_FACE_RANGE_CONTRACT.bindingsSha256 });
function inputs() {
  const binding = { source_sha256: 'a'.repeat(64), part: 0, loader_version: 2, face_count: 5 };
  return { analysis: { schema: 1, binding, faces: Array.from({ length: 5 }, (_, id) => ({ id, kind: 'plane', area: 1, centroid: [0, 0, 0] })),
    features: [{ id: 'one', family: 'holes', faces: [1, 3], record: {} }, { id: 'two', family: 'holes', faces: [3], record: {} }] },
  mesh: { format: 'pmi-assist-mesh', version: 2, binding: clone(binding),
    positions: [0, 0, 0, 1, 0, 0, 0, 1, 0], indices: [0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2],
    faces: [[0, 0], [0, 2], [2, 0], [2, 2], [4, 0]], missing: [0, 2, 4] } };
}
function fixture(input = inputs(), extractionIdentity = identity()) {
  const catalog = createFeatureCatalog({ ...input, extractionIdentity });
  return { ...input, catalog, mapping: createSourceFaceMeshMap({ catalog, mesh: input.mesh }) };
}
const invalid = (input) => assert.throws(() => fixture(input), { code: 'INVALID_FACE_MESH_MAPPING' });

test('native contract yields explicit IDs at both sides of every populated range boundary', () => {
  const { mapping, mesh, catalog } = fixture();
  assert.equal(mapping.status, 'qualified');
  assert.equal(mapping.qualification, 'recorded_artifact_contract');
  assert.equal(catalog.meshEvidence.faceMapping, 'not_inferred_from_row_order');
  assert.deepEqual([0, 1, 2, 3].map((triangle) => sourceFaceForTriangle(mapping, triangle, mesh).faceId), [1, 1, 3, 3]);
  assert.deepEqual(trianglesForSourceFace(mapping, 3, mesh), { status: 'resolved', faceId: 3, startTriangle: 2, triangleCount: 2, scopeKey: catalog.scopeKey });
  for (const face of [0, 2, 4]) assert.equal(trianglesForSourceFace(mapping, face, mesh).reason, 'face_not_meshed');
  assert.deepEqual(mapping.unmeshedFaceIds, [0, 2, 4]);
  const selected = createSelection(catalog, { kind: 'faces', ids: [sourceFaceForTriangle(mapping, 2, mesh).faceId] });
  assert.equal(selected.items[0].id, 3);
  assert.deepEqual(featuresForFaces(catalog, [3]).featureIds, ['one', 'two']);
});

test('old and unit-qualified exact pairs retain separate contracts and cannot mix artifacts', () => {
  const newer = SPECIFY_UNIT_QUALIFIED_FACE_RANGE_CONTRACT;
  assert.equal(fixture().mapping.contract, SPECIFY_FACE_RANGE_CONTRACT.id);
  const current = fixture(inputs(), { wasmSha256: newer.wasmSha256, bindingsSha256: newer.bindingsSha256 });
  assert.equal(current.mapping.contract, newer.id);
  assert.equal(sourceFaceForTriangle(current.mapping, 2, current.mesh).faceId, 3);
  for (const artifact of [
    { wasmSha256: newer.wasmSha256, bindingsSha256: SPECIFY_FACE_RANGE_CONTRACT.bindingsSha256 },
    { wasmSha256: SPECIFY_FACE_RANGE_CONTRACT.wasmSha256, bindingsSha256: newer.bindingsSha256 },
  ]) assert.equal(fixture(inputs(), artifact).mapping.reason, 'unqualified_extractor');
});

test('reordered analysis rows do not renumber the explicit source face descriptors', () => {
  const input = inputs(); input.analysis.faces.reverse();
  const { mapping, mesh } = fixture(input);
  assert.deepEqual([0, 1, 2, 3].map((triangle) => sourceFaceForTriangle(mapping, triangle, mesh).faceId), [1, 1, 3, 3]);
});

test('unknown or incomplete recorded artifact identity disables source lookup without hiding geometry', () => {
  for (const artifact of [null, {}, { version: '0.1.12' }, { ...identity(), wasmSha256: 'b'.repeat(64) },
    { ...identity(), bindingsSha256: 'b'.repeat(64) }]) {
    const { mapping, mesh } = fixture(inputs(), artifact);
    assert.equal(mapping.reason, 'unqualified_extractor');
    assert.equal(sourceFaceForTriangle(mapping, 0, mesh).status, 'unavailable');
    assert.equal(trianglesForSourceFace(mapping, 1, mesh).status, 'unavailable');
    assert.equal(mesh.indices.length, 12);
  }
});

test('current displayed mesh incarnation is required even after same-source identical or remeshed replacement', () => {
  const { mapping, mesh, catalog } = fixture();
  assert.equal(sourceFaceForTriangle(mapping, 0).reason, 'stale_mesh_incarnation');
  const identicalReplacement = clone(mesh);
  assert.equal(sourceFaceForTriangle(mapping, 0, identicalReplacement).reason, 'stale_mesh_incarnation');
  assert.equal(trianglesForSourceFace(mapping, 1, identicalReplacement).reason, 'stale_mesh_incarnation');
  const remeshed = clone(mesh); remeshed.faces = [[0, 0], [0, 1], [1, 0], [1, 3], [4, 0]];
  const next = createSourceFaceMeshMap({ catalog, mesh: remeshed });
  assert.equal(next.scopeKey, mapping.scopeKey, 'Source identity alone does not identify triangulation');
  assert.equal(sourceFaceForTriangle(mapping, 1, remeshed).reason, 'stale_mesh_incarnation');
  assert.equal(sourceFaceForTriangle(next, 1, remeshed).faceId, 3);
  assert.equal(sourceFaceForTriangle(next, 1, mesh).reason, 'stale_mesh_incarnation');
  assert.equal(sourceFaceForTriangle(mapping, 0, null).reason, 'stale_mesh_incarnation');
});

test('copied frozen range metadata and empty-face metadata cannot be altered by callers', () => {
  const { mapping, mesh } = fixture();
  mesh.faces[1][1] = 99; mesh.missing.push(1);
  assert.equal(trianglesForSourceFace(mapping, 1, mesh).triangleCount, 2);
  assert.deepEqual(mapping.unmeshedFaceIds, [0, 2, 4]);
  assert.throws(() => { mapping.ranges[1].faceId = 3; }, TypeError);
  assert.throws(() => { mapping.ranges[1] = {}; }, TypeError);
  assert.throws(() => mapping.unmeshedFaceIds.push(1), TypeError);
  assert.equal(sourceFaceForTriangle(mapping, 0, mesh).faceId, 1);
});

test('invalid triangle hits and unmapped explicit face IDs never acquire selection authority', () => {
  const { mapping, mesh } = fixture();
  for (const triangle of [-1, 4, 0.5, NaN, Infinity, '0', true, 2 ** 53]) {
    assert.equal(sourceFaceForTriangle(mapping, triangle, mesh).status, 'unavailable');
  }
  for (const face of [-1, 5, 0.5, NaN, '1', true, 2 ** 53]) {
    assert.equal(trianglesForSourceFace(mapping, face, mesh).status, 'unavailable');
  }
  assert.equal(sourceFaceForTriangle({ ...mapping }, 0, mesh).reason, 'unrecognized_mapping');
});

test('full binding metadata, supported schema, format and loader are enforced', () => {
  for (const mutate of [
    (input) => { input.mesh.binding.extra = 'different'; },
    (input) => { input.mesh.binding.source_sha256 = 'b'.repeat(64); },
    (input) => { input.mesh.binding.part = 1; },
    (input) => { input.mesh.version = 3; },
    (input) => { input.mesh.format = 'viewer-mesh'; },
    (input) => { input.analysis.binding.loader_version = 3; input.mesh.binding.loader_version = 3; },
  ]) { const input = inputs(); mutate(input); invalid(input); }
  const state = fixture();
  assert.throws(() => createSourceFaceMeshMap({ catalog: { ...state.catalog, rawAnalysis: { schema: 2 } }, mesh: state.mesh }), { code: 'INVALID_FACE_MESH_MAPPING' });
});

test('face descriptors must uniquely cover the numeric native face-index domain', () => {
  for (const mutate of [
    (input) => { input.analysis.faces[1].id = 0; },
    (input) => { input.analysis.faces[1].id = '1'; },
    (input) => { input.analysis.faces[1].id = 5; },
    (input) => { input.analysis.faces.pop(); },
    (input) => { input.mesh.faces.pop(); },
    (input) => { input.analysis.binding.face_count = 6; input.mesh.binding.face_count = 6; },
  ]) { const input = inputs(); mutate(input); invalid(input); }
});

test('malformed, overlapping, gapped, fractional, negative and unsafe endpoint ranges refuse', () => {
  for (const mutate of [
    (input) => { input.mesh.faces[1] = null; },
    (input) => { input.mesh.faces[1] = [0, 2, 7]; },
    (input) => { input.mesh.faces[3][0] = 1; },
    (input) => { input.mesh.faces[3][0] = 3; },
    (input) => { input.mesh.faces[3][1] = 1.5; },
    (input) => { input.mesh.faces[1][0] = -1; },
    (input) => { input.mesh.faces[1][1] = Number.MAX_SAFE_INTEGER; input.mesh.faces[1][0] = 1; },
    (input) => { input.mesh.faces[3][1] = 3; },
    (input) => { input.mesh.faces[3][1] = 1; input.mesh.faces[4][0] = 3; },
    (input) => { input.mesh.faces[3][0] = '2'; },
  ]) { const input = inputs(); mutate(input); invalid(input); }
});

test('missing metadata must be exactly the unique zero-range face set', () => {
  for (const missing of [undefined, [], [0, 2], [0, 2, 2], [0, 2, 1], [0, 2, 5], [0, 2, '4']]) {
    const input = inputs(); input.mesh.missing = missing; invalid(input);
  }
  const input = inputs(); input.mesh.missing = [4, 0, 2];
  assert.equal(fixture(input).mapping.status, 'qualified', 'Missing metadata is a set, not row ordering');
});

test('invalid coordinate/index buffers refuse while complete empty tessellation stays explicit', () => {
  for (const mutate of [
    (input) => { input.mesh.positions[0] = Infinity; },
    (input) => { input.mesh.positions.pop(); },
    (input) => { input.mesh.indices[0] = 9; },
    (input) => { input.mesh.indices[0] = 0.5; },
    (input) => { input.mesh.indices.pop(); },
    (input) => { input.mesh.positions = new DataView(new ArrayBuffer(24)); },
  ]) { const input = inputs(); mutate(input); invalid(input); }
  const input = inputs(); input.mesh.positions = []; input.mesh.indices = [];
  input.mesh.faces = Array.from({ length: 5 }, () => [0, 0]); input.mesh.missing = [0, 1, 2, 3, 4];
  const { mapping, mesh } = fixture(input);
  assert.equal(sourceFaceForTriangle(mapping, 0, mesh).status, 'unavailable');
  for (let face = 0; face < 5; face++) assert.equal(trianglesForSourceFace(mapping, face, mesh).reason, 'face_not_meshed');
});
