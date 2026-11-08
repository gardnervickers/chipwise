// Explicit focused proof: CHIPWISE_IMPORT_ARTIFACT=/immutable/site nix develop -c
// node --test packages/browser-compute/test/step-import.native.test.mjs
// Native Node workers execute actual Specify and create_job WASM; no run/finish is allowed.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { Worker as NodeWorker } from 'node:worker_threads';
import { fileURLToPath, pathToFileURL } from 'node:url';
import path from 'node:path';
import { createStepImportClient } from '../step-import.js';
import { qualifiedStepArtifact } from '../step-unit-policy.js';

const hash = (bytes) => createHash('sha256').update(bytes).digest('hex');
const checkout = fileURLToPath(new URL('../../../', import.meta.url));
const workerSource = `
const { parentPort, workerData } = require('node:worker_threads');
const { readFile } = require('node:fs/promises');
const { pathToFileURL } = require('node:url');
let specify, cam;
const load = async (directory, name) => {
  const module = await import(pathToFileURL(directory + '/' + name + '.js').href);
  module.initSync({module: await readFile(directory + '/' + name + '_bg.wasm')});
  return module;
};
const runtime = import(workerData.runtime).then(({createWorkerRuntime}) => createWorkerRuntime({
  loadSpecify: () => specify ??= load(workerData.site + '/specify', 'specify_core_wasm')
    .then(module => ({...module, extractionIdentity: workerData.extractionIdentity})),
  loadCam: () => cam ??= load(workerData.site + '/step2cam', 'step2cam'),
  loadTools: () => { throw new Error('Ambient library lookup is forbidden'); },
}));
parentPort.on('message', async message => {
  try {
    if (!['parts','detect','prepare'].includes(message.action)) throw new Error('Forbidden import action: ' + message.action);
    const payload = await (await runtime)(message.action, message.payload);
    parentPort.postMessage({...message, type:'result', payload});
  } catch(error) {
    parentPort.postMessage({...message, type:'error', error:{message:String(error?.message ?? error),code:error?.code ?? 'COMPUTE_FAILED'}});
  }
});
`;

class NativeWorker {
  constructor(site, calls, extractionIdentity) {
    this.listeners = new Map();
    this.worker = new NodeWorker(workerSource, { eval: true, workerData: { site, extractionIdentity,
      runtime: new URL('../runtime.js', import.meta.url).href } });
    this.calls = calls;
  }
  addEventListener(type, callback) {
    const wrapper = type === 'message' ? (data) => callback({ data }) : (error) => callback({ message: error.message, preventDefault() {} });
    if (!this.listeners.has(type)) this.listeners.set(type, new Map());
    this.listeners.get(type).set(callback, wrapper);
    this.worker.on(type, wrapper);
  }
  removeEventListener(type, callback) {
    const wrapper = this.listeners.get(type)?.get(callback);
    if (wrapper) this.worker.off(type, wrapper);
    this.listeners.get(type)?.delete(callback);
  }
  postMessage(message, transfer) {
    this.calls.push(message.action);
    this.worker.postMessage(message, transfer);
  }
  terminate() { this.worker.terminate(); }
}

// Two independent physical contexts are outside the uniform-file policy, even
// when both declarations happen to be millimetres. Keep a real refusal probe.
function twoProducts(first, second) {
  const data = (text) => text.split('DATA;')[1].split('ENDSEC;')[0];
  const one = data(first);
  const maximum = Math.max(...[...one.matchAll(/#(\d+)/g)].map((match) => Number(match[1])));
  const two = data(second).replace(/#(\d+)/g, (_, number) => `#${Number(number) + maximum + 1}`);
  return Buffer.from(`${first.split('DATA;')[0]}DATA;${one}${two}ENDSEC;\nEND-ISO-10303-21;\n`);
}

test('actual local STEP extraction/planning accepts another file and requires multipart choice', async () => {
  assert(process.env.CHIPWISE_IMPORT_ARTIFACT, 'Set CHIPWISE_IMPORT_ARTIFACT to an immutable actual WASM site');
  const site = path.resolve(process.env.CHIPWISE_IMPORT_ARTIFACT);
  const build = JSON.parse(await readFile(path.join(site, 'build-info.json')));
  assert.equal(build.compute_artifacts, true);
  for (const [file, expected] of [
    ['specify/specify_core_wasm.js', build.specify_bindings_sha256],
    ['specify/specify_core_wasm_bg.wasm', build.specify_wasm_sha256],
    ['step2cam/step2cam.js', build.bindings_sha256], ['step2cam/step2cam_bg.wasm', build.wasm_sha256],
  ]) assert.equal(hash(await readFile(path.join(site, file))), expected, file);
  for (const name of ['index.js', 'detector-adapter.js']) {
    assert.equal(hash(await readFile(path.join(checkout, 'packages/project', name))), hash(await readFile(path.join(site, 'project', name))));
  }
  const explicitLibrary = JSON.parse(await readFile(path.join(site, 'tools.json')));
  const plate = await readFile(path.join(checkout, 'tests/fixtures/plate.step'));
  const other = await readFile(path.join(checkout, 'tests/fixtures/synthetic/stepped-plate.step'));
  assert.notEqual(hash(plate), hash(other));
  const calls = [];
  const { SPECIFY_ARTIFACT_IDENTITY: extractionIdentity } = await import(pathToFileURL(path.join(site, 'specify/artifact-identity.js')));
  assert.deepEqual(extractionIdentity, { wasmSha256: build.specify_wasm_sha256, bindingsSha256: build.specify_bindings_sha256 });
  assert(qualifiedStepArtifact(extractionIdentity), 'Generic import requires the new exact qualified native pair');
  const importer = createStepImportClient({ workerFactory: () => new NativeWorker(site, calls, extractionIdentity) });
  const cases = [];
  try {
    for (const [name, input] of [['local-plate.step', plate], ['local-stepped.step', other]]) {
      const extraction = await importer.inspect({ name, bytes: input, extractionIdentity });
      assert.equal(extraction.status, 'extracted');
      assert.equal(extraction.source.contentHash, `sha256:${hash(input)}`);
      assert.equal(hash(new Uint8Array(extraction.source.bytes)), hash(input));
      assert.deepEqual(extraction.analysis.binding, extraction.mesh.binding);
      assert.equal(extraction.analysis.binding.source_sha256, hash(input));
      assert.equal(String(extraction.analysis.binding.part), extraction.source.selectedPart);
      const report = extraction.provenance.unit_normalization;
      assert.equal(report.policy, 'uniform-file-units-v1');
      assert.equal(report.status, 'resolved');
      assert.equal(report.source_sha256, hash(input));
      assert.equal(String(report.part), extraction.source.selectedPart);
      assert.equal(report.output_length_unit, 'mm');
      assert.equal(report.factor_to_mm, 1);
      assert.equal(report.plane_angle_unit, 'radian');
      assert.equal(report.factor_to_radians, 1);
      assert.deepEqual(extraction.extractionIdentity, extractionIdentity);
      assert(Array.isArray(extraction.mesh.positions), 'Authoritative f64 numbers remain ordinary JSON arrays');
      assert(extraction.mesh.positions.length > 0);
      assert.equal(extraction.catalog.bindingStrength, 'recorded_artifact_identity');
      const result = await importer.prepareProject({ extraction, library: explicitLibrary });
      assert.equal(result.status, 'ready', JSON.stringify(result.error));
      assert.equal(result.store.generated, null);
      assert.equal(result.store.document.source.contentHash, extraction.source.contentHash);
      assert(result.store.document.setups.length > 0);
      assert(result.store.document.setups.every((setup) => setup.fixtures.length === 0));
      assert.deepEqual(result.detection.mesh.positions, extraction.mesh.positions);
      assert.deepEqual(result.detection.plan.source.source_sha256, hash(input));
      cases.push({ name, sha256: hash(input), faces: extraction.analysis.faces.length,
        features: extraction.catalog.features.length, setups: result.store.document.setups.length });
      const invalidLibrary = structuredClone(explicitLibrary);
      // An invalid posting precision deterministically fails machine.validate.
      invalidLibrary.machine.decimals = 30;
      const failed = await importer.prepareProject({ extraction, library: invalidLibrary });
      assert.equal(failed.status, 'unplannable');
      assert.deepEqual(failed.detection.mesh.binding, extraction.mesh.binding);
      assert.equal((await importer.prepareProject({ extraction, library: explicitLibrary })).status, 'ready');
    }
    const normalized = new Map();
    for (const [fixture, factor, translated] of [
      ['cube-mm.step', 1, false], ['cube-cm.step', 10, false],
      ['cube-inch.step', 25.4, false], ['cube-metre.step', 1000, false],
      ['cube-mm-translated.step', 1, true], ['cube-cm-translated.step', 10, true],
    ]) {
      const input = await readFile(path.join(checkout, 'tests/fixtures/step-units', fixture));
      const extraction = await importer.inspect({ name: fixture, bytes: input, extractionIdentity });
      assert.equal(extraction.provenance.unit_normalization.factor_to_mm, factor);
      assert.equal(extraction.provenance.unit_normalization.source_sha256, hash(input));
      const reference = normalized.get(translated);
      if (reference) {
        assert.equal(extraction.mesh.positions.length, reference.length);
        extraction.mesh.positions.forEach((value, index) => assert(Math.abs(value - reference[index]) < 1e-7,
          `${fixture} normalized coordinate ${index} differs`));
      } else normalized.set(translated, extraction.mesh.positions);
      const ready = await importer.prepareProject({ extraction, library: explicitLibrary });
      assert.equal(ready.status, 'ready', JSON.stringify(ready.error));
      assert.equal(ready.store.document.units, 'mm');
      assert.equal(ready.detection.plan.units, 'mm');
      assert.deepEqual(ready.detection.mesh.positions, extraction.mesh.positions);
      assert.deepEqual(ready.detection.provenance, extraction.provenance);
      cases.push({ name: fixture, sha256: hash(input), factorToMm: factor,
        sourcePart: extraction.source.selectedPart, setups: ready.store.document.setups.length });
    }
    for (const fixture of ['cube-missing.step', 'cube-derived-cm.step']) {
      const input = await readFile(path.join(checkout, 'tests/fixtures/step-units', fixture));
      const before = calls.length;
      await assert.rejects(importer.inspect({ name: fixture, bytes: input, extractionIdentity }), /unit|context/i);
      assert.equal(importer.state.status, 'error');
      assert.deepEqual(calls.slice(before), ['parts']);
    }
    const independentContexts = twoProducts(plate.toString(), other.toString());
    const beforeRefusal = calls.length;
    await assert.rejects(importer.inspect({ name: 'two-independent-contexts.step', bytes: independentContexts,
      extractionIdentity }), /unit|context/i);
    assert.equal(importer.state.status, 'error');
    assert.deepEqual(calls.slice(beforeRefusal), ['parts']);
    const combined = await readFile(path.join(checkout, 'tests/fixtures/step-units/cubes-mm-shared-context.step'));
    const choice = await importer.inspect({ name: 'two-local-products.step', bytes: combined, extractionIdentity });
    assert.equal(choice.status, 'choose_part');
    assert.equal(choice.parts.length, 2);
    for (const part of choice.parts) {
      const extraction = await importer.inspect({ name: 'two-local-products.step', bytes: combined, selectedPart: part.part, extractionIdentity });
      assert.equal(extraction.status, 'extracted');
      assert.equal(extraction.source.contentHash, `sha256:${hash(combined)}`);
      assert.equal(extraction.source.selectedPart, String(part.part));
      assert.deepEqual(extraction.analysis.binding, extraction.mesh.binding);
      assert.equal(extraction.analysis.binding.source_sha256, hash(combined));
      assert.equal(extraction.provenance.unit_normalization.source_sha256, hash(combined));
      assert.equal(String(extraction.provenance.unit_normalization.part), String(part.part));
      assert.equal((await importer.prepareProject({ extraction, library: explicitLibrary })).status, 'ready');
    }
    await assert.rejects(importer.inspect({ name: 'two-local-products.step', bytes: combined, selectedPart: 0xffffffff }), { code: 'PART_UNAVAILABLE' });
    assert(calls.every((action) => ['parts', 'detect', 'prepare'].includes(action)));
    console.log(JSON.stringify({ artifact: site, kernel: build.kernel_source_sha256, specifyWasm: build.specify_wasm_sha256,
      specifyBindings: build.specify_bindings_sha256, cases, multipartHash: hash(combined), partIds: choice.parts.map((part) => part.part), actions: calls }));
  } finally { importer.dispose(); }
});
