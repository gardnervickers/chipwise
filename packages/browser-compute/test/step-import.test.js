import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { createStepImportClient } from '../step-import.js';
import { createWorkerRuntime } from '../runtime.js';
import { workerBudgetUsage } from '../pool.js';
import { resolveDetectedPlan } from '../../project/detector-adapter.js';
import { setOverride } from '../../project/index.js';
import { SPECIFY_UNIT_NORMALIZATION_CONTRACTS } from '../step-unit-policy.js';

const hash = (bytes) => createHash('sha256').update(new Uint8Array(bytes)).digest('hex');
const bytes = () => new Uint8Array([1, 2, 3, 4]);
const library = () => ({ machine: { name: 'explicit frozen machine' }, tools: [{ id: 'drill4', diameter: 4 }], material: { name: 'frozen' } });
const pause = () => new Promise((resolve) => setTimeout(resolve, 0));
const extractionIdentity = () => {
  assert(SPECIFY_UNIT_NORMALIZATION_CONTRACTS.length > 0, 'The candidate must qualify a new native pair');
  const { wasmSha256, bindingsSha256 } = SPECIFY_UNIT_NORMALIZATION_CONTRACTS[0];
  return { wasmSha256, bindingsSha256 };
};

class FakeWorker {
  constructor(handle) { this.handle = handle; this.listeners = new Map(); this.terminated = false; }
  addEventListener(type, callback) {
    if (!this.listeners.has(type)) this.listeners.set(type, new Set());
    this.listeners.get(type).add(callback);
  }
  removeEventListener(type, callback) { this.listeners.get(type)?.delete(callback); }
  emit(type, event) { for (const callback of [...this.listeners.get(type) ?? []]) callback(event); }
  postMessage(message, transfer) {
    const received = structuredClone(message, { transfer });
    Promise.resolve().then(() => this.handle(received, this)).catch((error) => {
      this.emit('message', { data: { ...received, type: 'error', error: { message: error.message, code: error.code ?? 'COMPUTE_FAILED' } } });
    });
  }
  reply(message, payload) { this.emit('message', { data: { ...message, type: 'result', payload } }); }
  terminate() { this.terminated = true; }
}

function detection(message, parts, artifactIdentity = extractionIdentity()) {
  const binding = { source_sha256: hash(message.payload.bytes), part: Number(message.payload.selectedPart), loader_version: 2, face_count: 1 };
  return { name: message.payload.name, parts: structuredClone(parts), selectedPart: Number(message.payload.selectedPart),
    extractionIdentity: artifactIdentity,
    provenance: { unit_normalization: { policy: 'uniform-file-units-v1', status: 'resolved',
      source_sha256: binding.source_sha256, part: binding.part, output_length_unit: 'mm', factor_to_mm: 1,
      plane_angle_unit: 'radian', factor_to_radians: 1, scope: 'all-global-and-representation-contexts',
      context_ids: [37], global_context_id: 37 } },
    analysis: { schema: 1, binding, faces: [{ id: 10, surface: 'plane' }],
      features: [{ id: 'source-hole', family: 'holes', faces: [10], record: { diameter: 4, depth: 5 } }] },
    mesh: { format: 'pmi-assist-mesh', version: 2, binding: structuredClone(binding), bbox: [[0, 0, -5], [10, 10, 0]],
      positions: [100000000.125, 0, 0, 100000001.125, 0, 0, 100000000.125, 1, 0], indices: [0, 1, 2], faces: [[0, 1]], missing: [], edges: [] } };
}
function prepared(message) {
  const { analysis, library: tools, context } = message.payload;
  if (tools.machine.fail) throw new Error('unsupported explicit machine');
  return { job: { version: 1, stamp: { ...context.stamp, inputFingerprint: 'native-added-metadata' }, tasks: [],
    operationOutcomes: [{ id: 'native-only', status: 'requested' }], log: ['planning only'],
    plan: { format: 'specify-cam-plan', version: 1, units: 'mm', source: { ...analysis.binding }, part: { bbox: [[0, 0, -5], [10, 10, 0]] },
      setups: [{ id: 'top', rotation: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], origin_model: [0, 0, 0],
        stock: { min: [0, 0, -5], max: [10, 10, 0] },
        operations: [{ kind: 'drilling', features: ['source-hole'], diameter: 4, top_z: 0, bottom_z: -5, centers: [[2, 2]] }] }] } } };
}
function harness({ parts = [{ part: 0, name: 'one', faces: 1 }], intercept = () => false, onState } = {}) {
  const calls = [], workers = [];
  const reply = (message, worker) => {
    const output = message.action === 'parts' ? structuredClone(parts)
      : message.action === 'detect' ? detection(message, parts)
        : message.action === 'prepare' ? prepared(message) : assert.fail(`Import ran forbidden action ${message.action}`);
    worker.reply(message, output);
  };
  const importer = createStepImportClient({ onState, workerFactory: () => {
    const worker = new FakeWorker(async (message, self) => {
      calls.push(message);
      if (!await intercept(message, self, reply)) reply(message, self);
    });
    workers.push(worker);
    return worker;
  } });
  return { importer, calls, workers, reply };
}
const open = (importer, extra = {}) => importer.inspect({ name: 'local.step', bytes: bytes(), ...extra });

test('parts runtime uses the existing Specify loader without CAM or tool lookup', async () => {
  const expected = [{ part: 3, name: 'third', faces: 9 }];
  const runtime = createWorkerRuntime({ loadSpecify: async () => ({ IntentEngine: { parts(name, input) {
    assert.equal(name, 'local.step'); assert.deepEqual(input, bytes()); return JSON.stringify(expected);
  } } }), loadCam: () => assert.fail('parts loaded CAM'), loadTools: () => assert.fail('parts loaded tools') });
  assert.deepEqual(await runtime('parts', { name: 'local.step', bytes: bytes().buffer }), expected);
});

test('detect runtime forwards native provenance and trusted loader identity without synthesis', async () => {
  for (const supplied of [true, false]) {
    const message = { payload: { name: 'local.step', bytes: bytes(), selectedPart: 0 } };
    const identity = { wasmSha256: 'b'.repeat(64), bindingsSha256: 'c'.repeat(64) };
    const snapshot = detection(message, [{ part: 0, name: 'one', faces: 1 }], identity);
    if (!supplied) delete snapshot.provenance;
    else snapshot.provenance.extra_native_field = { retained: true };
    let freed = 0;
    const runtime = createWorkerRuntime({ loadSpecify: async () => ({ extractionIdentity: supplied ? identity : undefined, IntentEngine: {
      parts: () => JSON.stringify(snapshot.parts), openPart: () => ({
        snapshot: () => JSON.stringify(snapshot), free: () => { freed++; } }),
    } }), loadCam: () => assert.fail('detect loaded CAM'), loadTools: () => assert.fail('detect loaded tools') });
    const result = await runtime('detect', message.payload);
    assert.deepEqual(result.provenance, snapshot.provenance);
    assert.deepEqual(result.extractionIdentity, supplied ? identity : null);
    assert.notEqual(result.extractionIdentity, identity);
    assert.equal(freed, 1);
  }
});

test('local import adopts one canonical project without running paths or copying a sample scene', async () => {
  const { importer, calls } = harness();
  const original = bytes();
  const extraction = await open(importer, { bytes: original });
  assert.equal(extraction.status, 'extracted');
  assert.equal(original.byteLength, 4);
  assert.equal(extraction.source.contentHash, `sha256:${hash(original)}`);
  assert.equal(extraction.source.selectedPart, '0');
  assert.equal(extraction.catalog.faces[0].id, 10);
  assert.equal(extraction.catalog.meshEvidence.faceMapping, 'not_inferred_from_row_order');
  assert.equal(extraction.catalog.reports.refused.availability, 'not_supplied');
  const result = await importer.prepareProject({ extraction, library: library() });
  assert.equal(result.status, 'ready');
  assert.equal(result.store.generated, null);
  assert.deepEqual(calls.map((call) => call.action), ['parts', 'detect', 'prepare']);
  assert.deepEqual(result.store.document.setups[0].fixtures, []);
  assert.equal(result.store.document.source.contentHash, extraction.source.contentHash);
  assert.equal(result.store.save().includes('positions'), false);
  result.store.transact('Correct a tool', (draft) => setOverride(draft.operations[0], 'toolId', 'drill4'));
  const plan = resolveDetectedPlan(result.store.document, result.bindings, result.store.beginGeneration());
  assert.equal(plan.setups[0].operations[0].toolId, 'drill4');
  assert.deepEqual(plan.setups[0].origin_model, [0, 0, 0]);
  importer.dispose();
});

test('source/analysis/mesh/viewer mutations cannot change retained f64 planning inputs', async () => {
  const { importer, calls } = harness();
  const original = bytes();
  const callerArtifact = extractionIdentity();
  const pending = open(importer, { bytes: original, extractionIdentity: callerArtifact });
  original.fill(9);
  callerArtifact.wasmSha256 = 'e'.repeat(64);
  const extraction = await pending;
  assert.equal(extraction.source.contentHash, `sha256:${hash(bytes())}`);
  new Uint8Array(extraction.source.bytes).fill(8);
  extraction.analysis.features[0].record.diameter = 88;
  extraction.mesh.positions[0] = -999;
  extraction.geometry.positions[0] = -888;
  extraction.parts[0].part = 99;
  extraction.selectedPart = 99;
  extraction.provenance.unit_normalization.source_sha256 = 'f'.repeat(64);
  extraction.provenance.unit_normalization.status = 'assumed';
  extraction.extractionIdentity.wasmSha256 = 'f'.repeat(64);
  const tools = library();
  const preparing = importer.prepareProject({ extraction, library: tools });
  tools.machine.name = 'changed after call'; tools.tools[0].diameter = 99;
  const result = await preparing;
  assert.equal(result.status, 'ready');
  const preparedInput = calls.find((call) => call.action === 'prepare').payload;
  assert.equal(preparedInput.mesh.positions[0], 100000000.125);
  assert.equal(preparedInput.analysis.features[0].record.diameter, 4);
  assert.equal(preparedInput.library.tools[0].diameter, 4);
  assert.equal(preparedInput.library.machine.name, 'explicit frozen machine');
  assert.equal(result.detection.mesh.positions[0], 100000000.125);
  assert.notEqual(result.detection.geometry.positions[0], result.detection.mesh.positions[0]);
  assert.equal(hash(result.source.bytes), hash(bytes()));
  assert.equal(result.detection.provenance.unit_normalization.status, 'resolved');
  assert.equal(result.detection.provenance.unit_normalization.source_sha256, hash(bytes()));
  assert.deepEqual(result.detection.extractionIdentity, extractionIdentity());
  result.detection.mesh.positions[0] = 123;
  const retry = await importer.prepareProject({ extraction, library: library() });
  assert.equal(retry.detection.mesh.positions[0], 100000000.125);
  importer.dispose();
});

test('pooled Buffer and subarray imports snapshot only visible bytes before caller mutation', async () => {
  for (const input of [Buffer.from([1, 2, 3, 4]), Buffer.from([8, 1, 2, 3, 4, 8]).subarray(1, 5),
    new Uint8Array([8, 1, 2, 3, 4, 8]).subarray(1, 5)]) {
    const state = harness();
    const pending = open(state.importer, { bytes: input });
    input.fill(9);
    const extraction = await pending;
    assert.equal(extraction.source.bytes.byteLength, 4);
    assert.deepEqual(new Uint8Array(extraction.source.bytes), bytes());
    assert.equal(extraction.source.contentHash, `sha256:${hash(bytes())}`);
    assert.equal((await state.importer.prepareProject({ extraction, library: library() })).status, 'ready');
    state.importer.dispose();
  }
});

test('multiple bodies require explicit choice; normalized duplicate and unknown IDs refuse', async () => {
  const parts = [{ part: 0, name: 'small', faces: 1 }, { part: 2, name: 'large', faces: 50 }];
  const { importer, calls } = harness({ parts });
  const choice = await open(importer);
  assert.equal(choice.status, 'choose_part');
  assert.deepEqual(calls.map((call) => call.action), ['parts']);
  assert.equal(choice.source.selectedPart, null);
  const selected = await open(importer, { selectedPart: '2' });
  assert.equal(selected.source.selectedPart, '2');
  assert.equal(selected.analysis.binding.part, 2);
  await assert.rejects(open(importer, { selectedPart: 33 }), { code: 'PART_UNAVAILABLE' });
  await assert.rejects(importer.prepareProject({ extraction: selected, library: library() }), { code: 'STALE_EXTRACTION' });
  importer.dispose();
  for (const invalid of [[], [{ part: 0 }, { part: '0' }], [{ part: {} }]]) {
    const state = harness({ parts: invalid });
    await assert.rejects(open(state.importer), { code: 'INVALID_PARTS' });
    state.importer.dispose();
  }
});

test('failed or cancelled preparation retains current extraction for a corrected-library retry', async () => {
  let held;
  const state = harness({ intercept: (message, worker) => {
    if (message.action === 'prepare' && message.payload.library.machine.block) { held = { message, worker }; return true; }
    return false;
  } });
  const extraction = await open(state.importer);
  const unavailable = library(); unavailable.machine.fail = true;
  const refused = await state.importer.prepareProject({ extraction, library: unavailable });
  assert.equal(refused.status, 'unplannable');
  assert.match(refused.error.message, /unsupported explicit machine/);
  assert.equal(refused.catalog.features.length, 1);
  assert.equal(refused.detection.mesh.positions[0], 100000000.125);
  const blocked = library(); blocked.machine.block = true;
  const promise = state.importer.prepareProject({ extraction, library: blocked });
  const rejection = assert.rejects(promise, { name: 'AbortError' });
  while (!held) await pause();
  state.importer.cancel();
  await rejection;
  assert.equal(held.worker.terminated, true);
  const result = await state.importer.prepareProject({ extraction, library: library() });
  assert.equal(result.status, 'ready');
  state.importer.dispose();
});

test('missing libraries cannot reach ambient worker tool lookup', async () => {
  const state = harness();
  const extraction = await open(state.importer);
  for (const tools of [undefined, null, {}, { tools: [] }, { machine: {} }]) {
    await assert.rejects(state.importer.prepareProject({ extraction, library: tools }), { code: 'LIBRARY_REQUIRED' });
  }
  assert.deepEqual(state.calls.map((call) => call.action), ['parts', 'detect']);
  assert.equal((await state.importer.prepareProject({ extraction, library: library() })).status, 'ready');
  state.importer.dispose();
});

test('all extraction bindings, schemas and selected identities are checked before adoption', async () => {
  for (const mutate of [
    (value) => { value.mesh.binding.loader_version = 77; },
    (value) => { value.analysis.binding.source_sha256 = 'a'.repeat(64); value.mesh.binding = structuredClone(value.analysis.binding); },
    (value) => { value.selectedPart = 2; },
    (value) => { value.parts = [{ part: 0 }, { part: '0' }]; },
    (value) => { value.analysis.schema = 99; },
    (value) => { value.mesh.version = 1; },
    (value) => { value.mesh.indices = [0, 1, 9]; },
  ]) {
    const state = harness({ intercept: (message, worker) => {
      if (message.action !== 'detect') return false;
      const value = detection(message, [{ part: 0, name: 'one', faces: 1 }]); mutate(value); worker.reply(message, value); return true;
    } });
    await assert.rejects(open(state.importer));
    assert.equal(state.calls.some((call) => call.action === 'prepare'), false);
    state.importer.dispose();
  }
});

test('unit reports and trusted runtime artifact identity gate retention and all planning', async () => {
  for (const [edit, code] of [
    [(value) => { delete value.provenance; }, 'STEP_UNITS_UNQUALIFIED'],
    [(value) => { value.provenance.unit_normalization.policy = 'future-unit-policy'; }, 'STEP_UNITS_UNQUALIFIED'],
    [(value) => { value.provenance.unit_normalization.status = 'assumed'; }, 'STEP_UNITS_UNQUALIFIED'],
    [(value) => { value.provenance.unit_normalization.source_sha256 = 'f'.repeat(64); }, 'SOURCE_MISMATCH'],
    [(value) => { value.provenance.unit_normalization.part = 1; }, 'SOURCE_MISMATCH'],
    [(value) => { delete value.extractionIdentity; }, 'STEP_ARTIFACT_UNQUALIFIED'],
    [(value) => { value.extractionIdentity.wasmSha256 = 'f'.repeat(64); }, 'STEP_ARTIFACT_UNQUALIFIED'],
    [(value) => { value.extractionIdentity.bindingsSha256 = 'f'.repeat(64); }, 'STEP_ARTIFACT_UNQUALIFIED'],
  ]) {
    const state = harness({ intercept: (message, worker) => {
      if (message.action !== 'detect') return false;
      const value = detection(message, [{ part: 0, name: 'one', faces: 1 }]);
      edit(value); worker.reply(message, value); return true;
    } });
    await assert.rejects(open(state.importer, { extractionIdentity: extractionIdentity() }), { code });
    assert.equal(state.importer.state.status, 'error');
    assert.equal(state.calls.some((call) => call.action === 'prepare'), false);
    state.importer.dispose();
  }
  const state = harness();
  await assert.rejects(open(state.importer, { extractionIdentity: { wasmSha256: 'f'.repeat(64),
    bindingsSha256: 'e'.repeat(64) } }), { code: 'STEP_ARTIFACT_MISMATCH' });
  const accepted = await open(state.importer, { extractionIdentity: extractionIdentity() });
  assert.equal((await state.importer.prepareProject({ extraction: accepted, library: library() })).status, 'ready');
  state.importer.dispose();
});

test('native normalized mesh and dimensional analysis are never scaled again by report factors', async () => {
  const state = harness({ intercept: (message, worker) => {
    if (message.action !== 'detect') return false;
    const value = detection(message, [{ part: 0, name: 'one', faces: 1 }]);
    value.provenance.unit_normalization.factor_to_mm = 10;
    worker.reply(message, value); return true;
  } });
  const extraction = await open(state.importer);
  const ready = await state.importer.prepareProject({ extraction, library: library() });
  assert.equal(ready.status, 'ready');
  const preparedInput = state.calls.find((call) => call.action === 'prepare').payload;
  assert.equal(preparedInput.mesh.positions[0], 100000000.125);
  assert.equal(preparedInput.analysis.features[0].record.diameter, 4);
  assert.equal(ready.store.document.units, 'mm');
  state.importer.dispose();
});

test('partial tessellation and unknown reports remain explicit extraction evidence', async () => {
  const state = harness({ intercept: (message, worker) => {
    if (message.action !== 'detect') return false;
    const value = detection(message, [{ part: 0, name: 'one', faces: 1 }]);
    value.mesh.missing = [10]; worker.reply(message, value); return true;
  } });
  const extraction = await open(state.importer);
  assert.deepEqual(extraction.catalog.meshEvidence.missing, [10]);
  assert.equal(extraction.catalog.reports.unexplained.availability, 'not_supplied');
  assert.equal(extraction.catalog.accounting.recognitionIsIndependentProof, false);
  state.importer.dispose();
});

test('wrong embedded prepare stamps cannot become ready even with a valid transport reply', async () => {
  for (const field of ['requestId', 'projectId', 'projectRevision', 'sourceHash', 'projectFingerprint', 'generationId', 'planFingerprint', 'protocolVersion']) {
    const state = harness({ intercept: (message, worker) => {
      if (message.action !== 'prepare') return false;
      const value = prepared(message); value.job.stamp[field] = 'wrong'; worker.reply(message, value); return true;
    } });
    const extraction = await open(state.importer);
    await assert.rejects(state.importer.prepareProject({ extraction, library: library() }), { code: 'RESULT_MISMATCH' });
    assert.equal(state.importer.state.status, 'error');
    state.importer.dispose();
  }
});

test('later import retires stale success/error and cannot resurrect old extraction', async () => {
  const held = [], events = [];
  const state = harness({ onState: (event) => events.push(event), intercept: (message, worker) => {
    if (message.action === 'detect' && message.payload.name === 'old.step') { held.push({ message, worker }); return true; }
    return false;
  } });
  const old = open(state.importer, { name: 'old.step' });
  const rejected = assert.rejects(old, { name: 'AbortError' });
  while (!held.length) await pause();
  const current = await open(state.importer, { name: 'new.step', bytes: new Uint8Array([4, 3, 2, 1]) });
  await rejected;
  const count = events.length;
  for (const item of held) {
    state.reply(item.message, item.worker);
    item.worker.emit('message', { data: { ...item.message, type: 'error', error: { message: 'late failure' } } });
    assert.equal(item.worker.terminated, true);
  }
  assert.equal(events.length, count);
  assert.equal(current.source.filename, 'new.step');
  assert.equal((await state.importer.prepareProject({ extraction: current, library: library() })).status, 'ready');
  await open(state.importer);
  await assert.rejects(state.importer.prepareProject({ extraction: current, library: library() }), { code: 'STALE_EXTRACTION' });
  state.importer.dispose();
});

test('prepare supersession and observer reentrancy reject stale completion but allow same-extraction retry', async () => {
  let held;
  const state = harness({ intercept: (message, worker) => {
    if (message.action === 'prepare' && message.payload.library.machine.block) { held = { message, worker }; return true; }
    return false;
  } });
  const extraction = await open(state.importer);
  const blocked = library(); blocked.machine.block = true;
  const pending = state.importer.prepareProject({ extraction, library: blocked });
  const rejected = assert.rejects(pending, { name: 'AbortError' });
  while (!held) await pause();
  assert.equal((await state.importer.prepareProject({ extraction, library: library() })).status, 'ready');
  await rejected;
  state.importer.dispose();

  let importer;
  const reentrant = harness({ onState: (event) => { if (event.status === 'ready') importer.cancel(); } });
  importer = reentrant.importer;
  const next = await open(importer);
  await assert.rejects(importer.prepareProject({ extraction: next, library: library() }), { name: 'AbortError' });
  assert.equal(importer.state.status, 'cancelled');
  importer.dispose();
});

test('progress-triggered cancel/supersede rejects old work without escaping its message callback', async () => {
  for (const action of ['cancel', 'supersede']) {
    let importer, escaped, replacement;
    const state = harness({ onState: (event) => {
      if (!event.progress) return;
      if (action === 'cancel') importer.cancel();
      else replacement = open(importer, { name: 'new.step' });
    }, intercept: (message, worker, reply) => {
      if (message.payload.name !== 'old.step') return false;
      try { worker.emit('message', { data: { ...message, type: 'progress', progress: { completed: 0, total: 1 } } }); }
      catch (error) { escaped = error; }
      reply(message, worker);
      return true;
    } });
    importer = state.importer;
    await assert.rejects(open(importer, { name: 'old.step' }), { name: 'AbortError' });
    assert.equal(escaped, undefined);
    if (replacement) {
      assert.equal((await replacement).source.filename, 'new.step');
      assert.equal(importer.state.status, 'extracted');
    } else assert.equal(importer.state.status, 'cancelled');
    importer.dispose();
  }
});

test('cancellation at every action stage and dispose retire workers without leaking admission', async () => {
  for (const stage of ['parts', 'detect', 'prepare']) {
    let held;
    const state = harness({ intercept: (message, worker) => {
      if (message.action === stage) { held = { message, worker }; return true; } return false;
    } });
    const extraction = stage === 'prepare' ? await open(state.importer) : null;
    const promise = extraction ? state.importer.prepareProject({ extraction, library: library() }) : open(state.importer);
    const rejected = assert.rejects(promise, { name: 'AbortError' });
    while (!held) await pause();
    state.importer.dispose();
    await rejected;
    assert.equal(held.worker.terminated, true);
    await assert.rejects(open(state.importer), { code: 'CLIENT_DISPOSED' });
  }
  await pause();
  assert.equal(workerBudgetUsage().activeWeight, 0);
});
