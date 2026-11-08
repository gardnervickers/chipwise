#!/usr/bin/env node
// Planned-source immediate display pose versus actual native archive queries.
// This does not validate recorded posted-NC gap interpolation or browser UI.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile, readdir, writeFile, mkdir } from 'node:fs/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';
import path from 'node:path';
import { selectReplayContract, assertReplayInputs, assertReplayProgram, assertReplayTimeline, assertReplayFinalStock } from './retained-replay-contract.mjs';

const checkout = fileURLToPath(new URL('../', import.meta.url)), args = new Map();
for (let i = 2; i < process.argv.length; i += 2) {
  if (!['--artifact-root', '--source-root', '--helper-file', '--output'].includes(process.argv[i]) || !process.argv[i + 1]) throw new Error('Usage: check-wasm-immediate-pose.mjs [--artifact-root SITE] [--source-root SOURCE] [--helper-file MODULE] [--output REPORT.json]');
  args.set(process.argv[i], process.argv[i + 1]);
}
const artifactRoot = path.resolve(args.get('--artifact-root') ?? path.join(checkout, '.cache/browser-builds/streaming-final-candidate'));
const helperFile = path.resolve(args.get('--helper-file') ?? path.join(checkout, 'packages/browser-compute/operation-timeline.js'));
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const readArtifact = name => readFile(path.join(artifactRoot, name));
const jsonArtifact = async name => JSON.parse(await readArtifact(name));
const buildBytes = await readArtifact('build-info.json'), build = JSON.parse(buildBytes);
const replayExpectation = await selectReplayContract(build), { contract, workload } = replayExpectation;
const source = path.resolve(args.get('--source-root') ?? path.resolve(checkout, build.source_snapshot ?? ''));
async function filesBelow(root, name) {
  return (await Promise.all((await readdir(path.join(root, name), { withFileTypes: true })).map(entry => {
    const child = `${name}/${entry.name}`; return entry.isDirectory() ? filesBelow(root, child) : entry.isFile() ? [child] : [];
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
  for (const full of (await filesBelow(artifactRoot, name)).filter(full => !full.split('/').includes('node_modules') && !path.basename(full).includes('.test.')).sort()) {
    digest.update(full.slice(name.length + 1)); digest.update('\0'); digest.update(await readArtifact(full)); digest.update('\0');
  }
  return digest.digest('hex');
}
const sourceBefore = await sourceFingerprint(), projectBefore = await moduleFingerprint('project');
assert(build.compute_artifacts && build.features.includes('provisional-streaming'));
assert.equal(sourceBefore, build.kernel_source_sha256); assert.equal(projectBefore, build.module_source_sha256.project);
const [wasmBytes, bindingsBytes, helperBytes, protocolBytes] = await Promise.all([
  readArtifact('step2cam/step2cam_bg.wasm'), readArtifact('step2cam/step2cam.js'), readFile(helperFile), readFile(path.join(path.dirname(helperFile), 'protocol.js')),
]);
assert.equal(hash(wasmBytes), build.wasm_sha256); assert.equal(hash(bindingsBytes), build.bindings_sha256);
const helper = await import(pathToFileURL(helperFile));
const engine = await import(pathToFileURL(path.join(artifactRoot, 'step2cam/step2cam.js'))); engine.initSync({ module: wasmBytes });
const model = await import(pathToFileURL(path.join(artifactRoot, 'project/index.js')));
const adapter = await import(pathToFileURL(path.join(artifactRoot, 'project/detector-adapter.js')));
const sampleBytes = await readArtifact('samples/vise-plate.json'), sample = JSON.parse(sampleBytes), sampleBase = path.join(artifactRoot, 'samples');
const [analysisBytes, meshBytes, stepBytes, libraryBytes] = await Promise.all([
  readFile(path.resolve(sampleBase, sample.source.analysisFixture)), readFile(path.resolve(sampleBase, sample.source.meshFixture)),
  readFile(path.resolve(sampleBase, sample.source.url)), readArtifact('tools.json'),
]);
const analysis = JSON.parse(analysisBytes), mesh = JSON.parse(meshBytes), library = JSON.parse(libraryBytes);
assert.equal(hash(stepBytes), sample.source.sha256); assert.equal(analysis.binding.source_sha256, sample.source.sha256); assert.deepEqual(analysis.binding, mesh.binding);
library.fixture_clearance_mm = sample.fixture_clearance_mm;
const detected = JSON.parse(engine.create_job(JSON.stringify(analysis), JSON.stringify(mesh), JSON.stringify(library), '{}'));
const { store, bindings } = adapter.createDetectedProject({ id: 'project-immediate-pose-native-differential', source: { filename: sample.source.name,
  contentHash: `sha256:${sample.source.sha256}`, selectedPart: String(analysis.binding.part) }, analysis, plan: detected.plan, library, sample });
store.transact('Canonical facing correction', draft => { for (const op of draft.operations) if (model.resolvedValues(op).kind === 'facing') model.setOverride(op, 'toolId', 'em6'); });
const saved = store.save(), profileHash = hash(model.canonicalJson(store.document.snapshots));
const handles = new Set(), cases = []; let queries = 0, maxTipErrorMm = 0, maxModelTipErrorMm = 0, maxTimeErrorSeconds = 0;
function prepare(projectStore, label) {
  const stamp = projectStore.beginGeneration(label), plan = adapter.resolveDetectedPlan(projectStore.document, bindings, stamp);
  const job = JSON.parse(engine.create_job(JSON.stringify(analysis), JSON.stringify(mesh), JSON.stringify(adapter.libraryFromProject(projectStore.document)), JSON.stringify({ plan, stamp })));
  assert.equal(job.tasks.length, 1); return { job, task: job.tasks[0], plan };
}
function capture(prepared, label, simulation = {}) {
  const result = JSON.parse(engine.run_task_stream(JSON.stringify(prepared.task), JSON.stringify({ jobFingerprint: prepared.job.jobFingerprint, attemptId: label }),
    JSON.stringify({ maxPreviewBytes: 0, simulation }), () => assert.fail('Preview is disabled')));
  assert.equal(result.result.status, 'complete', result.result.error); assert(result.simulation.available, result.simulation.reason);
  handles.add(result.simulation.handle);
  const task = prepared.task, metadata = result.simulation.metadata;
  assert.equal(task.stamp.engineBuildId, build.engine_build_id);
  assert.equal(metadata.binding.taskFingerprint, task.taskFingerprint); assert.deepEqual(metadata.binding.stamp, task.stamp);
  assert.equal(metadata.binding.resultFingerprint, result.result.resultFingerprint); assert.equal(metadata.binding.postedNcSha256, hash(result.result.program.nc));
  const artifact = { archiveId: `${label}:${result.simulation.handle}`, taskId: task.id, timelineBasis: 'planned_source_motion', taskFingerprint: task.taskFingerprint,
    resultFingerprint: result.result.resultFingerprint, postedNcSha256: hash(result.result.program.nc), setupId: task.setup, stamp: structuredClone(task.stamp) };
  return { prepared, result, handle: result.simulation.handle, artifact, metadata,
    setupTransform: { originModel: structuredClone(task.stockProvenance.originModel), rotation: structuredClone(task.stockProvenance.rotation) },
    toolAssemblies: structuredClone(task.manifest.tools), frames: [], pageBytes: 0 };
}
async function load(capture) {
  const client = { simulation: { tasks: [{ ...capture, available: true, taskId: capture.prepared.task.id }] }, async simulationTimeline(taskId, start, limit) {
    assert.equal(taskId, capture.prepared.task.id);
    const page = JSON.parse(engine.simulation_timeline(capture.handle, start, limit));
    assert.deepEqual(page.binding, capture.metadata.binding);
    capture.pageBytes += Buffer.byteLength(JSON.stringify(page)); capture.frames.push(...page.frames); return page;
  } };
  return helper.loadOperationTimeline(client, capture.prepared.task.id);
}
function native(capture, cursor) {
  queries++; assert(queries <= 65, 'Keep the actual native pose query set bounded');
  const result = JSON.parse(engine.simulation_snapshot(capture.handle, cursor.completed, cursor.fraction));
  assert.deepEqual(result.binding, capture.metadata.binding); assert.equal(result.exportAuthority, false); return result;
}
function near(actual, expected, label) {
  assert.equal(actual.length, expected.length);
  let maximum = 0;
  for (let i = 0; i < actual.length; i++) { const error = Math.abs(actual[i] - expected[i]); maximum = Math.max(maximum, error); assert(error <= 1e-9, `${label}: ${actual} differs from ${expected} by ${error}`); }
  return maximum;
}
function modelPoint(point, transform) { return transform.originModel.map((origin, column) => origin + point.reduce((sum, value, row) => sum + transform.rotation[row][column] * value, 0)); }
function compare(capture, timeline, cursor) {
  const actual = native(capture, cursor), pose = timeline.sample(cursor), motion = actual.tool.sourceMotion;
  if (cursor.completed === contract.motions && cursor.fraction === 0) assertReplayFinalStock(contract, actual, model.canonicalJson);
  maxTipErrorMm = Math.max(maxTipErrorMm, near(pose.tipMm, actual.tool.tipMm, 'setup-mm tip'));
  assert.deepEqual(pose.assembly, actual.tool.assembly); assert.equal(pose.toolId, motion.tool); assert.equal(pose.motionId, motion.id); assert.equal(pose.operationId, motion.operation);
  assert.equal(pose.coordinateSpace, 'setup-mm'); assert.equal(pose.basis, 'planned_source_motion');
  assert.equal(pose.exportAuthority, false); assert.equal(pose.stockReplayed, false);
  assert.deepEqual(pose.setupTransform, capture.setupTransform); assert.deepEqual(pose.artifact.stamp, actual.binding.stamp);
  const active = cursor.fraction > 0 ? cursor.completed : Math.max(0, cursor.completed - 1);
  assert.deepEqual(timeline.frames[active].curve, motion.curve); assert.equal(timeline.frames[active].toolId, motion.tool);
  const incoming = cursor.fraction === 0 && cursor.completed < timeline.frames.length ? timeline.frames[cursor.completed].operationId : null;
  assert.equal(pose.incomingOperationId, incoming);
  maxModelTipErrorMm = Math.max(maxModelTipErrorMm, near(modelPoint(pose.tipMm, pose.setupTransform), modelPoint(actual.tool.tipMm, capture.setupTransform), 'model-mm tip'));
  // Both are the native three-axis setup +Z convention. The archive/helper do
  // not carry independent time-varying orientation or physical ATC poses.
  assert.deepEqual(pose.setupTransform.rotation[2], capture.prepared.plan.setups[0].frame.zAxis);
  assert.equal(pose.provisional, actual.provisional); assert.equal(pose.trialHistory, actual.trialHistory);
  if (actual.nominalTimeSeconds === null) assert.equal(pose.nominalTimeSeconds, null, 'Unknown nominal time must remain null');
  else { assert.notEqual(pose.nominalTimeSeconds, null, `Known native time at ${JSON.stringify(cursor)} was discarded`);
    const error = Math.abs(pose.nominalTimeSeconds - actual.nominalTimeSeconds); assert(error <= 1e-9, 'Nominal time differs'); maxTimeErrorSeconds = Math.max(maxTimeErrorSeconds, error); }
  return { cursor, motionId: pose.motionId, operationId: pose.operationId, toolId: pose.toolId, tipMm: pose.tipMm, nominalTimeSeconds: pose.nominalTimeSeconds };
}
async function check(name, action) { try { cases.push({ name, passed: true, evidence: await action() }); } catch (error) { cases.push({ name, passed: false, error: error.message.slice(0, 4096) }); } }
function release(capture) { assert.equal(engine.simulation_release(capture.handle), true); handles.delete(capture.handle); }
let full, timeline;
try {
  const prepared = prepare(store, 'immediate-pose-full-source'); full = capture(prepared, 'immediate-pose-full-attempt');
  assertReplayInputs(workload, { sampleBytes, stepBytes, libraryBytes, task: prepared.task });
  assertReplayProgram(contract, full.result.result.program, prepared.plan, prepared.task);
  assert.equal(full.metadata.availableCompleted, contract.motions); assert.equal(full.metadata.truncated, false);
  await check('actual full source timeline and native tool assemblies fit the 8MiB immediate display budget', async () => {
    timeline = await load(full);
    const bytes = Buffer.byteLength(JSON.stringify({ artifact: full.artifact, metadata: full.metadata, setupTransform: full.setupTransform, toolAssemblies: full.toolAssemblies, frames: timeline.frames }));
    assert(bytes <= 8 * 1024 * 1024); assert(full.pageBytes <= 8 * 1024 * 1024); assert.equal(timeline.frames.length, contract.motions);
    assertReplayTimeline(contract, timeline.frames, full.result.result.program.operations, model.canonicalJson);
    assert.deepEqual(timeline.toolAssemblies, prepared.task.manifest.tools); assert.equal(timeline.operationRanges.length, 5);
    return { motions: contract.motions, operations: 5, serializedInputBytes: bytes, nativePagesBytes: full.pageBytes, maxBytes: 8 * 1024 * 1024,
      curveKinds: [...new Set(timeline.frames.map(frame => frame.curve.kind))], planes: [...new Set(timeline.frames.map(frame => frame.curve.plane).filter(Boolean))] };
  });
  assert(timeline, 'Native immediate timeline is required for remaining checks');
  const samples = new Map(), add = (completed, fraction) => samples.set(`${completed}:${fraction}`, { completed, fraction });
  for (const range of full.result.result.program.operations) { add(range.start, 0); add(Math.floor((range.start + range.end - 1) / 2), 0.5); add(range.end, 0); add(range.end - 1, 1); }
  for (const kind of new Set(timeline.frames.map(frame => frame.curve.kind))) {
    const index = timeline.frames.findIndex(frame => frame.curve.kind === kind);
    for (const fraction of [0, 0.25, 0.5, 0.75, 1]) add(index, fraction);
  }
  assert(samples.size <= 36);
  await check('immediate setup/model tip, tool assembly, source frame and time match native at operation and curve samples', () => {
    const comparisons = [];
    for (const cursor of samples.values()) {
      comparisons.push(compare(full, timeline, cursor));
      if (cursor.fraction > 0) maxTipErrorMm = Math.max(maxTipErrorMm, near(helper.nativeCurvePosition(timeline.frames[cursor.completed].curve, cursor.fraction), native(full, cursor).tool.tipMm, 'direct prepared-curve tip'));
    }
    return { comparisons, constantToolAxisSetup: [0, 0, 1], constantToolAxisModel: full.setupTransform.rotation[2], setupTransform: full.setupTransform,
      transformEquation: 'p_model = originModel + transpose(rotation) * p_setup', independentTimeVaryingAxisAvailable: false };
  });
  await check('reverse exact endpoints and tool-change boundaries never borrow an incoming tool point or invent an ATC bridge', () => {
    const boundaryRows = [];
    for (const range of [...full.result.result.program.operations].reverse()) {
      const boundary = compare(full, timeline, { completed: range.start, fraction: 0 });
      const next = timeline.frames[range.start], previous = range.start ? timeline.frames[range.start - 1] : null;
      assert.deepEqual(helper.nativeCurvePosition(next.curve, 0), next.curve.start);
      assert.deepEqual(helper.nativeCurvePosition(next.curve, 1), next.curve.end);
      if (previous) { assert.equal(boundary.toolId, previous.toolId); assert.deepEqual(boundary.tipMm, previous.curve.end); }
      const gapMm = previous ? Math.hypot(...next.curve.start.map((value, axis) => value - previous.curve.end[axis])) : 0;
      boundaryRows.push({ completed: range.start, committedToolId: boundary.toolId, incomingToolId: next.toolId, incomingOperationId: next.operationId,
        nextStartGapMm: gapMm, physicalToolChangeTrajectory: 'not_available_not_interpolated' });
    }
    return { boundaries: boundaryRows, final: compare(full, timeline, { completed: contract.motions, fraction: 0 }) };
  });
  await check('real truncated archive and invalid cursors remain explicitly unavailable', async () => {
    const prefix = capture(prepared, 'immediate-pose-prefix-attempt', { maxFrames: 64 });
    try {
      assert.equal(prefix.metadata.truncated, true); assert.equal(prefix.metadata.availableCompleted, 64);
      const partial = await load(prefix); compare(prefix, partial, { completed: 64, fraction: 0 });
      for (const cursor of [{ completed: 65, fraction: 0 }, { completed: 64, fraction: 0.5 }]) {
        assert.throws(() => partial.sample(cursor), { code: 'SIMULATION_UNAVAILABLE' });
        assert.throws(() => engine.simulation_snapshot(prefix.handle, cursor.completed, cursor.fraction), /unavailable/);
      }
      assert.throws(() => timeline.sample({ completed: contract.motions + 1, fraction: 0 }), { code: 'SIMULATION_UNAVAILABLE' });
      assert.throws(() => timeline.cursorForOperation('foreign-operation', 0.5), { code: 'INVALID_SIMULATION_TIMELINE' });
      assert.throws(() => helper.createOperationTimeline({ ...prefix, frames: full.frames }), { code: 'INVALID_SIMULATION_TIMELINE' });
      return { retainedInterval: partial.availableInterval, truncated: partial.metadata.truncated, reason: partial.metadata.reason,
        beyondPrefix: 'SIMULATION_UNAVAILABLE', foreignOperation: 'INVALID_SIMULATION_TIMELINE' };
    } finally { release(prefix); }
  });
  await check('actual profile without rapid speed preserves known endpoints and unknown nominal timing', async () => {
    const untimedStore = model.ProjectStore.open(store.save());
    untimedStore.transact('Remove declared nominal rapid speed for timing availability proof', draft => { delete draft.snapshots.profiles.find(profile => profile.id === 'cam-library').values.machine.rapid_mm_min; });
    const unknownPrepared = prepare(untimedStore, 'immediate-pose-unknown-time'), unknown = capture(unknownPrepared, 'immediate-pose-unknown-time-attempt');
    try {
      assert.equal(hash(unknown.result.result.program.nc), hash(full.result.result.program.nc));
      assert.equal(unknown.metadata.nominalDurationSeconds, null);
      const untimed = await load(unknown); assert.equal(untimed.nominalDurationSeconds, null);
      assert.throws(() => untimed.cursorForNominalTime(0), { code: 'SIMULATION_TIME_UNAVAILABLE' });
      assert.throws(() => engine.simulation_snapshot_time(unknown.handle, 0), /time unavailable|without declared rapid/);
      const comparisons = [];
      for (const cursor of [{ completed: 0, fraction: 0 }, { completed: 0, fraction: 0.5 }, { completed: 1, fraction: 0 }, { completed: Math.floor(contract.motions / 2), fraction: 0.5 }, { completed: contract.motions, fraction: 0 }]) comparisons.push(compare(unknown, untimed, cursor));
      return { comparisons, nominalTimeUnavailable: true, nominalTimeLookup: 'SIMULATION_TIME_UNAVAILABLE',
        separateProfileSnapshotsSha256: hash(model.canonicalJson(untimedStore.document.snapshots)), sameCheckedNc: true };
    } finally { release(unknown); }
  });
} finally { for (const handle of handles) assert.equal(engine.simulation_release(handle), true); }
assert.equal(hash(await readFile(helperFile)), hash(helperBytes)); assert.equal(hash(await readFile(path.join(path.dirname(helperFile), 'protocol.js'))), hash(protocolBytes));
assert.equal(await sourceFingerprint(), sourceBefore); assert.equal(await moduleFingerprint('project'), projectBefore);
assert.equal(hash(await readArtifact('build-info.json')), hash(buildBytes)); assert.equal(hash(await readArtifact('step2cam/step2cam_bg.wasm')), hash(wasmBytes)); assert.equal(hash(await readArtifact('step2cam/step2cam.js')), hash(bindingsBytes));
assert.equal(hash(await readArtifact('samples/vise-plate.json')), hash(sampleBytes)); assert.equal(hash(await readArtifact('tools.json')), hash(libraryBytes));
assert.equal(hash(await readFile(path.resolve(sampleBase, sample.source.url))), hash(stepBytes)); assert.equal(hash(await readFile(path.resolve(sampleBase, sample.source.analysisFixture))), hash(analysisBytes)); assert.equal(hash(await readFile(path.resolve(sampleBase, sample.source.meshFixture))), hash(meshBytes));
assert.equal(store.save(), saved); assert.equal(hash(model.canonicalJson(store.document.snapshots)), profileHash);
await replayExpectation.assertUnchanged();
const report = { passed: cases.every(item => item.passed), artifactRoot, immutableSourceRoot: source, kernelSourceSha256: sourceBefore,
  replayContractId: contract.id, replayContractFixtureSha256: replayExpectation.fixtureSha256,
  wasmSha256: hash(wasmBytes), bindingsSha256: hash(bindingsBytes), engineBuildId: build.engine_build_id, projectModuleSha256: projectBefore,
  helperFile, helperSha256: hash(helperBytes), protocolSha256: hash(protocolBytes), sourceStepSha256: hash(stepBytes), profileSnapshotsSha256: profileHash,
  jobFingerprint: full.prepared.job.jobFingerprint, taskFingerprint: full.prepared.task.taskFingerprint, resultFingerprint: full.result.result.resultFingerprint,
  postedNcSha256: hash(full.result.result.program.nc), nativeSnapshotQueries: queries, maxTipErrorMm, maxModelTipErrorMm, maxTimeErrorSeconds,
  tolerance: { coordinateAbsoluteMm: 1e-9, nominalTimeAbsoluteSeconds: 1e-9, categoricalFields: 'exact' }, cases,
  sourceHelperProfileAndArtifactsUnchanged: true, archiveHandlesReleased: true,
  scope: 'actual reviewed source/artifact contract native planned-source timeline versus immediate planned-source helper; work coordinates and captured model transform explicit',
  limitations: ['This does not validate older recorded posted-NC/parsed geometry timelines, which have distinct gap and tool-attribution semantics.',
    'Fixed three-axis setup+Z is the native convention; neither API emits independent orientation interpolation or a physical M6/controller bridge.',
    'Immediate pose does not replay stock, certify collisions or authorize export. Native stock snapshots remain separate.',
    'Nominal feed/rapid timing excludes ATC, dwell, acceleration and control time. Node execution is not browser lifecycle or UI proof.'] };
if (args.has('--output')) { const output = path.resolve(args.get('--output')); await mkdir(path.dirname(output), { recursive: true }); await writeFile(output, JSON.stringify(report, null, 2) + '\n'); }
console.log(JSON.stringify({ passed: report.passed, helperSha256: report.helperSha256, wasmSha256: report.wasmSha256, nativeSnapshotQueries: queries,
  maxTipErrorMm, maxModelTipErrorMm, maxTimeErrorSeconds, cases: cases.map(item => ({ name: item.name, passed: item.passed, error: item.error })), output: args.get('--output') }, null, 2));
if (!report.passed) process.exitCode = 1;
