import test from 'node:test';
import assert from 'node:assert/strict';
Object.defineProperty(globalThis, 'navigator', { value: { hardwareConcurrency: 5 }, configurable: true });
const { GLOBAL_WORKER_BUDGET, reserveWorkerBudget, workerBudgetUsage, WorkerPool } = await import('../pool.js');
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

class Worker {
  constructor() { this.listeners = new Map(); }
  addEventListener(type, listener) { if (!this.listeners.has(type)) this.listeners.set(type, new Set()); this.listeners.get(type).add(listener); }
  removeEventListener(type, listener) { this.listeners.get(type)?.delete(listener); }
  postMessage(message) { queueMicrotask(() => { for (const listener of this.listeners.get('message') ?? []) listener({ data: { ...message, type: 'result', payload: 'done' } }); }); }
  terminate() {}
}

test('caller+inner workers reserve atomically in the same budget as ordinary setup workers', async () => {
  assert.equal(GLOBAL_WORKER_BUDGET, 4);
  const group = await reserveWorkerBudget({ weight: 3 });
  const pool = new WorkerPool({ workerFactory: () => new Worker(), concurrency: 1 });
  assert.equal(workerBudgetUsage().activeWeight, 3);
  assert.equal(await pool.run('task', {}, { protocolVersion: 1, requestId: 'r', projectRevision: 1, projectFingerprint: 'fp' }), 'done');
  await tick();
  assert.equal(workerBudgetUsage().activeWeight, 3);
  group.release(); group.release(); pool.dispose();
  assert.equal(workerBudgetUsage().activeWeight, 0);
  await assert.rejects(reserveWorkerBudget({ weight: 5 }), { code: 'INVALID_WORKER_BUDGET' });
  await assert.rejects(reserveWorkerBudget(), { code: 'INVALID_WORKER_BUDGET' });
});

test('cancelled group waiter admits the next bounded task without partial reservation', async () => {
  const existing = await reserveWorkerBudget({ weight: 2 });
  const abort = new AbortController();
  const pendingGroup = reserveWorkerBudget({ weight: 3, signal: abort.signal });
  const rejected = assert.rejects(pendingGroup, { name: 'AbortError' });
  let acquired = false;
  const smaller = reserveWorkerBudget({ weight: 1 }).then((lease) => { acquired = true; return lease; });
  await tick();
  assert.equal(acquired, false); // FIFO group fairness, no partial3-permit hold.
  assert.equal(workerBudgetUsage().activeWeight, 2);
  abort.abort(); await rejected;
  const lease = await smaller;
  assert.equal(workerBudgetUsage().activeWeight, 3);
  lease.release(); existing.release();
  assert.equal(workerBudgetUsage().activeWeight, 0);
});

test('a whole group waits for every required permit and releases exactly once', async () => {
  const first = await reserveWorkerBudget({ weight: 1 });
  let admitted = false;
  const pending = reserveWorkerBudget({ weight: 4 }).then((lease) => { admitted = true; return lease; });
  await tick();
  assert.equal(admitted, false);
  assert.equal(workerBudgetUsage().activeWeight, 1);
  first.release();
  const group = await pending;
  assert.equal(workerBudgetUsage().activeWeight, 4);
  group.release(); group.release();
  assert.equal(workerBudgetUsage().activeWeight, 0);
});
