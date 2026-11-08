#!/usr/bin/env node
// Actual optional-WASM failed-generation diagnostic-event evidence under Node.
// Uses supported project inputs and normal create_job identity construction; no
// descriptor mutation, guard bypass, imported NC, or simulation_probe substitute.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile, readdir, writeFile, mkdir } from 'node:fs/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';
import path from 'node:path';

const checkout = fileURLToPath(new URL('../', import.meta.url));
const args = new Map();
for (let i = 2; i < process.argv.length; i += 2) {
  if (!['--artifact-root', '--source-root', '--output', '--initial-over-hole'].includes(process.argv[i]) || !process.argv[i + 1]) {
    throw new Error('Usage: check-wasm-failed-generation.mjs [--artifact-root SITE] [--source-root IMMUTABLE_SOURCE] [--output REPORT.json] [--initial-over-hole true|false]');
  }
  args.set(process.argv[i], process.argv[i + 1]);
}
const artifact = path.resolve(args.get('--artifact-root') ?? path.join(checkout, 'site'));
assert(!args.has('--initial-over-hole') || ['true', 'false'].includes(args.get('--initial-over-hole')), 'Expected --initial-over-hole true|false');
const initialOverHole = args.get('--initial-over-hole') === 'true';
const expectedCompleted = initialOverHole ? 0 : 1, expectedMotion = expectedCompleted + 1;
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
if (initialOverHole) library.tool_change_xy_mm = [97, 32];
const detected = JSON.parse(engine.create_job(JSON.stringify(analysis), JSON.stringify(mesh), JSON.stringify(library), '{}'));
const { store, bindings } = adapter.createDetectedProject({
  id: 'project-native-failed-generation-proof',
  source: { filename: sample.source.name, contentHash: `sha256:${sample.source.sha256}`, selectedPart: String(analysis.binding.part) },
  analysis, plan: detected.plan, library, sample,
});

const computeModuleBefore = await moduleFingerprint('compute');
assert.equal(computeModuleBefore, build.module_source_sha256?.compute, 'Compute modules differ from the build manifest');
const { bindSimulationCapture } = await import(pathToFileURL(path.join(artifact, 'compute/simulation-session.js')));

// Controlled fixture intent: a narrow, elevated obstruction beside the known
// source-bound 4.2 mm hole. Its cutter keep-out remains clear, but the real
// library holder overlaps it during descent. This tests independent assembly
// verification through ordinary supported project inputs, with all guards on.
const declaredFixture = { id: 'holder-contact-fixture', name: 'Controlled narrow holder obstruction', role: 'fixture',
  shape: { kind: 'box', size: [2, 2, 10] }, frame: { origin: [104, 32, 45],
    xAxis: [1, 0, 0], yAxis: [0, 1, 0], zAxis: [0, 0, 1] } };
store.transact('Select source hole and declare controlled holder-contact fixture', draft => {
  let selected = false;
  for (const operation of draft.operations) {
    const values = model.resolvedValues(operation);
    operation.enabled = !selected && values.kind === 'holes' && values.diameter === 4.2;
    if (operation.enabled) { selected = true; model.setOverride(operation, 'toolId', 'drill4.2'); }
  }
  assert(selected, 'Canonical source has no 4.2 mm hole');
  draft.setups[0].fixtures = [structuredClone(declaredFixture)];
});
const projectBefore = store.save();
const stamp = store.beginGeneration('node-native-failed-generation-request');
const plan = adapter.resolveDetectedPlan(store.document, bindings, stamp);
assert.equal(plan.setups.length, 1);
assert.equal(plan.setups[0].operations.length, 1);
assert.deepEqual(plan.setups[0].fixtures, [declaredFixture]);
assert.deepEqual(plan.setups[0].operations[0].centers, [[97, 32]]);
const resolvedLibrary = adapter.libraryFromProject(store.document);
const job = JSON.parse(engine.create_job(JSON.stringify(analysis), JSON.stringify(mesh), JSON.stringify(resolvedLibrary), JSON.stringify({ plan, stamp })));
assert.equal(job.tasks.length, 1);
const task = job.tasks[0], taskJSON = JSON.stringify(task);
assert.equal(task.stamp.engineBuildId, build.engine_build_id);
assert.equal(task.manifest.operations.length, 1);
assert.equal(task.manifest.operations[0].tool, 'drill4.2');
assert(task.manifest.operations[0].limits.avoid.length > 0, 'Normal fixture avoidance must remain enabled');
assert.equal(task.manifest.verification.scene.scene.bodies.length, 1);
const assembly = task.manifest.tools[0];
assert.equal(assembly.cutter.diameter_mm, 4.2);
assert.equal(assembly.stickout_mm, 52);
assert.equal(assembly.holders[0].radius_min_mm, 8);
assert.equal(assembly.holders[0].radius_max_mm, 8);
const cutterPlannerEdge = 97 + assembly.cutter.diameter_mm / 2 + library.fixture_clearance_mm;
const fixtureNearestEdge = declaredFixture.frame.origin[0] - declaredFixture.shape.size[0] / 2;
assert(cutterPlannerEdge < fixtureNearestEdge, 'Fixture must clear the actual cutter plus planner clearance');
assert(97 + assembly.holders[0].radius_min_mm > fixtureNearestEdge, 'Fixture must overlap the actual holder footprint');
const taskBefore = hash(taskJSON);
const baseline = JSON.parse(engine.run_task(taskJSON));
assert.equal(baseline.status, 'refused', baseline.error);
assert.equal(baseline.program, null);
assert.equal(baseline.export.eligible, false);
assert.equal(baseline.operationOutcomes.length, 1);
const outcome = baseline.operationOutcomes[0];
assert.equal(outcome.status, 'refused');
assert.equal(outcome.obstruction.kind, 'motion');
assert.equal(outcome.obstruction.report.status, 'violation');

const context = { jobFingerprint: job.jobFingerprint, attemptId: 'node-native-failed-generation-attempt' };
const archiveBudget = 32 * 1024 * 1024;
const captured = JSON.parse(engine.run_task_stream(taskJSON, JSON.stringify(context), JSON.stringify({
  maxPreviewBytes: 0, simulation: { maxBytes: archiveBudget },
}), () => assert.fail('Display preview is disabled in this focused native-event proof')));
assert.deepEqual(captured.result, baseline, 'Capture changed the exact authoritative refusal');
assert(captured.simulation?.available, captured.simulation?.reason);
const handle = captured.simulation.handle, metadata = captured.simulation.metadata;
let evidence;
try {
  assert.equal(metadata.events.length, 1);
  assert.equal(metadata.eventsTruncated, false);
  assert.equal(metadata.truncated, false);
  assert.equal(metadata.exportAuthority, false);
  assert.equal(metadata.provisional, true);
  assert.equal(metadata.trialHistory, true);
  assert.equal(metadata.finalStatus, 'refused');
  assert.equal(metadata.authoritativeCompleted, 0);
  assert.equal(metadata.availableCompleted, expectedCompleted);
  assert.equal(metadata.observedMotions, expectedCompleted);
  const event = metadata.events[0];
  assert.equal(event.motionId, String(expectedMotion));
  assert.equal(event.beforeCompleted, expectedCompleted);
  assert.equal(event.reconstructible, true);
  assert.equal(event.provisional, true);
  assert.equal(event.exportAuthority, false);
  assert.equal(event.operationId, outcome.id);
  assert.equal(event.toolId, 'drill4.2');
  assert.equal(event.motion.id, expectedMotion);
  assert.equal(event.motion.operation, event.operationId);
  assert.equal(event.motion.tool, event.toolId);
  assert.equal(event.motion.kind, 'plunge');
  assert.deepEqual(event.motion.curve, { kind: 'line', start: [97, 32, 52], end: [97, 32, -2.5] });
  assert.deepEqual(event.check, outcome.obstruction, 'Event must retain the actual native refusal check');
  assert.equal(event.check.report.motion_id, expectedMotion);
  assert.equal(event.check.report.tool, event.toolId);
  assert.equal(event.check.report.operation, event.operationId);
  assert.equal(event.check.report.stats.budget_exhausted, false);
  assert.equal(event.check.report.stats.findings_truncated, false);
  const finding = event.check.report.findings.find(item => item.object_id === declaredFixture.id);
  assert(finding);
  assert.equal(finding.kind, 'fixture_contact');
  assert.equal(finding.part, 'holder');
  assert.equal(finding.status, 'violation');
  assert.equal(finding.holder_section, 0);
  assert(finding.witness && finding.witness.margin_lower_mm > 0);
  assert(finding.fraction_interval[0] <= finding.witness.fraction && finding.witness.fraction <= finding.fraction_interval[1]);
  assert(finding.witness.fraction > 0 && finding.witness.fraction < 1);
  const interpolated = event.motion.curve.start.map((start, index) => start + finding.witness.fraction * (event.motion.curve.end[index] - start));
  assert(interpolated.every((value, index) => Math.abs(value - finding.witness.tip_mm[index]) < 1e-9));
  const contactZ = finding.witness.tip_mm[2] + finding.witness.section_height_mm;
  assert(contactZ > 40 && contactZ < 50, 'Actual holder witness must intersect the declared fixture Z interval');
  assert.equal(event.check.stock_contact.status, 'clear', 'Ordinary cutting stock contact must not be relabeled as this fixture failure');
  assert.equal(event.check.stock_contact.findings.length, 0);

  const bound = await bindSimulationCapture({ task, taskResult: captured.result, simulation: captured.simulation,
    transportTaskId: context.attemptId, jobFingerprint: job.jobFingerprint, maxBytes: archiveBudget });
  assert.equal(bound.available, true);
  assert.deepEqual(bound.metadata.events, metadata.events, 'Existing compute binding must preserve failed native events');
  const expectedBinding = { stamp: task.stamp, taskFingerprint: task.taskFingerprint, setup: task.setup,
    sourceBinding: task.sourceBinding, stockId: task.stockId, resultFingerprint: baseline.resultFingerprint,
    postedNcSha256: null, basis: 'planned_source_motion', postedRoundedReplay: false,
    jobFingerprint: job.jobFingerprint, attemptId: context.attemptId, handle };
  assert.deepEqual(metadata.binding, expectedBinding);
  assert.equal(bound.artifact.postedNcSha256, null, 'No NC identity may be invented for a refused task');
  assert.equal(bound.artifact.resultFingerprint, baseline.resultFingerprint);
  const before = JSON.parse(engine.simulation_snapshot(handle, event.beforeCompleted, 0));
  const original = JSON.parse(engine.simulation_snapshot(handle, 0, 0));
  const timeline = JSON.parse(engine.simulation_timeline(handle, 0, 256));
  assert.deepEqual(before.binding, expectedBinding);
  assert.deepEqual(timeline.binding, expectedBinding);
  assert.equal(timeline.frames.length, expectedCompleted);
  assert(timeline.frames.every(frame => frame.motionId !== event.motionId), 'Rejected motion must not become a retained committed frame');
  if (!initialOverHole) assert.equal(timeline.frames[0].motionId, '1');
  else assert.equal(metadata.nominalDurationSeconds, null);
  assert.equal(before.cursor.completed, event.beforeCompleted);
  assert.equal(before.cursor.fraction, 0);
  assert.deepEqual(before.tool.tipMm, event.motion.curve.start);
  assert.equal(before.belongsToGeneratedSourcePrefix, initialOverHole, 'Only the zero-motion original stock is within the empty authoritative prefix');
  assert.equal(before.provisional, true);
  assert.equal(before.trialHistory, true);
  assert.equal(before.exportAuthority, false);
  assert.equal(original.belongsToGeneratedSourcePrefix, true);
  for (const field of ['stockVolume', 'lowerMm', 'upperMm']) assert.deepEqual(before[field], original[field]);
  assert.throws(() => engine.simulation_snapshot(handle, event.beforeCompleted, finding.witness.fraction), /next partial motion is unavailable/);
  assert.throws(() => engine.simulation_snapshot(handle, expectedCompleted + 1, 0), /cursor unavailable/);
  assert.deepEqual(JSON.parse(engine.simulation_snapshot(handle, expectedCompleted, 0)), before, 'Diagnostic selection must not mutate retained stock');
  const combined = JSON.parse(engine.finish_job(JSON.stringify(job), JSON.stringify([captured.result])));
  assert.equal(combined.export.eligible, false);
  assert.equal(combined.status, 'refused');
  assert.equal(Object.keys(combined.programs).length, 0, 'Rejected motion must not appear in posted NC');
  assert.deepEqual(task, JSON.parse(taskJSON));
  assert.equal(hash(taskJSON), taskBefore);
  assert.equal(store.save(), projectBefore, 'Proof must not alter the authored project after generation begins');
  evidence = { initialOverHole, declaredToolChangeXYMm: resolvedLibrary.tool_change_xy_mm ?? null, declaredFixture, setup: { id: task.setup, rotation: plan.setups[0].rotation,
      originModel: plan.setups[0].origin_model, stock: plan.setups[0].stock },
    sceneIntent: 'Controlled nominal holder-contact fixture, authored through ordinary supported project fixture inputs; library tool dimensions and all planner/continuous verification guards preserved.',
    cutterAndHolder: { cutterDiameterMm: assembly.cutter.diameter_mm, plannerClearanceMm: library.fixture_clearance_mm,
      cutterPlusPlannerEdgeX: cutterPlannerEdge, nearestFixtureEdgeX: fixtureNearestEdge,
      holderRadiusMm: assembly.holders[0].radius_min_mm, holderStickoutMm: assembly.stickout_mm,
      witnessContactZMm: contactZ },
    event, metadata, boundArtifact: bound.artifact, taskStamp: task.stamp, taskFingerprint: task.taskFingerprint,
    resultFingerprint: baseline.resultFingerprint, jobFingerprint: job.jobFingerprint,
    postedNcSha256: null, taskInputSha256: taskBefore, authoredProjectSha256: hash(projectBefore),
    actualTaskInput: task, actualGenerationPlan: plan, finalStatus: baseline.status, export: baseline.export,
    cursor: { beforeCompleted: before.cursor.completed, reconstructible: true, availableCompleted: metadata.availableCompleted,
      authoritativeCompleted: metadata.authoritativeCompleted, trialHistory: true, rejectedMotionRetained: false,
      witnessPartialNativeSeekRejected: true, cursorAfterRejectedMotionRejected: true, preEventTipMm: before.tool.tipMm,
      stockUnchanged: true, preEventSnapshotSha256: hash(JSON.stringify(before)), timeline: timeline.frames },
    existingComputeBindingPreservedEvents: true, ordinaryAndStreamingResultsExactlyEqual: true,
    emptyTimelineWithRetainedDiagnostic: initialOverHole, preEventStockCursorKnown: true, postedPrograms: Object.keys(combined.programs), sourceAndArtifactsUnchanged: true };
} finally {
  assert.equal(engine.simulation_release(handle), true);
  assert.equal(engine.simulation_release(handle), false);
  assert.throws(() => engine.simulation_snapshot(handle, 0, 0), /released|stale/);
}
assert.equal(await sourceFingerprint(), sourceBefore);
assert.equal(hash(await readArtifact('build-info.json')), hash(buildBytes));
assert.equal(hash(await readArtifact('step2cam/step2cam_bg.wasm')), hash(wasmBytes));
assert.equal(hash(await readArtifact('step2cam/step2cam.js')), hash(bindingBytes));
assert.equal(await moduleFingerprint('project'), projectModuleBefore);
assert.equal(await moduleFingerprint('compute'), computeModuleBefore);
for (const [name, before] of Object.entries(assetHashes)) assert.equal(hash(await readArtifact(name)), before);
assert.equal(hash(await readFile(path.resolve(sampleBase, sample.source.url))), hash(stepBytes));
assert.equal(hash(await readFile(path.resolve(sampleBase, sample.source.analysisFixture))), hash(analysisBytes));
assert.equal(hash(await readFile(path.resolve(sampleBase, sample.source.meshFixture))), hash(meshBytes));
const report = { passed: true, runtime: 'Actual held generated WASM/web bindings under Node, with normal project fixture inputs',
  validationScriptSha256: hash(await readFile(fileURLToPath(import.meta.url))),
  artifactRoot: artifact, immutableSourceRoot: source, kernelSourceSha256: sourceBefore,
  wasmSha256: hash(wasmBytes), bindingsSha256: hash(bindingBytes), buildInfoSha256: hash(buildBytes), engineBuildId: build.engine_build_id,
  projectModuleSha256: projectModuleBefore, computeModuleSha256: computeModuleBefore, sampleAndLibrarySha256: assetHashes,
  sourceStepSha256: hash(stepBytes), analysisSha256: hash(analysisBytes), meshSha256: hash(meshBytes),
  evidence, cleanup: { nativeHandleReleased: true, staleQueryRejected: true },
  limitations: ['Node endpoint and existing compute binding evidence; browser delivery and UI diagnostic selection remain separate acceptance gates.',
    'The rejected motion is retained as event geometry only. Native partial-stock replay cannot seek into an uncommitted rejected motion; the reconstructible cursor is beforeCompleted at fraction zero.',
    'Declared nominal fixture geometry and library assembly dimensions do not establish physical machining safety or controller execution.',
    'No protected target was configured. This holder fixture finding establishes no target gouging or remaining-material claim.'] };
const output = path.resolve(args.get('--output') ?? `/private/tmp/chipwise-native-failed-generation-event${initialOverHole ? '-zero-frame' : ''}-proof-267cfc35.json`);
await mkdir(path.dirname(output), { recursive: true });
await writeFile(output, `${JSON.stringify(report, null, 2)}\n`);
console.log(JSON.stringify({ passed: report.passed, output, kernelSourceSha256: sourceBefore, wasmSha256: report.wasmSha256,
  resultFingerprint: evidence.resultFingerprint, event: evidence.event.id, motion: evidence.event.motionId,
  status: evidence.finalStatus, fixture: evidence.event.check.report.findings[0].object_id,
  part: evidence.event.check.report.findings[0].part, cursor: evidence.cursor.beforeCompleted,
  nativeHandleReleased: true }, null, 2));
