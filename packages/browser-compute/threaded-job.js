// Explicit opt-in path. Ordinary createComputeClient remains the default.
import { cloneInput, ComputeError, makeIdentity, abortError, geometryOf, typedMesh, matchesIdentity, PROTOCOL_VERSION } from './protocol.js';
import { GLOBAL_WORKER_BUDGET, reserveWorkerBudget } from './pool.js';
import { createComputeClient } from './client.js';
import { loadVerifiedEngineGraph } from './verified-engine-graph.js';
import { createMainOwnedWorkerBroker } from './main-owned-worker-broker.js';
import { validateContextRetirement } from './threaded-runtime.js';
import { allocatePreviewBudgets, createPreviewGate } from './preview.js';
import { bindSimulationCapture, createSimulationSession, MAX_ARCHIVE_BYTES, reserveSimulationMemory } from './simulation-session.js';

const active = (signal) => { if (signal?.aborted) throw abortError(); };
const unavailable = (message) => new ComputeError(message, 'THREADS_UNAVAILABLE');
function equal(a, b) { return a === b || Boolean(a && b && typeof a === 'object' && typeof b === 'object'
  && Object.keys(a).length === Object.keys(b).length && Object.keys(a).every(key => equal(a[key], b[key]))); }
function stampMatches(stamp, expected, buildId) {
  if (!stamp || Object.keys(expected).some(key => stamp[key] !== expected[key]) || stamp.engineBuildId !== buildId) {
    throw new ComputeError('Threaded engine returned a foreign project or build stamp', 'RESULT_MISMATCH');
  }
}

/** One caller owns one ordered setup task at a time; only its optional roughing
 * preflight hotspot uses Rayon. MAIN's lease counts caller+children throughout
 * logical retirement, not physical OS threads, RSS, or browser compiler threads.
 * Caller input is captured before await. Connect signal to every authoring edit;
 * accept the returned response only through ProjectStore's current-result gate.
 */
async function executeThreadedJob(input, { buildInfo, artifactBaseURL = new URL('../', import.meta.url),
  innerWorkers = Math.min(2, GLOBAL_WORKER_BUDGET - 1), signal, onProgress = () => {}, onBrokerEvent,
  workerFactory, loadGraph = loadVerifiedEngineGraph, makeBroker = createMainOwnedWorkerBroker,
  admit = reserveWorkerBudget, makeBaseline = callbacks => createComputeClient({ workerBudget: 1, ...callbacks }) } = {}, owner = null) {
  const captured = cloneInput(input);
  buildInfo = structuredClone(buildInfo);
  artifactBaseURL = new URL(artifactBaseURL);
  if (!captured.analysis || !captured.mesh || !captured.library || (captured.project && !captured.plan)) {
    throw new ComputeError('Threaded generation requires current extraction, library and an explicitly resolved editable plan', 'INVALID_REQUEST');
  }
  if (captured.options?.simulation && !owner) {
    throw new ComputeError('Retained stock replay requires a live createComputeClient session; this optional job retires its worker group after generation', 'UNSUPPORTED_THREAD_OPTIONS');
  }
  const identity = makeIdentity(captured, captured.stamp?.requestId ?? `threaded-${crypto.randomUUID()}`);
  const stamp = { ...identity, projectId: identity.projectId ?? '', sourceHash: identity.sourceHash ?? '', planFingerprint: identity.projectFingerprint };
  const variant = buildInfo?.variants?.threaded;
  const emit = (event) => { try { onProgress({ ...identity, ...event }); } catch { /* Observer only. */ } };
  const began = performance.now();
  let graph, broker, lease, ready, retirement = null, cleanupPromise, phase = 'loading', pendingSetup;
  let simulationReservation = null, poolAdapter;
  const captures = [], previews = [], executions = [];
  const previewInput = captured.options?.preview;
  const previewOptions = previewInput && typeof previewInput === 'object' ? previewInput : {};
  const previewEnabled = Boolean(owner) && previewInput !== false && (Boolean(owner.onPreview) || Boolean(previewInput));
  const simulationInput = captured.options?.simulation;
  const simulationOptions = simulationInput && typeof simulationInput === 'object' ? simulationInput : {};
  const archiveBytes = simulationOptions.maxBytes ?? MAX_ARCHIVE_BYTES;
  if (simulationInput && (!Number.isSafeInteger(archiveBytes) || archiveBytes < 1024 || archiveBytes > MAX_ARCHIVE_BYTES)) {
    throw new ComputeError('Simulation archive bytes must be in [1024,33554432]', 'INVALID_SIMULATION_OPTIONS');
  }
  const cleanup = (reason) => {
    if (cleanupPromise) return cleanupPromise;
    poolAdapter?.seal();
    cleanupPromise = (async () => {
    // Abort has already sealed the client. Let an in-flight acquisition settle
    // before deciding which exact lease/graph must be retired.
    try { await pendingSetup; } catch { /* The original request reports it. */ }
    let proof;
    try { if (broker) proof = await broker.close(reason); }
    finally { graph?.dispose(); }
    if (broker) {
      // No release on unknown handles, unsettled factories or failed disposal.
      retirement = validateContextRetirement(proof, { epoch: broker.state.epoch, innerWorkers,
        sourceGraphSha256: graph.identity.sourceGraphSha256, graphDisposed: graph.discarded });
    } else {
      // This branch is before ANY worker factory was invoked. Fetch/compilation
      // cancellation has no caller/child context to retire or acknowledge.
      retirement = { contextRetired: true, phase: 'before-worker-creation', actualExitConfirmed: false,
        terminationRequested: 0, pendingCreations: 0 };
    }
    lease?.release(); lease = null;
    simulationReservation?.release(); simulationReservation = null;
    return retirement;
    })();
    owner?.track(cleanupPromise);
    return cleanupPromise;
  };
  owner?.setCleanup(cleanup);
  const fallback = async (reason) => {
    active(signal);
    emit({ stage: 'loading', mode: 'single-worker-fallback', reason });
    const baseline = makeBaseline(owner ? { onPreview:event => owner.preview(event), onSimulation:event => owner.simulationEvent(event) } : {});
    const cancel = () => baseline.cancel();
    signal?.addEventListener('abort', cancel, { once: true });
    try {
      active(signal);
      const response = await baseline.compute({ ...captured, stamp: { ...captured.stamp, ...identity },
        options: { ...captured.options, workerBudget: 1 } });
      active(signal);
      const expected = buildInfo?.variants?.single?.engine_build_id;
      if (expected) stampMatches(response.result.stamp, stamp, expected);
      if (owner && response.simulation?.available && !owner.discardSimulation()) {
        owner.retainBaseline(baseline);
      }
      return { ...response, threading: { requested: true, mode: 'single-worker-fallback', reason, retirement },
        metrics: { ...response.metrics, mode: 'single-worker-fallback', elapsedMs: performance.now() - began } };
    } finally { signal?.removeEventListener('abort', cancel); if (!owner?.ownsBaseline(baseline)) baseline.dispose(); }
  };
  try {
    active(signal);
    if (!Number.isSafeInteger(innerWorkers) || innerWorkers < 1 || innerWorkers + 1 > GLOBAL_WORKER_BUDGET) throw unavailable('The admitted-context budget cannot fit one caller plus its inner pool');
    if (!variant || !/^[A-Za-z0-9_-]+$/.test(variant.directory ?? '')) throw unavailable('The build contains no verified owned-worker variant');
    emit({ stage: 'loading', mode: 'shared-wasm', admittedContexts: 1 + innerWorkers });
    active(signal);
    pendingSetup = admit({ weight: 1 + innerWorkers, signal }).then(value => { lease = value; });
    await pendingSetup;
    active(signal);
    if (lease.weight !== 1 + innerWorkers || typeof lease.release !== 'function') throw new ComputeError('Invalid atomic worker group lease', 'THREAD_BUDGET_INVALID');
    pendingSetup = loadGraph({ baseURL: new URL(`${variant.directory}/`, artifactBaseURL), manifest: variant, signal }).then(value => { graph = value; });
    await pendingSetup;
    active(signal);
    const epoch = crypto.randomUUID();
    broker = makeBroker({ callerURL: new URL('./threaded-worker.js', import.meta.url), childURLs: [graph.helperURL],
      maxChildren: innerWorkers, epoch, workerFactory, onEvent: event => {
        if (event.type === 'group-failure') poolAdapter?.onIdleWorkerLoss?.(new ComputeError(event.error?.message ?? 'Owned worker stopped', 'THREAD_BROKER_WORKER_FAILED'));
        try { onBrokerEvent?.(event); } catch { /* Observer only. */ }
      } });
    phase = 'starting';
    ready = await broker.start({ compiledModule: graph.module, bindingsURL: graph.bindingsURL, helperURL: graph.helperURL,
      identity: graph.identity, admissionToken: { epoch, weight: 1 + innerWorkers, policy: 'admitted-usable-contexts-v1', owner: 'main-broker' } }, { signal });
    active(signal);
    if (ready.mode !== 'shared-wasm') throw unavailable(ready.reason ?? 'Threaded initialization is unavailable');
    if (!ready.memoryCreatedInCaller || ready.sharedMemory !== true || ready.sourceGraphSha256 !== graph.identity.sourceGraphSha256
        || ready.compiledIdentity?.buildId !== graph.identity.buildId) throw new ComputeError('Caller did not instantiate this verified graph with fresh shared memory', 'ENGINE_ARTIFACT_MISMATCH');
    phase = 'planning'; emit({ stage: 'planning', mode: 'shared-wasm' });
    const job = await broker.request('prepare', { analysis: captured.analysis, mesh: captured.mesh, library: captured.library,
      context: { stamp, project: captured.project, plan: captured.plan } }, { signal });
    active(signal);
    stampMatches(job.stamp, stamp, graph.identity.buildId);
    if (job.version !== 1 || job.tasks.some(task => task.dependsOn?.length)) throw new ComputeError('Threaded engine cannot consume predecessor stock across tasks', 'UNSUPPORTED_TASK_DEPENDENCY');
    const results = [], taskMetrics = [];
    const previewBudgets = allocatePreviewBudgets(job.tasks.length, previewEnabled ? previewOptions.maxBytes ?? 4 * 1024 * 1024 : 0);
    const captureCount = simulationInput ? Math.min(2, job.tasks.length) : 0;
    simulationReservation = captureCount ? reserveSimulationMemory(captureCount * archiveBytes) : null;
    poolAdapter = createBrokerQueryPool(broker, cleanup, signal);
    const simulationReason = simulationInput && !simulationReservation ? 'The shared simulation payload or retained worker budget is already reserved' : null;
    phase = 'toolpaths';
    for (const task of job.tasks) {
      active(signal);
      if (!equal(task.stamp, job.stamp)) throw new ComputeError('Task changed its immutable job stamp', 'RESULT_MISMATCH');
      emit({ stage: 'toolpaths', mode: 'shared-wasm', completed: results.length, total: job.tasks.length });
      const index = results.length, reserved = previewBudgets[index];
      const capture = Boolean(simulationReservation && index < captureCount);
      const attemptId = `threaded-stream-${crypto.randomUUID()}`;
      let previewFailed;
      const gate = reserved ? createPreviewGate({ jobFingerprint:job.jobFingerprint, task, maxBytes:reserved,
        onChunk:chunk => owner.preview({ type:'chunk', chunk }) }) : null;
      const stream = reserved || capture ? { context:{ jobFingerprint:job.jobFingerprint, attemptId }, options:{
        maxPreviewBytes:reserved, segmentsPerChunk:previewOptions.segmentsPerChunk ?? 256,
        maxSegmentsPerMotion:previewOptions.maxSegmentsPerMotion ?? 1024, chordToleranceMm:previewOptions.chordToleranceMm ?? 0.05,
        ...(capture ? { simulation:{ maxBytes:archiveBytes, maxCells:simulationOptions.maxCells ?? 1048576,
          maxFrames:simulationOptions.maxFrames ?? 100000, checkpointEvery:simulationOptions.checkpointEvery ?? 1024,
          maxCheckpoints:simulationOptions.maxCheckpoints ?? 8, maxEvents:simulationOptions.maxEvents ?? 128 } } : {}) } } : null;
      const run = await broker.request('run', { task, stream }, { signal, onProgress:event => {
        if (event.event === 'preview') {
          if (gate && !previewFailed && !signal?.aborted && owner.isCurrent()) {
            try { gate.accept(event, attemptId); } catch (error) { previewFailed = error.message; owner.retirePreview('Invalid provisional data'); }
          }
        } else emit({ stage:'toolpaths', ...event });
      } });
      active(signal);
      if (run.execution) executions.push({ ...run.execution, engineTaskId:task.id, phase:'wasm' });
      if (gate) previews.push({ taskId:task.id, reservedBytes:reserved, receivedBytes:gate.emittedBytes, receivedChunks:gate.chunks, rejected:previewFailed ?? null, native:run.auxiliary?.preview ?? null });
      if (run.mode !== 'shared-wasm') throw unavailable(run.reason ?? 'Threaded operation requires a fresh baseline');
      const result = JSON.parse(run.result);
      if (result.version !== 1 || !equal(result.stamp, job.stamp) || result.taskFingerprint !== task.taskFingerprint) throw new ComputeError('Threaded operation returned a foreign signed result', 'RESULT_MISMATCH');
      results.push(result); taskMetrics.push({ taskId: task.id, metrics: run.metrics });
      if (simulationInput) {
        if (capture) {
          try { captures.push(await bindSimulationCapture({ task, taskResult:result, simulation:run.auxiliary?.simulation,
            transportTaskId:attemptId, jobFingerprint:job.jobFingerprint, maxBytes:archiveBytes })); }
          catch (error) {
            // An unbound native handle must never be retained, even if release fails.
            if (run.auxiliary?.simulation?.handle) {
              try { await broker.request('simulation-release', { handle:run.auxiliary.simulation.handle }, { signal }); }
              catch { owner.discard('Optional native archive release failed'); }
            }
            captures.push({ available:false, taskId:task.id, reason:error.message });
          }
        } else captures.push({ available:false, taskId:task.id, reason:simulationReason ?? 'Archive slots allocated to earlier setups' });
      }
    }
    phase = 'assembling'; emit({ stage: 'assembling', mode: 'shared-wasm' });
    const finished = await broker.request('finish', { job, results }, { signal });
    if (finished.version !== 1 || !equal(finished.stamp, job.stamp)) throw new ComputeError('Threaded assembly changed its immutable stamp', 'RESULT_MISMATCH');
    const artifactIdentity = graph.identity;
    // Caller-local helper shutdown is diagnostic only. MAIN must not wait for
    // a possibly blocked caller or child callback before retiring the group.
    active(signal);
    let session = null;
    if (owner && !owner.discardSimulation() && captures.some(capture => capture.available)) {
      session = createSimulationSession({ pool:poolAdapter, identity, captures,
        reservation:{ bytes:simulationReservation.bytes, release:() => { void cleanup('Simulation released').catch(() => {}); } },
        isCurrent:() => owner.isCurrent() && owner.ownsSession(session), onEvent:event => owner.simulationEvent(event) });
      owner.retainSession(session);
    } else await cleanup('normal completion');
    owner?.retirePreview('Generation finished');
    active(signal);
    const response = { ...identity, type: 'result', result: { name: captured.name ?? captured.project?.source?.filename ?? '',
      analysis: captured.analysis, mesh: captured.mesh, geometry: geometryOf(typedMesh(captured.mesh)),
      tools: captured.library.tools, machine: captured.library.machine, ...finished },
      threading: { requested: true, mode: 'shared-wasm', identity: artifactIdentity, ready, taskMetrics,
        localShutdownDiagnostic: { requested: false, reason: 'MAIN retires all owned contexts independently' }, retirement },
      ...(owner ? { simulation:session?.metadata ?? { available:false, tasks:captures.map(capture => ({ ...capture, available:false })), reason:simulationReason } } : {}),
      metrics: { executions, preview:{ enabled:previewEnabled, tasks:previews }, mode: 'shared-wasm', workerBudget: 1 + innerWorkers, innerWorkers, taskCount: job.tasks.length, elapsedMs: performance.now() - began } };
    emit({ stage: 'complete', mode: 'shared-wasm' });
    active(signal);
    return response;
  } catch (error) {
    await cleanup(error.message);
    if (signal?.aborted || error.name === 'AbortError') throw abortError();
    const correctnessFailure = ['RESULT_MISMATCH', 'ENGINE_ARTIFACT_MISMATCH', 'THREAD_BUDGET_INVALID', 'INVALID_REQUEST', 'UNRESOLVED_PROJECT'].includes(error.code);
    if (!correctnessFailure && (['loading', 'starting'].includes(phase) || ['THREADS_UNAVAILABLE', 'THREAD_BROKER_WORKER_FAILED'].includes(error.code))) return fallback(error.message);
    throw error;
  }
}

// Public one-shot generation deliberately cannot return ownerless native archives.
export function runThreadedJob(input, options) { return executeThreadedJob(input, options); }

// The native registry is caller-local. Serialize the existing session's bounded
// requests over that exact broker; no replacement worker can answer a handle.
function createBrokerQueryPool(broker, cleanup, lifetimeSignal) {
  let closed = false, running = null;
  const queue = [];
  const seal = () => {
    if (closed) return;
    closed = true;
    const error = abortError('Threaded simulation retired');
    running?.reject(error);
    for (const entry of queue.splice(0)) entry.reject(error);
  };
  const drain = () => {
    if (closed || running || !queue.length) return;
    const entry = queue.shift(); running = entry;
    broker.request(entry.action, entry.payload, { signal:lifetimeSignal }).then(value => {
      if (!closed && !entry.signal?.aborted) entry.resolve(value);
      else entry.reject(abortError());
    }, entry.reject).finally(() => { if (running === entry) running = null; drain(); });
  };
  return {
    seal,
    dispose() { seal(); void cleanup('Retained session disposed').catch(() => {}); },
    onIdleWorkerLoss:null,
    run(action, payload, _identity, { signal } = {}) {
      if (closed || signal?.aborted || lifetimeSignal?.aborted) return Promise.reject(abortError());
      if (queue.length + Boolean(running) >= 2) return Promise.reject(new ComputeError('Two bounded archive queries are already pending', 'SIMULATION_BUSY'));
      return new Promise((resolve, reject) => { queue.push({ action, payload, signal, resolve, reject }); drain(); });
    },
  };
}

/** Explicit backend-only opt-in. Call invalidate on every edit/reopen, and use
 * the ProjectStore result gate. Retained replay reserves the whole 1+N group;
 * whenRetired() observes logical MAIN retirement, never physical OS exit. */
export function createThreadedComputeClient({ onState = () => {}, onPreview = null, onSimulation = null,
  onProgress = () => {}, ...options } = {}) {
  let activeRun = null, retained = null, current = null, epoch = 0, disposed = false;
  let state = Object.freeze({ status:'idle', stage:null });
  const pendingCleanup = new Set(), cleanupErrors = [];
  const notify = (observer, value) => { try { observer?.(value); } catch { /* Observer only. */ } };
  const track = promise => {
    if (pendingCleanup.has(promise)) return;
    pendingCleanup.add(promise);
    promise.then(() => pendingCleanup.delete(promise), error => { pendingCleanup.delete(promise); cleanupErrors.push(error); });
  };
  const retireOwner = owner => {
    if (!owner) return;
    if (owner.kind === 'session') owner.value.dispose();
    else {
      // Ordinary client owns its own existing worker/registry retirement policy.
      owner.value.dispose();
    }
  };
  const retire = reason => {
    const run = activeRun, previous = retained;
    activeRun = null; retained = null;
    if (run) {
      run.controller.abort(reason);
      run.retirePreview(reason);
      if (run.cleanup) track(run.cleanup(reason));
    }
    retireOwner(previous);
  };
  const emit = (run, change) => {
    if (!run.isCurrent()) return;
    state = Object.freeze({ ...run.identity, ...change });
    notify(onState, state);
  };
  const simulationOwner = () => {
    if (!retained) throw new ComputeError('No retained simulation for the current generation', 'SIMULATION_UNAVAILABLE');
    return retained;
  };
  const client = {
    get state() { return state; },
    get simulation() { return retained ? (retained.kind === 'session' ? retained.value.metadata : retained.value.simulation) : null; },
    seekSimulation(taskId, cursor) { const owner = simulationOwner(); return owner.kind === 'session' ? owner.value.seek(taskId, cursor) : owner.value.seekSimulation(taskId, cursor); },
    simulationTimeline(taskId, start, limit) { const owner = simulationOwner(); return owner.kind === 'session' ? owner.value.timeline(taskId, start, limit) : owner.value.simulationTimeline(taskId, start, limit); },
    probeSimulation(taskId, cursor, motion) { const owner = simulationOwner(); return owner.kind === 'session' ? owner.value.probe(taskId, cursor, motion) : owner.value.probeSimulation(taskId, cursor, motion); },
    releaseSimulation() {
      const previous = retained; retained = null;
      if (activeRun) activeRun.discardedSimulation = true;
      retireOwner(previous);
      return Boolean(previous || activeRun);
    },
    invalidate(identity = {}) {
      if (disposed) return;
      const action = ++epoch; retire('Project changed');
      if (epoch !== action) return;
      current = { protocolVersion:PROTOCOL_VERSION, ...identity };
      state = Object.freeze({ ...current, status:'stale', stage:null }); notify(onState, state);
    },
    cancel() {
      if (disposed) return;
      const action = ++epoch, identity = activeRun?.identity ?? current ?? {};
      retire('Cancelled'); if (epoch !== action) return;
      current = null; state = Object.freeze({ ...identity, status:'cancelled', stage:null }); notify(onState, state);
    },
    dispose() { if (disposed) return; disposed = true; ++epoch; retire('Disposed'); current = null; },
    async whenRetired() {
      while (pendingCleanup.size) await Promise.allSettled([...pendingCleanup]);
      if (cleanupErrors.length) throw cleanupErrors[0];
    },
    async compute(input) {
      if (disposed) throw new ComputeError('Compute client is disposed', 'CLIENT_DISPOSED');
      const captured = cloneInput(input), identity = makeIdentity(captured, captured.stamp?.requestId ?? `threaded-${crypto.randomUUID()}`);
      const action = ++epoch;
      // Retire before awaiting admission: a retained weight-three group must
      // never block its own replacement behind a lease it still owns.
      retire('Superseded');
      if (disposed || epoch !== action) throw abortError();
      const run = { identity, epoch:action, controller:new AbortController(), cleanup:null, previewUsed:false,
        discardedSimulation:false, owner:null, isCurrent:() => !disposed && epoch === action && matchesIdentity(identity, current),
        retirePreview(reason) { if (run.previewUsed) { run.previewUsed = false; notify(onPreview, { ...identity, type:'retire', reason }); } },
      };
      activeRun = run; current = identity;
      const owner = {
        onPreview,
        isCurrent:run.isCurrent,
        track,
        setCleanup(cleanup) { run.cleanup = cleanup; },
        discardSimulation:() => run.discardedSimulation,
        discard() { run.discardedSimulation = true; },
        preview(event) { if (run.isCurrent() && !run.controller.signal.aborted) {
          if (event.type === 'chunk') run.previewUsed = true;
          else if (event.type === 'retire') run.previewUsed = false;
          notify(onPreview, { ...identity, ...event });
        } },
        retirePreview:run.retirePreview,
        ownsSession:session => retained?.kind === 'session' && retained.value === session && retained.epoch === action,
        ownsBaseline:baseline => retained?.kind === 'baseline' && retained.value === baseline && retained.epoch === action,
        retainSession(session) {
          if (!run.isCurrent() || run.controller.signal.aborted || run.discardedSimulation) { session.dispose(); return; }
          retained = { kind:'session', value:session, epoch:action };
        },
        retainBaseline(baseline) {
          if (!run.isCurrent() || run.controller.signal.aborted || run.discardedSimulation) { baseline.dispose(); return; }
          retained = { kind:'baseline', value:baseline, epoch:action };
        },
        simulationEvent(event) {
          if (!run.isCurrent()) return;
          if (event.type === 'retire' && retained?.epoch === action) retained = null;
          notify(onSimulation, event);
        },
      };
      emit(run, { status:'queued', stage:'loading' });
      try {
        if (!run.isCurrent() || run.controller.signal.aborted) throw abortError();
        const execution = executeThreadedJob(captured, { ...options, signal:run.controller.signal,
          onProgress:event => { emit(run, { status:'running', stage:event.stage, execution:event.event === 'wasm-start' ? event : undefined }); if (run.isCurrent()) notify(onProgress, event); } }, owner);
        // Also observe active baseline/partial-startup settlement during retirement.
        track(execution.then(() => {}, () => {}));
        const response = await execution;
        run.retirePreview('Generation finished');
        if (!run.isCurrent() || run.controller.signal.aborted) throw abortError();
        emit(run, { status:'ready', stage:'complete', metrics:response.metrics });
        if (!run.isCurrent() || run.controller.signal.aborted) throw abortError();
        if (!retained && response.simulation?.available) response.simulation = { available:false, tasks:[], reason:'Released during result delivery' };
        return response;
      } catch (error) {
        run.retirePreview('Generation failed');
        if (retained?.epoch === action) { const previous = retained; retained = null; retireOwner(previous); }
        if (run.controller.signal.aborted || !run.isCurrent()) throw abortError();
        emit(run, { status:'error', stage:state.stage, error:{ message:error.message, code:error.code ?? 'COMPUTE_FAILED' } });
        if (!run.isCurrent()) throw abortError();
        throw error;
      } finally { if (activeRun === run) activeRun = null; }
    },
  };
  return client;
}
