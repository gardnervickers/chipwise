import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, readFile, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';

const root = fileURLToPath(new URL('../', import.meta.url));
const directory = await mkdtemp(join(tmpdir(), 'chipwise-rayon-helper-'));
const filename = join(directory, 'workerHelpers.no-bundler.js');
await writeFile(filename, await readFile(join(root, 'tests/fixtures/wasm-bindgen-rayon/workerHelpers.no-bundler.js')));
await writeFile(join(directory, 'package.json'), '{"type":"module"}');
const applied = spawnSync('patch', ['-p1', '--batch', '--forward', '-i', join(root, 'patches/camlib-wasm-worker-ownership.patch')], { cwd: directory, encoding: 'utf8' });
assert.equal(applied.status, 0, applied.stderr + applied.stdout);
after(() => rm(directory, { recursive: true, force: true }));
let instance = 0;
const load = async () => {
  globalThis.self = new EventTarget();
  return import(pathToFileURL(filename) + `?case=${++instance}`);
};
const builder = (count = 2) => ({ numThreads: () => count, receiver: () => 1, mainJS: () => 'test-module', build() { this.built = true; } });
class OwnedWorker extends EventTarget {
  sent = 0; ended = 0;
  constructor(mode = 'ready') { super(); this.mode = mode; }
  postMessage() {
    this.sent++;
    if (this.mode === 'send-error') throw new Error('post failed');
    queueMicrotask(() => this.dispatchEvent(new MessageEvent('message', { data: {
      type: this.mode === 'init-error' ? 'wasm_bindgen_worker_error' : 'wasm_bindgen_worker_ready', message: 'init failed',
    } })));
  }
  async terminate() { this.ended++; return { closed: this.mode !== 'refuse-stop' }; }
}
const closed = { closed: true, pendingCreations: 0, liveWorkers: 0 };

test('ownership is mandatory and pool budget is bounded before creation', async () => {
  const helper = await load();
  await assert.rejects(helper.startWorkers({}, {}, builder()), /owned/);
  let created = 0;
  helper.setThreadWorkerFactory(() => { created++; return new OwnedWorker(); });
  await assert.rejects(helper.startWorkers({}, {}, builder(17)), /between 1 and 16/);
  assert.equal(created, 0);
});

test('every ready child remains owned until acknowledged pool teardown', async () => {
  const helper = await load(), handles = [], plan = builder(3);
  helper.setThreadWorkerFactory(() => { const worker = new OwnedWorker(); handles.push(worker); return worker; });
  await helper.startWorkers({}, {}, plan);
  assert.equal(plan.built, true);
  assert.equal(helper.threadWorkerCount(), 3);
  assert.deepEqual(await helper.terminateThreadWorkers(), closed);
  assert.ok(handles.every((worker) => worker.ended === 1));
  assert.throws(() => helper.setThreadWorkerFactory(() => new OwnedWorker()), /retired/);
});

test('partial initialization failure terminates all created siblings', async () => {
  const helper = await load(), handles = [];
  helper.setThreadWorkerFactory(() => { const worker = new OwnedWorker(handles.length === 1 ? 'init-error' : 'ready'); handles.push(worker); return worker; });
  await assert.rejects(helper.startWorkers({}, {}, builder(3)), /init failed/);
  assert.deepEqual(await helper.terminateThreadWorkers(), closed);
  assert.ok(handles.every((worker) => worker.ended >= 1));
});

test('late factory creation must quiesce before a closed acknowledgement', async () => {
  const helper = await load();
  let release, entered;
  const active = new Promise((resolve) => { entered = resolve; });
  const delayed = new Promise((resolve) => { release = resolve; });
  const worker = new OwnedWorker();
  helper.setThreadWorkerFactory(() => { entered(); return delayed; });
  const startup = helper.startWorkers({}, {}, builder(1));
  const rejected = assert.rejects(startup, /retired/);
  await active;
  let acknowledged = false;
  const teardown = helper.terminateThreadWorkers().then((ack) => { acknowledged = true; return ack; });
  await Promise.resolve();
  assert.equal(acknowledged, false);
  release(worker);
  assert.deepEqual(await teardown, closed);
  await rejected;
  assert.equal(worker.sent, 0);
  assert.equal(worker.ended, 1);
});

test('failure to terminate stays fail-closed with a live handle', async () => {
  const helper = await load();
  helper.setThreadWorkerFactory(() => new OwnedWorker('refuse-stop'));
  await helper.startWorkers({}, {}, builder(1));
  const ack = await helper.terminateThreadWorkers();
  assert.equal(ack.closed, false);
  assert.equal(ack.liveWorkers, 1);
});

test('postMessage failure cleans ready listeners and produces no orphan rejection', async () => {
  const helper = await load(), worker = new OwnedWorker('send-error');
  helper.setThreadWorkerFactory(() => worker);
  await assert.rejects(helper.startWorkers({}, {}, builder(1)), /post failed/);
  assert.deepEqual(await helper.terminateThreadWorkers(), closed);
  assert.equal(worker.ended, 1);
});
