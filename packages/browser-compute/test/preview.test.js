import test from 'node:test';
import assert from 'node:assert/strict';
import { allocatePreviewBudgets, createPreviewGate, MAX_RUN_PREVIEW_BYTES } from '../preview.js';

const task = { id: 'task', setup: 'top', taskFingerprint: 'signed-task', stamp: { requestId: 'r', projectRevision: 1 }, requestedOperations: [{ id: 'op' }] };
function chunk(change = {}) {
  return { metadataJSON: JSON.stringify({ streamVersion: 1, type: 'provisional-toolpath', provisional: true,
    basis: 'nominal-motion-after-post-readback', encoding: 'segment-pairs-f32-mm-v1', jobFingerprint: 'job',
    attemptId: 'transport-task', taskId: task.id, taskFingerprint: task.taskFingerprint, setupId: task.setup,
    stamp: task.stamp, operationId: 'op', toolId: 'em6', sequence: 0, firstMotionId: '9007199254740993',
    lastMotionId: '9007199254740993', segmentCount: 1, maxChordErrorMm: 0, maxEndpointRoundingMm: 0,
    motionSpans: [{ motionId: '9007199254740993', segmentOffset: 0, subdivisionStart: 0, count: 1, total: 1 }], ...change }),
  positions: new Float32Array([0, 0, 10, 2, 3, 4]), flags: new Uint8Array([17]) };
}
const gate = (options = {}) => createPreviewGate({ jobFingerprint: 'job', task, maxBytes: 1024 * 1024, ...options });

test('task reservations never exceed the shared run preview budget', () => {
  for (const count of [0, 1, 2, 4, 20, 10000]) {
    const budgets = allocatePreviewBudgets(count, MAX_RUN_PREVIEW_BYTES);
    assert.equal(budgets.length, count);
    assert.ok(budgets.every((value) => value >= 0 && value <= 1024 * 1024));
    assert.ok(budgets.reduce((sum, value) => sum + value, 0) <= MAX_RUN_PREVIEW_BYTES);
  }
});

test('exact received identities, sequence and large decimal motion IDs are preserved', () => {
  const accepted = [];
  const value = gate({ onChunk: (part) => accepted.push(part) });
  value.accept(chunk(), 'transport-task');
  assert.equal(accepted[0].metadata.motionSpans[0].motionId, '9007199254740993');
  assert.throws(() => value.accept(chunk(), 'transport-task'), { code: 'PREVIEW_RESULT_MISMATCH' });
  assert.equal(value.chunks, 1);
});

test('stale project/task/attempt and incomplete attribution cannot publish geometry', () => {
  for (const change of [
    { taskFingerprint: 'old' }, { stamp: { ...task.stamp, projectRevision: 2 } },
    { attemptId: 'old-worker' }, { jobFingerprint: 'old' }, { provisional: false },
    { motionSpans: [] }, { maxEndpointRoundingMm: Infinity },
  ]) assert.throws(() => gate().accept(chunk(change), 'transport-task'));
});

test('bad typed buffers, flag meanings and byte budgets fail before publication', () => {
  const invalid = chunk(); invalid.positions[0] = Infinity;
  assert.throws(() => gate().accept(invalid, 'transport-task'), { code: 'INVALID_PREVIEW_DATA' });
  const unknown = chunk(); unknown.flags[0] = 49;
  assert.throws(() => gate().accept(unknown, 'transport-task'), { code: 'INVALID_PREVIEW_DATA' });
  assert.throws(() => gate({ maxBytes: 1 }).accept(chunk(), 'transport-task'), { code: 'PREVIEW_BUDGET_EXCEEDED' });
});

test('motion spans continue exact subdivisions and never replay an earlier motion', () => {
  const value = gate();
  const span = (start, count, total) => [{ motionId: '9007199254740993', segmentOffset: 0, subdivisionStart: start, count, total }];
  value.accept(chunk({ motionSpans: span(0, 1, 2) }), 'transport-task');
  assert.throws(() => value.accept(chunk({ sequence: 1, motionSpans: span(0, 1, 2) }), 'transport-task'), { code: 'PREVIEW_RESULT_MISMATCH' });
  assert.throws(() => value.accept(chunk({ sequence: 1, motionSpans: span(1, 1, 3) }), 'transport-task'), { code: 'PREVIEW_RESULT_MISMATCH' });
  value.accept(chunk({ sequence: 1, motionSpans: span(1, 1, 2) }), 'transport-task');
  assert.throws(() => value.accept(chunk({ sequence: 2 }), 'transport-task'), { code: 'PREVIEW_RESULT_MISMATCH' });
  const newer = '9007199254740994';
  value.accept(chunk({ sequence: 2, firstMotionId: newer, lastMotionId: newer,
    motionSpans: [{ motionId: newer, segmentOffset: 0, subdivisionStart: 0, count: 1, total: 1 }] }), 'transport-task');
  const unfinished = gate();
  unfinished.accept(chunk({ motionSpans: span(0, 1, 2) }), 'transport-task');
  assert.throws(() => unfinished.accept(chunk({ sequence: 1, firstMotionId: newer, lastMotionId: newer,
    motionSpans: [{ motionId: newer, segmentOffset: 0, subdivisionStart: 0, count: 1, total: 1 }] }), 'transport-task'), { code: 'PREVIEW_RESULT_MISMATCH' });
});

test('explicit operation tool attribution must match the signed manifest', () => {
  const value = gate({ task: { ...task, manifest: { operations: [{ id: 'op', tool: 'em12' }] } } });
  assert.throws(() => value.accept(chunk(), 'transport-task'), { code: 'PREVIEW_RESULT_MISMATCH' });
});
