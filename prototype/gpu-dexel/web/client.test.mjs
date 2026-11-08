// Transport-only regression tests; these are not GPU execution evidence.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createGpuProofClient } from './client.mjs';
class ControlledWorker {
  postMessage(value) { this.request = value; }
  terminate() { this.terminated = true; }
  emit(type, extra = {}) { this.onmessage({ data: { ...this.request, type, ...extra } }); }
}
test('constructor preserves the fixed two-request resource bound', () => {
  for (const maxInFlight of [0, -1, NaN, Infinity, 3, 1.5]) assert.throws(() => createGpuProofClient({ maxInFlight }));
});
test('serialization errors reject and leave no pending publication', async () => {
  const client = createGpuProofClient();
  const cyclic = {}; cyclic.self = cyclic;
  for (const value of [cyclic, { n: 1n }]) {
    await assert.rejects(client.run(value));
    assert.equal(client.state.status, 'error'); assert.equal(client.state.result, null); assert.equal(client.ownedWorkers, 0);
  }
  client.dispose();
});
test('cancel and stale completion cannot overwrite a newer result', async () => {
  const workers = [], client = createGpuProofClient({ workerFactory: () => { const worker = new ControlledWorker(); workers.push(worker); return worker; } });
  const old = client.run({ id: 'old' }), rejected = assert.rejects(old, { name: 'AbortError' });
  workers[0].emit('started'); client.cancel();
  assert.equal(client.state.result, null); await rejected;
  const newer = client.run({ id: 'new' }); workers[1].emit('result', { result: { status: 'complete', id: 'new' } });
  await newer;
  workers[0].emit('result', { result: { status: 'complete', id: 'old' } });
  assert.equal(client.state.result.id, 'new'); assert.equal(client.ownedWorkers, 0);
  assert(client.events.some(event => event.type === 'stale-completion')); client.dispose();
});
test('capacity refusal and allocation errors never preserve an accepted result', async () => {
  const workers = [], client = createGpuProofClient({ maxInFlight: 1, workerFactory: () => { const worker = new ControlledWorker(); workers.push(worker); return worker; } });
  const first = client.run({}), rejected = assert.rejects(first, { name: 'AbortError' });
  await assert.rejects(client.run({}), /capacity/); await rejected;
  assert.equal(client.state.result, null); workers[0].emit('result', { result: { status: 'complete' } });
  assert.equal(client.state.status, 'resource-refused'); client.dispose(); assert.equal(client.ownedWorkers, 0);
  const failed = createGpuProofClient({ workerFactory() { throw new Error('injected allocation failure'); } });
  await assert.rejects(failed.run({}), /allocation/); assert.equal(failed.state.result, null); assert.equal(failed.ownedWorkers, 0); failed.dispose();
});
