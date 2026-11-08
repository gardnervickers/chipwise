import { abortError, ComputeError } from './protocol.js';
import { createSimulationPlayback } from './simulation.js';
import { GLOBAL_WORKER_BUDGET } from './pool.js';

export const GLOBAL_SIMULATION_BYTES = 64 * 1024 * 1024;
export const MAX_ARCHIVE_BYTES = 32 * 1024 * 1024;
let reservedBytes = 0;
let reservedWorkers = 0;

export function reserveSimulationMemory(bytes) {
  if (!Number.isSafeInteger(bytes) || bytes < 0 || bytes > GLOBAL_SIMULATION_BYTES) {
    throw new ComputeError('Invalid simulation memory reservation', 'INVALID_SIMULATION_OPTIONS');
  }
  if (reservedBytes + bytes > GLOBAL_SIMULATION_BYTES || reservedWorkers >= GLOBAL_WORKER_BUDGET) return null;
  reservedBytes += bytes;
  reservedWorkers++;
  let released = false;
  return { bytes, release() { if (!released) { released = true; reservedBytes -= bytes; reservedWorkers--; } } };
}
export const simulationMemoryUsage = () => ({ reservedBytes, maxBytes: GLOBAL_SIMULATION_BYTES,
  reservedWorkers, maxWorkers: GLOBAL_WORKER_BUDGET });

function equal(a, b) {
  if (a === b) return true;
  if (!a || !b || typeof a !== 'object' || typeof b !== 'object') return false;
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every((key) => equal(a[key], b[key]));
}

export function validateSimulationBinding(actual, expected) {
  if (!actual || Object.keys(expected).some((key) => !equal(actual[key], expected[key]))) {
    throw new ComputeError('Native simulation belongs to a different generated task, NC, attempt or source', 'SIMULATION_RESULT_MISMATCH');
  }
}

export async function bindSimulationCapture({ task, taskResult, simulation, transportTaskId, jobFingerprint, maxBytes }) {
  if (!simulation?.available) return { available: false, taskId: task.id, reason: simulation?.reason ?? 'The loaded engine has no retained simulation API' };
  if (typeof simulation.handle !== 'string' || !simulation.handle || simulation.metadata?.version !== 1) {
    throw new ComputeError('Invalid native archive handle', 'INVALID_SIMULATION_DATA');
  }
  const nc = taskResult.program?.nc;
  const postedNcSha256 = typeof nc === 'string' ? [...new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(nc)))]
    .map((byte) => byte.toString(16).padStart(2, '0')).join('') : null;
  const expected = { stamp: task.stamp, taskFingerprint: task.taskFingerprint, setup: task.setup,
    sourceBinding: task.sourceBinding, stockId: task.stockId, resultFingerprint: taskResult.resultFingerprint,
    postedNcSha256, basis: 'planned_source_motion', postedRoundedReplay: false,
    jobFingerprint, attemptId: transportTaskId, handle: simulation.handle };
  validateSimulationBinding(simulation.metadata.binding, expected);
  const metadata = simulation.metadata;
  if (!Number.isSafeInteger(metadata.payloadBytes) || metadata.payloadBytes < 0 || metadata.payloadBytes > maxBytes
      || metadata.maxPayloadBytes !== maxBytes || metadata.exportAuthority !== false
      || metadata.availableInterval?.firstCompleted !== 0
      || !Number.isSafeInteger(metadata.availableInterval.lastCompleted) || metadata.availableInterval.lastCompleted < 0
      || metadata.availableInterval.lastCompleted > 100000) {
    throw new ComputeError('Native archive exceeded its reserved payload budget or authority', 'INVALID_SIMULATION_DATA');
  }
  const frame = task.stockProvenance;
  if (!Array.isArray(frame?.rotation) || !Array.isArray(frame.originModel)) {
    throw new ComputeError('Simulation archive has no captured setup transform', 'INVALID_SIMULATION_DATA');
  }
  return { available: true, taskId: task.id, handle: simulation.handle, expected,
    setupTransform: { rotation: structuredClone(frame.rotation), originModel: [...frame.originModel] },
    // Exact native assemblies from the signed descriptor, for immediate pose
    // display while its stock query is pending. Never rebuild holder geometry
    // from a UI catalog or change this snapshot after authoring edits.
    toolAssemblies: structuredClone(task.manifest?.tools ?? []),
    metadata: structuredClone(metadata),
    artifact: { archiveId: `${transportTaskId}:${simulation.handle}`, taskId: task.id, taskFingerprint: task.taskFingerprint,
      resultFingerprint: taskResult.resultFingerprint, postedNcSha256, stamp: structuredClone(task.stamp),
      setupId: task.setup, timelineBasis: 'planned_source_motion' } };
}

function stockSnapshot(raw) {
  const [nx, ny] = raw.nativeGrid ?? [], [dx, dy] = raw.displayGrid ?? [];
  if (![nx, ny, dx, dy].every((n) => Number.isSafeInteger(n) && n > 0)
      || nx * ny > 1048576 || dx > 64 || dy > 64 || dx > nx || dy > ny
      || raw.displayAggregation !== 'minimum_lower_and_maximum_upper_over_each_complete_source_block'
      || (!Array.isArray(raw.lowerMm) && !(raw.lowerMm instanceof Float64Array))
      || (!Array.isArray(raw.upperMm) && !(raw.upperMm instanceof Float64Array))
      || raw.lowerMm.length !== dx * dy || raw.upperMm.length !== dx * dy
      || !Array.isArray(raw.stock?.min) || !Array.isArray(raw.stock?.max)
      || raw.stock.min.length !== 3 || raw.stock.max.length !== 3
      || !raw.stock.min.every(Number.isFinite) || !raw.stock.max.every(Number.isFinite)) {
    throw new ComputeError('Invalid native simulation display grid', 'INVALID_SIMULATION_DATA');
  }
  const lowerHeights = new Float64Array(raw.lowerMm), heights = new Float64Array(raw.upperMm);
  if (!heights.every((upper, i) => Number.isFinite(upper) && Number.isFinite(lowerHeights[i]) && lowerHeights[i] <= upper
      && lowerHeights[i] >= raw.stock.min[2] && upper <= raw.stock.max[2])) {
    throw new ComputeError('Invalid native simulated height intervals', 'INVALID_SIMULATION_DATA');
  }
  // Native aggregation partitions integer source cells. The last few blocks
  // need not have equal world widths when nativeGrid is not divisible by 64.
  const edges = (axis, source, display) => Float64Array.from({ length: display + 1 }, (_, i) =>
    raw.stock.min[axis] + Math.floor(i * source / display) * (raw.stock.max[axis] - raw.stock.min[axis]) / source);
  return { representation: 'conservative-heightfield-upper-envelope', dimensions: [dx, dy], nativeGrid: [nx, ny],
    heights, lowerHeights, cellEdgesX: edges(0, nx, dx), cellEdgesY: edges(1, ny, dy),
    min: [...raw.stock.min], max: [...raw.stock.max], volume: raw.stockVolume,
    aggregation: raw.displayAggregation, model: raw.model, overhangsAndCavities: raw.overhangsAndCavities };
}

/** Own one retained worker and its globally reserved archive payload memory. */
export function createSimulationSession({ pool, identity, captures, reservation, isCurrent, onEvent = () => {} }) {
  const records = new Map(captures.filter((capture) => capture.available).map((capture) => [capture.taskId, capture]));
  const controllers = new Map();
  const shutdown = new AbortController();
  let disposed = false;
  let retiredReason = null;
  let outstanding = 0;
  const check = () => { if (disposed || !isCurrent()) throw abortError('Simulation generation changed'); };
  const publish = (event) => { if (!disposed && isCurrent()) onEvent({ ...identity, ...event }); };
  function recordFor(taskId) {
    check();
    const record = records.get(taskId);
    if (!record) throw new ComputeError('No retained simulation for this task', 'SIMULATION_UNAVAILABLE');
    return record;
  }
  async function call(action, record, payload) {
    check();
    if (outstanding >= 2) throw new ComputeError('Two bounded archive queries are already pending', 'SIMULATION_BUSY');
    outstanding++;
    try {
      const raw = await pool.run(action, { handle: record.handle, ...payload }, identity, { signal: shutdown.signal });
      check();
      validateSimulationBinding(raw.binding, record.expected);
      if (raw.handle !== record.handle) throw new ComputeError('Simulation returned a foreign worker handle', 'SIMULATION_RESULT_MISMATCH');
      return raw;
    } catch (error) {
      // A replacement worker has no archives from this WASM instance. Retire
      // the entire optional session on a failed query; checked NC stays valid.
      dispose(`Simulation query failed: ${error.message}`);
      throw error;
    } finally { outstanding--; }
  }
  function dispose(reason = 'Simulation released') {
    if (disposed) return;
    const notify = isCurrent();
    disposed = true;
    retiredReason = reason;
    shutdown.abort();
    if (pool.onIdleWorkerLoss === lostWorker) pool.onIdleWorkerLoss = null;
    for (const controller of controllers.values()) controller.dispose();
    try { pool.dispose(); } finally { reservation.release(); }
    if (notify) { try { onEvent({ ...identity, type: 'retire', reason }); } catch { /* Observer only. */ } }
  }
  const lostWorker = (error) => dispose(`Retained simulation worker stopped: ${error.message}`);
  pool.onIdleWorkerLoss = lostWorker;
  function playback(taskId) {
    const record = recordFor(taskId);
    if (!controllers.has(taskId)) controllers.set(taskId, createSimulationPlayback({ artifact: record.artifact,
      query: async (request) => {
        const cursor = request.cursor;
        const last = record.metadata.availableInterval?.lastCompleted;
        if (cursor.completed > last || (cursor.completed === last && cursor.fraction > 0)) {
          return { ...request, available: false, reason: record.metadata.reason ?? 'Cursor is outside the retained source interval', availableThrough: last };
        }
        const raw = await call('simulation-snapshot', record, { completed: cursor.completed, fraction: cursor.fraction });
        let stock;
        try {
          if (!equal(raw.cursor, cursor) || raw.exportAuthority !== false) throw new ComputeError('Native stock cursor differs from the requested playhead', 'SIMULATION_RESULT_MISMATCH');
          stock = stockSnapshot(raw);
          if (!Array.isArray(raw.tool?.tipMm) || raw.tool.tipMm.length !== 3 || !raw.tool.tipMm.every(Number.isFinite)) throw new ComputeError('Invalid native tool pose', 'INVALID_SIMULATION_DATA');
        } catch (error) { dispose(error.message); throw error; }
        return { ...request, available: true, stock, coordinateSpace: 'setup-mm',
          setupTransform: record.setupTransform, nativeCursor: raw.cursor, binding: raw.binding,
          pose: { tipMm: raw.tool?.tipMm, assembly: raw.tool?.assembly, sourceMotion: raw.tool?.sourceMotion },
          nominalTimeSeconds: raw.nominalTimeSeconds, timeBasis: raw.timeBasis,
          provisional: raw.provisional, trialHistory: raw.trialHistory,
          belongsToGeneratedSourcePrefix: raw.belongsToGeneratedSourcePrefix,
          authoritativeCompleted: raw.authoritativeCompleted, exportAuthority: raw.exportAuthority };
      },
      onSnapshot: (snapshot) => publish({ type: 'snapshot', taskId, snapshot }),
      onState: (state) => publish({ type: 'playback-state', taskId, state }),
    }));
    return controllers.get(taskId);
  }
  return {
    pool,
    get metadata() { return { available: !disposed && records.size > 0, reason: retiredReason, tasks: captures.map((capture) => capture.available && !disposed ? {
      available: true, taskId: capture.taskId, artifact: structuredClone(capture.artifact),
      metadata: structuredClone(capture.metadata), setupTransform: structuredClone(capture.setupTransform),
      toolAssemblies: structuredClone(capture.toolAssemblies),
    } : { ...structuredClone(capture), available: false, reason: retiredReason ?? capture.reason }), reservedBytes: disposed ? 0 : reservation.bytes }; },
    seek(taskId, cursor) {
      if (!Number.isSafeInteger(cursor?.completed) || cursor.completed < 0 || cursor.completed > 0xffffffff) throw new ComputeError('A native archive cursor requires a completed-frame index', 'INVALID_SIMULATION_CURSOR');
      return playback(taskId).seek(cursor);
    },
    async timeline(taskId, start = 0, limit = 256) {
      const record = recordFor(taskId);
      if (!Number.isSafeInteger(start) || start < 0 || start > 0xffffffff || !Number.isSafeInteger(limit) || limit < 1 || limit > 256) throw new ComputeError('Invalid bounded timeline range', 'INVALID_SIMULATION_CURSOR');
      return call('simulation-timeline', record, { start, limit });
    },
    async probe(taskId, cursor, motion) {
      const record = recordFor(taskId);
      if (!Number.isSafeInteger(cursor?.completed) || cursor.completed < 0 || !Number.isFinite(cursor.fraction) || cursor.fraction < 0 || cursor.fraction > 1) throw new ComputeError('Invalid diagnostic simulation cursor', 'INVALID_SIMULATION_CURSOR');
      const raw = await call('simulation-probe', record, { completed: cursor.completed, fraction: cursor.fraction, motion });
      if (!equal(raw.cursor, cursor) || raw.stockMutated !== false || raw.exportAuthority !== false) {
        dispose('Simulation probe authority or cursor mismatch');
        throw new ComputeError('Simulation probe mutated stock or returned a foreign cursor', 'SIMULATION_RESULT_MISMATCH');
      }
      return raw;
    },
    dispose,
  };
}
