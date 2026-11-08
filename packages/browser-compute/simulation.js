// Nonvisual playback/visibility state. Native camlib remains the stock authority.
import { abortError, ComputeError } from './protocol.js';

export const SIMULATION_LAYERS = Object.freeze([
  'part', 'stock', 'remaining', 'fixtures', 'tool', 'holder', 'toolpaths', 'rapids', 'collisions',
]);

export function createSimulationLayers(initial = {}) {
  for (const key of Object.keys(initial)) if (!SIMULATION_LAYERS.includes(key)) throw new RangeError(`Unknown simulation layer: ${key}`);
  const listeners = new Set();
  let visibility = Object.freeze(Object.fromEntries(SIMULATION_LAYERS.map((key) => {
    if (initial[key] !== undefined && typeof initial[key] !== 'boolean') throw new TypeError('Layer visibility must be boolean');
    return [key, initial[key] ?? true];
  })));
  return {
    get visibility() { return visibility; },
    setVisible(layer, visible) {
      if (!SIMULATION_LAYERS.includes(layer)) throw new RangeError(`Unknown simulation layer: ${layer}`);
      if (typeof visible !== 'boolean') throw new TypeError('Layer visibility must be boolean');
      if (visibility[layer] === visible) return;
      visibility = Object.freeze({ ...visibility, [layer]: visible });
      for (const listener of listeners) listener(visibility);
    },
    subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener); },
  };
}

function dimensionsOf(dimensions) {
  if (!Array.isArray(dimensions) || dimensions.length !== 2
      || !dimensions.every((value) => Number.isSafeInteger(value) && value > 0 && value <= 256)) {
    throw new ComputeError('Stock display dimensions must be in [1,256]', 'INVALID_SIMULATION_DATA');
  }
  return dimensions[0] * dimensions[1];
}

/** Decode camlib buffers::display_patch, never calculate material removal. */
export function decodeStockDisplayPatch(raw, dimensions, { complete = true } = {}) {
  const count = dimensionsOf(dimensions);
  const bytes = raw instanceof ArrayBuffer ? new Uint8Array(raw) : raw;
  if (!(bytes instanceof Uint8Array) || !(bytes.buffer instanceof ArrayBuffer)
      || bytes.byteLength % 8 || bytes.byteLength > count * 8
      || (complete && bytes.byteLength !== count * 8)) {
    throw new ComputeError('Invalid bounded stock display patch size', 'INVALID_SIMULATION_DATA');
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const indices = new Uint32Array(bytes.byteLength / 8);
  const heights = new Float32Array(indices.length);
  let previous = -1;
  for (let i = 0; i < indices.length; i++) {
    const index = view.getUint32(i * 8, true);
    const height = view.getFloat32(i * 8 + 4, true);
    if (index >= count || index <= previous || !Number.isFinite(height)
        || (complete && index !== i)) {
      throw new ComputeError('Invalid stock display index/order/height', 'INVALID_SIMULATION_DATA');
    }
    indices[i] = index;
    heights[i] = height;
    previous = index;
  }
  return { representation: 'conservative-heightfield-upper-envelope', dimensions: [...dimensions],
    complete, indices, heights };
}

function recordEqual(a, b) {
  if (a === b) return true;
  if (!a || !b || typeof a !== 'object' || typeof b !== 'object') return false;
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every((key) => recordEqual(a[key], b[key]));
}

function frozenArtifact(value) {
  if (!value || typeof value.archiveId !== 'string' || !value.archiveId
      || typeof value.taskId !== 'string' || !value.taskId
      || typeof value.taskFingerprint !== 'string' || !/^[a-f0-9]{64}$/.test(value.taskFingerprint)
      || typeof value.resultFingerprint !== 'string' || !/^[a-f0-9]{64}$/.test(value.resultFingerprint)
      || (value.postedNcSha256 !== null && (typeof value.postedNcSha256 !== 'string' || !/^[a-f0-9]{64}$/.test(value.postedNcSha256)))
      || !value.stamp || typeof value.stamp.requestId !== 'string'
      || !Number.isSafeInteger(value.stamp.projectRevision)
      || typeof value.stamp.projectFingerprint !== 'string' || value.timelineBasis !== 'planned_source_motion') {
    throw new ComputeError('Simulation requires an exact generated artifact identity', 'INVALID_SIMULATION_ARTIFACT');
  }
  const artifact = structuredClone(value);
  Object.freeze(artifact.stamp);
  return Object.freeze(artifact);
}

function cursorOf(value) {
  if (!value || !Number.isFinite(value.fraction) || value.fraction < 0 || value.fraction > 1) {
    throw new ComputeError('Simulation cursor needs a fraction in [0,1]', 'INVALID_SIMULATION_CURSOR');
  }
  if (Number.isSafeInteger(value.completed) && value.completed >= 0 && value.completed <= 0xffffffff) {
    return Object.freeze({ completed: value.completed, fraction: value.fraction });
  }
  if (typeof value.motionId !== 'string' || !/^(0|[1-9][0-9]*)$/.test(value.motionId)) {
    throw new ComputeError('Simulation cursor needs a completed-frame index or decimal motion ID', 'INVALID_SIMULATION_CURSOR');
  }
  return Object.freeze({ motionId: value.motionId, fraction: value.fraction });
}

/**
 * `query` is the worker/native archive adapter. Only one native query may run at
 * once; rapid scrubbing retains only the latest pending cursor. The query must
 * echo artifact/queryId/cursor and return actual native stock/pose data.
 */
export function createSimulationPlayback({ artifact: inputArtifact, query,
  onSnapshot = () => {}, onState = () => {}, release = () => {} }) {
  const artifact = frozenArtifact(inputArtifact);
  if (typeof query !== 'function') throw new TypeError('A native simulation query adapter is required');
  const shutdown = new AbortController();
  let disposed = false;
  let sequence = 0;
  let latest = 0;
  let active = null;
  let pending = null;
  let state = Object.freeze({ status: 'idle', artifact });
  const emit = (next) => { state = Object.freeze({ artifact, ...next }); onState(state); };
  const reject = (entry, error) => {
    if (entry && !entry.settled) { entry.settled = true; entry.reject(error); }
  };
  async function execute(entry) {
    active = entry;
    try {
      const response = await query({ artifact, queryId: entry.id, cursor: entry.cursor }, { signal: shutdown.signal });
      if (disposed || entry.id !== latest) { reject(entry, abortError('Scrub superseded')); return; }
      if (response?.queryId !== entry.id || !recordEqual(response.artifact, artifact)
          || !recordEqual(response.cursor, entry.cursor)) {
        throw new ComputeError('Simulation query returned a foreign artifact or cursor', 'SIMULATION_RESULT_MISMATCH');
      }
      if (response.available !== true) {
        const error = new ComputeError(response.reason ?? 'The requested stock cursor is not retained', 'SIMULATION_UNAVAILABLE');
        emit({ status: 'unavailable', queryId: entry.id, cursor: entry.cursor, error: { message: error.message, code: error.code },
          availableThrough: response.availableThrough });
        reject(entry, error);
        return;
      }
      const stock = response.stock;
      const cells = dimensionsOf(stock?.dimensions);
      if (stock.representation !== 'conservative-heightfield-upper-envelope'
          || (!(stock.heights instanceof Float32Array) && !(stock.heights instanceof Float64Array)) || !(stock.heights.buffer instanceof ArrayBuffer)
          || stock.heights.length !== cells || !stock.heights.every(Number.isFinite)
          || !Array.isArray(response.pose?.tipMm) || response.pose.tipMm.length !== 3
          || !response.pose.tipMm.every(Number.isFinite)) {
        throw new ComputeError('Simulation response has invalid bounded stock/pose data', 'INVALID_SIMULATION_DATA');
      }
      emit({ status: 'ready', queryId: entry.id, cursor: entry.cursor });
      if (disposed || entry.id !== latest) { reject(entry, abortError('Scrub superseded')); return; }
      onSnapshot(response);
      if (disposed || entry.id !== latest) { reject(entry, abortError('Scrub superseded')); return; }
      entry.settled = true;
      entry.resolve(response);
    } catch (error) {
      if (disposed || entry.id !== latest || shutdown.signal.aborted) reject(entry, abortError());
      else {
        emit({ status: 'error', queryId: entry.id, cursor: entry.cursor, error: { message: error.message, code: error.code } });
        reject(entry, disposed || entry.id !== latest ? abortError() : error);
      }
    } finally {
      if (active === entry) active = null;
      if (pending && !disposed) { const next = pending; pending = null; execute(next); }
    }
  }
  return {
    get artifact() { return artifact; },
    get state() { return state; },
    seek(cursor) {
      if (disposed) return Promise.reject(abortError('Simulation is disposed'));
      cursor = cursorOf(cursor);
      const id = ++sequence;
      latest = id;
      reject(active, abortError('Scrub superseded'));
      reject(pending, abortError('Scrub superseded'));
      return new Promise((resolve, fail) => {
        const entry = { id, cursor, resolve, reject: fail, settled: false };
        emit({ status: 'seeking', queryId: id, cursor });
        if (disposed || id !== latest) { reject(entry, abortError()); return; }
        if (active) pending = entry;
        else execute(entry);
      });
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      latest = ++sequence;
      shutdown.abort();
      reject(active, abortError());
      reject(pending, abortError());
      pending = null;
      release();
      emit({ status: 'disposed' });
    },
  };
}
