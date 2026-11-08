// A bounded in-memory cache of immutable computation candidates. Rust owns task
// semantic keys, descriptor/result verification and rebinding to a new request.
// This module never edits a task stamp or recomputes a Rust result fingerprint.
import { abortError } from './protocol.js';

const HEX = /^[0-9a-f]{64}$/i;
const SOURCE_HASH = /^(?:sha256:)?[0-9a-f]{64}$/i;
const DEFAULT_BYTES = 64 * 1024 * 1024;
const encoder = new TextEncoder();
const ownObject = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);

function canonical(value) {
  if (value === null || typeof value === 'string' || typeof value === 'boolean') return JSON.stringify(value);
  if (typeof value === 'number' && Number.isFinite(value)) return JSON.stringify(value);
  if (Array.isArray(value)) return `[${value.map(canonical).join(',')}]`;
  if (ownObject(value) && [Object.prototype, null].includes(Object.getPrototypeOf(value))) {
    return `{${Object.keys(value).sort().filter((key) => value[key] !== undefined)
      .map((key) => `${JSON.stringify(key)}:${canonical(value[key])}`).join(',')}}`;
  }
  throw new TypeError('Cache identities require finite JSON values');
}

function same(a, b) {
  try { return canonical(a) === canonical(b); } catch { return false; }
}

function artifactIdentity(engine) {
  if (!ownObject(engine) || !HEX.test(engine.wasmSha256 ?? '') || !HEX.test(engine.bindingsSha256 ?? '')
      || typeof engine.buildId !== 'string' || !engine.buildId || typeof engine.variant !== 'string' || !engine.variant
      || !Number.isSafeInteger(engine.apiVersion) || engine.apiVersion < 1) return null;
  const value = { ...engine, wasmSha256: engine.wasmSha256.toLowerCase(), bindingsSha256: engine.bindingsSha256.toLowerCase() };
  try { canonical(value); return value; } catch { return null; }
}

function capturedBytes(bytes) {
  // Copy before the first await. The caller may later transfer or edit its
  // buffer, and shared memory cannot provide an immutable extraction snapshot.
  if (bytes instanceof ArrayBuffer) return new Uint8Array(bytes).slice();
  if (bytes instanceof Uint8Array && bytes.buffer instanceof ArrayBuffer) return bytes.slice();
  return null;
}

async function sha256(bytes) {
  if (!globalThis.crypto?.subtle) return null;
  const value = new Uint8Array(await globalThis.crypto.subtle.digest('SHA-256', bytes));
  return Array.from(value, (part) => part.toString(16).padStart(2, '0')).join('');
}

function extractionEligible(value) {
  if (!ownObject(value) || !ownObject(value.analysis) || !ownObject(value.mesh)) return false;
  const { positions, normals, indices } = value.mesh;
  const vector = (array) => (Array.isArray(array) || ArrayBuffer.isView(array))
    && Number.isInteger(array.length) && array.length % 3 === 0 && Array.from(array).every(Number.isFinite);
  if (!vector(positions) || positions.length === 0) return false;
  if (normals != null && (!vector(normals) || (normals.length && normals.length !== positions.length))) return false;
  return (Array.isArray(indices) || ArrayBuffer.isView(indices)) && indices.length % 3 === 0
    && Array.from(indices).every((index) => Number.isInteger(index) && index >= 0 && index < positions.length / 3);
}

function completeSetup(task) {
  return task?.preparationComplete === true && task.independentStock === true
    && Array.isArray(task.dependsOn) && task.dependsOn.length === 0
    && HEX.test(task.planningFingerprint ?? '') && ownObject(task.sourceBinding)
    && task.sourceBinding.part != null && SOURCE_HASH.test(task.sourceBinding.source_sha256 ?? '')
    && String(task.sourceBinding.source_sha256).replace(/^sha256:/i, '').toLowerCase()
      === String(task.stamp?.sourceHash).replace(/^sha256:/i, '').toLowerCase();
}

/** Shape/binding eligibility only. Rust verifies the actual content fingerprints
 * on every candidate hit before any cached result can enter finish_job. */
export function reusableTask(task, result) {
  if (!ownObject(task) || !ownObject(result) || !completeSetup(task) || task.version !== 1 || result.version !== task.version
      || !HEX.test(task.taskFingerprint ?? '') || !HEX.test(result.resultFingerprint ?? '')
      || typeof task.stamp?.engineBuildId !== 'string' || !task.stamp.engineBuildId
      || !SOURCE_HASH.test(task.stamp?.sourceHash ?? '')
      || result.id !== task.id || result.setup !== task.setup
      || result.taskFingerprint !== task.taskFingerprint || !same(result.stamp, task.stamp)
      || result.status !== 'complete' || result.error != null || result.obstruction != null
      || result.export?.eligible !== true || !ownObject(result.program)) return false;
  const program = result.program;
  if (program.setup !== task.setup || program.taskFingerprint !== task.taskFingerprint
      || !same(program.stamp, task.stamp) || program.uncertain !== 0 || program.uncertainMaterialReports !== 0
      || program.checks?.motion_readback !== 'passed'
      || program.checks?.restricted_linuxcnc_modal_readback !== 'passed'
      || program.verification?.uncertainMotions !== 0 || program.verification?.uncertainMaterialReports !== 0
      || typeof program.nc !== 'string') return false;
  if (!Array.isArray(task.requestedOperations) || !task.requestedOperations.length
      || !Array.isArray(result.operationOutcomes) || !Array.isArray(program.operations)) return false;
  const expected = task.requestedOperations.map((operation) => operation.id);
  if (expected.some((id) => typeof id !== 'string' || !id) || new Set(expected).size !== expected.length) return false;
  const matchesOperations = (operations, valid) => operations.length === expected.length
    && new Set(operations.map((operation) => operation.id)).size === expected.length
    && operations.every((operation) => expected.includes(operation.id) && valid(operation));
  return matchesOperations(result.operationOutcomes, (operation) => operation.status === 'generated'
      && operation.uncertain === 0 && operation.uncertainMotions === 0 && operation.uncertainMaterialReports === 0)
    && matchesOperations(program.operations, (operation) => operation.uncertain === 0 && operation.uncertain_material === 0);
}

// Conservative accounting bounds retained payloads, including cloned typed
// buffers. Sharing a buffer between views counts its storage only once.
function retainedBytes(value, seen = new Set()) {
  if (value == null) return 4;
  if (typeof value === 'string') return 16 + encoder.encode(value).byteLength * 2;
  if (typeof value === 'number') { if (!Number.isFinite(value)) throw new TypeError('Cache payload contains a nonfinite number'); return 8; }
  if (typeof value === 'boolean') return 8;
  if (typeof value !== 'object') throw new TypeError('Cache payload is not data');
  if (seen.has(value)) return 0;
  seen.add(value);
  if (typeof SharedArrayBuffer !== 'undefined' && value instanceof SharedArrayBuffer) throw new TypeError('Shared buffers are not immutable cache data');
  if (value instanceof ArrayBuffer) return 64 + value.byteLength;
  if (ArrayBuffer.isView(value)) return 64 + retainedBytes(value.buffer, seen);
  if (!Array.isArray(value) && ![Object.prototype, null].includes(Object.getPrototypeOf(value))) throw new TypeError('Cache payload must be plain data');
  return 64 + Object.entries(value).reduce((sum, [key, child]) => sum + 16 + encoder.encode(key).byteLength * 2 + retainedBytes(child, seen), 0);
}

function active(signal) { if (signal?.aborted) throw abortError(); }

export class ComputeResultCache {
  #entries = new Map();
  #bytes = 0;
  #counters = { candidateHits: 0, misses: 0, stored: 0, rejected: 0, evictions: 0, disabled: 0 };

  constructor({ maxEntries = 32, maxBytes = DEFAULT_BYTES, digest = sha256 } = {}) {
    if (!Number.isSafeInteger(maxEntries) || maxEntries < 0 || !Number.isSafeInteger(maxBytes) || maxBytes < 0) throw new RangeError('Cache limits must be nonnegative safe integers');
    if (typeof digest !== 'function') throw new TypeError('Cache digest must be a function');
    this.maxEntries = maxEntries;
    this.maxBytes = maxBytes;
    this.digest = digest;
  }

  get stats() { return Object.freeze({ ...this.#counters, entries: this.#entries.size, bytes: this.#bytes }); }

  async #key(stage, identity) {
    try {
      const digest = await this.digest(encoder.encode(canonical({ schemaVersion: 1, stage, ...identity })));
      if (typeof digest === 'string' && HEX.test(digest)) return `${stage}:v1:${digest.toLowerCase()}`;
    } catch { /* Missing crypto/identity means ordinary uncached generation. */ }
    this.#counters.disabled++;
    return null;
  }

  /** No project revision, feed or unrelated tool affects a STEP extraction. */
  async extractionKey({ bytes, name, selectedPart = null, engine } = {}) {
    const identity = artifactIdentity(engine);
    const captured = capturedBytes(bytes);
    if (!identity || !captured?.byteLength || typeof name !== 'string' || !name
        || !(selectedPart === null || typeof selectedPart === 'string' || (typeof selectedPart === 'number' && Number.isFinite(selectedPart)))) {
      this.#counters.disabled++; return null;
    }
    try {
      const sourceHash = await this.digest(captured);
      if (typeof sourceHash !== 'string' || !HEX.test(sourceHash)) { this.#counters.disabled++; return null; }
      return this.#key('extraction', { engine: identity, sourceHash: sourceHash.toLowerCase(), name, selectedPart });
    } catch { this.#counters.disabled++; return null; }
  }

  /** semanticKey is issued by Rust after verifying the whole immutable task.
   * The runtime must verify these artifact hashes against the loaded engine. */
  async taskKey({ task, semanticKey, engine } = {}) {
    const identity = artifactIdentity(engine);
    if (!identity || typeof identity.buildId !== 'string' || !identity.buildId
        || identity.buildId !== task?.stamp?.engineBuildId || task?.version !== 1 || identity.apiVersion !== task.version || !completeSetup(task)
        || !SOURCE_HASH.test(task.stamp?.sourceHash ?? '') || !HEX.test(semanticKey ?? '')
        || !HEX.test(task.taskFingerprint ?? '')) {
      this.#counters.disabled++; return null;
    }
    return this.#key('task', { engine: identity, semanticKey: semanticKey.toLowerCase() });
  }

  #get(stage, key) {
    const entry = typeof key === 'string' && key.startsWith(`${stage}:v1:`) ? this.#entries.get(key) : null;
    if (!entry || entry.stage !== stage) { this.#counters.misses++; return null; }
    this.#entries.delete(key); this.#entries.set(key, entry);
    this.#counters.candidateHits++;
    return structuredClone(entry.value);
  }

  #put(stage, key, value) {
    if (typeof key !== 'string' || !key.startsWith(`${stage}:v1:`) || !this.maxEntries || !this.maxBytes) return false;
    let copy, bytes;
    try { copy = structuredClone(value); bytes = retainedBytes(copy); }
    catch { this.#counters.rejected++; return false; }
    if (bytes > this.maxBytes) { this.#counters.rejected++; return false; }
    this.delete(key);
    while (this.#entries.size >= this.maxEntries || this.#bytes + bytes > this.maxBytes) {
      this.delete(this.#entries.keys().next().value); this.#counters.evictions++;
    }
    this.#entries.set(key, { stage, value: copy, bytes }); this.#bytes += bytes; this.#counters.stored++;
    return true;
  }

  getExtraction(key) { return this.#get('extraction', key); }
  putExtraction(key, value) {
    if (!extractionEligible(value)) { this.#counters.rejected++; return false; }
    return this.#put('extraction', key, value);
  }
  getTask(key) { return this.#get('task', key); }
  putTask(key, { task, result } = {}) {
    if (!reusableTask(task, result)) { this.#counters.rejected++; return false; }
    return this.#put('task', key, { task, result });
  }

  delete(key) {
    const entry = this.#entries.get(key);
    if (!entry) return false;
    this.#entries.delete(key); this.#bytes -= entry.bytes;
    return true;
  }
  clear() { this.#entries.clear(); this.#bytes = 0; }

  async reuseExtraction({ key, run, signal }) {
    active(signal);
    const cached = this.getExtraction(key);
    if (cached) return { result: cached, cacheHit: true };
    const result = await run(); active(signal);
    this.putExtraction(key, result);
    return { result, cacheHit: false };
  }

  /** Rust rebind must verify the cached original and the exact new descriptor.
   * A rejected candidate is removed and recomputed, never relabeled in JS. */
  async reuseTask({ key, task, run, rebind, signal }) {
    active(signal);
    const candidate = typeof rebind === 'function' ? this.getTask(key) : null;
    if (candidate) {
      try {
        const result = await rebind(candidate.task, candidate.result, task); active(signal);
        if (!reusableTask(task, result)) throw new Error('Rebound cache candidate has invalid result binding or verification status');
        return { result, cacheHit: true };
      } catch (error) {
        active(signal);
        if (error?.name === 'AbortError') throw error;
        this.delete(key); this.#counters.rejected++;
      }
    }
    const result = await run(); active(signal);
    this.putTask(key, { task, result });
    return { result, cacheHit: false };
  }
}
