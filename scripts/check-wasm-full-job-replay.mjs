#!/usr/bin/env node
// Independent actual-WASM capacity/scrub evidence for the canonical five-op
// sample. This is not browser lifecycle, UI, or rounded-NC stock replay proof.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile, readdir, writeFile, mkdir } from 'node:fs/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';
import path from 'node:path';
import { selectReplayContract, assertReplayInputs, assertReplayProgram, assertReplayTimeline, assertReplayFinalStock } from './retained-replay-contract.mjs';

const checkout = fileURLToPath(new URL('../', import.meta.url));
const args = new Map();
for (let i = 2; i < process.argv.length; i += 2) {
  if (!['--artifact-root', '--source-root', '--output'].includes(process.argv[i]) || !process.argv[i + 1]) throw new Error('Usage: check-wasm-full-job-replay.mjs --artifact-root SITE [--source-root IMMUTABLE_SOURCE] [--output REPORT.json]');
  args.set(process.argv[i], process.argv[i + 1]);
}
const artifact = path.resolve(args.get('--artifact-root') ?? path.join(checkout, '.cache/browser-builds/streaming-final-candidate'));
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const readArtifact = name => readFile(path.join(artifact, name));
const jsonArtifact = async name => JSON.parse(await readArtifact(name));
const buildBytes = await readArtifact('build-info.json'), build = JSON.parse(buildBytes);
const replayExpectation = await selectReplayContract(build), { contract, workload } = replayExpectation;
const source = path.resolve(args.get('--source-root') ?? path.resolve(checkout, build.source_snapshot ?? ''));
assert(build.compute_artifacts && build.features?.includes('provisional-streaming'), 'An actual optional streaming artifact is required');
async function filesBelow(root, name) {
  return (await Promise.all((await readdir(path.join(root, name), { withFileTypes: true })).map(entry => {
    const child = `${name}/${entry.name}`;
    return entry.isDirectory() ? filesBelow(root, child) : entry.isFile() ? [child] : [];
  }))).flat();
}
async function sourceFingerprint() {
  const names = ['Cargo.toml', 'Cargo.lock', 'rust/Cargo.toml', 'rust/camlib-wasm32.patch', 'upstream-sources.json', 'crates/chipwise-feeds/Cargo.toml',
    ...await filesBelow(source, 'rust/src'), ...await filesBelow(source, 'crates/chipwise-feeds/src')];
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
assert.equal(sourceBefore, build.kernel_source_sha256, 'Immutable source does not match the artifact declaration');
const [wasmBytes, bindingsBytes] = await Promise.all([readArtifact('step2cam/step2cam_bg.wasm'), readArtifact('step2cam/step2cam.js')]);
assert.equal(hash(wasmBytes), build.wasm_sha256); assert.equal(hash(bindingsBytes), build.bindings_sha256);
const projectModuleBefore = await moduleFingerprint('project');
assert.equal(projectModuleBefore, build.module_source_sha256.project);
const engine = await import(pathToFileURL(path.join(artifact, 'step2cam/step2cam.js')));
const wasm = engine.initSync({ module: wasmBytes });
const model = await import(pathToFileURL(path.join(artifact, 'project/index.js')));
const adapter = await import(pathToFileURL(path.join(artifact, 'project/detector-adapter.js')));
const sampleBytes = await readArtifact('samples/vise-plate.json'), sample = JSON.parse(sampleBytes);
const sampleBase = path.join(artifact, 'samples');
const [analysisBytes, meshBytes, stepBytes, libraryBytes] = await Promise.all([
  readFile(path.resolve(sampleBase, sample.source.analysisFixture)), readFile(path.resolve(sampleBase, sample.source.meshFixture)),
  readFile(path.resolve(sampleBase, sample.source.url)), readArtifact('tools.json'),
]);
const analysis = JSON.parse(analysisBytes), mesh = JSON.parse(meshBytes), library = JSON.parse(libraryBytes);
assert.equal(hash(stepBytes), sample.source.sha256); assert.equal(analysis.binding.source_sha256, sample.source.sha256);
assert.deepEqual(analysis.binding, mesh.binding);
library.fixture_clearance_mm = sample.fixture_clearance_mm;
const inputLibraryHash = hash(model.canonicalJson(library));
const detected = JSON.parse(engine.create_job(JSON.stringify(analysis), JSON.stringify(mesh), JSON.stringify(library), '{}'));
const { store, bindings } = adapter.createDetectedProject({ id: 'project-full-job-replay-capacity',
  source: { filename: sample.source.name, contentHash: `sha256:${sample.source.sha256}`, selectedPart: String(analysis.binding.part) },
  analysis, plan: detected.plan, library, sample });
store.transact('Canonical facing-tool correction only', draft => {
  for (const operation of draft.operations) if (model.resolvedValues(operation).kind === 'facing') model.setOverride(operation, 'toolId', 'em6');
});
const savedBefore = store.save(), profileHash = hash(model.canonicalJson(store.document.snapshots));
const stamp = store.beginGeneration('node-full-job-replay');
const plan = adapter.resolveDetectedPlan(store.document, bindings, stamp);
assert.equal(plan.setups.length, 1); assert.equal(plan.setups[0].operations.length, 5);
assert.deepEqual(plan.setups[0].fixtures, sample.setup.fixtures);
assert(store.document.operations.every(operation => operation.enabled));
const roughing = store.document.operations.find(operation => model.resolvedValues(operation).kind === 'roughing');
assert(!Object.hasOwn(roughing.values.toolId ?? {}, 'user'), 'This workload must preserve automatic roughing tool selection');
const job = JSON.parse(engine.create_job(JSON.stringify(analysis), JSON.stringify(mesh), JSON.stringify(adapter.libraryFromProject(store.document)), JSON.stringify({ plan, stamp })));
assert.equal(job.tasks.length, 1);
const task = job.tasks[0], taskJSON = JSON.stringify(task), jobJSON = JSON.stringify(job);
assertReplayInputs(workload, { sampleBytes, stepBytes, libraryBytes, task });
assert.equal(task.stamp.engineBuildId, build.engine_build_id);
assert.equal(task.manifest.operations.find(operation => operation.id === roughing.id).tool, 'em12');
const started = performance.now(), baseline = JSON.parse(engine.run_task(taskJSON));
const baselineMs = performance.now() - started;
assert.equal(baseline.status, 'complete', baseline.error); assertReplayProgram(contract, baseline.program, plan, task);
const ncSha256 = hash(baseline.program.nc), authoritative = JSON.parse(engine.finish_job(jobJSON, JSON.stringify([baseline])));
const archiveBudget = 32 * 1024 * 1024, context = { jobFingerprint: job.jobFingerprint, attemptId: 'node-full-job-replay-attempt-1' };
const captureStart = performance.now();
const captured = JSON.parse(engine.run_task_stream(taskJSON, JSON.stringify(context), JSON.stringify({ maxPreviewBytes: 0,
  simulation: { maxBytes: archiveBudget } }), () => assert.fail('Path preview was disabled for this stock-capacity probe')));
const captureMs = performance.now() - captureStart;
assert.deepEqual(captured.result, baseline, 'Stock capture changed the exact authoritative task result');
assert(captured.simulation?.available, captured.simulation?.reason);
const handle = captured.simulation.handle, metadata = captured.simulation.metadata;
const combined = JSON.parse(engine.finish_job(jobJSON, JSON.stringify([captured.result])));
assert.deepEqual(combined, authoritative, 'Capture changed combined results or checked NC');
assert(store.acceptGeneration(stamp, { status: 'success', result: combined })); assert.equal(store.save(), savedBefore);
assert(metadata.payloadBytes <= archiveBudget); assert.equal(metadata.maxPayloadBytes, archiveBudget);
assert.equal(metadata.observedMotions, contract.motions); assert.equal(metadata.authoritativeCompleted, contract.motions);
assert.equal(metadata.availableInterval.firstCompleted, 0);
assert.equal(metadata.availableInterval.lastCompleted, metadata.availableCompleted);
const availableEnd = metadata.availableCompleted, fullTimeline = availableEnd === contract.motions && metadata.truncated === false;
assert(fullTimeline, 'The reviewed canonical fixture must retain its complete native timeline within 32MiB');
const cases = [], seekCosts = [], wasmMemorySamples = [{ phase: 'after-capture', bytes: wasm.memory.buffer.byteLength }];
function binding(value) {
  assert.equal(value.handle, handle); assert.equal(value.binding.handle, handle);
  assert.equal(value.binding.attemptId, context.attemptId); assert.equal(value.binding.jobFingerprint, job.jobFingerprint);
  assert.equal(value.binding.taskFingerprint, task.taskFingerprint); assert.equal(value.binding.resultFingerprint, baseline.resultFingerprint);
  assert.equal(value.binding.postedNcSha256, ncSha256); assert.deepEqual(value.binding.stamp, task.stamp);
  assert.equal(value.binding.basis, 'planned_source_motion'); assert.equal(value.binding.postedRoundedReplay, false);
}
function query(completed, fraction = 0) {
  const start = performance.now();
  const snapshot = JSON.parse(engine.simulation_snapshot(handle, completed, fraction));
  seekCosts.push({ completed, fraction, milliseconds: performance.now() - start }); binding(snapshot);
  assert.equal(snapshot.exportAuthority, false); assert.equal(snapshot.availableInterval.lastCompleted, availableEnd);
  assert.equal(snapshot.lowerMm.length, snapshot.upperMm.length);
  assert(snapshot.lowerMm.every((lo, index) => Number.isFinite(lo) && lo <= snapshot.upperMm[index] && Number.isFinite(snapshot.upperMm[index])));
  return snapshot;
}
const state = snapshot => ({ stockVolume: snapshot.stockVolume, lowerMm: snapshot.lowerMm, upperMm: snapshot.upperMm });
const summary = snapshot => ({ cursor: snapshot.cursor, stockVolume: snapshot.stockVolume,
  heightStateSha256: hash(model.canonicalJson(state(snapshot))), nominalTimeSeconds: snapshot.nominalTimeSeconds,
  sourceMotionId: snapshot.tool.sourceMotion?.id ?? null, toolId: snapshot.tool.assembly?.id ?? null });
async function check(name, action) {
  try { cases.push({ name, passed: true, evidence: await action() }); }
  catch (error) { cases.push({ name, passed: false, error: error.message.slice(0, 4096) }); }
}
let released = false;
try {
  await check('full task capture is bounded and exactly preserves the ordinary checked result', () => {
    binding(metadata); assert.equal(metadata.exportAuthority, false);
    return { motions: contract.motions, operationCount: 5, fullTimeline, availableInterval: metadata.availableInterval,
      truncated: metadata.truncated, reason: metadata.reason, payloadBytes: metadata.payloadBytes,
      maxPayloadBytes: archiveBudget, checkpoints: metadata.checkpoints, nativeGrid: metadata.nativeGrid,
      nominalDurationSeconds: metadata.nominalDurationSeconds, exactTaskAndFinalJobEquality: true, postedNcSha256: ncSha256 };
  });
  const timeline = [];
  await check('paged timeline preserves source motion and operation identities through the available interval', () => {
    for (let start = 0; start < availableEnd; start += 256) {
      const page = JSON.parse(engine.simulation_timeline(handle, start, 256)); binding(page);
      assert.equal(page.nextCompleted, Math.min(start + 256, availableEnd)); assert(page.frames.length <= 256);
      timeline.push(...page.frames);
    }
    assert.equal(timeline.length, availableEnd); assert(timeline.every((frame, index) => frame.completedBefore === index && typeof frame.motionId === 'string'));
    const ranges = baseline.program.operations;
    assertReplayTimeline(contract, timeline, ranges, model.canonicalJson);
    for (const range of ranges) for (let index = range.start; index < Math.min(range.end, availableEnd); index++) assert.equal(timeline[index].operationId, range.id);
    return { frames: timeline.length, operationRanges: ranges.map(range => ({ ...range,
      kind: plan.setups[0].operations.find(operation => operation.id === range.id).kind,
      toolId: timeline[range.start]?.toolId ?? null, fullyAvailable: range.end <= availableEnd })) };
  });
  await check('first middle final and reverse seeks reproduce exact retained stock', () => {
    const cursors = [...new Set([0, Math.floor(availableEnd / 4), Math.floor(availableEnd / 2), Math.floor(availableEnd * 3 / 4), availableEnd])];
    const snapshots = new Map(cursors.map(cursor => [cursor, query(cursor)]));
    assert.equal(snapshots.get(0).stockVolume.removed_upper_mm3, 0);
    assert(snapshots.get(availableEnd).stockVolume.removed_lower_mm3 > 0);
    assertReplayFinalStock(contract, snapshots.get(availableEnd), model.canonicalJson);
    for (const cursor of [...cursors].reverse()) assert.deepEqual(query(cursor), snapshots.get(cursor));
    assert.deepEqual(query(availableEnd), snapshots.get(availableEnd));
    if (!fullTimeline) assert.throws(() => engine.simulation_snapshot(handle, contract.motions, 0), /cursor unavailable/);
    return { seeks: cursors.map(cursor => summary(snapshots.get(cursor))), reverseExact: true,
      finalStockAvailable: fullTimeline, finalUnavailableReason: fullTimeline ? null : metadata.reason };
  });
  await check('scrub visits every retained operation boundary and midpoint with truthful tool identities', () => {
    return baseline.program.operations.map(range => {
      if (range.end > availableEnd) return { operationId: range.id, available: false, reason: metadata.reason };
      const first = query(range.start), middle = query(Math.floor((range.start + range.end) / 2)), end = query(range.end);
      return { operationId: range.id, available: true, kind: plan.setups[0].operations.find(operation => operation.id === range.id).kind,
        declaredToolId: timeline[range.start].toolId, first: summary(first), middle: summary(middle), end: summary(end) };
    });
  });
  await check('bounded fraction-one endpoints use exact committed deltas across all retained operations', () => {
    const indices = new Set();
    for (const range of baseline.program.operations) if (range.end <= availableEnd) {
      indices.add(range.start); indices.add(Math.floor((range.start + range.end - 1) / 2)); indices.add(range.end - 1);
    }
    for (const kind of new Set(timeline.map(frame => frame.curve.kind))) indices.add(timeline.findIndex(frame => frame.curve.kind === kind));
    assert(indices.size <= 24, 'The endpoint probe must remain bounded');
    const checked = [];
    for (const index of indices) {
      const endpoint = query(index, 1), committed = query(index + 1);
      assert.deepEqual(state(endpoint), state(committed), `Fraction-one stock differs at source cursor ${index}`);
      assert.deepEqual(endpoint.tool.tipMm, committed.tool.tipMm);
      checked.push({ completedBefore: index, motionId: timeline[index].motionId, operationId: timeline[index].operationId, curveKind: timeline[index].curve.kind });
    }
    return { endpoints: checked, exactHeightBoundsVolumesAndToolTips: true };
  });
  await check('fractional scrubs and out-of-range refusal never invent or mutate available stock', () => {
    const index = timeline.findIndex(frame => frame.kind === 'plunge' && frame.durationSeconds > 0);
    assert(index >= 0); const before = query(index), half = query(index, 0.5), committed = query(index + 1);
    assert.deepEqual(query(index), before); assert.deepEqual(query(index + 1), committed);
    const byTime = JSON.parse(engine.simulation_snapshot_time(handle, half.nominalTimeSeconds)); binding(byTime);
    assert.equal(byTime.cursor.completed, index); assert(Math.abs(byTime.cursor.fraction - 0.5) < 1e-8);
    assert.throws(() => engine.simulation_snapshot(handle, availableEnd + 1, 0), /cursor unavailable/);
    return { half: summary(half), readOnly: true, unavailableCursor: availableEnd + 1, refusedBeyondAvailable: true };
  });
  wasmMemorySamples.push({ phase: 'after-scrub-queries', bytes: wasm.memory.buffer.byteLength });
  assert.equal(engine.simulation_release(handle), true); released = true;
  assert.equal(engine.simulation_release(handle), false);
  assert.throws(() => engine.simulation_snapshot(handle, 0, 0), /released|stale/);
} finally { if (!released) engine.simulation_release(handle); }
assert.equal(await sourceFingerprint(), sourceBefore); assert.equal(await moduleFingerprint('project'), projectModuleBefore);
assert.equal(hash(await readArtifact('build-info.json')), hash(buildBytes)); assert.equal(hash(await readArtifact('step2cam/step2cam_bg.wasm')), hash(wasmBytes));
assert.equal(hash(await readArtifact('step2cam/step2cam.js')), hash(bindingsBytes));
assert.equal(hash(await readFile(path.resolve(sampleBase, sample.source.url))), hash(stepBytes));
assert.equal(hash(await readFile(path.resolve(sampleBase, sample.source.analysisFixture))), hash(analysisBytes));
assert.equal(hash(await readFile(path.resolve(sampleBase, sample.source.meshFixture))), hash(meshBytes));
assert.equal(hash(model.canonicalJson(library)), inputLibraryHash); assert.equal(hash(model.canonicalJson(store.document.snapshots)), profileHash);
assert.equal(store.save(), savedBefore);
await replayExpectation.assertUnchanged();
const report = { passed: cases.every(item => item.passed), runtime: 'actual generated WASM/web bindings under Node; frozen source-bound extraction fixtures',
  replayContractId: contract.id, replayContractFixtureSha256: replayExpectation.fixtureSha256,
  artifactRoot: artifact, immutableSourceRoot: source, kernelSourceSha256: sourceBefore, wasmSha256: hash(wasmBytes), bindingsSha256: hash(bindingsBytes),
  engineBuildId: build.engine_build_id, projectModuleSha256: projectModuleBefore, buildInfoSha256: hash(buildBytes),
  sourceStepSha256: hash(stepBytes), analysisSha256: hash(analysisBytes), meshSha256: hash(meshBytes),
  inputLibrarySha256: inputLibraryHash, projectSnapshotsSha256: profileHash, projectFingerprint: store.fingerprint,
  jobFingerprint: job.jobFingerprint, taskFingerprint: task.taskFingerprint, resultFingerprint: baseline.resultFingerprint, postedNcSha256: ncSha256,
  capacity: { budgetBytes: archiveBudget, payloadBytes: metadata.payloadBytes, fullTimeline, interval: metadata.availableInterval,
    observedMotions: metadata.observedMotions, authoritativeMotions: metadata.authoritativeCompleted, checkpoints: metadata.checkpoints,
    truncated: metadata.truncated, reason: metadata.reason, nominalDurationSeconds: metadata.nominalDurationSeconds },
  timings: { ordinaryTaskMs: baselineMs, captureTaskMs: captureMs, seekSamples: seekCosts }, wasmMemorySamples,
  sourceProfileAndArtifactsUnchanged: true, exactOrdinaryAndCaptureResult: true, handleReleased: released, cases,
  limitations: ['No browser worker/lifecycle/UI claim is made by this Node probe.',
    'Remaining stock replays planned-source deltas with conservative lower/upper height bounds; this is not rounded posted-NC or arbitrary BRep residual replay.',
    'Nominal time excludes acceleration, tool changes, dwell and control time; modeled fixtures and explicit example stock do not establish physical machining acceptance.',
    '32MiB limits retained archive payload, not allocator overhead, WASM heap or active-query working memory. Larger jobs can expose only an explicitly available prefix.'] };
if (args.has('--output')) { const output = path.resolve(args.get('--output')); await mkdir(path.dirname(output), { recursive: true }); await writeFile(output, JSON.stringify(report, null, 2) + '\n'); }
console.log(JSON.stringify({ passed: report.passed, kernelSourceSha256: sourceBefore, wasmSha256: report.wasmSha256,
  postedNcSha256: ncSha256, capacity: report.capacity, cases: cases.map(item => ({ name: item.name, passed: item.passed, error: item.error })), output: args.get('--output') ?? null }, null, 2));
if (!report.passed) process.exitCode = 1;
