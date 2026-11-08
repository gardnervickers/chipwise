import test from 'node:test';
import assert from 'node:assert/strict';
import { createOperationTimeline, loadOperationTimeline, nativeCurvePosition } from '../operation-timeline.js';
const line = (start, end) => ({ kind: 'line', start, end });
const near = (actual, expected) => actual.forEach((n, i) => assert.ok(Math.abs(n - expected[i]) < 1e-10, `${actual} != ${expected}`));
function input() {
  const artifact = { archiveId: 'attempt:handle', taskId: 'task', taskFingerprint: 'a'.repeat(64), resultFingerprint: 'b'.repeat(64),
    postedNcSha256: 'c'.repeat(64), setupId: 'top', timelineBasis: 'planned_source_motion', stamp: { requestId: 'r', projectRevision: 2 } };
  const metadata = { binding: { taskFingerprint: artifact.taskFingerprint, resultFingerprint: artifact.resultFingerprint,
    postedNcSha256: artifact.postedNcSha256, setup: 'top', basis: 'planned_source_motion', stamp: artifact.stamp },
    availableInterval: { firstCompleted: 0, lastCompleted: 3 }, timeBasis: 'declared_feed',
    authoritativeCompleted: 3, provisional: false, trialHistory: false, truncated: false };
  return { artifact, metadata, setupTransform: { originModel: [-52, -32, 6], rotation: [[1, 0, 0], [0, 1, 0], [0, 0, 1]] },
    toolAssemblies: [{ id: 'em6', holders: [{ diameter_mm: 20 }] }, { id: 'drill', holders: [{ diameter_mm: 16 }] }],
    frames: [
      { completedBefore: 0, motionId: '9007199254740993', operationId: 'facing', toolId: 'em6', kind: 'rapid', curve: line([0, 0, 10], [0, 0, 2]), startSeconds: 0, durationSeconds: 1, endSeconds: 1 },
      { completedBefore: 1, motionId: '9007199254740994', operationId: 'facing', toolId: 'em6', kind: 'cut', curve: line([0, 0, 2], [4, 0, 2]), startSeconds: 1, durationSeconds: 4, endSeconds: 5 },
      { completedBefore: 2, motionId: '9007199254740995', operationId: 'holes', toolId: 'drill', kind: 'plunge', curve: line([4, 0, 2], [4, 0, -8]), startSeconds: 5, durationSeconds: 5, endSeconds: 10 },
    ] };
}
test('native line, all right-handed planes and helix use camlib endpoint snapping and interior equations', () => {
  near(nativeCurvePosition(line([1, 2, 3], [5, 6, 7]), 0.25), [2, 3, 4]);
  for (const [plane, axes] of Object.entries({ xy: [0, 1, 2], xz: [2, 0, 1], yz: [1, 2, 0] })) {
    const [u, v, w] = axes, start = [0, 0, 0], end = [0, 0, 0]; start[u] = 2; end[v] = 2;
    const arc = { kind: 'arc', start, end, center: [0, 0, 0], plane, sweep_rad: Math.PI / 2 };
    const expected = [0, 0, 0]; expected[u] = Math.sqrt(2); expected[v] = Math.sqrt(2);
    near(nativeCurvePosition(arc, 0.5), expected);
    const helix = { ...arc, kind: 'helix', end: [...end] }; helix.end[w] = -6; expected[w] = -3;
    near(nativeCurvePosition(helix, 0.5), expected);
    assert.deepEqual(nativeCurvePosition(helix, 1), helix.end);
  }
  assert.throws(() => nativeCurvePosition({ kind: 'spline', start: [0, 0, 0], end: [1, 1, 1] }, 0.5));
  assert.throws(() => nativeCurvePosition(line([0, 0, 0], [1, 1, 1]), NaN));
});
test('one source cursor links operation, exact tool assembly, immediate pose and nominal time without stock claims', () => {
  const data = input(), timeline = createOperationTimeline(data);
  const pose = timeline.sample({ completed: 2, fraction: 0.5 });
  assert.deepEqual(pose.tipMm, [4, 0, -3]);
  assert.equal(pose.assembly.id, 'drill');
  assert.equal(pose.motionId, '9007199254740995');
  assert.equal(pose.nominalTimeSeconds, 7.5);
  assert.equal(pose.stockReplayed, false); assert.equal(pose.exportAuthority, false);
  assert.deepEqual(timeline.cursorForNominalTime(7.5), { completed: 2, fraction: 0.5 });
  assert.deepEqual(timeline.cursorForOperation('facing', 0.75), { completed: 1, fraction: 0.5 });
  // A committed boundary uses the previous motion's tool until the next begins,
  // exactly like native snapshot; incoming operation remains explicitly known.
  assert.equal(timeline.sample({ completed: 2, fraction: 0 }).toolId, 'em6');
  assert.equal(timeline.sample({ completed: 2, fraction: 0 }).incomingOperationId, 'holes');
  assert.deepEqual(timeline.sample({ completed: 3, fraction: 0 }).tipMm, [4, 0, -8]);
  data.metadata.provisional = true; data.metadata.availableInterval.lastCompleted = 1;
  data.frames[2].curve.end[2] = 999; data.toolAssemblies[1].holders[0].diameter_mm = 999;
  assert.equal(timeline.sample({ completed: 3, fraction: 0 }).provisional, false);
  assert.equal(timeline.sample({ completed: 3, fraction: 0 }).assembly.holders[0].diameter_mm, 16);
});
test('unknown timing uses motion progress, and truncated or foreign timeline never invents availability', () => {
  const data = input();
  for (const frame of data.frames) frame.startSeconds = frame.durationSeconds = frame.endSeconds = null;
  const timeline = createOperationTimeline(data);
  assert.equal(timeline.nominalDurationSeconds, null);
  assert.equal(timeline.sample({ completed: 1, fraction: 0.5 }).nominalTimeSeconds, null);
  assert.throws(() => timeline.cursorForNominalTime(1), { code: 'SIMULATION_TIME_UNAVAILABLE' });
  assert.throws(() => timeline.sample({ completed: 3, fraction: 0.1 }), { code: 'SIMULATION_UNAVAILABLE' });
  const foreign = input(); foreign.metadata.binding.resultFingerprint = 'old';
  assert.throws(() => createOperationTimeline(foreign));
  const missing = input(); missing.frames.pop();
  assert.throws(() => createOperationTimeline(missing));
  const bad = input(); bad.frames[1].motionId = bad.frames[0].motionId;
  assert.throws(() => createOperationTimeline(bad));
});
test('a missing rapid speed preserves the known initial time without inventing interior timing', () => {
  const data = input();
  for (const frame of data.frames) frame.startSeconds = frame.endSeconds = null;
  data.frames[0].startSeconds = 0;
  data.frames[0].durationSeconds = null;
  const timeline = createOperationTimeline(data);
  assert.equal(timeline.sample({ completed: 0, fraction: 0 }).nominalTimeSeconds, 0);
  assert.equal(timeline.sample({ completed: 0, fraction: 0.5 }).nominalTimeSeconds, null);
  assert.equal(timeline.sample({ completed: 0, fraction: 1 }).nominalTimeSeconds, null);
  assert.equal(timeline.sample({ completed: 1, fraction: 0 }).nominalTimeSeconds, null);
  assert.equal(timeline.sample({ completed: 1, fraction: 0.5 }).nominalTimeSeconds, null);
  assert.equal(timeline.nominalDurationSeconds, null);
  assert.throws(() => timeline.cursorForNominalTime(0), { code: 'SIMULATION_TIME_UNAVAILABLE' });
});
test('bounded page loading rejects a changed generation and never publishes old frames', async () => {
  const data = input();
  let finish, capture = { ...data, available: true, taskId: 'task' };
  const client = { get simulation() { return capture ? { tasks: [capture] } : null; },
    simulationTimeline() { return new Promise(resolve => { finish = resolve; }); } };
  const pending = loadOperationTimeline(client, 'task');
  const rejected = assert.rejects(pending, { name: 'AbortError' });
  capture = null;
  finish({ frames: data.frames, binding: data.metadata.binding, timeBasis: data.metadata.timeBasis, availableCompleted: 3, nextCompleted: 3, truncated: false });
  await rejected;
  const current = { simulation: { tasks: [{ ...data, taskId: 'task', available: true }] },
    async simulationTimeline() { return { frames: data.frames, binding: data.metadata.binding, timeBasis: data.metadata.timeBasis, availableCompleted: 3, nextCompleted: 3, truncated: false }; } };
  assert.equal((await loadOperationTimeline(current, 'task')).frames.length, 3);
  await assert.rejects(loadOperationTimeline(current, 'task', { maxBytes: 1 }), { code: 'INVALID_SIMULATION_TIMELINE' });
});
