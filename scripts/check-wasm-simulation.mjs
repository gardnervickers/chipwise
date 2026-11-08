#!/usr/bin/env node
// Actual optional WASM endpoint evidence under Node. This does not establish
// browser worker delivery, UI rendering, or independently imported NC replay.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile, readdir, writeFile, mkdir } from 'node:fs/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';
import path from 'node:path';

const checkout = fileURLToPath(new URL('../', import.meta.url));
const args = new Map();
for (let i = 2; i < process.argv.length; i += 2) {
  if (!['--artifact-root', '--source-root', '--output'].includes(process.argv[i]) || !process.argv[i + 1]) {
    throw new Error('Usage: check-wasm-simulation.mjs [--artifact-root SITE] [--source-root IMMUTABLE_SOURCE] [--output REPORT.json]');
  }
  args.set(process.argv[i], process.argv[i + 1]);
}
const artifact = path.resolve(args.get('--artifact-root') ?? path.join(checkout, 'site'));
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const readArtifact = name => readFile(path.join(artifact, name));
const jsonArtifact = async name => JSON.parse(await readArtifact(name));
const buildBytes = await readArtifact('build-info.json');
const build = JSON.parse(buildBytes);
const source = path.resolve(args.get('--source-root') ?? path.resolve(checkout, build.source_snapshot ?? ''));
assert(build.compute_artifacts && build.features?.includes('provisional-streaming'), 'A real optional --streaming artifact is required');

async function filesBelow(root, name) {
  return (await Promise.all((await readdir(path.join(root, name), { withFileTypes: true })).map(entry => {
    const child = `${name}/${entry.name}`;
    return entry.isDirectory() ? filesBelow(root, child) : entry.isFile() ? [child] : [];
  }))).flat();
}
async function sourceFingerprint() {
  const names = ['Cargo.toml', 'Cargo.lock', 'rust/Cargo.toml', 'rust/camlib-wasm32.patch', 'upstream-sources.json',
    'crates/chipwise-feeds/Cargo.toml', ...await filesBelow(source, 'rust/src'), ...await filesBelow(source, 'crates/chipwise-feeds/src')];
  const patches = await readdir(path.join(source, 'patches')).catch(error => { if (error.code === 'ENOENT') return []; throw error; });
  names.push(...patches.filter(name => /^camlib-.*\.patch$/.test(name)).map(name => `patches/${name}`));
  const digest = createHash('sha256');
  for (const name of names.sort()) { digest.update(name); digest.update('\0'); digest.update(await readFile(path.join(source, name))); digest.update('\0'); }
  return digest.digest('hex');
}
async function moduleFingerprint(name) {
  const digest = createHash('sha256');
  for (const full of (await filesBelow(artifact, name)).filter(full => !full.split('/').includes('node_modules') && !path.basename(full).includes('.test.')).sort()) {
    digest.update(full.slice(name.length + 1)); digest.update('\0'); digest.update(await readArtifact(full)); digest.update('\0');
  }
  return digest.digest('hex');
}
const sourceBefore = await sourceFingerprint();
assert.equal(sourceBefore, build.kernel_source_sha256, 'Declared immutable source differs from this artifact');
const [wasmBytes, bindingBytes] = await Promise.all([readArtifact('step2cam/step2cam_bg.wasm'), readArtifact('step2cam/step2cam.js')]);
assert.equal(hash(wasmBytes), build.wasm_sha256, 'WASM bytes differ from the build manifest');
assert.equal(hash(bindingBytes), build.bindings_sha256, 'Generated JS bindings differ from the build manifest');
const projectModuleBefore = await moduleFingerprint('project');
assert.equal(projectModuleBefore, build.module_source_sha256?.project, 'Project adapter modules differ from the build manifest');
const engine = await import(pathToFileURL(path.join(artifact, 'step2cam/step2cam.js')));
const wasm = engine.initSync({ module: wasmBytes });
for (const name of ['create_job', 'run_task', 'run_task_stream', 'simulation_snapshot', 'simulation_snapshot_time', 'simulation_timeline', 'simulation_probe', 'simulation_release']) {
  assert.equal(typeof engine[name], 'function', `Missing actual WASM export ${name}`);
}
const model = await import(pathToFileURL(path.join(artifact, 'project/index.js')));
const adapter = await import(pathToFileURL(path.join(artifact, 'project/detector-adapter.js')));
const sample = await jsonArtifact('samples/vise-plate.json');
const assetHashes = { 'samples/vise-plate.json': hash(await readArtifact('samples/vise-plate.json')), 'tools.json': hash(await readArtifact('tools.json')) };
const sampleBase = path.join(artifact, 'samples');
const [analysisBytes, meshBytes, stepBytes, library] = await Promise.all([
  readFile(path.resolve(sampleBase, sample.source.analysisFixture)), readFile(path.resolve(sampleBase, sample.source.meshFixture)),
  readFile(path.resolve(sampleBase, sample.source.url)), jsonArtifact('tools.json'),
]);
const analysis = JSON.parse(analysisBytes), mesh = JSON.parse(meshBytes);
assert.equal(hash(stepBytes), sample.source.sha256, 'Sample STEP bytes changed');
assert.equal(analysis.binding.source_sha256, sample.source.sha256, 'Extraction fixture is bound to another source');
assert.deepEqual(analysis.binding, mesh.binding, 'Analysis and mesh fixtures have different identities');
library.fixture_clearance_mm = sample.fixture_clearance_mm;
const detected = JSON.parse(engine.create_job(JSON.stringify(analysis), JSON.stringify(mesh), JSON.stringify(library), '{}'));
const { store, bindings } = adapter.createDetectedProject({
  id: 'project-node-wasm-simulation-proof',
  source: { filename: sample.source.name, contentHash: `sha256:${sample.source.sha256}`, selectedPart: String(analysis.binding.part) },
  analysis, plan: detected.plan, library, sample,
});
store.transact('Select one small hole for bounded endpoint checks', draft => {
  let selected = false;
  for (const operation of draft.operations) {
    const values = model.resolvedValues(operation);
    operation.enabled = !selected && values.kind === 'holes' && values.diameter === 4.2;
    if (operation.enabled) { selected = true; model.setOverride(operation, 'toolId', 'drill4.2'); }
  }
  assert(selected, 'The canonical source has no 4.2 mm hole');
});
const stamp = store.beginGeneration('node-wasm-simulation-request');
const plan = adapter.resolveDetectedPlan(store.document, bindings, stamp);
const job = JSON.parse(engine.create_job(JSON.stringify(analysis), JSON.stringify(mesh), JSON.stringify(adapter.libraryFromProject(store.document)), JSON.stringify({ plan, stamp })));
assert.equal(job.tasks.length, 1, 'This bounded proof requires one ordered stock task');
const task = job.tasks[0], taskJSON = JSON.stringify(task);
assert.equal(task.stamp.engineBuildId, build.engine_build_id, 'Task is bound to a different compiled engine');
const baseline = JSON.parse(engine.run_task(taskJSON));
assert.equal(baseline.status, 'complete', `The bounded source task refused: ${baseline.error}`);
assert.equal(baseline.program.verification.fixtureBodies, 3);
assert.equal(baseline.program.verification.uncertainMotions, 0);
const baselineNC = hash(baseline.program.nc);
const active = new Set();
let attempt = 0;
function capture(simulation = {}, previewBytes = 1024 * 1024) {
  const context = { jobFingerprint: job.jobFingerprint, attemptId: `node-execution-${++attempt}` };
  const events = [];
  let returned = false, bytes = 0, firstBeforeReturn = false;
  const start = performance.now();
  const run = JSON.parse(engine.run_task_stream(taskJSON, JSON.stringify(context), JSON.stringify({
    segmentsPerChunk: 4, maxPreviewBytes: previewBytes, simulation,
  }), (text, positions, flags) => {
    const event = JSON.parse(text);
    if (events.length === 0) firstBeforeReturn = !returned;
    assert(positions instanceof Float32Array && flags instanceof Uint8Array);
    assert.notEqual(positions.buffer, wasm.memory.buffer, 'Preview transferred a view of live WASM memory');
    assert.notEqual(flags.buffer, wasm.memory.buffer, 'Preview flags alias live WASM memory');
    assert.equal(positions.length, flags.length * 6);
    assert(positions.every(Number.isFinite));
    assert.equal(event.sequence, events.length);
    assert.equal(event.attemptId, context.attemptId);
    assert.equal(event.jobFingerprint, job.jobFingerprint);
    assert.equal(event.taskFingerprint, task.taskFingerprint);
    assert.deepEqual(event.stamp, task.stamp);
    assert.equal(event.provisional, true);
    assert.equal(event.basis, 'nominal-motion-after-post-readback');
    const size = Buffer.byteLength(text) + positions.byteLength + flags.byteLength;
    assert(size <= 64 * 1024);
    bytes += size;
    events.push({ sequence: event.sequence, first: event.firstMotionId, last: event.lastMotionId,
      segments: flags.length, timeMs: performance.now() - start });
  }));
  returned = true;
  if (run.simulation?.available) active.add(run.simulation.handle);
  assert.deepEqual(run.result, baseline, 'Streaming/capture changed the authoritative checked task result');
  assert(bytes <= previewBytes && bytes <= 1024 * 1024);
  assert.equal(bytes, run.preview.emittedBytes);
  assert(run.preview.retireOnCompletion);
  return { run, context, events, bytes, firstBeforeReturn, elapsedMs: performance.now() - start };
}
function query(handle, completed, fraction = 0) { return JSON.parse(engine.simulation_snapshot(handle, completed, fraction)); }
function checkBinding(value, capture) {
  assert.equal(value.handle, capture.run.simulation.handle);
  assert.equal(value.binding.handle, capture.run.simulation.handle);
  assert.equal(value.binding.attemptId, capture.context.attemptId);
  assert.equal(value.binding.jobFingerprint, job.jobFingerprint);
  assert.equal(value.binding.taskFingerprint, task.taskFingerprint);
  assert.equal(value.binding.resultFingerprint, baseline.resultFingerprint);
  assert.equal(value.binding.postedNcSha256, baselineNC);
  assert.deepEqual(value.binding.stamp, task.stamp);
  assert.equal(value.binding.basis, 'planned_source_motion');
  assert.equal(value.binding.postedRoundedReplay, false);
}
const cases = [];
async function check(name, action) {
  try { cases.push({ name, passed: true, evidence: await action() }); }
  catch (error) { cases.push({ name, passed: false, error: String(error.message).slice(0, 4096) }); }
}
let first;
try {
  await check('actual typed chunks precede final return without changing checked output', () => {
    first = capture();
    assert(first.run.simulation.available, first.run.simulation.reason);
    assert(first.events.length > 0 && first.firstBeforeReturn);
    assert(BigInt(first.events[0].last) < BigInt(baseline.program.motions));
    assert.equal(first.run.preview.truncated, false);
    checkBinding(first.run.simulation.metadata, first);
    return { chunks: first.events.length, bytes: first.bytes, firstCallbackMs: first.events[0].timeMs,
      returnedMs: first.elapsedMs, firstLastMotion: first.events[0].last, finalMotions: baseline.program.motions, exactFinalResult: true };
  });
  assert(first?.run.simulation.available, 'A retained archive is required for remaining endpoint checks');
  const handle = first.run.simulation.handle;
  const metadata = first.run.simulation.metadata;
  const end = metadata.availableCompleted;
  let original, remaining, timeline;
  await check('original and remaining stock come from real retained source deltas', () => {
    assert.equal(end, baseline.program.motions, 'The small task did not retain its whole source history');
    original = query(handle, 0); remaining = query(handle, end);
    checkBinding(original, first); checkBinding(remaining, first);
    assert.equal(original.exportAuthority, false); assert.equal(remaining.exportAuthority, false);
    assert.equal(original.stockVolume.removed_upper_mm3, 0);
    assert(remaining.stockVolume.removed_lower_mm3 > 0);
    assert(remaining.displayGrid.every(side => side <= 64));
    assert.equal(remaining.lowerMm.length, remaining.displayGrid[0] * remaining.displayGrid[1]);
    assert.equal(remaining.upperMm.length, remaining.lowerMm.length);
    assert(remaining.lowerMm.every((lo, i) => lo <= remaining.upperMm[i]));
    return { originalVolume: original.stockVolume, remainingVolume: remaining.stockVolume,
      nativeGrid: remaining.nativeGrid, displayGrid: remaining.displayGrid, upperEnvelopeHash: hash(JSON.stringify(remaining.upperMm)) };
  });
  await check('reverse/repeated cursor seeks preserve exact stock and source bindings', () => {
    query(handle, Math.floor(end / 2)); query(handle, 0);
    assert.deepEqual(query(handle, end), remaining);
    assert.deepEqual(query(handle, 0), original);
    timeline = JSON.parse(engine.simulation_timeline(handle, 0, 256));
    checkBinding(timeline, first);
    assert.equal(timeline.frames.length, end);
    assert(timeline.frames.every(frame => typeof frame.motionId === 'string'));
    assert.throws(() => engine.simulation_snapshot(handle, end + 1, 0), /cursor unavailable/);
    assert.throws(() => engine.simulation_timeline(handle, 0, 257), /1\.\.256|1.*256/);
    return { exactRepeat: true, events: timeline.frames.length, lastSourceMotion: timeline.frames.at(-1).motionId };
  });
  await check('fraction-one endpoint is exactly its committed wire state', () => {
    const differences = [];
    for (let index = 0; index < end; index++) {
      const endpoint = query(handle, index, 1), committed = query(handle, index + 1);
      for (const field of ['stockVolume', 'lowerMm', 'upperMm']) {
        if (JSON.stringify(endpoint[field]) !== JSON.stringify(committed[field])) differences.push({ completedBefore: index, sourceMotion: endpoint.tool.sourceMotion.id, field,
          fractionOneHash: hash(JSON.stringify(endpoint[field])), committedHash: hash(JSON.stringify(committed[field])) });
      }
      assert.deepEqual(endpoint.tool.tipMm, committed.tool.tipMm);
    }
    assert.equal(differences.length, 0, `Fraction-one replay differs from its exact committed frame: ${JSON.stringify(differences)}`);
    return { checkedMotionEndpoints: end, exactHeightFieldsAndVolumes: true };
  });
  await check('partial sweep and nominal time use the current source motion and do not mutate stock', () => {
    const index = timeline.frames.findIndex(frame => frame.kind === 'plunge');
    const before = query(handle, index), half = query(handle, index, 0.5), after = query(handle, index + 1);
    checkBinding(half, first);
    assert(before.stockVolume.removed_upper_mm3 <= half.stockVolume.removed_upper_mm3);
    assert(half.stockVolume.removed_lower_mm3 <= after.stockVolume.removed_upper_mm3);
    assert.deepEqual(query(handle, index), before);
    const byTime = JSON.parse(engine.simulation_snapshot_time(handle, half.nominalTimeSeconds));
    checkBinding(byTime, first);
    assert.equal(byTime.cursor.completed, index);
    assert(Math.abs(byTime.cursor.fraction - 0.5) < 1e-9);
    assert(half.tool.assembly.id && half.tool.assembly.holders.length > 0);
    return { cursor: half.cursor, tipMm: half.tool.tipMm, nominalTimeSeconds: half.nominalTimeSeconds,
      timeBasis: half.timeBasis, toolId: half.tool.assembly.id, holderSections: half.tool.assembly.holders.length };
  });
  await check('rapid-stock and fixture witnesses remain separate read-only diagnostics', () => {
    const proposed = (kind, start, finish) => ({ id: '9007199254740993', operation: 'simulation-probe', tool: original.tool.assembly.id,
      kind, curve: { kind: 'line', start, end: finish }, feed_mm_min: kind === 'rapid' ? null : 100 });
    const stock = JSON.parse(engine.simulation_probe(handle, 0, 0, JSON.stringify(proposed('rapid', original.tool.tipMm, [25, 25, -5]))));
    checkBinding(stock, first);
    assert.equal(stock.status, 'violation'); assert.equal(stock.stockContact.status, 'violation');
    assert.equal(stock.proposedMotion.id, '9007199254740993');
    assert(stock.stockContact.findings.some(finding => finding.finding?.witness));
    const jaw = JSON.parse(engine.simulation_probe(handle, 0, 0, JSON.stringify(proposed('cut', [22, -6, -8], [82, -6, -8]))));
    checkBinding(jaw, first);
    assert.equal(jaw.status, 'violation');
    assert(jaw.scene.findings.some(finding => finding.object_id === 'vise-fixed-jaw' && finding.witness));
    assert.equal(stock.stockMutated, false); assert.equal(jaw.stockMutated, false);
    assert.equal(stock.exportAuthority, false); assert.equal(jaw.exportAuthority, false);
    assert.deepEqual(query(handle, 0), original);
    return { rapidStockStatus: stock.stockContact.status, rapidWitness: stock.stockContact.findings[0]?.finding?.witness,
      fixtureStatus: jaw.scene.status, fixtureWitness: jaw.scene.findings.find(finding => finding.object_id === 'vise-fixed-jaw'),
      configuredMaterialTargets: stock.materialTargets.length, targetGougingClaim: 'not_configured', originalStockUnchanged: true };
  });
  await check('insufficient archive memory reports unavailable without changing generation', () => {
    const tiny = capture({ maxBytes: 1024 }, 0);
    assert.equal(tiny.run.simulation.available, false);
    assert.match(tiny.run.simulation.reason, /budget|initial stock/);
    return { reason: tiny.run.simulation.reason, finalResultUnchanged: true, exportPolicy: tiny.run.result.export };
  });
  await check('two-handle admission, idempotent release, and fresh identities enforce the registry bound', () => {
    const changed = structuredClone(task);
    changed.stamp.projectRevision += 1;
    assert.throws(() => engine.run_task_stream(JSON.stringify(changed), JSON.stringify({ jobFingerprint: job.jobFingerprint, attemptId: 'rejected-stale-attempt' }),
      JSON.stringify({ maxPreviewBytes: 0, simulation: {} }), () => assert.fail('A stale task emitted preview data')), /fingerprint/);
    const second = capture({}, 0);
    assert(second.run.simulation.available);
    assert.notEqual(second.run.simulation.handle, handle);
    const third = capture({}, 0);
    assert.equal(third.run.simulation.available, false);
    assert.match(third.run.simulation.reason, /registry is full/);
    assert.equal(engine.simulation_release(handle), true); active.delete(handle);
    assert.equal(engine.simulation_release(handle), false);
    assert.throws(() => engine.simulation_snapshot(handle, 0, 0), /released|stale/);
    const next = capture({}, 0);
    assert(next.run.simulation.available);
    assert.notEqual(next.run.simulation.handle, handle);
    assert.notEqual(next.run.simulation.handle, second.run.simulation.handle);
    checkBinding(query(second.run.simulation.handle, 0), second);
    checkBinding(query(next.run.simulation.handle, 0), next);
    return { initial: handle, second: second.run.simulation.handle, denied: third.run.simulation.reason,
      afterRelease: next.run.simulation.handle, noHandleReuse: true, rejectedTaskDidNotLeakReservation: true, unchangedCheckedResults: true };
  });
} finally {
  for (const handle of active) assert.equal(engine.simulation_release(handle), true);
  for (const handle of active) assert.throws(() => engine.simulation_snapshot(handle, 0, 0), /released|stale/);
}
const sourceAfter = await sourceFingerprint();
const artifactAfter = { build: hash(await readArtifact('build-info.json')), wasm: hash(await readArtifact('step2cam/step2cam_bg.wasm')), bindings: hash(await readArtifact('step2cam/step2cam.js')) };
assert.equal(sourceAfter, sourceBefore); assert.equal(artifactAfter.build, hash(buildBytes));
assert.equal(artifactAfter.wasm, hash(wasmBytes)); assert.equal(artifactAfter.bindings, hash(bindingBytes));
assert.equal(await moduleFingerprint('project'), projectModuleBefore);
for (const [name, before] of Object.entries(assetHashes)) assert.equal(hash(await readArtifact(name)), before);
assert.equal(hash(await readFile(path.resolve(sampleBase, sample.source.url))), hash(stepBytes));
assert.equal(hash(await readFile(path.resolve(sampleBase, sample.source.analysisFixture))), hash(analysisBytes));
assert.equal(hash(await readFile(path.resolve(sampleBase, sample.source.meshFixture))), hash(meshBytes));
const report = {
  passed: cases.every(test => test.passed), runtime: 'Node executing the actual generated web bindings and WASM bytes',
  artifactRoot: artifact, immutableSourceRoot: source, kernelSourceSha256: sourceBefore,
  wasmSha256: hash(wasmBytes), bindingsSha256: hash(bindingBytes), buildInfoSha256: hash(buildBytes), engineBuildId: build.engine_build_id,
  projectModuleSha256: projectModuleBefore, sampleAndLibrarySha256: assetHashes,
  sourceStepSha256: hash(stepBytes), analysisSha256: hash(analysisBytes), meshSha256: hash(meshBytes),
  sourceMode: 'frozen extraction fixtures bound to verified STEP bytes; STEP parsing is covered separately by the browser proof',
  taskFingerprint: task.taskFingerprint, resultFingerprint: baseline.resultFingerprint, postedNcSha256: baselineNC,
  motions: baseline.program.motions, fixtureBodies: baseline.program.verification.fixtureBodies,
  sourceAndArtifactsUnchanged: true, cases,
  limits: { previewBytesPerTask: 1048576, chunkBytes: 65536, archivePayloadBytesPerTask: 33554432, archivesPerWorker: 2, archivePayloadBytesPerWorker: 67108864 },
  limitations: ['This is not browser worker delivery, browser UI, or aggregate multi-worker budget evidence.',
    'Simulation replays planned-source stock deltas and nominal feed time; rounded posted NC, controller acceleration, dwell, ATC, and physical execution are not replayed.',
    'Remaining stock uses conservative height intervals; arbitrary cavities and overhangs are unresolved. Probes never emit NC.'],
};
if (args.has('--output')) { const output = path.resolve(args.get('--output')); await mkdir(path.dirname(output), { recursive: true }); await writeFile(output, `${JSON.stringify(report, null, 2)}\n`); }
console.log(JSON.stringify(report, null, 2));
if (!report.passed) process.exitCode = 1;
