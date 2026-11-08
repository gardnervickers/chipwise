import test from 'node:test';
import assert from 'node:assert/strict';
import { createSimulationLayers, createSimulationPlayback, decodeStockDisplayPatch } from '../simulation.js';

const artifact = { archiveId: 'worker:archive1', taskId: 'task', taskFingerprint: 'a'.repeat(64),
  resultFingerprint: 'b'.repeat(64), postedNcSha256: 'c'.repeat(64),
  stamp: { requestId: 'request', projectRevision: 1, projectFingerprint: 'project' },
  timelineBasis: 'planned_source_motion' };
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
function response(request) {
  return { ...request, available: true,
    stock: { representation: 'conservative-heightfield-upper-envelope', dimensions: [2, 1], heights: new Float32Array([0, -2]) },
    pose: { tipMm: [2, 3, 4], toolId: 'tool' } };
}

test('visibility changes only render preferences and keeps every native check scope outside state', () => {
  const layers = createSimulationLayers({ stock: false, remaining: true });
  let updates = 0;
  const unsubscribe = layers.subscribe(() => { updates++; });
  layers.setVisible('part', false);
  layers.setVisible('fixtures', false);
  layers.setVisible('collisions', false);
  layers.setVisible('part', false);
  assert.equal(updates, 3);
  assert.equal(layers.visibility.stock, false);
  assert.equal(layers.visibility.remaining, true);
  assert.equal(layers.visibility.checkFixtures, undefined);
  assert.throws(() => layers.setVisible('checkFixtures', false), RangeError);
  unsubscribe();
});

test('packed actual display heights decode little-endian with bounded dimensions and complete coverage', () => {
  const bytes = new ArrayBuffer(16), data = new DataView(bytes);
  data.setUint32(0, 0, true); data.setFloat32(4, 0, true);
  data.setUint32(8, 1, true); data.setFloat32(12, -3.5, true);
  assert.deepEqual([...decodeStockDisplayPatch(bytes, [2, 1]).heights], [0, -3.5]);
  data.setUint32(8, 0, true);
  assert.throws(() => decodeStockDisplayPatch(bytes, [2, 1]), { code: 'INVALID_SIMULATION_DATA' });
  assert.throws(() => decodeStockDisplayPatch(bytes, [257, 1]), { code: 'INVALID_SIMULATION_DATA' });
  assert.throws(() => decodeStockDisplayPatch(bytes.slice(0, 8), [2, 1]), { code: 'INVALID_SIMULATION_DATA' });
});

test('scrubbing keeps one active native query and only the latest pending cursor', async () => {
  const queries = [], displays = [];
  const playback = createSimulationPlayback({ artifact,
    query: (request) => new Promise((resolve) => queries.push({ request, resolve })),
    onSnapshot: (value) => displays.push(value.cursor.motionId) });
  const first = playback.seek({ motionId: '1', fraction: 1 });
  const firstRejected = assert.rejects(first, { name: 'AbortError' });
  const middle = playback.seek({ motionId: '2', fraction: 0.5 });
  const middleRejected = assert.rejects(middle, { name: 'AbortError' });
  const last = playback.seek({ motionId: '9007199254740993', fraction: 0.25 });
  await firstRejected; await middleRejected;
  assert.equal(queries.length, 1);
  queries[0].resolve(response(queries[0].request));
  await tick();
  assert.equal(queries.length, 2);
  assert.equal(queries[1].request.cursor.motionId, '9007199254740993');
  queries[1].resolve(response(queries[1].request));
  assert.equal((await last).cursor.motionId, '9007199254740993');
  assert.deepEqual(displays, ['9007199254740993']);
  playback.dispose();
});

test('foreign response stamps and incomplete archives cannot become a stock snapshot', async () => {
  const displayed = [];
  const wrong = createSimulationPlayback({ artifact, onSnapshot: (value) => displayed.push(value), query: async (request) => ({
    ...response(request), artifact: { ...artifact, stamp: { ...artifact.stamp, projectRevision: 2 } },
  }) });
  await assert.rejects(wrong.seek({ motionId: '1', fraction: 1 }), { code: 'SIMULATION_RESULT_MISMATCH' });
  wrong.dispose();
  const truncated = createSimulationPlayback({ artifact, onSnapshot: (value) => displayed.push(value),
    query: async (request) => ({ ...request, available: false, reason: 'Retention cap exhausted', availableThrough: '10' }) });
  await assert.rejects(truncated.seek({ motionId: '11', fraction: 1 }), { code: 'SIMULATION_UNAVAILABLE' });
  assert.equal(truncated.state.availableThrough, '10');
  assert.deepEqual(displayed, []);
  truncated.dispose();
});

test('dispose cancels current/pending promises and releases the archive exactly once', async () => {
  let finish, signal, releases = 0;
  const displays = [];
  const playback = createSimulationPlayback({ artifact, release: () => { releases++; }, onSnapshot: (value) => displays.push(value),
    query: (request, options) => { signal = options.signal; return new Promise((resolve) => { finish = () => resolve(response(request)); }); } });
  const first = playback.seek({ motionId: '1', fraction: 1 });
  const rejectFirst = assert.rejects(first, { name: 'AbortError' });
  const second = playback.seek({ motionId: '2', fraction: 1 });
  const rejectSecond = assert.rejects(second, { name: 'AbortError' });
  playback.dispose(); playback.dispose();
  await rejectFirst; await rejectSecond;
  assert.equal(signal.aborted, true);
  assert.equal(releases, 1);
  finish(); await tick();
  assert.deepEqual(displays, []);
});

test('native completed-frame cursors preserve Float64 stock heights and reentrant disposal starts no query', async () => {
  const playback = createSimulationPlayback({ artifact, query: async (request) => {
    const value = response(request);
    value.stock.heights = new Float64Array([0.00000000001, -2.123456789]);
    return value;
  } });
  const snapshot = await playback.seek({ completed: 1, fraction: 0.25 });
  assert.equal(snapshot.stock.heights[1], -2.123456789);
  assert.equal(snapshot.cursor.completed, 1);
  playback.dispose();
  let queries = 0;
  const immediate = createSimulationPlayback({ artifact, query: async (request) => { queries++; return response(request); },
    onState: (state) => { if (state.status === 'seeking') immediate.dispose(); } });
  await assert.rejects(immediate.seek({ completed: 1, fraction: 1 }), { name: 'AbortError' });
  assert.equal(queries, 0);
});
