import test from 'node:test';
import assert from 'node:assert/strict';
import { requireStepUnitNormalization, requireStepImportAdmission, qualifiedStepArtifact,
  SPECIFY_UNIT_NORMALIZATION_CONTRACTS, STEP_UNIT_POLICY } from '../step-unit-policy.js';

const sourceHash = 'a'.repeat(64);
function input() {
  return { sourceHash: `sha256:${sourceHash}`, selectedPart: '7',
    binding: { source_sha256: sourceHash, part: 7, loader_version: 2, face_count: 6 },
    provenance: { unit_normalization: { policy: STEP_UNIT_POLICY, status: 'resolved', source_sha256: sourceHash,
      part: 7, output_length_unit: 'mm', factor_to_mm: 10, plane_angle_unit: 'radian', factor_to_radians: 1,
      scope: 'all-global-and-representation-contexts', context_ids: [37], global_context_id: 37 } } };
}

test('native resolved same-source/part report qualifies physical units without scaling geometry', () => {
  const value = input();
  const before = structuredClone(value);
  assert.equal(requireStepUnitNormalization(value), value.provenance.unit_normalization);
  assert.deepEqual(value, before);
  // Native also inspects bounded unit-free parametric contexts. They are not
  // independent physical unit choices and remain listed for diagnosis.
  value.provenance.unit_normalization.context_ids.push(42, 45);
  assert.equal(requireStepUnitNormalization(value), value.provenance.unit_normalization);
});

test('missing, unknown, assumed or unsupported native policy reports refuse', () => {
  for (const edit of [
    (value) => { delete value.provenance; },
    (value) => { value.provenance.unit_normalization = null; },
    (value) => { value.provenance.unit_normalization.policy = 'uniform-file-units-v2'; },
    (value) => { value.provenance.unit_normalization.status = 'assumed'; },
    (value) => { value.provenance.unit_normalization.output_length_unit = 'cm'; },
    (value) => { value.provenance.unit_normalization.plane_angle_unit = 'degree'; },
    (value) => { value.provenance.unit_normalization.factor_to_radians = Math.PI / 180; },
  ]) {
    const value = input(); edit(value);
    assert.throws(() => requireStepUnitNormalization(value), { code: 'STEP_UNITS_UNQUALIFIED' });
  }
});

test('invalid normalization factors and unqualified context scope refuse', () => {
  for (const factor of [0, -1, Infinity, -Infinity, NaN, '10', null]) {
    const value = input(); value.provenance.unit_normalization.factor_to_mm = factor;
    assert.throws(() => requireStepUnitNormalization(value), { code: 'STEP_UNITS_UNQUALIFIED' });
  }
  for (const edit of [
    (report) => { report.scope = 'first-global-context'; },
    (report) => { report.context_ids = []; },
    (report) => { report.context_ids = [37, 37]; },
    (report) => { report.context_ids = ['37']; },
    (report) => { report.context_ids = [0]; },
    (report) => { report.context_ids = [1.5]; },
    (report) => { report.global_context_id = 38; },
    (report) => { delete report.global_context_id; },
  ]) {
    const value = input(); edit(value.provenance.unit_normalization);
    assert.throws(() => requireStepUnitNormalization(value), { code: 'STEP_UNITS_UNQUALIFIED' });
  }
});

test('native normalization source and selected part must match both source and extraction binding', () => {
  for (const edit of [
    (value) => { value.provenance.unit_normalization.source_sha256 = 'b'.repeat(64); },
    (value) => { value.binding.source_sha256 = 'b'.repeat(64); },
    (value) => { value.sourceHash = 'b'.repeat(64); },
    (value) => { value.provenance.unit_normalization.source_sha256 = 'invalid'; },
    (value) => { value.provenance.unit_normalization.part = 8; },
    (value) => { value.binding.part = 8; },
    (value) => { value.selectedPart = '8'; },
    (value) => { value.provenance.unit_normalization.part = null; },
  ]) {
    const value = input(); edit(value);
    assert.throws(() => requireStepUnitNormalization(value), { code: 'SOURCE_MISMATCH' });
  }
});

test('unknown and historical fixture-only pairs cannot be qualified by caller metadata', () => {
  for (const identity of [null, {}, { wasmSha256: 'c'.repeat(64), bindingsSha256: 'd'.repeat(64) },
    { wasmSha256: 'd206ee191edcadb60746ebbf2e4d4bfc4e8f7e66ae9a64e12cf7595408ed17e6',
      bindingsSha256: '85679a0288aaea12198f8ffbb6750b24c5c24cfaa4728762c66960f2c6c48b85' }]) {
    assert.equal(qualifiedStepArtifact(identity), null);
    const value = input();
    assert.throws(() => requireStepImportAdmission({ detection: { analysis: { binding: value.binding },
      provenance: value.provenance, extractionIdentity: identity },
    source: { contentHash: value.sourceHash, selectedPart: value.selectedPart }, extractionIdentity: identity }),
    { code: 'STEP_ARTIFACT_UNQUALIFIED' });
  }
  assert(Object.isFrozen(SPECIFY_UNIT_NORMALIZATION_CONTRACTS));
});
