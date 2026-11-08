#!/usr/bin/env node
// Independent smoke of the built WASM boundary. Browser scheduling has its own
// real-worker proof in packages/browser-compute/browser-proof.js.
import { readFile } from 'node:fs/promises';

const root = new URL('../', import.meta.url);
const readJSON = async (path) => JSON.parse(await readFile(new URL(path, root), 'utf8'));
const build = await readJSON('site/build-info.json');
if (!build.compute_artifacts || !build.kernel_source_sha256) {
  throw new Error('Build a stable Rust/browser candidate with scripts/build-web.sh first.');
}
const engine = await import(new URL('site/step2cam/step2cam.js', root));
await engine.default({ module_or_path: await readFile(new URL('site/step2cam/step2cam_bg.wasm', root)) });
const [analysis, mesh, library] = await Promise.all([
  readJSON('tests/fixtures/plate.analysis.json'),
  readJSON('tests/fixtures/plate.mesh.json'),
  readJSON('demo/tools.json'),
]);
const job = JSON.parse(engine.create_job(JSON.stringify(analysis), JSON.stringify(mesh),
  JSON.stringify(library), JSON.stringify({ stamp: {
    projectRevision: 1, projectFingerprint: 'build-smoke-fixture', sourceHash: 'frozen-plate-fixture',
  } })));
if (!job.tasks?.length) throw new Error('Frozen plate fixture produced no executable setup task');

// Every payload goes through the same host parse/stringify round-trip as a
// browser message, including 1.0 -> 1 and negative-zero normalization.
const results = job.tasks.map((task) => JSON.parse(engine.run_task(JSON.stringify(task))));
const result = JSON.parse(engine.finish_job(JSON.stringify(job), JSON.stringify(results)));
if (!result.programs?.length) throw new Error('Frozen plate fixture produced no generated program');
if (result.operationOutcomes?.some((operation) => operation.status === 'queued')) {
  throw new Error('A requested operation was left without an outcome');
}
const rejected = (call, expected) => {
  try { call(); } catch (error) {
    if (!expected.test(String(error.message ?? error))) throw error;
    return true;
  }
  throw new Error('A modified immutable payload was accepted');
};
const changedTask = structuredClone(job.tasks[0]);
changedTask.manifest.operations[0].feed_mm_min += 1;
const tamperedTaskRejected = rejected(() => engine.run_task(JSON.stringify(changedTask)), /fingerprint/);
const changedResults = structuredClone(results);
changedResults[0].setup = 'foreign-setup';
const tamperedResultRejected = rejected(() => engine.finish_job(JSON.stringify(job), JSON.stringify(changedResults)), /fingerprint/);

console.log(JSON.stringify({
  engine: 'built-step2cam-camlib-webassembly',
  kernelSourceSha256: build.kernel_source_sha256,
  hostRoundTripAccepted: true,
  tasks: job.tasks.length,
  operationOutcomes: result.operationOutcomes.length,
  programs: result.programs.length,
  status: result.status,
  tamperedTaskRejected,
  tamperedResultRejected,
}, null, 2));
