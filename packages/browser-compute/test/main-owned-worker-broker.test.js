import test from 'node:test';
import assert from 'node:assert/strict';
import { MessageChannel } from 'node:worker_threads';
import { createMainOwnedWorkerBroker, createBrokeredWorkerFactory,
  OWNED_WORKER_PROTOCOL, OWNED_WORKER_VERSION } from '../main-owned-worker-broker.js';

// These tests exercise transport/ownership over real MessagePorts and fake
// Worker handles. They do not establish browser WASM/Rayon execution or OS exit.
const epoch = 'owned-test-epoch';
const wire = (type, values = {}, generation = epoch) => ({ protocol:OWNED_WORKER_PROTOCOL,
  version:OWNED_WORKER_VERSION, epoch:generation, type, ...values });
const deferred = () => { let resolve, reject; const promise = new Promise((yes, no) => { resolve=yes; reject=no; }); return { promise, resolve, reject }; };
const tick = () => new Promise((resolve) => setImmediate(resolve));
async function until(predicate) { for (let i=0; i<30; i++) { if (predicate()) return; await tick(); } assert.fail('Transport did not settle'); }
const isPort = (value) => value?.constructor?.name === 'MessagePort';
function copied(payload, transfer = []) {
  return structuredClone({ payload, ports:transfer.filter(isPort) }, { transfer });
}
class FakeWorker extends EventTarget {
  ended = 0; received = []; callback;
  constructor(callback) { super(); this.callback = callback; }
  postMessage(payload, transfer = []) {
    const message = copied(payload, transfer); this.received.push(message);
    this.callback?.(message.payload, message.ports);
  }
  emit(payload, transfer = []) {
    const message = copied(payload, transfer);
    this.dispatchEvent(new MessageEvent('message', { data:message.payload, ports:message.ports }));
  }
  terminate() { this.ended++; } // Browser contract: void, NOT an exit acknowledgement.
}
function fixture({ maxChildren = 2, childFactory, callerFactory, ready = true, onTask, closeTimeoutMs, onEvent } = {}) {
  const real = [], caller = { port:null, factory:null, payload:null };
  const createCaller = () => new FakeWorker((message) => {
    assert.equal(message.type, 'connect'); caller.port = message.port; caller.payload = message.payload;
    caller.factory = createBrokeredWorkerFactory({ port:message.port, epoch:message.epoch, maxChildren:message.maxChildren });
    caller.port.addEventListener('message', ({ data }) => {
      if (data.type === 'task-request') onTask?.(data, caller.port);
    });
    caller.port.start();
    if (ready) caller.port.postMessage(wire('caller-ready', { payload:{ initialized:true } }));
  });
  const broker = createMainOwnedWorkerBroker({ callerURL:'blob:verified-caller', childURLs:['blob:verified-helper'],
    maxChildren, epoch, closeTimeoutMs, onEvent, channelFactory:() => new MessageChannel(),
    workerFactory:(url, options, context) => {
      const handle = context.role === 'caller' ? (callerFactory?.(context, createCaller) ?? createCaller())
        : (childFactory?.(context) ?? new FakeWorker());
      real.push({ url, options, context, handle }); return handle;
    } });
  return { broker, caller, real };
}

test('main owns the actual caller and every bounded child and reports context retirement without invented exit ACKs', async () => {
  const { broker, caller, real } = fixture();
  assert.deepEqual(await broker.start({ compiledCode:'verified' }), { initialized:true });
  const children = await Promise.all([caller.factory.factory('blob:verified-helper'), caller.factory.factory(new URL('blob:verified-helper'))]);
  assert.equal(children.length, 2); assert.equal(real.length, 3);
  assert.equal(broker.state.ownedWorkers, 3);
  await assert.rejects(caller.factory.factory('blob:verified-helper'), { code:'THREAD_BROKER_OWNERSHIP_INVALID' });
  const close = broker.close(); assert.equal(broker.close('again'), close);
  const proof = await close;
  assert.deepEqual(proof, { closed:true, contextRetired:true, contextDisposed:true, creationSealed:true,
    policyStatus:'contexts-retired', retirement:'termination-issued', actualExitConfirmed:false,
    epoch, pendingCreations:0, ownedWorkers:0, terminationRequested:3, callerWorkers:1, childWorkers:2 });
  assert.equal('liveWorkers' in proof, false);
  assert.ok(real.every(({ handle }) => handle.ended === 1));
  assert.equal(broker.state.phase, 'closed');
  await assert.rejects(broker.start({}), { code:'THREAD_BROKER_CLOSED' });
  await assert.rejects(broker.request('run', {}), { code:'THREAD_BROKER_CLOSED' });
  caller.port.close();
});

test('task RPC captures mutable inputs, restricts actions and rejects concurrent calls and stale results', async () => {
  const commands = [], progress = [];
  const { broker, caller } = fixture({ onTask:(message) => commands.push(message) });
  await broker.start({});
  await assert.rejects(broker.request('arbitrary-operation', {}), { code:'INVALID_REQUEST' });
  const payload = { taskJSON:'exact-signed-task' };
  const running = broker.request('run', payload, { onProgress:(value) => progress.push(value) });
  payload.taskJSON = 'changed';
  await assert.rejects(broker.request('run', {}), { code:'THREAD_BROKER_BUSY' });
  await until(() => commands.length === 1);
  assert.equal(commands[0].payload.taskJSON, 'exact-signed-task');
  caller.port.postMessage(wire('task-result', { requestId:commands[0].requestId, payload:'stale' }, 'old-epoch'));
  caller.port.postMessage(wire('task-result', { requestId:commands[0].requestId + 1, payload:'wrong-request' }));
  caller.port.postMessage(wire('task-progress', { requestId:commands[0].requestId, payload:{ completed:1 } }));
  caller.port.postMessage(wire('task-result', { requestId:commands[0].requestId, payload:'exact-result' }));
  assert.equal(await running, 'exact-result'); assert.deepEqual(progress, [{ completed:1 }]);
  assert.equal(broker.state.rejectedMessages, 2);
  const finishing = broker.request('finish', { jobJSON:'signed-job', orderedResultsJSON:'ordered-results' });
  await until(() => commands.length === 2);
  assert.equal(commands[1].action, 'finish');
  assert.deepEqual(commands[1].payload, { jobJSON:'signed-job', orderedResultsJSON:'ordered-results' });
  caller.port.postMessage(wire('task-result', { requestId:commands[1].requestId, payload:'exact-finished-job' }));
  assert.equal(await finishing, 'exact-finished-job');
  await broker.close(); caller.port.close();
});

test('child proxy forwards buffers, MessageEvent ports, listeners and once handlers in both directions', async () => {
  const { broker, caller, real } = fixture({ maxChildren:1 });
  await broker.start({}); const proxy = await caller.factory.factory('blob:verified-helper');
  const child = real[1].handle;
  const outbound = new Uint8Array([1,2,3]); const outboundChannel = new MessageChannel();
  proxy.postMessage({ bytes:outbound, port:outboundChannel.port2 }, [outbound.buffer, outboundChannel.port2]);
  assert.equal(outbound.byteLength, 0);
  await until(() => child.received.length === 1);
  assert.deepEqual([...child.received[0].payload.bytes], [1,2,3]);
  const viaPort = deferred(); outboundChannel.port1.once('message', viaPort.resolve);
  child.received[0].payload.port.postMessage('main-to-child-port');
  assert.equal(await viaPort.promise, 'main-to-child-port');
  const events = [], once = (event) => events.push(['once', event.data]);
  const removed = () => assert.fail('Removed listener fired');
  proxy.addEventListener('message', once, { once:true }); proxy.addEventListener('message', removed); proxy.removeEventListener('message', removed);
  const incoming = deferred(); proxy.onmessage = incoming.resolve;
  const inbound = new Uint8Array([8,9]); const inboundChannel = new MessageChannel();
  child.emit({ bytes:inbound }, [inbound.buffer, inboundChannel.port2]);
  assert.equal(inbound.byteLength, 0);
  const received = await incoming.promise;
  assert.deepEqual([...received.data.bytes], [8,9]); assert.equal(received.ports.length, 1);
  const viaInbound = deferred(); inboundChannel.port1.once('message', viaInbound.resolve);
  received.ports[0].postMessage('child-to-main-port'); assert.equal(await viaInbound.promise, 'child-to-main-port');
  child.emit('second'); await tick(); await tick(); assert.equal(events.length, 1);
  received.ports[0].close(); inboundChannel.port1.close(); outboundChannel.port1.close(); child.received[0].payload.port.close();
  await caller.factory.close(); assert.equal(child.ended, 1);
  assert.equal(caller.factory.state.ownedProxies, 0);
  assert.throws(() => proxy.postMessage('late'), { code:'THREAD_BROKER_CLOSED' });
  await broker.close(); assert.equal(child.ended, 1); caller.port.close();
});

test('unknown helper URLs, invalid module options and malformed/out-of-epoch spawn messages never create workers', async () => {
  const { broker, caller, real } = fixture({ maxChildren:1 });
  await broker.start({});
  caller.port.postMessage(wire('child-create', { childId:1, url:'blob:verified-helper', options:{ type:'module' } }, 'old-epoch'));
  caller.port.postMessage(wire('child-create', { childId:17, url:'blob:verified-helper', options:{ type:'module' } }));
  caller.port.postMessage({ type:'child-create', childId:1, url:'blob:verified-helper' });
  await assert.rejects(caller.factory.factory('blob:unverified-helper'), { code:'THREAD_BROKER_PROTOCOL_INVALID' });
  assert.equal(real.length, 1); assert.equal(broker.state.childSlots, 0);
  assert.ok(broker.state.rejectedMessages >= 3);
  await caller.factory.close(); await broker.close(); caller.port.close();
  const next = fixture({ maxChildren:1 }); await next.broker.start({});
  await assert.rejects(next.caller.factory.factory('blob:verified-helper', { type:'classic' }), { code:'THREAD_BROKER_PROTOCOL_INVALID' });
  assert.equal(next.real.length, 1); await next.broker.close(); next.caller.port.close();
});

test('abort while a caller constructor is pending retains ownership until its late handle is terminated', async () => {
  const factory = deferred(), acquired = deferred();
  const { broker, real } = fixture({ callerFactory:() => { acquired.resolve(); return factory.promise; } });
  const controller = new AbortController(); const starting = broker.start({}, { signal:controller.signal });
  const rejected = assert.rejects(starting, { name:'AbortError' });
  await acquired.promise; controller.abort();
  let finished = false; const closing = broker.close().then((proof) => { finished=true; return proof; });
  await tick(); assert.equal(finished, false); assert.equal(broker.state.pendingCreations, 1);
  const worker = new FakeWorker(); factory.resolve(worker);
  const proof = await closing; await rejected;
  assert.equal(worker.ended, 1); assert.equal(proof.terminationRequested, 1); assert.equal(proof.pendingCreations, 0);
  assert.equal(real.length, 1); assert.deepEqual(worker.received, []);
});

test('hard cancellation during blocked caller work directly retires caller and children without a caller reply', async () => {
  const commands = [];
  const { broker, caller, real } = fixture({ maxChildren:1, onTask:(message) => commands.push(message) });
  await broker.start({}); await caller.factory.factory('blob:verified-helper');
  const controller = new AbortController(); const running = broker.request('run', { taskJSON:'blocking sync WASM' }, { signal:controller.signal });
  const rejected = assert.rejects(running, { name:'AbortError' });
  await until(() => commands.length === 1); controller.abort(); await rejected;
  const proof = await broker.close(); assert.equal(proof.terminationRequested, 2);
  assert.ok(real.every(({ handle }) => handle.ended === 1));
  assert.equal(broker.state.phase, 'closed'); caller.port.close();
});

test('close seals creation before awaiting a pending child and retires its late factory resolution', async () => {
  const factory = deferred(), acquired = deferred();
  const { broker, caller } = fixture({ maxChildren:1, childFactory:() => { acquired.resolve(); return factory.promise; } });
  await broker.start({});
  const creating = caller.factory.factory('blob:verified-helper'); creating.catch(() => {});
  await acquired.promise;
  let finished = false; const closing = broker.close().then((proof) => { finished=true; return proof; });
  await tick(); assert.equal(finished, false); assert.equal(broker.state.pendingCreations, 1);
  const child = new FakeWorker(); factory.resolve(child); const proof = await closing;
  assert.equal(child.ended, 1); assert.equal(proof.childWorkers, 1); assert.equal(proof.terminationRequested, 2);
  assert.equal(proof.creationSealed, true); caller.port.close();
});

test('caller-side child abort waits for retirement of a pending real child before helper teardown closes', async () => {
  const factory = deferred(), acquired = deferred();
  const { broker, caller } = fixture({ maxChildren:1, childFactory:() => { acquired.resolve(); return factory.promise; } });
  await broker.start({}); const controller = new AbortController();
  const creating = caller.factory.factory('blob:verified-helper', { type:'module' }, { signal:controller.signal });
  const rejected = assert.rejects(creating, { name:'AbortError' });
  await acquired.promise; controller.abort();
  let closed = false; const closing = caller.factory.close().then(() => { closed=true; });
  await tick(); assert.equal(closed, false);
  const child = new FakeWorker(); factory.resolve(child); await closing; await rejected;
  assert.equal(child.ended, 1); assert.equal(caller.factory.state.ownedProxies, 0);
  await broker.close(); caller.port.close();
});

test('timeout cannot prove retirement or authorize fallback and late constructors remain tracked afterward', async () => {
  const factory = deferred(), acquired = deferred();
  const { broker, caller } = fixture({ maxChildren:1, closeTimeoutMs:10,
    childFactory:() => { acquired.resolve(); return factory.promise; } });
  await broker.start({}); caller.factory.factory('blob:verified-helper').catch(() => {}); await acquired.promise;
  await assert.rejects(broker.close(), { code:'THREAD_BROKER_TEARDOWN_UNPROVED' });
  assert.equal(broker.state.phase, 'teardown-failed'); assert.equal(broker.state.pendingCreations, 1);
  const child = new FakeWorker(); factory.resolve(child); await until(() => child.ended === 1);
  assert.equal(broker.state.phase, 'teardown-failed');
  await assert.rejects(broker.close(), { code:'THREAD_BROKER_TEARDOWN_UNPROVED' }); caller.port.close();
});

test('unknown factory handles and throwing or refused termination fail closed', async () => {
  for (const mode of ['unknown', 'throw', 'refuse']) {
    const { broker, caller, real } = fixture({ maxChildren:1, childFactory:() => {
      if (mode === 'unknown') return {};
      const worker = new FakeWorker();
      worker.terminate = () => { if (mode === 'throw') throw new Error('host refused'); return { closed:false }; };
      return worker;
    } });
    await broker.start({});
    const created = caller.factory.factory('blob:verified-helper'); created.catch(() => {});
    await until(() => real.length === 2 && (mode === 'unknown' || broker.state.pendingCreations === 0));
    await assert.rejects(broker.close(), { code:'THREAD_BROKER_TEARDOWN_UNPROVED' });
    assert.equal(broker.state.phase, 'teardown-failed'); assert.equal(broker.state.ownedWorkers, 1);
    caller.port.close();
  }
});

test('a Worker handle cannot be reused for the caller and a child', async () => {
  let actualCaller;
  const { broker, caller } = fixture({ maxChildren:1, callerFactory:(_context, create) => { actualCaller=create(); return actualCaller; }, childFactory:() => actualCaller });
  await broker.start({}); caller.factory.factory('blob:verified-helper').catch(() => {});
  await until(() => broker.state.phase === 'teardown-failed' || broker.state.phase === 'closing');
  await assert.rejects(broker.close(), { code:'THREAD_BROKER_TEARDOWN_UNPROVED' }); caller.port.close();
});

test('new callers and task commands refuse external shared memory so old WASM state cannot be reused', async () => {
  const { broker, caller, real } = fixture();
  const memory = new WebAssembly.Memory({ initial:1, maximum:2, shared:true });
  for (const payload of [{ memory }, { nested:{ buffer:memory.buffer } }, new Map([['old', new Set([new Uint8Array(memory.buffer)])]])]) {
    await assert.rejects(broker.start(payload), { code:'THREAD_BROKER_SHARED_STATE_REFUSED' });
  }
  assert.equal(real.length, 0); await broker.start({});
  await assert.rejects(broker.request('prepare', { memory }), { code:'THREAD_BROKER_SHARED_STATE_REFUSED' });
  assert.equal(broker.state.phase, 'ready'); await broker.close(); caller.port.close();
});

test('stale child traffic after retirement cannot publish messages or create a replacement child', async () => {
  const { broker, caller, real } = fixture({ maxChildren:1 });
  await broker.start({}); const proxy = await caller.factory.factory('blob:verified-helper');
  let published = 0; proxy.onmessage = () => published++;
  await proxy.terminate(); assert.equal(real[1].handle.ended, 1);
  real[1].handle.emit({ type:'late-success' });
  caller.port.postMessage(wire('child-create', { childId:1, url:'blob:verified-helper', options:{ type:'module' } }));
  await tick(); await tick(); assert.equal(published, 0); assert.equal(real.length, 2);
  await broker.close(); caller.port.close();
});

test('pre-aborted start creates no caller and repeated close is idempotent', async () => {
  const { broker, real } = fixture(); const controller = new AbortController(); controller.abort();
  await assert.rejects(broker.start({}, { signal:controller.signal }), { name:'AbortError' });
  const proof = await broker.close(); assert.equal(real.length, 0); assert.equal(proof.terminationRequested, 0);
  assert.equal(proof.callerWorkers, 0); assert.equal(proof.contextRetired, true);
});

test('idle failure seals transport before synchronous reentrant ownership notification',async () => {
  let fixtureValue,refused;
  fixtureValue=fixture({ onEvent:event=>{
    if(event.type==='group-failure') {
      assert.equal(fixtureValue.broker.state.phase,'closing');
      refused=assert.rejects(fixtureValue.broker.request('simulation-snapshot',{ handle:'old' }),{ code:'THREAD_BROKER_CLOSED' });
      assert.equal(event.error.code,'THREAD_BROKER_WORKER_FAILED');
    }
  } });
  await fixtureValue.broker.start({});
  const failure=new Event('error');Object.defineProperty(failure,'message',{ value:'idle caller failure' });
  fixtureValue.real[0].handle.dispatchEvent(failure);
  assert.ok(refused);await refused;await fixtureValue.broker.close();fixtureValue.caller.port.close();
});
