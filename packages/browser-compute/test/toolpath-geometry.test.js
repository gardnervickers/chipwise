import test from 'node:test';
import assert from 'node:assert/strict';
import { buildAcceptedToolpathGeometry } from '../toolpath-geometry.js';

const header = 'G21\nG90\nG91.1\nG17\nG94\nG97\nG40\nG49\nG80\nG92.1\nG61.1\nM5\nM9\nG54\nT3\nM6\nG43 H3\nM3 S10000\nM8\n';
const shutdown = '\nM5\nM9\nG49\nM2\n';
function fixture(moves = 'G0 X1 Y0 Z2\nG1 X1 Y0 Z0 F100\nG3 X0 Y1 I-1 J0 F100\nG18\nG2 X0 Y1 Z1 I0 K0.5 F100', count = 4) {
  const stamp = { requestId: 'r', projectId: 'doc', projectRevision: 1, projectFingerprint: 'fp', sourceHash: 'source' };
  return { stamp, tools: [{ id: 'em6', number: 3 }], machine: { tolerance_mm: 0.01 },
    plan: { source: { contentHash: 'source', selectedPart: '0' }, setups: [{ id: 'top',
      origin_model: [10, 20, 30], rotation: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], operations: [{ id: 'op', kind: 'roughing', features: ['face'] }] }] },
    programs: [{ setup: 'top', stamp, nc: header + moves + shutdown, motions: count,
      operations: [{ id: 'op', start: 0, end: count }],
      checks: { motion_readback: 'passed', restricted_linuxcnc_modal_readback: 'passed' } }] };
}

test('accepted posted line/XY arc/XZ arc map once into captured model frame with bounded chord error', () => {
  const geometry = buildAcceptedToolpathGeometry(fixture());
  assert.deepEqual([...geometry.positions.slice(0, 6)], [11, 20, 32, 11, 20, 30]);
  assert.deepEqual([...geometry.positions.slice(-3)], [10, 21, 31]);
  assert.ok(geometry.maxSampleChordErrorMm <= 0.05 + 1e-12);
  assert.ok(geometry.moveCodes.includes(2));
  assert.ok(geometry.moveCodes.includes(3));
  assert.ok(geometry.operationIndices.every((value) => value === 0));
  assert.equal(geometry.motions[3].operationId, 'op');
  assert.equal(geometry.motions[3].toolId, 'em6');
  assert.equal(geometry.omissions.length, 1);
  assert.equal(geometry.sourceMoveKindsAvailable, false);
});

test('full circles are sampled in both directions and tool changes do not invent connecting paths', () => {
  const nc = 'G0 X1 Y0 Z0\nG2 X1 Y0 I-1 J0 F100\nG3 X1 Y0 I-1 J0 F100\nM5\nM9\nT3\nM6\nG43 H3\nM3 S10000\nG0 X20 Y20 Z20\nG1 X20 Y20 Z19 F100';
  const geometry = buildAcceptedToolpathGeometry(fixture(nc, 5));
  assert.equal(geometry.omissions.length, 2);
  assert.equal(geometry.motions[3].segmentCount, 0);
  assert.deepEqual([...geometry.positions.slice(-6)], [30, 40, 50, 30, 40, 49]);
  assert.ok(geometry.bounds.min[0] < 9.1);
  assert.ok(geometry.bounds.min[1] < 19.1);
});

test('unknown modal codes, malformed arcs and geometry resource limits fail explicitly', () => {
  const unsupported = fixture(); unsupported.programs[0].nc = unsupported.programs[0].nc.replace('G94', 'G91');
  assert.throws(() => buildAcceptedToolpathGeometry(unsupported), { code: 'UNSUPPORTED_TOOLPATH_GEOMETRY' });
  const wrongRadius = fixture(); wrongRadius.programs[0].nc = wrongRadius.programs[0].nc.replace('I-1 J0', 'I-0.2 J0');
  assert.throws(() => buildAcceptedToolpathGeometry(wrongRadius), { code: 'UNSUPPORTED_TOOLPATH_GEOMETRY' });
  assert.throws(() => buildAcceptedToolpathGeometry(fixture(), { maxSegments: 1 }), { code: 'UNSUPPORTED_TOOLPATH_GEOMETRY' });
  assert.throws(() => buildAcceptedToolpathGeometry(fixture(), { maxNcBytes: 1 }), { code: 'UNSUPPORTED_TOOLPATH_GEOMETRY' });
});

test('unsupported source-to-post mapping remains unattributed and stale input mutations cannot retransform buffers', () => {
  const result = fixture(); result.programs[0].motions = 3;
  const geometry = buildAcceptedToolpathGeometry(result);
  assert.ok(geometry.operationIndices.every((value) => value === 0xffffffff));
  assert.ok(geometry.motions.every((motion) => motion.sourceMotionId === null));
  const before = [...geometry.positions];
  result.plan.setups[0].origin_model = [100, 200, 300];
  assert.deepEqual([...geometry.positions], before);
  assert.deepEqual(geometry.frames[0].originModel, [10, 20, 30]);
});

test('foreign generation and excessive Float32 display rounding are declined', () => {
  const foreign = fixture(); foreign.programs[0].stamp = { ...foreign.stamp, projectRevision: 2 };
  assert.throws(() => buildAcceptedToolpathGeometry(foreign), { code: 'UNSUPPORTED_TOOLPATH_GEOMETRY' });
  const large = fixture(); large.plan.setups[0].origin_model = [100000.01, 20, 30];
  assert.throws(() => buildAcceptedToolpathGeometry(large, { maxFloat32ErrorMm: 0.00001 }), { code: 'UNSUPPORTED_TOOLPATH_GEOMETRY' });
});
