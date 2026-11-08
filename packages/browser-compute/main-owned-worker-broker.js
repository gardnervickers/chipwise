// Optional transport for one trusted, independently terminable threaded caller.
// Main owns every real Worker; the caller receives only bounded child proxies.
// Acquire the complete 1+N admission lease BEFORE start(), and release it only
// after accepting close()'s explicit context-retirement policy. This transport
// does not acquire/release leases, load code, verify artifacts or reuse engines.
import { abortError, ComputeError, errorFromRecord, errorRecord } from './protocol.js';

export const OWNED_WORKER_PROTOCOL = 'chipwise-main-owned-workers';
export const OWNED_WORKER_VERSION = 1;
const ACTIONS = new Set(['prepare', 'run', 'finish', 'dispose', 'simulation-snapshot', 'simulation-snapshot-time', 'simulation-timeline', 'simulation-probe', 'simulation-release']);
const EVENTS = new Set(['message', 'error', 'messageerror']);
const LIMIT = 16;
const fault = (message, code = 'THREAD_BROKER_PROTOCOL_INVALID', details) => new ComputeError(message, code, details);
const object = (value) => value !== null && typeof value === 'object';
const index = (value, maximum = Number.MAX_SAFE_INTEGER) => Number.isSafeInteger(value) && value > 0 && value <= maximum;
const deferred = () => {
  let resolve, reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  // Teardown may settle a request before its consumer installs a handler.
  promise.catch(() => {});
  return { promise, resolve, reject };
};
const wire = (epoch, type, values = {}) => ({ protocol:OWNED_WORKER_PROTOCOL, version:OWNED_WORKER_VERSION, epoch, type, ...values });
const matches = (value, epoch) => object(value) && value.protocol === OWNED_WORKER_PROTOCOL
  && value.version === OWNED_WORKER_VERSION && value.epoch === epoch && typeof value.type === 'string';
const portLike = (value) => object(value) && typeof value.postMessage === 'function' && typeof value.close === 'function'
  && typeof value.addEventListener === 'function' && typeof value.removeEventListener === 'function';
const workerLike = (value) => object(value) && typeof value.postMessage === 'function' && typeof value.terminate === 'function'
  && typeof value.addEventListener === 'function' && typeof value.removeEventListener === 'function';
const urlString = (value) => typeof value === 'string' ? value : value instanceof URL ? value.href : '';

function moduleOptions(value = { type:'module' }) {
  if (!object(value) || value.type !== 'module' || Object.keys(value).some((key) => !['type', 'name'].includes(key))
      || (value.name !== undefined && (typeof value.name !== 'string' || value.name.length > 128))) {
    throw fault('Only bounded module-worker options are supported');
  }
  return Object.freeze({ type:'module', ...(value.name === undefined ? {} : { name:value.name }) });
}
function checkLimits(maxChildren, epoch) {
  if (!index(maxChildren, LIMIT) || typeof epoch !== 'string' || !epoch || epoch.length > 128) {
    throw fault('A fresh bounded worker-group epoch and 1..16 children are required');
  }
}
function freshCallerPayload(value, seen = new Set()) {
  if (!object(value) || seen.has(value)) return;
  seen.add(value);
  if ((typeof SharedArrayBuffer !== 'undefined' && value instanceof SharedArrayBuffer)
      || (typeof WebAssembly !== 'undefined' && value instanceof WebAssembly.Memory)) {
    throw fault('A new caller must instantiate its own fresh WASM memory', 'THREAD_BROKER_SHARED_STATE_REFUSED');
  }
  if (ArrayBuffer.isView(value)) freshCallerPayload(value.buffer, seen);
  else if (value instanceof Map) for (const [key, child] of value) { freshCallerPayload(key, seen); freshCallerPayload(child, seen); }
  else if (value instanceof Set) for (const child of value) freshCallerPayload(child, seen);
  else for (const child of Object.values(value)) freshCallerPayload(child, seen);
}
function closePorts(event) {
  for (const port of event?.ports ?? []) { try { port.close(); } catch {} }
}
// Preserve MessageEvent.ports as well as buffers reachable through event.data.
// SharedArrayBuffer and borrowed WASM memory are deliberately never transferred.
function transfers(value, ports = [], seen = new Set(), result = new Set(ports)) {
  if (!object(value) || seen.has(value)) return [...result];
  seen.add(value);
  if (value instanceof ArrayBuffer) result.add(value);
  else if (ArrayBuffer.isView(value)) { if (value.buffer instanceof ArrayBuffer) result.add(value.buffer); }
  else if (portLike(value)) result.add(value);
  else for (const child of Object.values(value)) transfers(child, [], seen, result);
  return [...result];
}
function send(port, epoch, type, values, ports = []) {
  const message = wire(epoch, type, values);
  port.postMessage(message, transfers(message, ports));
}

/** A group is single-use. workerFactory must return EVERY created handle, even
 * when resolving after cancellation; it must never create hidden descendants.
 * Trusted caller/helper code must create all descendants through this broker;
 * this protocol does not sandbox arbitrary code that invokes new Worker itself.
 * childURLs must be exact verified helper URLs. All imported code, bindings and
 * WASM identity verification remain the loader's responsibility.
 *
 * Browser Worker.terminate() returns void, not an exit/join acknowledgement:
 * https://html.spec.whatwg.org/multipage/workers.html#terminate-a-worker
 * close() seals this epoch, detaches its callbacks, requests host termination of
 * all real handles and waits for every in-flight factory. Its proof bounds
 * usable contexts, not physical OS threads or instantaneous heap reclamation.
 * Any failed termination, unknown handle or creation timeout fails closed. */
export function createMainOwnedWorkerBroker({ callerURL, callerOptions = { type:'module' }, childURLs,
  maxChildren, workerFactory = (url, options) => new Worker(url, options), onEvent,
  epoch = globalThis.crypto?.randomUUID?.(), closeTimeoutMs = 5000,
  channelFactory = () => new MessageChannel() } = {}) {
  checkLimits(maxChildren, epoch);
  const caller = urlString(callerURL), options = moduleOptions(callerOptions);
  const allowed = new Set(Array.from(childURLs ?? [], urlString));
  if (!caller || caller.length > 8192 || !allowed.size || allowed.size > LIMIT
      || [...allowed].some((url) => !url || url.length > 8192) || typeof workerFactory !== 'function'
      || typeof channelFactory !== 'function' || !index(closeTimeoutMs, 60000)) throw fault('Invalid owned worker broker configuration');
  let phase = 'new', control = null, otherPort = null, starting = null, request = null, serial = 0;
  let closePromise = null, closeFailure = null, rejectedMessages = 0, terminationRequested = 0;
  const records = [], children = new Map(), pending = new Set(), handles = new WeakSet(), lifetime = new AbortController();
  const notify = (type, detail) => { try { onEvent?.(Object.freeze({ type, epoch, ...detail })); } catch {} };
  const rejectMessage = (event) => { rejectedMessages = Math.min(Number.MAX_SAFE_INTEGER, rejectedMessages + 1); closePorts(event); };
  const active = () => phase === 'starting' || phase === 'ready' || phase === 'running';

  function settle(slot, failure, value) {
    if (!slot) return;
    slot.removeAbort?.();
    if (failure) slot.reject(failure); else slot.resolve(value);
  }
  function attachAbort(slot, signal) {
    if (!signal) return;
    const abort = () => { void close('aborted').catch(() => {}); };
    signal.addEventListener('abort', abort, { once:true });
    slot.removeAbort = () => signal.removeEventListener('abort', abort);
    if (signal.aborted) abort();
  }
  function stopFor(failure) {
    closeFailure ??= failure;
    void close(failure.message).catch(() => {});
    // close seals transport before a reentrant ownership observer can run.
    notify('group-failure', { error: errorRecord(failure) });
  }
  function post(type, values, ports) {
    if (!active() || !control) { for (const port of ports ?? []) port.close(); return; }
    try { send(control, epoch, type, values, ports); }
    catch (failure) { for (const port of ports ?? []) { try { port.close(); } catch {} } stopFor(failure); }
  }
  function retire(record) {
    record.cancelled = true;
    if (record.retiring) return record.retiring;
    if (!record.worker) return Promise.resolve(); // Its tracked factory still owns the pending slot.
    const worker = record.worker;
    // Detach before host termination so no queued callback can publish results.
    for (const [type, listener] of record.listeners) worker.removeEventListener(type, listener);
    record.listeners.length = 0;
    record.retiring = Promise.resolve().then(() => {
      const returned = worker.terminate();
      terminationRequested++;
      return returned;
    }).then((ack) => {
      if (ack?.closed === false) throw fault('Worker refused retirement', 'THREAD_BROKER_TEARDOWN_UNPROVED');
      record.retired = true; record.worker = null;
      notify('worker-retired', { role:record.role, childId:record.id });
    }).catch((failure) => { record.uncertain = failure; throw failure; });
    record.retiring.catch(() => {});
    return record.retiring;
  }
  function create(role, id, url, workerOptions, payload) {
    const record = { role, id, worker:null, retired:false, cancelled:false, listeners:[], retiring:null, uncertain:null };
    records.push(record);
    if (role === 'child') children.set(id, record);
    // Register the pending token BEFORE invoking any application factory.
    const creation = Promise.resolve().then(() => workerFactory(url, workerOptions,
      Object.freeze({ role, childId:id, epoch, signal:lifetime.signal }))).then(async (worker) => {
      record.worker = worker;
      if (!workerLike(worker)) {
        record.uncertain = fault('Factory did not return an owned Worker handle', 'THREAD_BROKER_OWNERSHIP_INVALID');
        throw record.uncertain;
      }
      if (handles.has(worker)) {
        record.uncertain = fault('Factory returned a reused Worker handle', 'THREAD_BROKER_OWNERSHIP_INVALID');
        throw record.uncertain;
      }
      handles.add(worker); record.acquired = true;
      if (!active() || record.cancelled) {
        await retire(record);
        return;
      }
      const listen = (type, listener) => { worker.addEventListener(type, listener); record.listeners.push([type, listener]); };
      listen('error', (event) => {
        closePorts(event);
        if (!active() || record.cancelled) return;
        stopFor(fault(String(event.message ?? 'Owned worker failed'), 'THREAD_BROKER_WORKER_FAILED'));
      });
      listen('messageerror', (event) => { closePorts(event); if (active()) stopFor(fault('Owned worker message decoding failed', 'THREAD_BROKER_WORKER_FAILED')); });
      if (role === 'caller') {
        worker.postMessage(wire(epoch, 'connect', { payload, port:otherPort, maxChildren }), [otherPort]);
        otherPort = null;
      } else {
        listen('message', (event) => {
          if (!active() || record.cancelled) { closePorts(event); return; }
          post('child-event', { childId:id, eventType:'message', payload:event.data, ports:[...(event.ports ?? [])] }, event.ports);
        });
        post('child-created', { childId:id });
      }
      notify('worker-created', { role, childId:id });
    }).catch(async (failure) => {
      if (record.worker && workerLike(record.worker)) { try { await retire(record); } catch {} }
      if (role === 'child') post('child-error', { childId:id, error:errorRecord(failure) });
      stopFor(failure);
    }).finally(() => pending.delete(creation));
    pending.add(creation);
    record.creation = creation;
    return record;
  }
  function receive(event) {
    const message = event.data;
    if (!active() || !matches(message, epoch)) { rejectMessage(event); return; }
    if (message.type === 'caller-ready' && phase === 'starting') {
      if (event.ports?.length) { rejectMessage(event); return; }
      phase = 'ready'; const slot = starting; starting = null; settle(slot, null, message.payload); return;
    }
    if (message.type === 'caller-error') { closePorts(event); stopFor(errorFromRecord(message.error)); return; }
    if (message.type === 'task-progress' || message.type === 'task-result' || message.type === 'task-error') {
      if (event.ports?.length) {
        rejectMessage(event); stopFor(fault('Task replies cannot transfer unowned MessagePorts')); return;
      }
      if (!request || !index(message.requestId) || message.requestId !== request.id) { rejectMessage(event); return; }
      if (message.type === 'task-progress') {
        try { request.onProgress?.(message.payload); } catch (failure) { closePorts(event); stopFor(failure); }
      } else {
        const slot = request; request = null; phase = 'ready';
        settle(slot, message.type === 'task-error' ? errorFromRecord(message.error) : null, message.payload);
      }
      return;
    }
    const id = message.childId;
    if (!index(id, maxChildren)) { rejectMessage(event); return; }
    if (message.type === 'child-create') {
      let childOptions;
      try { childOptions = moduleOptions(message.options); }
      catch (failure) { closePorts(event); post('child-error', { childId:id, error:errorRecord(failure) }); return; }
      if (event.ports?.length || children.has(id) || id !== children.size + 1 || !allowed.has(message.url)) {
        rejectMessage(event); post('child-error', { childId:id, error:errorRecord(fault('Child creation is outside the verified group budget')) }); return;
      }
      create('child', id, message.url, childOptions); return;
    }
    const record = children.get(id);
    if (!record) { rejectMessage(event); return; }
    if (message.type === 'child-terminate') {
      closePorts(event); record.cancelled = true;
      // One continuation owns each retirement reply, even for repeated close
      // messages received while a constructor remains unresolved.
      record.retirementReply ??= record.creation.then(() => retire(record)).then(() => {
          if (record.uncertain) throw record.uncertain;
          post('child-retired', { childId:id, retirement:'termination-issued', actualExitConfirmed:false });
        }).catch(stopFor);
      return;
    }
    if (message.type === 'child-post' && record.worker && !record.cancelled) {
      try { record.worker.postMessage(message.payload, transfers(message.payload, event.ports)); }
      catch (failure) { closePorts(event); stopFor(failure); }
      return;
    }
    rejectMessage(event);
  }
  function start(payload, { signal } = {}) {
    if (phase !== 'new') return Promise.reject(fault('Worker group is single-use', 'THREAD_BROKER_CLOSED'));
    if (signal?.aborted) return close('aborted').then(() => { throw abortError(); });
    let captured;
    try { captured = structuredClone(payload); freshCallerPayload(captured); }
    catch (failure) { return Promise.reject(failure); }
    phase = 'starting'; starting = deferred(); const result = starting.promise;
    try {
      const channel = channelFactory(); control = channel.port1; otherPort = channel.port2;
      if (!portLike(control) || !portLike(otherPort)) throw fault('A real MessageChannel is required');
      control.addEventListener('message', receive);
      control.addEventListener('messageerror', decodeError); control.start();
      attachAbort(starting, signal);
      if (active()) create('caller', 0, caller, options, captured);
    } catch (failure) { stopFor(failure); }
    return result;
  }
  function decodeError(event) { closePorts(event); stopFor(fault('Broker control message decoding failed', 'THREAD_BROKER_PROTOCOL_INVALID')); }
  function requestTask(action, payload, { signal, onProgress } = {}) {
    if (!ACTIONS.has(action)) return Promise.reject(fault('Unsupported threaded worker action', 'INVALID_REQUEST'));
    if (phase !== 'ready' || request) return Promise.reject(fault('Worker group is not ready for a task', phase === 'running' ? 'THREAD_BROKER_BUSY' : 'THREAD_BROKER_CLOSED'));
    if (signal?.aborted) return close('aborted').then(() => { throw abortError(); });
    let captured;
    try { captured = structuredClone(payload); freshCallerPayload(captured); } catch (failure) { return Promise.reject(failure); }
    if (!index(serial + 1)) return Promise.reject(fault('Worker request sequence exhausted'));
    request = { ...deferred(), id:++serial, onProgress }; const result = request.promise;
    phase = 'running'; attachAbort(request, signal);
    if (active()) post('task-request', { requestId:serial, action, payload:captured });
    return result;
  }
  function close(reason = 'disposed') {
    if (closePromise) return closePromise;
    // Seal spawn/results synchronously, before any factory/termination await.
    phase = 'closing'; lifetime.abort();
    control?.removeEventListener('message', receive); control?.removeEventListener('messageerror', decodeError);
    control?.close(); otherPort?.close(); control = null; otherPort = null;
    const cleanup = (async () => {
      const known = records.map((record) => retire(record));
      await Promise.allSettled([...known, ...pending]);
      // A late factory has already entered retire(), which is included here.
      const stopped = await Promise.allSettled(records.map((record) => retire(record)));
      if (pending.size || stopped.some((result) => result.status === 'rejected')
          || records.some((record) => record.uncertain || record.worker)) throw fault('Owned worker context retirement could not be established', 'THREAD_BROKER_TEARDOWN_UNPROVED');
      return Object.freeze({ closed:true, contextRetired:true, contextDisposed:true, creationSealed:true, policyStatus:'contexts-retired',
        retirement:'termination-issued', actualExitConfirmed:false, epoch, pendingCreations:0,
        ownedWorkers:0, terminationRequested, callerWorkers:records.filter((record) => record.acquired && record.role === 'caller').length,
        childWorkers:records.filter((record) => record.acquired && record.role === 'child').length });
    })();
    let timer;
    const deadline = new Promise((_resolve, reject) => { timer = setTimeout(() => reject(fault('Worker creation or termination did not settle before the retirement deadline', 'THREAD_BROKER_TEARDOWN_UNPROVED')), closeTimeoutMs); });
    closePromise = Promise.race([cleanup, deadline]).then((proof) => {
      phase = 'closed'; notify('group-retired', { proof }); return proof;
    }, (failure) => { phase = 'teardown-failed'; closeFailure = failure; throw failure; }).finally(() => {
      clearTimeout(timer);
      const failure = closeFailure ?? abortError(String(reason));
      settle(starting, failure); starting = null; settle(request, failure); request = null;
    });
    closePromise.catch(() => {});
    return closePromise;
  }
  return Object.freeze({ start, request:requestTask, close,
    get state() { return Object.freeze({ epoch, phase, maxChildren, childSlots:children.size,
      pendingCreations:pending.size, ownedWorkers:records.filter((record) => record.worker !== null).length,
      terminationRequested, rejectedMessages }); },
  });
}

/** Caller-side transport only: this path never invokes a Worker constructor.
 * Import into the dedicated caller and give factory to the patched Rayon
 * helper. The same control port also carries the caller's task RPC messages. */
export function createBrokeredWorkerFactory({ port, epoch, maxChildren } = {}) {
  checkLimits(maxChildren, epoch);
  if (!portLike(port)) throw fault('A broker control MessagePort is required');
  let phase = 'open', serial = 0, closePromise = null;
  const records = new Map();
  function post(type, values, transfer = []) { port.postMessage(wire(epoch, type, values), transfer); }
  function end(record, failure) {
    record.phase = 'retired'; record.removeAbort?.();
    record.ready.reject(failure ?? abortError('Child worker retired before creation completed'));
    for (const listeners of record.listeners.values()) listeners.clear();
    record.onmessage = record.onerror = record.onmessageerror = null;
    record.stopped.resolve(Object.freeze({ closed:true, retirement:'termination-issued', actualExitConfirmed:false }));
  }
  function receive(event) {
    const message = event.data;
    // Other consumers on this port own task-request envelopes.
    if (!matches(message, epoch)) { closePorts(event); return; }
    if (!message.type.startsWith('child-')) return;
    const record = records.get(message.childId);
    if (!record) { closePorts(event); return; }
    if (message.type === 'child-created' && record.phase === 'creating' && !event.ports?.length) {
      record.phase = 'ready'; record.ready.resolve(record.proxy); return;
    }
    if (message.type === 'child-retired') {
      closePorts(event);
      if (message.retirement !== 'termination-issued' || message.actualExitConfirmed !== false) return;
      end(record); return;
    }
    if (message.type === 'child-error') {
      closePorts(event); end(record, errorFromRecord(message.error)); return;
    }
    if (message.type !== 'child-event' || record.phase !== 'ready' || !EVENTS.has(message.eventType)
        || !Array.isArray(message.ports) || message.ports.some((port) => !portLike(port))) { closePorts(event); return; }
    const type = message.eventType;
    const received = Object.freeze({ type, data:message.payload, ports:message.ports ?? [...(event.ports ?? [])],
      target:record.proxy, currentTarget:record.proxy });
    for (const [listener, once] of [...record.listeners.get(type)]) {
      if (once) record.listeners.get(type).delete(listener);
      try { typeof listener === 'function' ? listener.call(record.proxy, received) : listener.handleEvent(received); } catch {}
    }
    try { record[`on${type}`]?.call(record.proxy, received); } catch {}
  }
  port.addEventListener('message', receive); port.start();
  function factory(url, options = { type:'module' }, { signal } = {}) {
    if (phase !== 'open') return Promise.reject(fault('Child factory is retired', 'THREAD_BROKER_CLOSED'));
    if (signal?.aborted) return Promise.reject(abortError());
    if (serial === maxChildren) return Promise.reject(fault('Child factory exceeded its lifetime worker budget', 'THREAD_BROKER_OWNERSHIP_INVALID'));
    let normalized;
    try { normalized = moduleOptions(options); if (!urlString(url)) throw fault('A helper URL is required'); }
    catch (failure) { return Promise.reject(failure); }
    const id = ++serial;
    const record = { phase:'creating', ready:deferred(), stopped:deferred(),
      listeners:new Map([...EVENTS].map((type) => [type, new Map()])), proxy:null };
    function terminate() {
      if (record.phase === 'retired' || record.phase === 'retiring') return record.stopped.promise;
      record.phase = 'retiring'; post('child-terminate', { childId:id }); return record.stopped.promise;
    }
    record.proxy = Object.freeze({
      postMessage(payload, transferOrOptions = []) {
        if (record.phase !== 'ready') throw fault('Child worker context is retired', 'THREAD_BROKER_CLOSED');
        const transfer = Array.isArray(transferOrOptions) ? transferOrOptions : transferOrOptions.transfer ?? [];
        post('child-post', { childId:id, payload }, transfer);
      },
      addEventListener(type, listener, options) {
        if (!EVENTS.has(type) || !listener) return;
        if (typeof listener !== 'function' && typeof listener.handleEvent !== 'function') throw new TypeError('An event listener is required');
        const listeners = record.listeners.get(type);
        if (!listeners.has(listener) && listeners.size === 32) throw fault('Child proxy listener limit exceeded');
        listeners.set(listener, options?.once === true);
      },
      removeEventListener(type, listener) { record.listeners.get(type)?.delete(listener); },
      terminate,
      get onmessage() { return record.onmessage ?? null; }, set onmessage(value) { record.onmessage = typeof value === 'function' ? value : null; },
      get onerror() { return record.onerror ?? null; }, set onerror(value) { record.onerror = typeof value === 'function' ? value : null; },
      get onmessageerror() { return record.onmessageerror ?? null; }, set onmessageerror(value) { record.onmessageerror = typeof value === 'function' ? value : null; },
    });
    records.set(id, record);
    if (signal) {
      const abort = () => { void terminate().catch(() => {}); };
      signal.addEventListener('abort', abort, { once:true });
      record.removeAbort = () => signal.removeEventListener('abort', abort);
    }
    try { post('child-create', { childId:id, url:urlString(url), options:normalized }); }
    catch (failure) { end(record, failure); }
    if (signal?.aborted) void terminate().catch(() => {});
    return record.ready.promise;
  }
  function close() {
    if (closePromise) return closePromise;
    phase = 'closing';
    closePromise = Promise.all([...records.values()].map((record) => record.proxy.terminate())).then(() => {
      phase = 'closed'; port.removeEventListener('message', receive);
      return Object.freeze({ closed:true, retirement:'termination-issued', actualExitConfirmed:false,
        pendingCreations:0, ownedProxies:0 });
    });
    closePromise.catch(() => {}); return closePromise;
  }
  return Object.freeze({ factory, close,
    get state() { return Object.freeze({ phase, childSlots:records.size,
      pendingCreations:[...records.values()].filter((record) => record.phase === 'creating').length,
      ownedProxies:[...records.values()].filter((record) => record.phase !== 'retired').length }); },
  });
}
