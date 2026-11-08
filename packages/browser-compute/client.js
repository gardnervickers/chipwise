import { abortError, cloneInput, ComputeError, geometryOf, makeIdentity, matchesIdentity, PROTOCOL_VERSION, typedMesh } from './protocol.js';
import { GLOBAL_WORKER_BUDGET, WorkerPool } from './pool.js';
import { runTaskGraph } from './scheduler.js';
import { allocatePreviewBudgets, createPreviewGate } from './preview.js';
import { bindSimulationCapture, createSimulationSession, MAX_ARCHIVE_BYTES, reserveSimulationMemory } from './simulation-session.js';

export { GLOBAL_WORKER_BUDGET, PROTOCOL_VERSION, ComputeError };
let requestSequence = 0;
const retryable = new Set(['WORKER_DIED', 'MESSAGE_ERROR', 'WORKER_TIMEOUT', 'WORKER_SEND', 'WORKER_START']);
const defaultWorkerFactory = () => new Worker(new URL('./worker.js', import.meta.url), { type: 'module', name: 'chipwise-compute' });

function budget(value) {
  return Math.max(1, Math.min(GLOBAL_WORKER_BUDGET, Math.floor(value) || 1));
}

function engineStamp(identity) {
  return { ...identity, projectId: identity.projectId ?? '', sourceHash: identity.sourceHash ?? '',
    planFingerprint: identity.projectFingerprint };
}

function validateStamp(actual, identity) {
  const expected = engineStamp(identity);
  // Rust carries the project/request stamp through every task and its merge.
  // Fields are checked on the returned value, not only the worker closure.
  if (!actual || ['requestId', 'projectId', 'projectRevision', 'sourceHash', 'planFingerprint']
    .some((key) => actual[key] !== expected[key])) {
    throw new ComputeError('Engine returned a different project/request stamp', 'RESULT_MISMATCH');
  }
  for (const key of ['projectFingerprint', 'generationId']) {
    if (actual[key] !== identity[key]) {
      throw new ComputeError('Engine returned a different document identity', 'RESULT_MISMATCH');
    }
  }
}

function validateSameStamp(actual, expected, identity) {
  validateStamp(actual, identity);
  if (Object.keys(actual).length !== Object.keys(expected).length
      || Object.keys(expected).some((key) => actual[key] !== expected[key])) {
    throw new ComputeError('Engine changed the immutable input stamp', 'RESULT_MISMATCH');
  }
}

/**
 * The project is authoritative. Generated outcomes are returned separately and
 * must only be saved/accepted through the project's generation gate.
 */
export function createComputeClient({ workerFactory = defaultWorkerFactory,
  workerBudget = GLOBAL_WORKER_BUDGET, onState = () => {}, onPreview = null, onSimulation = null, taskTimeoutMs = 0 } = {}) {
  let active = null;
  let current = null;
  let disposed = false;
  let epoch = 0;
  let state = Object.freeze({ status: 'idle', stage: null });
  let retained = null;

  const previewEvent = (run, event) => {
    try { onPreview?.({ ...run.identity, ...event }); }
    catch { run.previewObserverFailed = true; }
  };
  const retirePreview = (run, reason) => {
    if (!run?.previewUsed) return;
    run.previewUsed = false;
    previewEvent(run, { type: 'retire', reason });
  };

  const emit = (run, change) => {
    if (active !== run || run.controller.signal.aborted || run.epoch !== epoch
        || !matchesIdentity(run.identity, current)) return;
    state = Object.freeze({ ...run.identity, ...change });
    onState(state);
  };

  const retire = (reason) => {
    const old = active;
    active = null;
    const session = retained;
    retained = null;
    if (old) {
      old.controller.abort(reason);
      old.pool?.dispose();
      old.simulationReservation?.release();
    }
    session?.dispose();
    if (old) retirePreview(old, reason);
  };

  const client = {
    get state() { return state; },
    get workerBudget() { return budget(workerBudget); },
    get simulation() { return retained?.metadata ?? null; },
    async seekSimulation(taskId, cursor) {
      if (!retained) throw new ComputeError('No retained simulation for the current generation', 'SIMULATION_UNAVAILABLE');
      return retained.seek(taskId, cursor);
    },
    async simulationTimeline(taskId, start, limit) {
      if (!retained) throw new ComputeError('No retained simulation for the current generation', 'SIMULATION_UNAVAILABLE');
      return retained.timeline(taskId, start, limit);
    },
    async probeSimulation(taskId, cursor, motion) {
      if (!retained) throw new ComputeError('No retained simulation for the current generation', 'SIMULATION_UNAVAILABLE');
      return retained.probe(taskId, cursor, motion);
    },
    releaseSimulation() {
      // Release during capture prevents retention after synchronous WASM
      // returns. Keep its reservation until the owning worker is terminated.
      if (active) { active.discardSimulation = true; active.simulationRetireReason = 'Released during capture'; }
      const session = retained;
      retained = null;
      session?.dispose();
      return Boolean(session || active?.simulationReservation);
    },

    // Call on every edit, undo, source/part change, or document reopen. Even an
    // identical revision/fingerprint invalidates an earlier open/request epoch.
    invalidate(identity = {}) {
      if (disposed) return;
      const actionEpoch = ++epoch;
      retire('Project changed');
      if (epoch !== actionEpoch) return;
      current = { protocolVersion: PROTOCOL_VERSION, ...identity };
      state = Object.freeze({ ...current, status: 'stale', stage: null });
      onState(state);
    },

    cancel() {
      if (disposed) return;
      const actionEpoch = ++epoch;
      const identity = active?.identity ?? current ?? {};
      retire('Cancelled');
      if (epoch !== actionEpoch) return;
      current = null;
      state = Object.freeze({ ...identity, status: 'cancelled', stage: null });
      onState(state);
    },

    dispose() {
      disposed = true;
      epoch++;
      retire('Disposed');
      current = null;
    },

    async compute(input) {
      if (disposed) throw new ComputeError('Compute client is disposed', 'CLIENT_DISPOSED');
      const captured = cloneInput(input);
      const requestId = captured.stamp?.requestId ?? `${Date.now().toString(36)}-${++requestSequence}`;
      if (typeof requestId !== 'string' || !requestId) throw new ComputeError('Invalid requestId', 'INVALID_REQUEST');
      const identity = makeIdentity(captured, requestId);
      const actionEpoch = ++epoch;
      retire('Superseded');
      if (epoch !== actionEpoch || disposed) throw abortError('Superseded by a newer observer action');
      const run = { identity, epoch, controller: new AbortController(), pool: null };
      active = run;
      current = identity;
      // Archive handles live in one specific WASM instance. Keep capture in one
      // retained worker; independent multi-worker generation remains the default.
      const concurrency = captured.options?.simulation ? 1 : budget(captured.options?.workerBudget ?? captured.workerBudget ?? workerBudget);
      const start = performance.now();
      emit(run, { status: 'queued', stage: 'loading', progress: { completed: 0, total: 1 }, workerBudget: concurrency });
      try {
        let output;
        for (let attempt = 0; attempt < 2; attempt++) {
          const workers = attempt ? 1 : concurrency;
          run.pool = new WorkerPool({ workerFactory, concurrency: workers, timeoutMs: taskTimeoutMs });
          try {
            output = await execute(captured, run, workers, attempt > 0);
            break;
          } catch (error) {
            run.pool.dispose();
            run.simulationReservation?.release();
            run.simulationReservation = null;
            if (run.controller.signal.aborted || attempt || !retryable.has(error.code)) throw error;
            retirePreview(run, 'Worker retry');
            emit(run, { status: 'running', stage: 'loading', fallback: true,
              fallbackReason: error.message, workerBudget: 1, progress: { completed: 0, total: 1 } });
          }
        }
        retirePreview(run, 'Generation finished');
        if (active !== run || run.epoch !== epoch || run.controller.signal.aborted
            || !matchesIdentity(identity, current)) throw abortError('Computation superseded');
        if (run.pool.lostIdleWorker) {
          run.discardSimulation = true;
          run.simulationRetireReason = 'A capture worker stopped before its archives could be retained';
        }
        if (!run.discardSimulation && output.captures?.some((capture) => capture.available)) {
          let session;
          session = createSimulationSession({ pool: run.pool, identity, captures: output.captures,
            reservation: run.simulationReservation,
            isCurrent: () => retained === session && run.epoch === epoch && !disposed && matchesIdentity(identity, current),
            onEvent: (event) => { try { onSimulation?.(event); } catch { /* Rendering observers never alter checked generation. */ } },
          });
          retained = session;
        }
        const response = { ...identity, type: 'result', result: output.result,
          simulation: retained?.metadata ?? { available: false,
            tasks: (output.captures ?? []).map((capture) => ({ ...capture, available: false,
              reason: run.discardSimulation ? run.simulationRetireReason : capture.reason })),
            reason: run.discardSimulation ? run.simulationRetireReason : output.simulationReason ?? null },
          metrics: { ...output.metrics, elapsedMs: performance.now() - start } };
        emit(run, { status: 'ready', stage: 'complete', progress: { completed: 1, total: 1 }, metrics: response.metrics });
        // Observers may synchronously edit/reopen or start another request.
        if (active !== run || run.epoch !== epoch || run.controller.signal.aborted) throw abortError();
        if (response.simulation.available && !retained) response.simulation = { available: false, tasks: [], reason: 'Released during result delivery' };
        return response;
      } catch (error) {
        if (run.controller.signal.aborted || active !== run || run.epoch !== epoch) throw abortError();
        // Stop sibling work before reporting a real error. Stale errors never
        // reach onState and cannot erase a newer accepted result.
        if (retained?.pool === run.pool) {
          const session = retained;
          retained = null;
          session.dispose();
        }
        run.pool?.dispose();
        retirePreview(run, 'Generation failed');
        if (run.controller.signal.aborted || active !== run || run.epoch !== epoch) throw abortError();
        emit(run, { status: 'error', stage: state.stage, error: { message: error.message, code: error.code ?? 'COMPUTE_FAILED' } });
        if (active !== run || run.epoch !== epoch || run.controller.signal.aborted) throw abortError();
        throw error;
      } finally {
        if (retained?.pool !== run.pool) {
          run.pool?.dispose();
          run.simulationReservation?.release();
        }
        if (active === run) active = null;
        retirePreview(run, 'Generation stopped');
      }
    },
  };

  async function execute(input, run, concurrency, fallback) {
    const { identity, controller, pool } = run;
    const signal = controller.signal;
    const timings = {};
    const executions = [];
    const previews = [];
    const captures = [];
    const task = async (action, payload, stage, transfer = []) => {
      if (signal.aborted) throw abortError();
      emit(run, { status: 'running', stage, fallback, workerBudget: concurrency,
        progress: { completed: 0, total: 1 } });
      const began = performance.now();
      const result = await pool.run(action, payload, identity, { signal, transfer,
        onProgress: (progress) => emit(run, { status: 'running', stage, fallback,
          workerBudget: concurrency, progress: progress.progress }) });
      timings[stage] = (timings[stage] ?? 0) + performance.now() - began;
      return result;
    };
    let detected;
    if (input.analysis && input.mesh) {
      detected = { name: input.name ?? input.project?.source?.filename ?? '', analysis: input.analysis,
        mesh: input.mesh, geometry: geometryOf(typedMesh(input.mesh)), notice: null };
    } else {
      const bytes = input.bytes instanceof Uint8Array
        ? input.bytes.slice().buffer : input.bytes?.slice(0);
      if (!(bytes instanceof ArrayBuffer) || !bytes.byteLength) throw new ComputeError('STEP bytes or analysis and mesh are required', 'INVALID_REQUEST');
      detected = await task('detect', { name: input.name ?? input.project?.source?.filename ?? 'part.step',
        bytes, selectedPart: input.selectedPart ?? input.project?.source?.selectedPart }, 'detecting', [bytes]);
    }
    const prepared = await task('prepare', { analysis: detected.analysis, mesh: detected.mesh,
      library: input.library, context: { stamp: engineStamp(identity), project: input.project,
        plan: input.plan } }, 'planning');
    validateStamp(prepared.job.stamp, identity);
    if (prepared.job.tasks.some((descriptor) => descriptor.dependsOn?.length)) {
      throw new ComputeError('The current engine cannot consume predecessor stock across tasks; dependent operations must share one manifest', 'UNSUPPORTED_TASK_DEPENDENCY');
    }
    const began = performance.now();
    const previewInput = input.options?.preview;
    const previewEnabled = previewInput !== false && (Boolean(onPreview) || Boolean(previewInput));
    const previewOptions = previewInput && typeof previewInput === 'object' ? previewInput : {};
    const previewBudgets = allocatePreviewBudgets(prepared.job.tasks.length, previewEnabled ? previewOptions.maxBytes ?? 4 * 1024 * 1024 : 0);
    const simulationInput = input.options?.simulation;
    const simulationOptions = simulationInput && typeof simulationInput === 'object' ? simulationInput : {};
    const archiveBytes = simulationOptions.maxBytes ?? MAX_ARCHIVE_BYTES;
    if (simulationInput && (!Number.isSafeInteger(archiveBytes) || archiveBytes < 1024 || archiveBytes > MAX_ARCHIVE_BYTES)) {
      throw new ComputeError('Simulation archive bytes must be in [1024,33554432]', 'INVALID_SIMULATION_OPTIONS');
    }
    const captureCount = simulationInput ? Math.min(2, prepared.job.tasks.length) : 0;
    run.simulationReservation = captureCount ? reserveSimulationMemory(captureCount * archiveBytes) : null;
    const simulationReason = simulationInput && captureCount && !run.simulationReservation ? 'The shared simulation payload or retained worker budget is already reserved' : null;
    emit(run, { status: 'running', stage: 'toolpaths', fallback, workerBudget: concurrency,
      progress: { completed: 0, total: prepared.job.tasks.length } });
    const results = await runTaskGraph(prepared.job.tasks, async (descriptor, predecessors) => {
      validateSameStamp(descriptor.stamp, prepared.job.stamp, identity);
      const taskIndex = prepared.job.tasks.indexOf(descriptor);
      const reserved = previewBudgets[taskIndex];
      const capture = Boolean(run.simulationReservation && taskIndex < captureCount);
      let previewFailed;
      const gate = reserved ? createPreviewGate({ jobFingerprint: prepared.job.jobFingerprint, task: descriptor,
        maxBytes: reserved, onChunk: (chunk) => {
          if (active !== run || signal.aborted || run.epoch !== epoch) return;
          run.previewUsed = true;
          previewEvent(run, { type: 'chunk', chunk });
        } }) : null;
      const stream = reserved || capture ? { jobFingerprint: prepared.job.jobFingerprint, options: {
        maxPreviewBytes: reserved, segmentsPerChunk: previewOptions.segmentsPerChunk ?? 256,
        maxSegmentsPerMotion: previewOptions.maxSegmentsPerMotion ?? 1024,
        chordToleranceMm: previewOptions.chordToleranceMm ?? 0.05,
        ...(capture ? { simulation: { maxBytes: archiveBytes, maxCells: simulationOptions.maxCells ?? 1048576,
          maxFrames: simulationOptions.maxFrames ?? 100000, checkpointEvery: simulationOptions.checkpointEvery ?? 1024,
          maxCheckpoints: simulationOptions.maxCheckpoints ?? 8, maxEvents: simulationOptions.maxEvents ?? 128 } } : {}),
      } } : null;
      let auxiliary;
      const value = await pool.run('run', { task: descriptor, predecessors, stream }, identity, { signal,
        onTiming: (execution) => executions.push({ ...execution, engineTaskId: descriptor.id }),
        onAuxiliary: (value) => { auxiliary = value; },
        onPartial: (message) => {
          if (!gate || previewFailed || signal.aborted || active !== run) return;
          try { gate.accept(message.payload, message.taskId); }
          catch (error) { previewFailed = error.message; retirePreview(run, 'Invalid provisional path data'); }
        },
        onProgress: (message) => {
          if (message.event === 'wasm-start') emit(run, { status: 'running', stage: 'toolpaths', fallback,
            workerBudget: concurrency, progress: state.progress,
            execution: { ...message.execution, engineTaskId: descriptor.id } });
        } });
      if (gate) previews.push({ taskId: descriptor.id, reservedBytes: reserved, receivedBytes: gate.emittedBytes,
        receivedChunks: gate.chunks, rejected: previewFailed ?? null, native: auxiliary?.preview ?? null });
      validateSameStamp(value.stamp, prepared.job.stamp, identity);
      if (value.taskFingerprint !== descriptor.taskFingerprint) {
        throw new ComputeError('Engine task input fingerprint mismatch', 'RESULT_MISMATCH');
      }
      if (simulationInput) {
        if (capture) {
          try {
            captures.push(await bindSimulationCapture({ task: descriptor, taskResult: value, simulation: auxiliary?.simulation,
              transportTaskId: auxiliary?.transportTaskId, jobFingerprint: prepared.job.jobFingerprint, maxBytes: archiveBytes }));
          } catch (error) {
            if (auxiliary?.simulation?.handle) {
              try { await pool.run('simulation-release', { handle: auxiliary.simulation.handle }, identity, { signal }); }
              catch (releaseError) {
                if (signal.aborted) throw releaseError;
                // Never retain an instance whose optional cleanup failed.
                // Finish still validates the checked task results; all archive
                // memory is discarded with the worker after that merge.
                run.discardSimulation = true;
                run.simulationRetireReason = `Optional archive cleanup failed: ${releaseError.message}`;
              }
            }
            captures.push({ available: false, taskId: descriptor.id, reason: error.message });
          }
        } else captures.push({ available: false, taskId: descriptor.id, reason: simulationReason ?? 'The bounded worker archive slots were allocated to earlier setups' });
      }
      return value;
    }, { concurrency, signal,
      onProgress: (progress) => emit(run, { status: 'running', stage: 'toolpaths', fallback,
        workerBudget: concurrency, progress }) });
    timings.toolpaths = performance.now() - began;
    const finished = await task('finish', { job: prepared.job, results }, 'assembling');
    validateSameStamp(finished.stamp, prepared.job.stamp, identity);
    return { result: { ...detected, tools: prepared.tools, machine: prepared.machine, ...finished }, captures, simulationReason,
      metrics: { mode: concurrency > 1 && prepared.job.tasks.filter((t) => t.independentStock === true).length > 1
        ? 'worker-pool' : 'single-worker', workerBudget: concurrency, stages: timings,
      taskCount: prepared.job.tasks.length, executions, preview: { enabled: previewEnabled,
        observerFailed: run.previewObserverFailed ?? false, tasks: previews }, fallback } };
  }
  return client;
}
