import test from 'node:test';
import assert from 'node:assert/strict';
// Node has no CPU budget hint; this test realm deliberately models four cores.
Object.defineProperty(globalThis, 'navigator', { value: { hardwareConcurrency: 4 }, configurable: true });
const { createComputeClient, GLOBAL_WORKER_BUDGET } = await import('../client.js');
const { WorkerPool } = await import('../pool.js');
const { runTaskGraph } = await import('../scheduler.js');
const { typedMesh, transferables } = await import('../protocol.js');
const { createWorkerRuntime } = await import('../runtime.js');
const { createProject, ProjectStore, resolvedPlan } = await import('../../project/index.js');
const { simulationMemoryUsage } = await import('../simulation-session.js');

const pause = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));
const mesh = { positions: [100000000.125, 0, 0, 100000001.125, 0, 0, 100000000.125, 1, 0], indices: [0, 1, 2] };
const input = (revision = 1) => ({ projectRevision: revision, projectFingerprint: `fp-${revision}`,
  analysis: { features: [] }, mesh, library: { tools: [], machine: {} } });
const envelope = { protocolVersion: 1, requestId: 'r', projectRevision: 1, projectFingerprint: 'fp' };

class FakeWorker {
  constructor(handle) { this.handle = handle; this.listeners = new Map(); this.terminated = false; }
  addEventListener(type, callback) {
    if (!this.listeners.has(type)) this.listeners.set(type, new Set());
    this.listeners.get(type).add(callback);
  }
  removeEventListener(type, callback) { this.listeners.get(type)?.delete(callback); }
  emit(type, event) { for (const callback of [...this.listeners.get(type) ?? []]) callback(event); }
  postMessage(message, transfers) {
    const received = structuredClone(message, { transfer: transfers });
    this.lastMessage = received;
    this.handle(received, this);
  }
  reply(message, payload) { this.emit('message', { data: { ...message, type: 'result', payload } }); }
  terminate() { this.terminated = true; }
}

function bridge(message) {
  if (message.action === 'detect') return { name: message.payload.name, analysis: { features: [] }, mesh,
    geometry: typedMesh(mesh) };
  if (message.action === 'prepare') return { tools: [], machine: {}, job: {
    stamp: message.payload.context.stamp,
    plan: message.payload.context.plan ?? {},
    tasks: ['a', 'b'].map((id) => ({ id, setup: id, independentStock: true, dependsOn: [], stamp: message.payload.context.stamp })),
  } };
  if (message.action === 'run') return { id: message.payload.task.id, stamp: message.payload.task.stamp, status: 'success' };
  if (message.action === 'finish') return { stamp: message.payload.job.stamp, programs: message.payload.results.map((v) => v.id), plan: message.payload.job.plan, log: [] };
  throw new Error(message.action);
}

const factory = (handler = (message, worker) => queueMicrotask(() => worker.reply(message, bridge(message)))) => () => new FakeWorker(handler);

test('latest request wins and document invalidation rejects stale success AND error', async () => {
  const events = [];
  const held = [];
  const client = createComputeClient({ workerFactory: factory((message, worker) => {
    if (message.projectRevision === 1) held.push({ message, worker });
    else queueMicrotask(() => worker.reply(message, bridge(message)));
  }), onState: (s) => events.push(s), workerBudget: 2 });
  const old = client.compute(input(1));
  const oldRejected = assert.rejects(old, { name: 'AbortError' });
  await pause();
  const newest = await client.compute(input(2));
  await oldRejected;
  assert.equal(newest.projectRevision, 2);
  assert.equal(client.state.status, 'ready');
  const count = events.length;
  for (const { message, worker } of held) {
    worker.reply(message, bridge(message));
    worker.emit('message', { data: { ...message, type: 'error', error: { message: 'late failure' } } });
    assert.equal(worker.terminated, true);
  }
  await pause();
  assert.equal(events.length, count);
  assert.equal(client.state.projectRevision, 2);
  const pending = client.compute(input(1));
  const rejected = assert.rejects(pending, { name: 'AbortError' });
  await pause();
  client.invalidate({ projectRevision: 1, projectFingerprint: 'fp-1' });
  await rejected;
  assert.equal(client.state.status, 'stale');
  client.dispose();
});

test('actual message identity is checked, not just its callback closure', async () => {
  let held;
  const pool = new WorkerPool({ workerFactory: factory((message, worker) => { held = { message, worker }; }), concurrency: 1 });
  const promise = pool.run('anything', {}, envelope);
  await pause();
  let complete = false;
  promise.then(() => { complete = true; });
  for (const field of ['protocolVersion', 'requestId', 'projectRevision', 'projectFingerprint', 'taskId', 'projectId', 'sourceHash', 'generationId']) {
    held.worker.reply({ ...held.message, [field]: 'wrong' }, 'wrong result');
    held.worker.emit('message', { data: { ...held.message, [field]: 'wrong', type: 'error', error: { message: 'wrong error' } } });
  }
  await pause();
  assert.equal(complete, false);
  held.worker.reply(held.message, 'accepted');
  assert.equal(await promise, 'accepted');
  pool.dispose();
});

test('cancel terminates blocked computation, releases permits, and replacement computes', async () => {
  const workers = [];
  let block = true;
  const client = createComputeClient({ workerFactory: () => {
    const worker = factory((message, instance) => {
      if (!block) queueMicrotask(() => instance.reply(message, bridge(message)));
    })();
    workers.push(worker);
    return worker;
  } });
  const pending = client.compute(input());
  const rejected = assert.rejects(pending, { name: 'AbortError' });
  await pause();
  client.cancel();
  await rejected;
  assert.equal(workers[0].terminated, true);
  block = false;
  const next = await client.compute(input(2));
  assert.equal(next.projectRevision, 2);
  assert.equal(client.state.status, 'ready');
  client.dispose();
});

test('worker crash restarts whole request once in bounded single-worker fallback', async () => {
  let crashed = false;
  const client = createComputeClient({ workerBudget: 3, workerFactory: factory((message, worker) => {
    queueMicrotask(() => {
      if (!crashed) { crashed = true; worker.emit('error', { message: 'crash', preventDefault() {} }); }
      else worker.reply(message, bridge(message));
    });
  }) });
  const result = await client.compute(input());
  assert.equal(result.metrics.fallback, true);
  assert.equal(result.metrics.workerBudget, 1);
  assert.equal(result.metrics.mode, 'single-worker');
  client.dispose();
});

test('repeated worker failure settles and does not leave a client stuck', async () => {
  let fail = true;
  const client = createComputeClient({ workerFactory: factory((message, worker) => queueMicrotask(() => {
    if (fail) worker.emit('error', { message: 'crash' });
    else worker.reply(message, bridge(message));
  })) });
  await assert.rejects(client.compute(input()), { code: 'WORKER_DIED' });
  assert.equal(client.state.status, 'error');
  fail = false;
  assert.equal((await client.compute(input(2))).projectRevision, 2);
  client.dispose();
});

test('worker construction failure gets one reproducible single-worker retry', async () => {
  let creations = 0;
  const client = createComputeClient({ workerBudget: 2, workerFactory: () => {
    if (++creations === 1) throw new Error('temporary worker resource limit');
    return factory()();
  } });
  const result = await client.compute(input());
  assert.equal(result.metrics.fallback, true);
  assert.equal(result.metrics.workerBudget, 1);
  client.dispose();
});

test('all clients share the global running budget and disposed permit waiters settle', async () => {
  let live = 0;
  let peak = 0;
  const handler = (message, worker) => {
    live++;
    peak = Math.max(peak, live);
    setTimeout(() => { live--; worker.reply(message, {}); }, 8);
  };
  const pools = Array.from({ length: GLOBAL_WORKER_BUDGET + 2 }, () => new WorkerPool({ workerFactory: factory(handler), concurrency: 3 }));
  const promises = pools.slice(0, -1).flatMap((pool) => [pool.run('a', {}, envelope), pool.run('b', {}, envelope)]);
  const waiter = pools.at(-1).run('waiting', {}, envelope);
  const rejected = assert.rejects(waiter, { name: 'AbortError' });
  pools.at(-1).dispose();
  await rejected;
  await Promise.all(promises);
  assert.ok(peak <= GLOBAL_WORKER_BUDGET, `${peak} > ${GLOBAL_WORKER_BUDGET}`);
  pools.forEach((pool) => pool.dispose());
});

test('source bytes survive transfer; geometry is typed and f64 mesh stays authoritative', async () => {
  const bytes = new Uint8Array([1, 2, 3, 4]);
  const doc = { source: { filename: 'part.step' }, untouched: { value: 7 } };
  let authoritative;
  const client = createComputeClient({ workerFactory: factory((message, worker) => {
    if (message.action === 'prepare') authoritative = message.payload.mesh.positions[0];
    queueMicrotask(() => worker.reply(message, bridge(message)));
  }) });
  const request = { projectRevision: 1, projectFingerprint: 'fp', bytes, project: doc };
  const before = JSON.stringify(doc);
  const result = await client.compute(request);
  assert.deepEqual([...bytes], [1, 2, 3, 4]);
  assert.equal(JSON.stringify(doc), before);
  assert.equal(authoritative, 100000000.125);
  assert.equal(result.result.mesh.positions[0], 100000000.125);
  assert.ok(result.result.geometry.positions instanceof Float32Array);
  assert.ok(result.result.geometry.indices instanceof Uint32Array);
  assert.equal(new Set(transferables(result.result.geometry)).size, 3);
  client.dispose();
});

test('generation nonce survives and returned engine stamp mismatch rejects', async () => {
  const stamp = { requestId: 'from-project', projectId: 'doc', projectRevision: 4,
    projectFingerprint: 'fp4', sourceHash: 'sha256:source', generationId: 'open-epoch:7' };
  const client = createComputeClient({ workerFactory: factory() });
  const result = await client.compute({ ...input(), projectRevision: 4, projectFingerprint: 'fp4', stamp });
  assert.equal(result.requestId, stamp.requestId);
  assert.equal(result.generationId, stamp.generationId);
  client.dispose();
  const wrong = createComputeClient({ workerFactory: factory((message, worker) => {
    const payload = bridge(message);
    if (message.action === 'finish') payload.stamp.projectRevision++;
    queueMicrotask(() => worker.reply(message, payload));
  }) });
  await assert.rejects(wrong.compute(input()), { code: 'RESULT_MISMATCH' });
  wrong.dispose();
});

test('setup fixture geometry and frame survive the immutable compute boundary', async () => {
  const fixture = { id: 'vise-fixed-jaw', name: 'Fixed jaw', role: 'jaw', shape: { kind: 'box', size: [120, 18, 35] },
    frame: { origin: [100000000.125, -24, -10], xAxis: [1, 0, 0], yAxis: [0, 1, 0], zAxis: [0, 0, 1] } };
  const plan = { setups: [{ id: 'top', fixtures: [fixture], operations: [] }] };
  let captured;
  const client = createComputeClient({ workerFactory: factory((message, worker) => {
    if (message.action === 'prepare') captured = message.payload.context.plan;
    queueMicrotask(() => worker.reply(message, bridge(message)));
  }) });
  const response = await client.compute({ ...input(), project: { operations: [] }, plan });
  assert.deepEqual(captured.setups[0].fixtures[0], fixture);
  assert.deepEqual(response.result.plan.setups[0].fixtures[0], fixture);
  client.dispose();
});

test('real project generation gate accepts compute identity while Save stays authoring-only', async () => {
  const store = new ProjectStore(createProject({ source: { filename: 'part.step', contentHash: 'sha256:part', selectedPart: '0' } }));
  const before = store.save();
  const stamp = store.beginGeneration();
  const source = input();
  const client = createComputeClient({ workerFactory: factory() });
  const response = await client.compute({ stamp, project: store.document,
    plan: resolvedPlan(store.document), analysis: source.analysis, mesh: source.mesh, library: source.library });
  assert.equal(store.acceptGeneration(response, { status: 'success', result: response.result }), true);
  assert.equal(store.save(), before);
  assert.equal(store.document.programs, undefined);
  store.transact('Rename source', (draft) => { draft.source.filename = 'renamed.step'; });
  client.invalidate({ projectRevision: store.revision, projectFingerprint: store.fingerprint });
  assert.equal(store.acceptGeneration(response, { status: 'failure', error: 'late failure' }), false);
  store.undo();
  const nextStamp = store.beginGeneration(stamp.requestId);
  assert.notEqual(nextStamp.generationId, stamp.generationId);
  assert.equal(store.acceptGeneration(response, { status: 'success' }), false);
  client.dispose();
});

test('reentrant edit from ready observer cannot return a newly stale result', async () => {
  const client = createComputeClient({ workerFactory: factory(), onState: (state) => {
    if (state.status === 'ready') client.invalidate({ projectRevision: 2, projectFingerprint: 'edited' });
  } });
  await assert.rejects(client.compute(input()), { name: 'AbortError' });
  assert.equal(client.state.status, 'stale');
  client.dispose();
});

test('scheduler runs declared independent work together, merges order, and blocks failed dependencies', async () => {
  const tasks = ['slow', 'fast'].map((id) => ({ id, independentStock: true, dependsOn: [] }));
  let running = 0;
  let peak = 0;
  const result = await runTaskGraph(tasks, async (task) => {
    running++;
    peak = Math.max(peak, running);
    await pause(task.id === 'slow' ? 12 : 2);
    running--;
    return { id: task.id, status: 'success' };
  }, { concurrency: 2 });
  assert.equal(peak, 2);
  assert.deepEqual(result.map((r) => r.id), ['slow', 'fast']);
  const called = [];
  const blocked = await runTaskGraph([
    { id: 'predecessor', independentStock: true },
    { id: 'dependent', dependsOn: ['predecessor'], independentStock: true },
  ], async (task) => { called.push(task.id); return { id: task.id, status: 'failed' }; }, { concurrency: 2 });
  assert.deepEqual(called, ['predecessor']);
  assert.equal(blocked[1].status, 'blocked');
  assert.equal(blocked.length, 2);
});

test('undeclared stock independence serializes and cycles fail closed', async () => {
  let active = 0;
  let peak = 0;
  await runTaskGraph([{ id: 'a' }, { id: 'b' }], async (task) => {
    active++;
    peak = Math.max(peak, active);
    await pause(1);
    active--;
    return { id: task.id };
  }, { concurrency: 2 });
  assert.equal(peak, 1);
  await assert.rejects(runTaskGraph([
    { id: 'a', dependsOn: ['b'], independentStock: true },
    { id: 'b', dependsOn: ['a'], independentStock: true },
  ], () => assert.fail('cycle executed')), { code: 'INVALID_TASK_GRAPH' });
});

test('viewer geometry rejects f32 overflow and invalid triangle indices', () => {
  assert.throws(() => typedMesh({ positions: [1e100, 0, 0], indices: [0, 0, 0] }), { code: 'INVALID_GEOMETRY' });
  assert.throws(() => typedMesh({ positions: [0, 0, 0], indices: [0, 0, 2] }), { code: 'INVALID_GEOMETRY' });
  assert.throws(() => typedMesh({ positions: new DataView(new ArrayBuffer(12)), indices: [] }), { code: 'INVALID_GEOMETRY' });
});

test('old WASM bridge cannot silently ignore edited project operations', async () => {
  const dispatch = createWorkerRuntime({ loadCam: async () => ({ process() { assert.fail('legacy automatic plan must not run'); } }) });
  await assert.rejects(dispatch('prepare', { analysis: {}, mesh,
    context: { project: { operations: [{ id: 'user-override' }] }, plan: { userOverride: true } } }), { code: 'ENGINE_BRIDGE_UNAVAILABLE' });
});

test('project edits require a resolved plan and signed tasks are not mutated', async () => {
  const task = { id: 'signed', taskFingerprint: 'immutable' };
  const dispatch = createWorkerRuntime({ loadCam: async () => ({
    create_job() {}, finish_job() {},
    run_task(text) { assert.deepEqual(JSON.parse(text), task); return JSON.stringify({ version: 1, id: 'signed' }); },
  }) });
  await assert.rejects(dispatch('prepare', { context: { project: { operations: [{ id: 'edited' }] } } }), { code: 'UNRESOLVED_PROJECT' });
  await assert.rejects(dispatch('prepare', { context: { project: { operations: [] } } }), { code: 'UNRESOLVED_PROJECT' });
  assert.equal((await dispatch('run', { task, predecessors: [] })).id, 'signed');
  await assert.rejects(dispatch('run', { task: { ...task, dependsOn: ['other-stock'] } }), { code: 'UNSUPPORTED_TASK_DEPENDENCY' });
});

test('engine API version cannot silently drift', async () => {
  const dispatch = createWorkerRuntime({ loadCam: async () => ({
    create_job() { return '{"version":2}'; }, finish_job() {}, run_task() {},
  }) });
  await assert.rejects(dispatch('prepare', { analysis: {}, mesh, library: {}, context: {} }), { code: 'ENGINE_VERSION_UNSUPPORTED' });
});

test('fixture diagnostic forwards signed task, tool assembly and scene unchanged', async () => {
  const task = { version: 1, id: 'fixture-task', taskFingerprint: 'signed',
    manifest: { tools: [{ id: 'tool', holder: { diameter: 32 } }], scene: { solids: [{ object_id: 'jaw' }] } } };
  const motion = { id: 1, tool: 'tool', kind: 'rapid', curve: { kind: 'line', start: [0, 0, 10], end: [0, 0, -5] } };
  const dispatch = createWorkerRuntime({ loadCam: async () => ({ verify_motion(taskText, motionText) {
    assert.deepEqual(JSON.parse(taskText), task);
    assert.deepEqual(JSON.parse(motionText), motion);
    return JSON.stringify({ version: 1, status: 'refused', report: { findings: [{ object_id: 'jaw', part: 'holder', witness: { tip_mm: [0, 0, -2] } }] }, export: { eligible: false } });
  } }) });
  const result = await dispatch('verify-motion', { task, motion });
  assert.equal(result.report.findings[0].object_id, 'jaw');
  assert.equal(result.report.findings[0].part, 'holder');
  assert.equal(result.export.eligible, false);
});

function streamingFactory({ badPreview = false, block = false } = {}) {
  return factory((message, worker) => queueMicrotask(() => {
    const value = bridge(message);
    if (message.action === 'prepare') {
      value.job.jobFingerprint = 'job';
      value.job.tasks = [{ ...value.job.tasks[0], setup: 'top', taskFingerprint: 'signed-task', requestedOperations: [{ id: 'op' }] }];
    }
    if (message.action === 'run') {
      const task = message.payload.task;
      worker.emit('message', { data: { ...message, type: 'partial', payload: {
        metadataJSON: JSON.stringify({ streamVersion: 1, type: 'provisional-toolpath', provisional: true,
          basis: 'nominal-motion-after-post-readback', encoding: 'segment-pairs-f32-mm-v1',
          jobFingerprint: 'job', attemptId: message.taskId, taskId: task.id, taskFingerprint: badPreview ? 'wrong' : task.taskFingerprint,
          setupId: task.setup, stamp: task.stamp, operationId: 'op', toolId: 'em6', sequence: 0,
          firstMotionId: '1', lastMotionId: '1', segmentCount: 1, maxChordErrorMm: 0, maxEndpointRoundingMm: 0,
          motionSpans: [{ motionId: '1', segmentOffset: 0, subdivisionStart: 0, count: 1, total: 1 }] }),
        positions: new Float32Array([0, 0, 0, 1, 2, 3]), flags: new Uint8Array([17]),
      } } });
      if (block) return;
      value.taskFingerprint = task.taskFingerprint;
    }
    worker.reply(message, value);
  }));
}

test('optional provisional chunks retire on checked completion and never mutate the result', async () => {
  const events = [];
  const client = createComputeClient({ workerFactory: streamingFactory(), onPreview: (event) => events.push(event) });
  const response = await client.compute(input());
  assert.equal(events[0].type, 'chunk');
  assert.equal(events[0].chunk.metadata.provisional, true);
  assert.equal(events.at(-1).type, 'retire');
  assert.equal(response.result.preview, undefined);
  assert.equal(response.metrics.preview.tasks[0].receivedChunks, 1);
  client.dispose();
});

test('invalid provisional data cannot publish paths or fail an otherwise valid checked result', async () => {
  const events = [];
  const client = createComputeClient({ workerFactory: streamingFactory({ badPreview: true }), onPreview: (event) => events.push(event) });
  const response = await client.compute(input());
  assert.deepEqual(events, []);
  assert.match(response.metrics.preview.tasks[0].rejected, /identity/);
  assert.equal(client.state.status, 'ready');
  client.dispose();
});

test('cancelling a blocked streamed task retires received paths and invalidates late messages', async () => {
  const events = [];
  const client = createComputeClient({ workerFactory: streamingFactory({ block: true }), onPreview: (event) => events.push(event) });
  const pending = client.compute(input());
  const rejected = assert.rejects(pending, { name: 'AbortError' });
  await pause();
  assert.equal(events[0].type, 'chunk');
  client.cancel();
  await rejected;
  assert.equal(events.at(-1).type, 'retire');
  assert.equal(client.state.status, 'cancelled');
  client.dispose();
});

test('native stream wrapper preserves the exact signed result and separately reports preview accounting', async () => {
  const task = { id: 'task', taskFingerprint: 'signed' };
  const signed = { version: 1, id: 'task', resultFingerprint: 'unchanged' };
  const chunks = [], auxiliary = [];
  const dispatch = createWorkerRuntime({ loadCam: async () => ({ run_task_stream(taskText, contextText, optionsText, callback) {
    assert.deepEqual(JSON.parse(taskText), task);
    assert.equal(JSON.parse(contextText).attemptId, 'roundtrip-id');
    assert.equal(JSON.parse(optionsText).maxPreviewBytes, 1024);
    callback('{}', new Float32Array([0, 0, 0, 1, 1, 1]), new Uint8Array([17]));
    return JSON.stringify({ result: signed, preview: { chunks: 1, retireOnCompletion: true } });
  } }) });
  const result = await dispatch('run', { task, stream: { jobFingerprint: 'job', options: { maxPreviewBytes: 1024 } } }, () => {},
    { attemptId: 'roundtrip-id', onPreview: (...args) => chunks.push(args), onAuxiliary: (value) => auxiliary.push(value) });
  assert.deepEqual(result, signed);
  assert.equal(chunks.length, 1);
  assert.equal(auxiliary[0].preview.chunks, 1);
});

test('stream timing ends at the synchronous WASM export return before auxiliary processing', async () => {
  let completed;
  const dispatch = createWorkerRuntime({ loadCam: async () => ({ run_task_stream() {
    return JSON.stringify({ result: { version: 1, id: 'task' }, preview: {} });
  } }) });
  let auxiliaryFinished;
  await dispatch('run', { task: {}, stream: { jobFingerprint: 'job', options: {} } }, (timing) => {
    if (timing.phase === 'wasm') completed = timing.finishedAt;
  }, { attemptId: 'transport', onAuxiliary() {
    const end = performance.now() + 5;
    while (performance.now() < end) { /* Meaningful processing delay outside WASM. */ }
    auxiliaryFinished = performance.timeOrigin + performance.now();
  } });
  assert.ok(auxiliaryFinished - completed >= 4, 'Auxiliary processing was incorrectly counted as synchronous WASM work');
});

test('a retirement observer edit cannot resolve the newly stale completed result', async () => {
  let edited = false;
  const client = createComputeClient({ workerFactory: streamingFactory(), onPreview: (event) => {
    if (event.type === 'retire' && !edited) { edited = true; client.invalidate({ projectRevision: 2, projectFingerprint: 'edited' }); }
  } });
  await assert.rejects(client.compute(input()), { name: 'AbortError' });
  assert.equal(client.state.status, 'stale');
  client.dispose();
});

test('a retirement observer replacement retains ownership and defeats the outer superseding request', async () => {
  let replacement, restarted = false;
  const stream = streamingFactory();
  const workers = [];
  const client = createComputeClient({ workerFactory: () => {
    const worker = stream();
    const original = worker.handle;
    worker.handle = (message, instance) => {
      if (message.projectRevision === 1 && message.action === 'finish') return;
      original(message, instance);
    };
    workers.push(worker);
    return worker;
  }, onPreview: (event) => {
    if (event.type === 'retire' && !restarted) { restarted = true; replacement = client.compute(input(3)); }
  } });
  const first = client.compute(input(1));
  const rejectFirst = assert.rejects(first, { name: 'AbortError' });
  await pause();
  await assert.rejects(client.compute(input(2)), { name: 'AbortError' });
  await rejectFirst;
  assert.equal((await replacement).projectRevision, 3);
  assert.equal(client.state.projectRevision, 3);
  assert.equal(client.state.status, 'ready');
  assert.ok(workers.every((worker) => worker.terminated));
  client.dispose();
});

function simulationFactory(workers, { foreignBinding = false, noAPI = false, rejectRelease = false } = {}) {
  return () => {
    const worker = factory((message, instance) => queueMicrotask(async () => {
      const value = ['prepare', 'run', 'finish'].includes(message.action) ? bridge(message) : null;
      if (message.action === 'prepare') {
        value.job.jobFingerprint = 'job';
        value.job.tasks = [{ ...value.job.tasks[0], taskFingerprint: 'a'.repeat(64),
          sourceBinding: { part: 0 }, stockId: 'stock', stockProvenance: {
            rotation: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], originModel: [0, 0, 0] } }];
      }
      if (message.action === 'run' && !noAPI) {
        const task = message.payload.task;
        value.taskFingerprint = task.taskFingerprint;
        value.resultFingerprint = 'b'.repeat(64);
        instance.archiveBinding = { stamp: task.stamp, taskFingerprint: task.taskFingerprint,
          setup: task.setup, sourceBinding: task.sourceBinding, stockId: task.stockId,
          resultFingerprint: value.resultFingerprint, postedNcSha256: null, basis: 'planned_source_motion',
          postedRoundedReplay: false, jobFingerprint: 'job', attemptId: message.taskId, handle: 'archive' };
        instance.emit('message', { data: { ...message, type: 'result', payload: value, auxiliary: {
          simulation: { available: true, handle: 'archive', metadata: { version: 1,
            binding: { ...instance.archiveBinding, ...(foreignBinding ? { resultFingerprint: 'c'.repeat(64) } : {}) },
            payloadBytes: 100, maxPayloadBytes: message.payload.stream.options.simulation.maxBytes,
            exportAuthority: false, availableInterval: { firstCompleted: 0, lastCompleted: 1 } } } } } });
        return;
      }
      if (message.action === 'simulation-snapshot') {
        instance.reply(message, { handle: 'archive', binding: instance.archiveBinding,
          cursor: { completed: message.payload.completed, fraction: message.payload.fraction }, exportAuthority: false,
          nativeGrid: [1, 1], displayGrid: [1, 1], lowerMm: [-1], upperMm: [-1],
          stock: { min: [0, 0, -2], max: [1, 1, 0] },
          displayAggregation: 'minimum_lower_and_maximum_upper_over_each_complete_source_block',
          tool: { tipMm: [0, 0, -1] } });
        return;
      }
      if (message.action === 'simulation-release' && rejectRelease) {
        instance.emit('message', { data: { ...message, type: 'error', error: { message: 'archive release failed', code: 'SIMULATION_UNAVAILABLE' } } });
        return;
      }
      instance.reply(message, message.action === 'simulation-release' ? true : value);
    }))();
    workers.push(worker); return worker;
  };
}

test('opt-in simulation retains the same single worker after completion and edit releases it', async () => {
  const workers = [], events = [];
  const client = createComputeClient({ workerFactory: simulationFactory(workers), workerBudget: 3,
    onSimulation: (event) => events.push(event) });
  const response = await client.compute({ ...input(), options: { simulation: { maxBytes: 1024 } } });
  assert.equal(response.metrics.workerBudget, 1);
  assert.equal(response.simulation.available, true);
  assert.equal(workers.length, 1);
  assert.equal(workers[0].terminated, false);
  assert.equal(simulationMemoryUsage().reservedBytes, 1024);
  const taskId = response.simulation.tasks[0].taskId;
  assert.equal((await client.seekSimulation(taskId, { completed: 1, fraction: 0 })).stock.heights[0], -1);
  assert.equal(workers.length, 1);
  assert.equal(events.some((event) => event.type === 'snapshot'), true);
  client.invalidate({ projectRevision: 2, projectFingerprint: 'edited' });
  assert.equal(workers[0].terminated, true);
  assert.equal(simulationMemoryUsage().reservedBytes, 0);
  assert.equal(client.simulation, null);
  await assert.rejects(client.seekSimulation(taskId, { completed: 0, fraction: 0 }), { code: 'SIMULATION_UNAVAILABLE' });
  client.dispose();
});

test('foreign native simulation cannot become available but does not alter checked generation', async () => {
  const workers = [];
  const client = createComputeClient({ workerFactory: simulationFactory(workers, { foreignBinding: true }) });
  const response = await client.compute({ ...input(), options: { simulation: { maxBytes: 1024 } } });
  assert.equal(client.state.status, 'ready');
  assert.equal(response.simulation.available, false);
  assert.equal(response.simulation.tasks[0].available, false);
  assert.equal(workers[0].terminated, true);
  assert.equal(simulationMemoryUsage().reservedBytes, 0);
  client.dispose();
});

test('failed optional archive cleanup quarantines the worker without discarding checked NC', async () => {
  const workers = [];
  const client = createComputeClient({ workerFactory: simulationFactory(workers, { foreignBinding: true, rejectRelease: true }) });
  const response = await client.compute({ ...input(), options: { simulation: { maxBytes: 1024 } } });
  assert.equal(client.state.status, 'ready');
  assert.equal(response.simulation.available, false);
  assert.equal(workers[0].terminated, true);
  assert.equal(simulationMemoryUsage().reservedBytes, 0);
  client.dispose();
});

test('release during generation discards captured archives after the checked result settles', async () => {
  const workers = [];
  let released = false;
  const client = createComputeClient({ workerFactory: simulationFactory(workers), onState: (state) => {
    if (state.stage === 'toolpaths' && !released) { released = true; client.releaseSimulation(); }
  } });
  const response = await client.compute({ ...input(), options: { simulation: { maxBytes: 1024 } } });
  assert.equal(response.simulation.available, false);
  assert.equal(response.simulation.tasks[0].available, false);
  assert.match(response.simulation.reason, /Released during capture/);
  assert.equal(workers[0].terminated, true);
  assert.equal(simulationMemoryUsage().reservedBytes, 0);
  client.dispose();
});

test('a failing completion observer tears down a newly retained archive', async () => {
  const workers = [];
  const client = createComputeClient({ workerFactory: simulationFactory(workers), onState: (state) => {
    if (state.status === 'ready') throw new Error('observer failed');
  } });
  await assert.rejects(client.compute({ ...input(), options: { simulation: { maxBytes: 1024 } } }), /observer failed/);
  assert.equal(client.simulation, null);
  assert.equal(workers[0].terminated, true);
  assert.equal(simulationMemoryUsage().reservedBytes, 0);
  client.dispose();
});

test('an idle retained worker death invalidates archives before another query can hang', async () => {
  const workers = [];
  const client = createComputeClient({ workerFactory: simulationFactory(workers) });
  const response = await client.compute({ ...input(), options: { simulation: { maxBytes: 1024 } } });
  await pause();
  workers[0].emit('error', { message: 'idle worker crash', preventDefault() {} });
  assert.equal(client.simulation.available, false);
  assert.match(client.simulation.reason, /worker stopped/);
  assert.equal(workers[0].terminated, true);
  assert.equal(simulationMemoryUsage().reservedBytes, 0);
  await assert.rejects(client.seekSimulation(response.simulation.tasks[0].taskId, { completed: 0, fraction: 0 }), { name: 'AbortError' });
  client.dispose();
});

test('idle worker death before session ownership cannot advertise a lost native archive', async () => {
  const workers = [];
  const client = createComputeClient({ workerFactory: simulationFactory(workers), onState: (state) => {
    if (state.stage === 'assembling' && !workers[0].terminated) {
      workers[0].emit('error', { message: 'capture instance lost before merge', preventDefault() {} });
    }
  } });
  const response = await client.compute({ ...input(), options: { simulation: { maxBytes: 1024 } } });
  assert.equal(client.state.status, 'ready');
  assert.equal(response.simulation.available, false);
  assert.match(response.simulation.reason, /worker stopped/);
  assert.equal(simulationMemoryUsage().reservedBytes, 0);
  assert.ok(workers.every((worker) => worker.terminated));
  client.dispose();
});
