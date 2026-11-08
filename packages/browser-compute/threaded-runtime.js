// Opt-in shared-WASM caller lifecycle. Correctness requires the surviving MAIN
// broker to retire its epoch, reject late RPC/spawn/results, seal creation,
// request termination of every owned caller/child and discard the old context.
// Worker.terminate() has no join/exit acknowledgement (HTML workers spec:
// https://html.spec.whatwg.org/multipage/workers.html#dom-worker-terminate).
// The budget bounds ADMITTED USABLE CONTEXTS, not physical OS threads or RSS.
// This caller-local facade cannot prove its own whole-group retirement, release
// the real MAIN lease or choose fallback. It neither loads artifacts nor changes
// task stamps. A blocked synchronous call requires independent MAIN retirement.
import { abortError, ComputeError } from './protocol.js';

const HEX = /^[0-9a-f]{64}$/i;
const claimedModules = new WeakSet();
const claimedMemories = new WeakSet();
const claimedBuffers = new WeakSet();
const requiredExports = ['initThreadPool', 'configure_preflight_workers', 'reset_preflight_metrics', 'preflight_metrics', 'engine_identity', 'run_task'];
const error = (message, code, details) => new ComputeError(message, code, details);
const json = (value) => typeof value === 'string' ? JSON.parse(value) : value;
const active = (signal) => { if (signal?.aborted) throw abortError(); };

function environmentDefaults() {
  return { crossOriginIsolated:globalThis.crossOriginIsolated === true,
    workerContext:typeof DedicatedWorkerGlobalScope !== 'undefined' && globalThis instanceof DedicatedWorkerGlobalScope,
    sharedArrayBuffer:typeof SharedArrayBuffer !== 'undefined',
    atomics:typeof Atomics !== 'undefined' && typeof Atomics.load === 'function' && typeof Atomics.store === 'function' };
}

/** These checks establish availability, not actual browser thread execution.
 * Artifact byte verification and main-thread worker ownership are separate
 * caller obligations, exercised by the application's browser proof. */
export function threadedCapabilities({ verifiedEngine, poolOwner, environment = environmentDefaults() } = {}) {
  const reasons = [];
  const { module, wasmExports, memory, identity } = verifiedEngine ?? {};
  if (!environment.crossOriginIsolated) reasons.push('cross_origin_isolation_required');
  if (!environment.workerContext) reasons.push('dedicated_worker_caller_required');
  if (!environment.sharedArrayBuffer || !environment.atomics) reasons.push('shared_memory_atomics_unavailable');
  if (!(typeof WebAssembly !== 'undefined' && memory instanceof WebAssembly.Memory)
      || !(typeof SharedArrayBuffer !== 'undefined' && memory?.buffer instanceof SharedArrayBuffer)
      || wasmExports?.memory !== memory) reasons.push('borrowed_shared_engine_memory_required');
  if (!identity || !HEX.test(identity.wasmSha256 ?? '') || !HEX.test(identity.bindingsSha256 ?? '')
      || !HEX.test(identity.sourceGraphSha256 ?? '') || (identity.bundleSha256 !== undefined && identity.bundleSha256 !== identity.sourceGraphSha256)
      || !HEX.test(identity.buildId ?? '') || identity.apiVersion !== 1 || !['threaded', 'wasm-threads'].includes(identity.variant)) reasons.push('verified_threaded_artifact_identity_required');
  for (const name of requiredExports) if (typeof module?.[name] !== 'function') reasons.push(`missing_export:${name}`);
  if (typeof module?.engine_identity === 'function' && identity) {
    try {
      const compiled = json(module.engine_identity());
      if (compiled.buildId !== identity.buildId || compiled.variant !== identity.variant || compiled.apiVersion !== identity.apiVersion) reasons.push('compiled_engine_identity_mismatch');
    } catch { reasons.push('compiled_engine_identity_unreadable'); }
  }
  if (poolOwner?.externalTeardown !== true || typeof poolOwner?.start !== 'function' || typeof poolOwner?.close !== 'function') reasons.push('externally_owned_worker_group_required');
  return Object.freeze({ available:reasons.length === 0, reasons:Object.freeze(reasons) });
}

/** Compose the integrator's child-helper hooks with a MAIN-owned worker proxy.
 * Helper counts describe its JS handle set only; they NEVER prove physical exit
 * or retirement of the dedicated caller. MAIN can retire the group without
 * waiting for this local diagnostic, including when this caller is blocked. */
export function createOwnedRayonPool({ helpers, ownedWorkerFactory, externalTeardown = false } = {}) {
  if (typeof helpers?.setThreadWorkerFactory !== 'function' || typeof helpers?.terminateThreadWorkers !== 'function'
      || typeof helpers?.threadWorkerCount !== 'function' || typeof ownedWorkerFactory !== 'function') return null;
  return Object.freeze({ externalTeardown,
    async start({ initialize, registerChild, signal }) {
      active(signal);
      let registrationFailure;
      helpers.setThreadWorkerFactory(async (...args) => {
        active(signal);
        const worker = await ownedWorkerFactory(...args);
        // A broker may resolve after cancellation. Always return its acquired
        // handle to the helper: that helper tracks the factory promise and must
        // register/terminate late handles before acknowledging closure. Throwing
        // here would orphan the handle outside its authoritative ownership set.
        try { registerChild(worker); }
        catch (failure) { registrationFailure ??= failure; }
        return worker;
      });
      await initialize();
      if (registrationFailure) throw registrationFailure;
      active(signal);
    },
    async close() {
      const ack = await helpers.terminateThreadWorkers();
      return Object.freeze({ scope:'child-helper-bookkeeping',
        creationSealed:ack?.closed === true, pendingCreations:ack?.pendingCreations ?? null,
        retainedChildHandles:helpers.threadWorkerCount(), reportedHandleCount:ack?.liveWorkers ?? null,
        terminationRequestsCompleted:ack?.closed === true && ack.pendingCreations === 0 && ack.liveWorkers === 0 && helpers.threadWorkerCount() === 0,
        actualExitConfirmed:false, ...(ack?.errors ? { errors:Object.freeze([...ack.errors]) } : {}) });
    },
  });
}

/** MAIN-only policy gate, after broker retirement and disposal of its old loaded
 * source graph. The expected epoch/graph identity come from MAIN's admitted
 * context record. No child-helper ACK can substitute for this receipt.
 * A successful receipt permits release of the sole MAIN admission lease; it
 * makes no claim that browser threads exited or shared memory was reclaimed.
 * Availability tradeoff: even a harmless unresolved create/throw keeps that
 * context's capacity reserved until MAIN can establish this policy. */
export function validateContextRetirement(proof, { epoch, innerWorkers, sourceGraphSha256, graphDisposed } = {}) {
  if (typeof epoch !== 'string' || !epoch || !Number.isSafeInteger(innerWorkers) || innerWorkers < 1 || innerWorkers > 16
      || !HEX.test(sourceGraphSha256 ?? '') || graphDisposed !== true) {
    throw error('MAIN must bind retirement to its admitted epoch and disposed source graph', 'THREAD_RETIREMENT_CONTEXT_INVALID');
  }
  if (!proof || proof.epoch !== epoch || proof.closed !== true || proof.contextRetired !== true || proof.contextDisposed !== true
      || proof.policyStatus !== 'contexts-retired' || proof.retirement !== 'termination-issued' || proof.creationSealed !== true
      || (proof.sourceGraphSha256 !== undefined && proof.sourceGraphSha256 !== sourceGraphSha256)
      || proof.actualExitConfirmed !== false || proof.pendingCreations !== 0 || proof.ownedWorkers !== 0
      || ![0, 1].includes(proof.callerWorkers) || !Number.isSafeInteger(proof.childWorkers) || proof.childWorkers < 0 || proof.childWorkers > innerWorkers
      || (proof.callerWorkers === 0 && (proof.childWorkers !== 0 || proof.terminationRequested !== 0))
      || proof.terminationRequested !== proof.callerWorkers + proof.childWorkers
      || (proof.unownedChildren !== undefined && proof.unownedChildren !== 0)
      || (proof.terminationErrors !== undefined && (!Array.isArray(proof.terminationErrors) || proof.terminationErrors.length !== 0))
      || (proof.errors !== undefined && (!Array.isArray(proof.errors) || proof.errors.length !== 0))) {
    throw error('MAIN group retirement is unproved; retain admission and refuse replacement', 'THREAD_CONTEXT_RETIREMENT_UNPROVED');
  }
  // ownedWorkers:0 means the broker retained no handles after issuing terminate;
  // it is bookkeeping, not a measurement of physically live browser threads.
  // Zero caller/children/requests is the sealed never-created context (e.g.
  // pre-start abort); it uses the same policy gate and sole MAIN release path.
  return Object.freeze({ ...proof, sourceGraphSha256, graphDisposed:true, budgetPolicy:'admitted-usable-contexts-v1' });
}

function sharedCancelDescriptor(module, memory, identity) {
  // 8796 has no such export and therefore reports no cooperative stop flag.
  // Never write an arbitrary caller-supplied offset into the Rust heap.
  if (typeof module.preflight_cancel_descriptor !== 'function') return null;
  const descriptor = json(module.preflight_cancel_descriptor());
  if (descriptor?.format !== 'chipwise-shared-cancel' || descriptor.version !== 1 || descriptor.engineBuildId !== identity.buildId
      || !['u8', 'u32'].includes(descriptor.element) || !Number.isSafeInteger(descriptor.byteOffset) || descriptor.byteOffset < 0) {
    throw error('Unsupported engine shared cancellation descriptor', 'THREAD_CANCEL_DESCRIPTOR_INVALID');
  }
  const size = descriptor.element === 'u32' ? 4 : 1;
  if (descriptor.byteOffset % size || descriptor.byteOffset + size > memory.buffer.byteLength) throw error('Shared cancellation flag is outside engine memory', 'THREAD_CANCEL_DESCRIPTOR_INVALID');
  return Object.freeze({ format:descriptor.format, version:1, engineBuildId:identity.buildId,
    buffer:memory.buffer, byteOffset:descriptor.byteOffset, element:descriptor.element });
}

export function requestSharedCancellation(descriptor) {
  if (!descriptor || typeof Atomics === 'undefined' || typeof Atomics.store !== 'function'
      || descriptor.format !== 'chipwise-shared-cancel' || descriptor.version !== 1 || !HEX.test(descriptor.engineBuildId ?? '')
      || !(typeof SharedArrayBuffer !== 'undefined' && descriptor.buffer instanceof SharedArrayBuffer)) return false;
  const View = descriptor.element === 'u32' ? Uint32Array : descriptor.element === 'u8' ? Uint8Array : null;
  if (!View || !Number.isSafeInteger(descriptor.byteOffset) || descriptor.byteOffset < 0
      || descriptor.byteOffset % View.BYTES_PER_ELEMENT || descriptor.byteOffset + View.BYTES_PER_ELEMENT > descriptor.buffer.byteLength) return false;
  Atomics.store(new View(descriptor.buffer, descriptor.byteOffset, 1), 0, 1);
  return true;
}
function sharedCancellationRequested(descriptor) {
  if (!descriptor) return false;
  const View = descriptor.element === 'u32' ? Uint32Array : Uint8Array;
  return Atomics.load(new View(descriptor.buffer, descriptor.byteOffset, 1), 0) !== 0;
}
function clearSharedCancellation(descriptor) {
  if (!descriptor) return;
  const View = descriptor.element === 'u32' ? Uint32Array : Uint8Array;
  Atomics.store(new View(descriptor.buffer, descriptor.byteOffset, 1), 0, 0);
}

function verifiedMetrics(text, innerWorkers) {
  const value = json(text);
  for (const name of ['requested_jobs', 'started_jobs', 'finished_jobs', 'active_jobs', 'peak_active_jobs']) {
    if (!Number.isSafeInteger(value?.[name]) || value[name] < 0) throw error('Invalid engine preflight counters', 'THREAD_METRICS_INVALID');
  }
  if (value.active_jobs !== 0 || value.started_jobs !== value.finished_jobs || value.started_jobs > value.requested_jobs
      || value.peak_active_jobs > innerWorkers || !Array.isArray(value.rayon_worker_indices)
      || new Set(value.rayon_worker_indices).size !== value.rayon_worker_indices.length
      || value.rayon_worker_indices.some((index) => !Number.isSafeInteger(index) || index < 0 || index >= innerWorkers)) {
    throw error('Preflight workers did not finish within their reserved budget', 'THREAD_METRICS_INVALID');
  }
  return Object.freeze({ ...value, rayon_worker_indices:Object.freeze([...value.rayon_worker_indices]) });
}

function abortRace(promise, signal) {
  if (!signal) return promise;
  active(signal);
  return new Promise((resolve, reject) => {
    const abort = () => { signal.removeEventListener('abort', abort); reject(abortError()); };
    signal.addEventListener('abort', abort, { once:true });
    Promise.resolve(promise).then((value) => { signal.removeEventListener('abort', abort); resolve(value); },
      (failure) => { signal.removeEventListener('abort', abort); reject(failure); });
    if (signal.aborted) abort();
  });
}

/** One caller-local engine/pool lifetime, already admitted by MAIN as 1+N usable
 * contexts. admissionToken is a frozen receipt, NOT a lease/release capability.
 * MAIN must independently retire this caller even if no local promise settles.
 * Fresh replacement initializes its own memory inside a new dedicated caller;
 * MAIN never sends old instantiated exports/Memory/SAB to a replacement.
 * The WeakSets below additionally refuse same-realm module/memory identity
 * reuse. They cannot identify aliased backing stores across separate realms.
 * sourceGraphSha256 binds all actually verified imports, including helpers. */
export function createThreadedRuntime({ verifiedEngine, innerWorkers, admissionToken, poolOwner, environment } = {}) {
  // Capture identity before the first await. A later authoring/loader update
  // cannot relabel an already admitted engine or its signed output.
  const capturedEngine = verifiedEngine && { ...verifiedEngine,
    identity:verifiedEngine.identity && Object.freeze({ ...verifiedEngine.identity }) };
  const capability = threadedCapabilities({ verifiedEngine:capturedEngine, poolOwner, environment });
  const { module, memory, identity } = capturedEngine ?? {};
  const admission = admissionToken && Object.freeze({ ...admissionToken });
  // This must be the actual synchronous wasm-bindgen export from the verified
  // artifact, not a caller's async wrapper retaining a borrowed engine.
  const runTask = module?.run_task;
  const runStream = module?.run_task_stream;
  let phase = 'new', initPromise = null, closePromise = null, poolStarted = false;
  let reason = null, cancelDescriptor = null, lastMetrics = null, running = false, localShutdown = null;
  const children = new Set();
  const internal = new AbortController();

  const singleRequired = (why) => Object.freeze({ mode:'single-required', reason:why, epoch:admission?.epoch ?? null,
    requiresMainRetirement:true, actualExitConfirmed:false });
  async function dispose(why = 'disposed') {
    if (closePromise) return closePromise;
    phase = 'stopping-locally'; internal.abort();
    requestSharedCancellation(cancelDescriptor);
    closePromise = (async () => {
      // This diagnostic may never settle if MAIN kills the caller. MAIN does
      // not wait for it: its own broker owns real handles and the real lease.
      const helperBookkeeping = poolStarted ? await poolOwner.close({ reason:why, children:[...children] }) : null;
      localShutdown = Object.freeze({ scope:'caller-local', epoch:admission?.epoch ?? null,
        requiresMainRetirement:true, contextRetired:false, actualExitConfirmed:false, helperBookkeeping });
      phase = 'locally-stopped';
      return localShutdown;
    })().catch((failure) => {
      phase = 'local-shutdown-failed';
      localShutdown = Object.freeze({ scope:'caller-local', epoch:admission?.epoch ?? null,
        requiresMainRetirement:true, contextRetired:false, actualExitConfirmed:false, error:failure.message ?? String(failure) });
      throw failure;
    });
    return closePromise;
  }
  const requestShutdown = (why) => { void dispose(why).catch(() => {}); };
  function registerChild(worker) {
    if (!worker || typeof worker.terminate !== 'function' || children.has(worker)) throw error('Thread ownership hook did not provide a unique terminable worker', 'THREAD_WORKER_OWNERSHIP_INVALID');
    children.add(worker);
    if (phase === 'stopping-locally' || phase === 'locally-stopped' || phase === 'local-shutdown-failed' || children.size > innerWorkers) {
      // The helper must receive late handles even on this refusal. Its own
      // bookkeeping is diagnostic; MAIN separately owns every real handle.
      throw error('Thread creation occurred outside its owned initialization budget', 'THREAD_WORKER_OWNERSHIP_INVALID');
    }
  }
  async function initialize({ signal } = {}) {
    if (phase === 'stopping-locally' || phase === 'locally-stopped' || phase === 'local-shutdown-failed') throw error('The threaded caller requires MAIN retirement and a fresh instance', 'THREAD_RUNTIME_CLOSED');
    if (initPromise) return initPromise;
    if (phase !== 'new') throw error('The threaded engine has been discarded; create a fresh instance', 'THREAD_RUNTIME_CLOSED');
    initPromise = (async () => {
      active(signal);
      if (!capability.available) { phase = 'unavailable'; reason = capability.reasons.join(', '); return singleRequired(reason); }
      if (!Number.isSafeInteger(innerWorkers) || innerWorkers < 1 || innerWorkers > 16 || admission?.weight !== 1 + innerWorkers
          || admission.owner !== 'main-broker' || admission.policy !== 'admitted-usable-contexts-v1'
          || typeof admission.epoch !== 'string' || !admission.epoch || 'release' in admission) {
        phase = 'unavailable'; reason = 'main_owned_admission_token_required'; return singleRequired(reason);
      }
      if (claimedModules.has(module) || claimedMemories.has(memory) || claimedBuffers.has(memory.buffer)) {
        phase = 'unavailable'; reason = 'engine_or_shared_memory_already_claimed'; return singleRequired(reason);
      }
      // Claim before asynchronous startup. A local shutdown never makes this
      // module or memory eligible for another global Rust pool initialization.
      claimedModules.add(module);
      claimedMemories.add(memory);
      claimedBuffers.add(memory.buffer);
      phase = 'initializing';
      const abort = () => requestShutdown('aborted');
      signal?.addEventListener('abort', abort, { once:true });
      try {
        active(signal); active(internal.signal);
        poolStarted = true;
        let initCalls = 0, initSucceeded = false;
        const start = poolOwner.start({ innerWorkers, memory, module, signal:internal.signal, registerChild,
          initialize:() => {
            if (++initCalls !== 1) throw error('A Rust global pool can be initialized only once', 'THREAD_POOL_INIT_UNPROVED');
            const initialized = Promise.resolve(module.initThreadPool(innerWorkers)).then(() => { initSucceeded = true; });
            initialized.catch(() => {});
            return initialized;
          } });
        await abortRace(start, internal.signal);
        active(signal); active(internal.signal);
        if (initCalls !== 1 || !initSucceeded) throw error('The owned pool hook did not complete exactly one engine initialization', 'THREAD_POOL_INIT_UNPROVED');
        if (children.size !== innerWorkers) throw error('Thread pool ownership count differs from its initialized size', 'THREAD_WORKER_OWNERSHIP_INVALID');
        module.configure_preflight_workers(innerWorkers);
        cancelDescriptor = sharedCancelDescriptor(module, memory, identity);
        clearSharedCancellation(cancelDescriptor); // Before publishing the new controller.
        phase = 'ready';
        return Object.freeze({ mode:'shared-wasm', innerWorkers, admission, identity:Object.freeze({ ...identity }), sharedCancellation:cancelDescriptor !== null });
      } catch (failure) {
        requestShutdown('initialization failed');
        if (signal?.aborted || failure?.name === 'AbortError') throw abortError();
        reason = failure.message ?? String(failure);
        return singleRequired(reason);
      } finally { signal?.removeEventListener('abort', abort); }
    })();
    return initPromise;
  }
  /** Execute one exact serialized descriptor through the synchronous WASM
   * export. No callback receives the raw module or can retain it past teardown.
   * The caller verifies/finishes the unchanged signed result as usual. */
  async function run({ taskJSON, stream, signal, onPreview = () => {} } = {}) {
    active(signal);
    if (running) throw error('One threaded engine cannot run concurrent setup/stock chains', 'THREAD_RUNTIME_BUSY');
    if (typeof taskJSON !== 'string' || taskJSON.length === 0) throw error('An exact serialized task descriptor is required', 'INVALID_REQUEST');
    // The primitive string is captured before the first await. No callback or
    // mutable object can replace it while admission/initialization is pending.
    const capturedStream = stream && structuredClone(stream);
    running = true;
    try {
      const initialized = await initialize({ signal });
      active(signal);
      if (initialized.mode !== 'shared-wasm') return initialized;
      if (phase !== 'ready') throw error('The threaded engine has been discarded; create a fresh instance', 'THREAD_RUNTIME_CLOSED');
      phase = 'running';
      const abort = () => requestShutdown('aborted');
      signal?.addEventListener('abort', abort, { once:true });
      try {
        active(signal); active(internal.signal);
        if (sharedCancellationRequested(cancelDescriptor)) throw abortError();
        module.reset_preflight_metrics();
        // No await/continuation can outlive the admitted caller here. Browser
        // cancellation of a blocked export requires the external owned group.
        const startedAt = performance.timeOrigin + performance.now();
        if (capturedStream && typeof runStream !== 'function') throw error('Streaming export unavailable', 'THREADS_UNAVAILABLE');
        const text = capturedStream ? runStream(taskJSON, JSON.stringify(capturedStream.context), JSON.stringify(capturedStream.options),
          (metadataJSON, positions, flags) => onPreview({ metadataJSON, positions:positions.slice(), flags:flags.slice() })) : runTask(taskJSON);
        // Capture native return before JSON parsing or auxiliary delivery.
        const finishedAt = performance.timeOrigin + performance.now();
        if (typeof text !== 'string') throw error('The verified native export must synchronously return serialized JSON', 'THREAD_EXPORT_CONTRACT_INVALID');
        const wrapper = capturedStream ? JSON.parse(text) : null;
        const result = capturedStream ? JSON.stringify(wrapper.result) : text;
        if (typeof result !== 'string') throw error('The verified run_task export must synchronously return serialized JSON', 'THREAD_EXPORT_CONTRACT_INVALID');
        active(signal); active(internal.signal);
        if (sharedCancellationRequested(cancelDescriptor)) throw abortError();
        lastMetrics = verifiedMetrics(module.preflight_metrics(), innerWorkers);
        phase = 'ready';
        return { result, mode:'shared-wasm', metrics:lastMetrics, identity:Object.freeze({ ...identity }), admission,
          ...(capturedStream ? { auxiliary:{ preview:wrapper.preview, simulation:wrapper.simulation ?? null, transportTaskId:capturedStream.context.attemptId } } : {}),
          execution:{ startedAt, finishedAt, durationMs:finishedAt-startedAt } };
      } catch (failure) {
        requestShutdown('operation failed');
        if (signal?.aborted || failure?.name === 'AbortError') throw abortError();
        // Only MAIN may choose a fresh baseline after independently retiring
        // this epoch and discarding its graph. A modeled refusal stays an error.
        if (failure instanceof WebAssembly.RuntimeError) return singleRequired(failure.message);
        throw failure;
      } finally { signal?.removeEventListener('abort', abort); }
    } finally { running = false; }
  }
  return Object.freeze({ capability, initialize, run, dispose,
    cancel:() => dispose('cancelled'),
    get state() { return Object.freeze({ phase, innerWorkers, registeredChildHandles:children.size, admission, reason, requiresMainRetirement:true }); },
    get cancellation() { return phase === 'ready' || phase === 'running' ? cancelDescriptor : null; },
    get metrics() { return lastMetrics; },
    get localShutdown() { return localShutdown; },
  });
}
