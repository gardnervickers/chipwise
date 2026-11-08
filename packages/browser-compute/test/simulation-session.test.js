import test from 'node:test';
import assert from 'node:assert/strict';
import { bindSimulationCapture, createSimulationSession, GLOBAL_SIMULATION_BYTES,
  reserveSimulationMemory, simulationMemoryUsage } from '../simulation-session.js';
import { GLOBAL_WORKER_BUDGET } from '../pool.js';

const task = { id: 'task', setup: 'top', taskFingerprint: 'a'.repeat(64),
  stamp: { requestId: 'r', projectRevision: 1, projectFingerprint: 'project', sourceHash: 'source' },
  sourceBinding: { source_sha256: 'source', part: 0 }, stockId: 'stock',
  stockProvenance: { rotation: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], originModel: [-52, -32, 6] } };
const result = { resultFingerprint: 'b'.repeat(64), program: { nc: 'G21\nG0 X1 Y2 Z3\n' } };
const bytes = 1024;
const ncHash = [...new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(result.program.nc)))].map((n) => n.toString(16).padStart(2, '0')).join('');
function nativeCapture() {
  return { available: true, handle: 'archive1', metadata: { version: 1,
    payloadBytes: 100, maxPayloadBytes: bytes, exportAuthority: false,
    availableInterval: { firstCompleted: 0, lastCompleted: 2 },
    binding: { stamp: task.stamp, taskFingerprint: task.taskFingerprint, setup: task.setup,
      sourceBinding: task.sourceBinding, stockId: task.stockId, resultFingerprint: result.resultFingerprint,
      postedNcSha256: ncHash, basis: 'planned_source_motion', postedRoundedReplay: false,
      jobFingerprint: 'job', attemptId: 'transport', handle: 'archive1' } } };
}
const bind = (simulation = nativeCapture()) => bindSimulationCapture({ task, taskResult: result,
  simulation, transportTaskId: 'transport', jobFingerprint: 'job', maxBytes: bytes });
function snapshot(record, cursor) {
  return { version: 1, handle: record.handle, binding: structuredClone(record.expected), cursor,
    exportAuthority: false, nativeGrid: [5, 2], displayGrid: [3, 1],
    displayAggregation: 'minimum_lower_and_maximum_upper_over_each_complete_source_block',
    stock: { min: [0, 0, -11], max: [10, 4, 0], cellSizeMm: 2 },
    lowerMm: [-2.123456789, -1, -3], upperMm: [-2.123456788, 0, -2],
    tool: { tipMm: [1, 2, -3], assembly: { id: 'em6' }, sourceMotion: { id: '9007199254740993' } },
    stockVolume: { remaining_lower_mm3: 100 }, nominalTimeSeconds: 1.5 };
}
function session(record, handler, events = []) {
  const pool = { calls: [], disposed: 0,
    async run(action, payload, identity, options) { this.calls.push({ action, payload }); return handler(action, payload, options); },
    dispose() { this.disposed++; } };
  const reservation = reserveSimulationMemory(bytes);
  assert.ok(reservation);
  const value = createSimulationSession({ pool, identity: { requestId: 'r' }, captures: [record], reservation,
    isCurrent: () => true, onEvent: (event) => events.push(event) });
  return { value, pool };
}

test('native binding validates returned task, exact NC, stock, source and transport attempt', async () => {
  assert.equal((await bind()).artifact.postedNcSha256, ncHash);
  for (const key of ['stamp', 'taskFingerprint', 'setup', 'sourceBinding', 'stockId', 'resultFingerprint', 'postedNcSha256', 'basis', 'postedRoundedReplay', 'jobFingerprint', 'attemptId', 'handle']) {
    const native = nativeCapture();
    native.metadata.binding[key] = 'foreign';
    await assert.rejects(bind(native), { code: 'SIMULATION_RESULT_MISMATCH' });
  }
  const over = nativeCapture(); over.metadata.payloadBytes = bytes + 1;
  await assert.rejects(bind(over), { code: 'INVALID_SIMULATION_DATA' });
});

test('immediate display assemblies are cloned from the exact signed task manifest', async () => {
  const signed = structuredClone(task);
  signed.manifest = { tools: [{ id: 'em6', holders: [{ diameter_mm: 20 }] }] };
  const capture = await bindSimulationCapture({ task: signed, taskResult: result,
    simulation: nativeCapture(), transportTaskId: 'transport', jobFingerprint: 'job', maxBytes: bytes });
  signed.manifest.tools[0].holders[0].diameter_mm = 999;
  assert.equal(capture.toolAssemblies[0].holders[0].diameter_mm, 20);
});

test('actual snapshot keeps conservative Float64 bounds and nonuniform source block extents', async () => {
  const record = await bind();
  const { value, pool } = session(record, async (_action, payload) => snapshot(record, { completed: payload.completed, fraction: payload.fraction }));
  try {
    const display = await value.seek(task.id, { completed: 1, fraction: 0.25 });
    assert.ok(display.stock.heights instanceof Float64Array);
    assert.equal(display.stock.lowerHeights[0], -2.123456789);
    assert.equal(display.stock.heights[0], -2.123456788);
    assert.deepEqual([...display.stock.cellEdgesX], [0, 2, 6, 10]);
    assert.deepEqual(display.setupTransform.originModel, [-52, -32, 6]);
    assert.equal(display.coordinateSpace, 'setup-mm');
    assert.equal(display.pose.sourceMotion.id, '9007199254740993');
    assert.equal(pool.disposed, 0);
    await assert.rejects(value.seek(task.id, { completed: 2, fraction: 0.1 }), { code: 'SIMULATION_UNAVAILABLE' });
    assert.equal(pool.calls.length, 1);
  } finally { value.dispose(); }
  assert.equal(pool.disposed, 1);
  assert.equal(value.metadata.available, false);
  assert.equal(value.metadata.reservedBytes, 0);
});

test('a foreign query result retires worker and quota without publishing stock', async () => {
  const record = await bind(), events = [];
  const { value, pool } = session(record, async (_action, payload) => {
    const raw = snapshot(record, { completed: payload.completed, fraction: payload.fraction });
    raw.binding.postedNcSha256 = 'c'.repeat(64); return raw;
  }, events);
  await assert.rejects(value.seek(task.id, { completed: 0, fraction: 0 }), { name: 'AbortError' });
  assert.equal(value.metadata.available, false);
  assert.match(value.metadata.reason, /different generated/);
  assert.equal(pool.disposed, 1);
  assert.equal(events.some((event) => event.type === 'snapshot'), false);
  assert.equal(events.filter((event) => event.type === 'retire').length, 1);
  value.dispose();
  assert.equal(pool.disposed, 1);
});

test('dead retained worker releases reservation and cannot silently reopen a handle in another instance', async () => {
  const record = await bind();
  const { value, pool } = session(record, async () => { throw Object.assign(new Error('worker died'), { code: 'WORKER_DIED' }); });
  await assert.rejects(value.timeline(task.id), { code: 'WORKER_DIED' });
  assert.equal(value.metadata.available, false);
  assert.equal(value.metadata.tasks[0].available, false);
  assert.equal(pool.disposed, 1);
  await assert.rejects(value.timeline(task.id), { name: 'AbortError' });
  assert.equal(pool.calls.length, 1);
});

test('public archive calls have a bounded pending count and disposal aborts every queued call', async () => {
  const record = await bind();
  const { value, pool } = session(record, (_action, _payload, { signal }) => new Promise((_resolve, reject) => {
    signal.addEventListener('abort', () => reject(Object.assign(new Error('disposed'), { name: 'AbortError' })), { once: true });
  }));
  const first = value.timeline(task.id), second = value.timeline(task.id);
  const rejectFirst = assert.rejects(first, { name: 'AbortError' });
  const rejectSecond = assert.rejects(second, { name: 'AbortError' });
  await assert.rejects(value.timeline(task.id), { code: 'SIMULATION_BUSY' });
  assert.equal(pool.calls.length, 2);
  value.dispose();
  await rejectFirst; await rejectSecond;
});

test('aggregate archive payload and retained worker budgets reserve before capture and release once', () => {
  assert.equal(simulationMemoryUsage().reservedBytes, 0);
  const large = reserveSimulationMemory(GLOBAL_SIMULATION_BYTES);
  assert.ok(large);
  assert.equal(reserveSimulationMemory(1), null);
  large.release(); large.release();
  const slots = Array.from({ length: GLOBAL_WORKER_BUDGET }, () => reserveSimulationMemory(bytes));
  assert.ok(slots.every(Boolean));
  assert.equal(reserveSimulationMemory(bytes), null);
  assert.equal(simulationMemoryUsage().reservedWorkers, GLOBAL_WORKER_BUDGET);
  slots.forEach((lease) => { lease.release(); lease.release(); });
  assert.equal(simulationMemoryUsage().reservedWorkers, 0);
  assert.equal(simulationMemoryUsage().reservedBytes, 0);
});
