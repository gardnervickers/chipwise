import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { createProject, ProjectStore } from '../../project/index.js';
import { getCurrentLinuxCNCExportArtifacts, getCurrentLinuxCNCExportReport, getCurrentLinuxCNCPrograms } from '../export.js';

function acceptedResult(store, modify = () => {}) {
  const stamp = store.beginGeneration();
  const engineStamp = { ...stamp, inputFingerprint: 'inputs', apiVersion: 1 };
  const result = { stamp: engineStamp, status: 'complete', post_error: null,
    export: { eligible: true, dialect: 'linuxcnc', units: 'mm' },
    programs: [{ setup: 'top', nc: '%\nG21 G90\nG0 X0 Y0 Z10\nM2\n%\n', stamp: engineStamp,
      uncertain: 0, uncertainMaterialReports: 0 }] };
  modify(result);
  assert.equal(store.acceptGeneration(stamp, { status: 'success', result }), true);
  return result;
}

const newStore = () => new ProjectStore(createProject({ source: { filename: 'part.step', contentHash: 'source', selectedPart: '0' } }));

test('export returns exact accepted NC without rewriting its text', () => {
  const store = newStore();
  const result = acceptedResult(store);
  assert.equal(getCurrentLinuxCNCPrograms(store)[0].nc, result.programs[0].nc);
});

test('edit, undo, and identical-document reopen invalidate export', () => {
  const store = newStore();
  const result = acceptedResult(store);
  const oldStamp = { ...store.generated.stamp };
  const saved = store.save();
  store.transact('rename', (draft) => { draft.source.filename = 'changed.step'; });
  assert.throws(() => getCurrentLinuxCNCPrograms(store), { code: 'EXPORT_STALE' });
  assert.equal(store.acceptGeneration(oldStamp, { status: 'success', result }), false);
  store.undo();
  assert.throws(() => getCurrentLinuxCNCPrograms(store), { code: 'EXPORT_STALE' });
  acceptedResult(store);
  store.reopen(saved);
  assert.throws(() => getCurrentLinuxCNCPrograms(store), { code: 'EXPORT_STALE' });
});

test('export refuses unknown, failed, unsupported and uncertain programs', () => {
  for (const change of [
    (r) => { r.status = 'uncertain'; },
    (r) => { r.export.eligible = false; },
    (r) => { r.export.dialect = 'pathpilot'; },
    (r) => { r.post_error = 'refused'; },
    (r) => { r.programs[0].uncertain = 1; },
    (r) => { delete r.programs[0].uncertainMaterialReports; },
    (r) => { r.programs[0].stamp = { ...r.programs[0].stamp, projectRevision: 999 }; },
  ]) {
    const store = newStore();
    acceptedResult(store, change);
    assert.throws(() => getCurrentLinuxCNCPrograms(store), { code: 'EXPORT_INELIGIBLE' });
  }
});

test('a foreign engine generation cannot be exported through a current project stamp', () => {
  const store = newStore();
  acceptedResult(store, (r) => { r.stamp = { ...r.stamp, generationId: 'foreign' }; });
  assert.throws(() => getCurrentLinuxCNCPrograms(store), { code: 'EXPORT_STALE' });
});

test('companion report hashes exact NC and copies saved authoring inputs without viewer meshes', async () => {
  const store = newStore();
  const result = acceptedResult(store, (value) => {
    value.geometry = { positions: new Float32Array([0, 0, 0]), indices: new Uint32Array([0, 0, 0]) };
    value.coverage = [{ featureId: 'feature', status: 'roughing_only' }];
    value.operationOutcomes = [{ id: 'operation', status: 'generated' }];
    value.programs[0].motions = 1;
    value.programs[0].verification = { fixtureBodies: 0, remainingMaterial: 'not_configured' };
  });
  const report = await getCurrentLinuxCNCExportReport(store);
  assert.equal(report.format, 'chipwise-linuxcnc-export-report');
  assert.equal(report.project.source.contentHash, store.document.source.contentHash);
  assert.equal(report.stamp.generationId, store.generated.stamp.generationId);
  assert.equal(report.programs[0].ncSha256, createHash('sha256').update(result.programs[0].nc).digest('hex'));
  assert.equal(report.programs[0].ncUtf8Bytes, Buffer.byteLength(result.programs[0].nc));
  assert.equal(report.programs[0].verification.remainingMaterial, 'not_configured');
  assert.equal(report.artifactProvenance.status, 'unavailable_in_accepted_result');
  assert.equal(report.artifactProvenance.wasmSha256, null);
  assert.equal(report.artifactProvenance.bindingsSha256, null);
  assert.deepEqual(report.result.coverage, result.coverage);
  assert.equal(report.result.geometry, undefined);
  assert.equal(report.programs[0].nc, undefined);
  report.inputs.snapshots.tools.push({ id: 'report-only' });
  assert.equal(store.document.snapshots.tools.length, 0);
});

test('report records only artifact identity already retained in the accepted payload', async () => {
  const store = newStore();
  acceptedResult(store, (result) => {
    result.stamp.engineBuildId = 'compiled-build';
    result.artifactIdentity = { wasmSha256: 'a'.repeat(64), bindingsSha256: 'b'.repeat(64), variant: 'baseline', apiVersion: 1 };
  });
  const report = await getCurrentLinuxCNCExportReport(store);
  assert.equal(report.artifactProvenance.status, 'recorded_in_accepted_result');
  assert.equal(report.artifactProvenance.engineBuildId, 'compiled-build');
  assert.equal(report.artifactProvenance.wasmSha256, 'a'.repeat(64));
});

test('companion report rejects an edit while its asynchronous NC hash is pending', async () => {
  const store = newStore();
  acceptedResult(store);
  const pending = getCurrentLinuxCNCExportReport(store);
  store.transact('edit during report', (draft) => { draft.source.filename = 'changed.step'; });
  await assert.rejects(pending, { code: 'EXPORT_STALE' });
});

test('one export action returns matching NC/report and rejects intervening edits', async () => {
  const store = newStore();
  const result = acceptedResult(store);
  const artifacts = await getCurrentLinuxCNCExportArtifacts(store);
  assert.equal(artifacts.programs[0].nc, result.programs[0].nc);
  assert.equal(artifacts.report.programs[0].ncSha256, createHash('sha256').update(artifacts.programs[0].nc).digest('hex'));
  const pending = getCurrentLinuxCNCExportArtifacts(store);
  store.transact('edit during export', (draft) => { draft.source.filename = 'changed.step'; });
  await assert.rejects(pending, { code: 'EXPORT_STALE' });
});
