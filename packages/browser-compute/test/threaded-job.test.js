import test from 'node:test';
import assert from 'node:assert/strict';
Object.defineProperty(globalThis, 'navigator', { value: { hardwareConcurrency: 5 }, configurable: true });
const { runThreadedJob } = await import('../threaded-job.js');
const identity = { buildId: 'a'.repeat(64), variant: 'threaded', apiVersion: 1,
  wasmSha256: 'b'.repeat(64), bindingsSha256: 'c'.repeat(64), sourceGraphSha256: 'd'.repeat(64) };
const singleId = 'e'.repeat(64);
function input() { return { stamp: { requestId: 'request', projectId: 'doc', projectRevision: 2, projectFingerprint: 'fp', sourceHash: 'source', generationId: 'nonce' },
  analysis: {}, mesh: { positions: [0, 0, 0, 1, 0, 0, 0, 1, 0], indices: [0, 1, 2] },
  library: { tools: [], machine: {} }, project: { operations: [] }, plan: { setups: [{ tool: 'em6' }] } }; }
const stamp = (request, buildId) => ({ ...request.stamp, protocolVersion: 1, planFingerprint: request.stamp.projectFingerprint, engineBuildId: buildId });
function harness({ mode = 'shared-wasm', foreign = false, failedClose = false, onRun, loadFailure = false } = {}) {
  const record = { released: 0, disposed: 0, baselineRuns: [], closed: 0, requests: [] };
  const graph = { identity, helperURL: 'blob:helper', bindingsURL: 'blob:bindings', module: {}, discarded: false,
    dispose() { if (!this.discarded) { this.discarded = true; record.disposed++; } } };
  let config, job;
  const broker = { get state() { return { epoch: config.epoch }; },
    async start(payload) {
      record.start = payload;
      return { mode, reason: mode !== 'shared-wasm' ? 'unavailable' : undefined, memoryCreatedInCaller: true,
        sharedMemory: true, sourceGraphSha256: identity.sourceGraphSha256, compiledIdentity: { buildId: identity.buildId } };
    },
    async request(action, payload, options) {
      record.requests.push(action);
      if (action === 'prepare') { record.prepared = payload; const s = { ...payload.context.stamp, engineBuildId: identity.buildId, inputFingerprint: 'input' };
        job = { version: 1, stamp: s, tasks: [{ id: 'task', stamp: s, taskFingerprint: 'f'.repeat(64), independentStock: true, dependsOn: [] }] };return job; }
      if (action === 'run') {
        if (onRun) return onRun(payload, options);
        return { mode: 'shared-wasm', result: JSON.stringify({ version: 1, stamp: foreign ? { ...job.stamp, projectRevision: 99 } : job.stamp,
          taskFingerprint: payload.task.taskFingerprint, id: payload.task.id }), metrics: { peak_active_jobs: 2 } };
      }
      if (action === 'finish') return { version: 1, stamp: job.stamp, status: 'complete', programs: [], operationOutcomes: [] };
      if (action === 'dispose') return { scope: 'child-helper-bookkeeping', actualExitConfirmed: false };
      throw new Error(action);
    },
    async close() {
      record.closed++;
      if (failedClose) throw new Error('unsettled owned factory');
      return { epoch: config.epoch, closed: true, contextRetired: true, contextDisposed: true, creationSealed: true,
        policyStatus: 'contexts-retired', retirement: 'termination-issued', actualExitConfirmed: false,
        pendingCreations: 0, ownedWorkers: 0, callerWorkers: 1, childWorkers: config.maxChildren, terminationRequested: config.maxChildren + 1 };
    } };
  const options = { innerWorkers: 2, artifactBaseURL: 'https://chipwise.test/',
    buildInfo: { variants: { threaded: { directory: 'step2cam-threaded' }, single: { engine_build_id: singleId } } },
    admit: async ({ weight }) => ({ weight, release() { assert.equal(graph.discarded || !record.start, true);record.released++; } }),
    loadGraph: async () => { if (loadFailure) throw new Error('optional graph unavailable');return graph; },
    makeBroker: (value) => { config = value;return broker; },
    makeBaseline: () => ({
      async compute(request) { assert.equal(record.released, 1); record.baselineRuns.push(request);return { ...request.stamp, result: { stamp: stamp(request, singleId), status: 'complete' }, metrics: {} }; },
      cancel() {}, dispose() {},
    }) };
  return { options, record, graph, broker };
}
test('threaded job preserves signed engine values and retires all contexts before releasing its sole main lease', async () => {
  const h = harness(), source = input();
  const response = await runThreadedJob(source, h.options);
  assert.equal(response.threading.mode, 'shared-wasm');
  assert.equal(response.result.stamp.engineBuildId, identity.buildId);
  assert.equal(response.threading.taskMetrics[0].metrics.peak_active_jobs, 2);
  assert.equal(response.threading.retirement.actualExitConfirmed, false);
  assert.equal(response.threading.retirement.terminationRequested, 3);
  assert.equal(h.record.start.admissionToken.weight, 3);
  assert.equal(h.record.start.memory, undefined);
  assert.equal(h.record.released, 1); assert.equal(h.record.disposed, 1); assert.equal(h.record.closed, 1);
  assert.deepEqual(h.record.requests, ['prepare', 'run', 'finish']);
  assert.equal(response.threading.localShutdownDiagnostic.requested, false);
});
test('unavailable startup retires its own group then re-prepares only captured authoring input in baseline', async () => {
  const h = harness({ mode: 'single-required' }), source = input();
  let admit;
  h.options.admit = ({ weight }) => new Promise(resolve => { admit = () => resolve({ weight, release() { h.record.released++; } }); });
  const pending = runThreadedJob(source, h.options);
  source.plan.setups[0].tool = 'mutated';admit();
  const response = await pending;
  assert.equal(response.threading.mode, 'single-worker-fallback');
  assert.equal(h.record.baselineRuns[0].plan.setups[0].tool, 'em6');
  assert.equal(h.record.baselineRuns[0].task, undefined);
  assert.equal(h.record.baselineRuns[0].options.workerBudget, 1);
  assert.equal(response.result.stamp.engineBuildId, singleId);
});
test('a trap fallback is owned by MAIN after retirement, never by the blocked caller facade', async () => {
  const h = harness({ onRun: async () => ({ mode: 'single-required', reason: 'actual WASM trap requires main retirement' }) });
  const result = await runThreadedJob(input(), h.options);
  assert.equal(result.threading.mode, 'single-worker-fallback');
  assert.equal(h.record.closed, 1); assert.equal(h.record.released, 1); assert.equal(h.record.baselineRuns.length, 1);
});
test('cancel during blocked execution rejects acceptance, retires the group and does not start fallback', async () => {
  let started;
  const begun = new Promise(resolve => { started = resolve; });
  const h = harness({ onRun: (_payload, { signal }) => new Promise((_resolve, reject) => {
    started();signal.addEventListener('abort', () => reject(Object.assign(new Error('cancelled'), { name: 'AbortError' })), { once: true });
  }) });
  const abort = new AbortController();
  const pending = runThreadedJob(input(), { ...h.options, signal: abort.signal });
  const rejected = assert.rejects(pending, { name: 'AbortError' });
  await begun;abort.abort();await rejected;
  assert.equal(h.record.closed, 1);assert.equal(h.record.released, 1);assert.deepEqual(h.record.baselineRuns, []);
});
test('foreign native output fails closed and an unproved retirement keeps admission held', async () => {
  const foreign = harness({ foreign: true });
  await assert.rejects(runThreadedJob(input(), foreign.options), { code: 'RESULT_MISMATCH' });
  assert.equal(foreign.record.released, 1);assert.deepEqual(foreign.record.baselineRuns, []);
  const uncertain = harness({ mode: 'single-required', failedClose: true });
  await assert.rejects(runThreadedJob(input(), uncertain.options), /unsettled owned factory/);
  assert.equal(uncertain.record.released, 0);assert.deepEqual(uncertain.record.baselineRuns, []);
  assert.equal(uncertain.graph.discarded, true);
});
test('graph loading failure and pre-start abort release only genuinely never-created contexts', async () => {
  const h = harness({ loadFailure: true });
  const result = await runThreadedJob(input(), h.options);
  assert.equal(result.threading.retirement.phase, 'before-worker-creation');
  assert.equal(result.threading.retirement.terminationRequested, 0);
  assert.equal(h.record.start, undefined);assert.equal(h.record.released, 1);
  const abort = new AbortController();abort.abort();const cancelled = harness();
  await assert.rejects(runThreadedJob(input(), { ...cancelled.options, signal: abort.signal }), { name: 'AbortError' });
  assert.equal(cancelled.record.start, undefined);assert.equal(cancelled.record.released, 0);
  const retained = harness();
  await assert.rejects(runThreadedJob({ ...input(), options: { simulation: true } }, retained.options), { code: 'UNSUPPORTED_THREAD_OPTIONS' });
  assert.equal(retained.record.start, undefined);
});
