/** Browser-local, session-only STEP extraction and candidate adoption. No toolpaths run here.
 * Public buffers/analysis are detached copies; planning consumes private retained f64 data.
 * Reselect the original matching STEP after reopening saved project JSON in a new session.
 */
import { canonicalJson } from '../project/index.js';
import { createDetectedProject } from '../project/detector-adapter.js';
import { createFeatureCatalog } from '../features/index.js';
import { WorkerPool } from './pool.js';
import { abortError, ComputeError, geometryOf, makeIdentity, typedMesh } from './protocol.js';
import { requireStepImportAdmission } from './step-unit-policy.js';

const copy = (value) => structuredClone(value);
const object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
const digest = (value) => String(value ?? '').replace(/^sha256:/i, '').toLowerCase();
const validPart = (part) => (typeof part === 'string' && part.trim().length > 0)
  || (Number.isSafeInteger(part) && part >= 0);
const defaultWorkerFactory = () => new Worker(new URL('./worker.js', import.meta.url), { type: 'module', name: 'chipwise-import' });
let sequence = 0;

function require(condition, message, code = 'INVALID_IMPORT') {
  if (!condition) throw new ComputeError(message, code);
}
function partList(value) {
  require(Array.isArray(value) && value.length > 0, 'STEP file contains no parts', 'INVALID_PARTS');
  const ids = new Set();
  for (const part of value) {
    require(object(part) && validPart(part.part), 'STEP part requires an explicit ID', 'INVALID_PARTS');
    const id = String(part.part);
    require(!ids.has(id), `STEP part ID ${id} is ambiguous`, 'INVALID_PARTS');
    ids.add(id);
  }
  return value;
}
function byteSnapshot(value) {
  require(value instanceof ArrayBuffer || value instanceof Uint8Array, 'Original STEP bytes are required');
  // Buffer.slice() shares its backing store; copy visible elements with the
  // plain constructor rather than dispatching to a caller's slice/species.
  const visible = value instanceof Uint8Array ? value : new Uint8Array(value);
  const bytes = new Uint8Array(visible).buffer;
  require(bytes.byteLength > 0, 'STEP bytes cannot be empty');
  return bytes;
}
function validateDetection(detection, source, selected, parts) {
  require(object(detection) && String(detection.selectedPart) === selected, 'Extraction selected a different STEP part', 'SOURCE_MISMATCH');
  require(canonicalJson(partList(detection.parts)) === canonicalJson(parts), 'Extraction part list changed', 'SOURCE_MISMATCH');
  const binding = detection.analysis?.binding;
  require(object(binding) && digest(binding.source_sha256) === digest(source.contentHash)
    && String(binding.part) === selected, 'Extraction belongs to a different source or selected part', 'SOURCE_MISMATCH');
  require(canonicalJson(binding) === canonicalJson(detection.mesh?.binding), 'Analysis and mesh bindings differ', 'SOURCE_MISMATCH');
  require(detection.mesh?.format === 'pmi-assist-mesh' && detection.mesh.version === 2,
    'Unsupported Specify mesh format/version', 'INVALID_GEOMETRY');
  typedMesh(detection.mesh);
}
function validatePrepared(prepared, stamp) {
  require(prepared?.job?.version === 1 && object(prepared.job.stamp)
    && Object.entries(stamp).every(([field, value]) => prepared.job.stamp[field] === value),
  'Planner returned a different import request identity', 'RESULT_MISMATCH');
}

/** One import source/extraction at a time. New inspect/dispose invalidates extraction handles.
 * Cancel retires the pending action but preserves an already completed current extraction,
 * so cancelled/failed preparation can be retried with a corrected explicit library.
 * All worker tasks share WorkerPool's ordinary global admission/cancellation controls.
 */
export function createStepImportClient({ workerFactory = defaultWorkerFactory, onState = () => {}, taskTimeoutMs = 0 } = {}) {
  let epoch = 0;
  let active = null;
  let retained = null;
  let disposed = false;
  let state = Object.freeze({ status: 'idle', stage: null });
  const handles = new WeakMap();

  function current(run) {
    return !disposed && active === run && epoch === run.epoch && !run.controller.signal.aborted;
  }
  function check(run) { if (!current(run)) throw abortError('Import superseded or cancelled'); }
  function emit(run, change, checkAfterObserver = true) {
    check(run);
    state = Object.freeze({ requestId: run.requestId, ...change });
    onState(state);
    // Async action paths must not return a result after observer reentrancy.
    // Progress event listeners return no result; their awaiting task owns that
    // post-observer check, so cancellation must not throw out of a DOM callback.
    if (checkAfterObserver) check(run);
  }
  function retire() {
    const old = active;
    active = null;
    old?.controller.abort();
    old?.pool.dispose();
  }
  function begin() {
    require(!disposed, 'STEP import client is disposed', 'CLIENT_DISPOSED');
    const next = ++epoch;
    retire();
    const run = { epoch: next, requestId: `import-${++sequence}`, controller: new AbortController(),
      pool: new WorkerPool({ workerFactory, concurrency: 1, timeoutMs: taskTimeoutMs }) };
    active = run;
    return run;
  }
  function identity(run, source, part = null) {
    return makeIdentity({ projectRevision: 0, projectFingerprint: `${source.contentHash}:${part ?? 'parts'}`,
      projectId: '', generationId: run.requestId, sourceHash: source.contentHash }, run.requestId);
  }
  async function task(run, action, payload, inputIdentity, stage, transfer = []) {
    emit(run, { status: 'running', stage });
    const result = await run.pool.run(action, payload, inputIdentity, { signal: run.controller.signal, transfer,
      onProgress: (event) => { if (current(run)) emit(run, { status: 'running', stage, progress: event.progress }, false); } });
    check(run);
    return result;
  }
  function view(held) {
    const detection = copy(held.detection);
    // Never use a returned/borrowed Float32 geometry buffer as future planning input.
    detection.geometry = geometryOf(typedMesh(detection.mesh));
    return { source: copy(held.source), detection, catalog: held.catalog };
  }
  function failed(run, error) {
    if (!current(run)) throw abortError('Import superseded or cancelled');
    emit(run, { status: 'error', stage: state.stage, error: { code: error.code ?? 'IMPORT_FAILED', message: error.message } });
    throw error;
  }
  function finish(run) {
    run.pool.dispose();
    if (active === run) active = null;
  }

  return {
    get state() { return state; },
    async inspect({ name, bytes, selectedPart = null, extractionIdentity = null } = {}) {
      const run = begin();
      retained = null;
      try {
        // Capture all caller-owned input synchronously, before hashing or worker awaits.
        const sourceBytes = byteSnapshot(bytes);
        const extractor = copy(extractionIdentity);
        require(typeof name === 'string' && name.length > 0, 'STEP filename is required');
        require(selectedPart == null || validPart(selectedPart), 'Selected STEP part ID is invalid');
        emit(run, { status: 'running', stage: 'hashing' });
        const hash = [...new Uint8Array(await crypto.subtle.digest('SHA-256', sourceBytes))]
          .map((byte) => byte.toString(16).padStart(2, '0')).join('');
        check(run);
        const source = { filename: name, contentHash: `sha256:${hash}`, selectedPart: null, bytes: sourceBytes };
        const inputIdentity = identity(run, source);
        const discoverBytes = sourceBytes.slice(0);
        const parts = partList(await task(run, 'parts', { name, bytes: discoverBytes }, inputIdentity, 'parts', [discoverBytes]));
        if (parts.length > 1 && selectedPart == null) {
          emit(run, { status: 'choose_part', stage: null });
          return { status: 'choose_part', source: copy(source), parts: copy(parts) };
        }
        const selected = selectedPart == null ? String(parts[0].part) : String(selectedPart);
        require(parts.some((part) => String(part.part) === selected), 'The selected STEP part is unavailable', 'PART_UNAVAILABLE');
        source.selectedPart = selected;
        const detectBytes = sourceBytes.slice(0);
        const detection = copy(await task(run, 'detect', { name, bytes: detectBytes, selectedPart: selected },
          identity(run, source, selected), 'extracting', [detectBytes]));
        validateDetection(detection, source, selected, parts);
        requireStepImportAdmission({ detection, source, extractionIdentity: extractor });
        const catalog = createFeatureCatalog({ analysis: detection.analysis, mesh: detection.mesh,
          extractionIdentity: detection.extractionIdentity });
        const held = { source, detection, catalog };
        const visible = view(held);
        const result = { status: 'extracted', source: visible.source,
          ...visible.detection, catalog };
        retained = held;
        handles.set(result, held);
        emit(run, { status: 'extracted', stage: null });
        return result;
      } catch (error) { return failed(run, error); }
      finally { finish(run); }
    },
    async prepareProject({ extraction, library } = {}) {
      const run = begin();
      try {
        // Missing libraries must never invoke runtime.prepare's ambient tools fallback.
        const explicitLibrary = copy(library);
        require(object(explicitLibrary) && Array.isArray(explicitLibrary.tools) && object(explicitLibrary.machine),
          'Import preparation requires an explicit machine/tool library snapshot', 'LIBRARY_REQUIRED');
        const held = handles.get(extraction);
        require(held && retained === held, 'Extraction is no longer owned by the current import source', 'STALE_EXTRACTION');
        requireStepImportAdmission({ detection: held.detection, source: held.source });
        const inputIdentity = identity(run, held.source, held.source.selectedPart);
        const stamp = { ...inputIdentity, planFingerprint: inputIdentity.projectFingerprint };
        let prepared;
        try {
          prepared = await task(run, 'prepare', { analysis: copy(held.detection.analysis), mesh: copy(held.detection.mesh),
            library: explicitLibrary, context: { stamp } }, inputIdentity, 'planning');
        } catch (error) {
          check(run);
          const result = { status: 'unplannable', ...view(held), error: { code: error.code ?? 'PLANNING_FAILED', message: error.message } };
          emit(run, { status: 'unplannable', stage: null, error: result.error });
          return result;
        }
        validatePrepared(prepared, stamp);
        let project;
        try {
          project = createDetectedProject({ source: { filename: held.source.filename, contentHash: held.source.contentHash,
            selectedPart: held.source.selectedPart }, analysis: held.detection.analysis,
          plan: prepared.job.plan, library: explicitLibrary, sample: null });
        } catch (error) {
          const result = { status: 'unplannable', ...view(held), error: { code: error.code ?? 'PLANNING_FAILED', message: error.message } };
          emit(run, { status: 'unplannable', stage: null, error: result.error });
          return result;
        }
        const result = { status: 'ready', ...view(held), ...project,
          planning: copy({ operationOutcomes: prepared.job.operationOutcomes ?? [], log: prepared.job.log ?? [] }) };
        result.detection.plan = copy(prepared.job.plan);
        emit(run, { status: 'ready', stage: null });
        return result;
      } catch (error) { return failed(run, error); }
      finally { finish(run); }
    },
    cancel() {
      if (disposed) return;
      ++epoch;
      retire();
      state = Object.freeze({ status: 'cancelled', stage: null });
      onState(state);
    },
    dispose() {
      disposed = true;
      ++epoch;
      retained = null;
      retire();
    },
  };
}
