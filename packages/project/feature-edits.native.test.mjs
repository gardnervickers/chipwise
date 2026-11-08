// Opt-in focused evidence using immutable built WASM, not a mocked planner or
// browser. Frozen extraction fixtures are SHA-bound to the real STEP bytes.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';
import path from 'node:path';
import { createFeatureCatalog } from '../features/index.js';
import { createDetectedProject, libraryFromProject, resolveDetectedPlan } from './detector-adapter.js';
import { createFeatureEdits } from './feature-edits.js';
import { effectiveValue, setOverride } from './index.js';

const artifactRoot = process.env.CHIPWISE_FEATURE_ARTIFACT;
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const checkout = fileURLToPath(new URL('../../', import.meta.url));

test('feature commands reach actual WASM checks, preserve unresolved edits and round-trip exact NC', { skip: !artifactRoot && 'Set CHIPWISE_FEATURE_ARTIFACT to an immutable browser build' }, async t => {
  const site = path.resolve(artifactRoot);
  const json = async name => JSON.parse(await readFile(path.join(site, name)));
  const build = await json('build-info.json');
  assert.equal(build.compute_artifacts, true);
  const [wasmBytes, bindingsBytes] = await Promise.all([readFile(path.join(site, 'step2cam/step2cam_bg.wasm')), readFile(path.join(site, 'step2cam/step2cam.js'))]);
  assert.equal(hash(wasmBytes), build.wasm_sha256); assert.equal(hash(bindingsBytes), build.bindings_sha256);
  // Current domain utility is tested against the same frozen base model and
  // adapter that the artifact uses. No artifact files are changed by this test.
  for (const name of ['index.js', 'detector-adapter.js']) assert.equal(hash(await readFile(path.join(checkout, 'packages/project', name))), hash(await readFile(path.join(site, 'project', name))));
  const engine = await import(pathToFileURL(path.join(site, 'step2cam/step2cam.js')));
  engine.initSync({ module: wasmBytes });
  const sample = await json('samples/vise-plate.json');
  const [analysisBytes, meshBytes, stepBytes, library] = await Promise.all([
    readFile(path.resolve(site, 'samples', sample.source.analysisFixture)), readFile(path.resolve(site, 'samples', sample.source.meshFixture)),
    readFile(path.resolve(site, 'samples', sample.source.url)), json('tools.json'),
  ]);
  const analysis = JSON.parse(analysisBytes), mesh = JSON.parse(meshBytes);
  assert.equal(hash(stepBytes), sample.source.sha256); assert.equal(analysis.binding.source_sha256, sample.source.sha256);
  assert.deepEqual(analysis.binding, mesh.binding);
  library.fixture_clearance_mm = sample.fixture_clearance_mm;
  const detected = JSON.parse(engine.create_job(JSON.stringify(analysis), JSON.stringify(mesh), JSON.stringify(library), '{}'));
  const catalog = createFeatureCatalog({ analysis, mesh });
  const moduleNames = ['feature-edits.js', 'feature-edits.native.test.mjs'];
  const moduleHashes = Object.fromEntries(await Promise.all(moduleNames.map(async name => [name, hash(await readFile(new URL(name, import.meta.url)))])));
  const cases = [];
  function authoring() {
    const { store, bindings } = createDetectedProject({ id: `feature-edit-native-${cases.length}`,
      source: { filename: sample.source.name, contentHash: `sha256:${sample.source.sha256}`, selectedPart: String(analysis.binding.part) },
      analysis, plan: detected.plan, library, sample });
    // Explicitly start with the unchanged declared incoming stock and no prior
    // operations enabled. This does not invent a cleared predecessor stock.
    store.transact('Author explicit manual intent on declared incoming stock', draft => { for (const op of draft.operations) op.enabled = false; });
    const initialSnapshots = structuredClone(store.document.snapshots), initialFixtures = structuredClone(store.document.setups[0].fixtures);
    const results = [], jobs = [];
    const generate = (project, stamp) => {
      const plan = resolveDetectedPlan(project, bindings, stamp);
      assert.deepEqual(plan.setups[0].fixtures, initialFixtures);
      const job = JSON.parse(engine.create_job(JSON.stringify(analysis), JSON.stringify(mesh), JSON.stringify(libraryFromProject(project)), JSON.stringify({ plan, stamp })));
      jobs.push(job);
      const taskResults = job.tasks.map(task => JSON.parse(engine.run_task(JSON.stringify(task))));
      const result = JSON.parse(engine.finish_job(JSON.stringify(job), JSON.stringify(taskResults)));
      assert.deepEqual(result.plan, plan, 'Native generation changed the authoring plan');
      results.push(result); return result;
    };
    const editor = createFeatureEdits({ store, getCatalog: () => catalog, getSetupId: () => store.document.setups[0].id,
      validateNative: request => ({ stamp: request.stamp, candidateFingerprint: request.candidateFingerprint, result: generate(request.project, request.stamp) }) });
    const apply = (target, action, values) => editor.apply({ token: editor.describe(target).token, action, values });
    const regenerate = () => { const stamp = store.beginGeneration(); const saved = store.save(); const result = generate(store.document, stamp);
      assert(store.acceptGeneration(stamp, { status: 'success', result })); assert.equal(store.save(), saved); return result; };
    return { store, editor, apply, results, jobs, regenerate, initialSnapshots, initialFixtures };
  }
  function checked(result) {
    assert.equal(result.status, 'complete', JSON.stringify(result.operationOutcomes));
    for (const program of result.programs) {
      assert(program.motions > 0); assert.equal(program.verification.fixtureBodies, 3);
      assert.equal(program.verification.clearMotions, program.motions); assert.equal(program.verification.uncertainMotions, 0);
      assert.equal(program.checks.motion_readback, 'passed'); assert.equal(program.checks.restricted_linuxcnc_modal_readback, 'passed');
    }
  }

  await t.test('missed through hole stays editable without a bound, then fresh explicit clearance reaches checked NC', async () => {
    const state = authoring();
    const added = await state.apply({}, 'add-hole', { center: [92, 32], diameter: 4.2, top_z: -1, bottom_z: -11, bottom: 'through', toolId: 'drill4.2' });
    assert.equal(added.status, 'applied', added.reason); assert.equal(added.validation.status, 'unresolved');
    assert.match(added.validation.reason, /numeric exit_clear_mm/);
    assert.equal(state.results.at(-1).programs.length, 0); assert.equal(state.results.at(-1).export.eligible, false);
    const target = { featureId: added.featureId, operationId: added.operationId };
    const fixed = await state.apply(target, 'correct-hole', { exit_clear_mm: 9 });
    assert.equal(fixed.status, 'applied', fixed.reason); assert.equal(fixed.validation.status, 'native_checked', fixed.validation.reason);
    checked(state.results.at(-1)); assert.equal(state.store.generated, null, 'Edit validation must not authorize export');
    const before = state.regenerate(); checked(before);
    assert.equal(before.operationOutcomes.find(outcome => outcome.id === added.operationId).status, 'generated');
    const saved = state.store.save(); state.store.reopen(saved); assert.equal(state.store.generated, null);
    assert.equal(state.editor.describe(target).validation.status, 'not_validated');
    const after = state.regenerate(); checked(after);
    assert.deepEqual(after.programs.map(program => program.nc), before.programs.map(program => program.nc));
    assert.deepEqual(state.store.document.snapshots, state.initialSnapshots); assert.deepEqual(state.store.document.setups[0].fixtures, state.initialFixtures);
    cases.push({ name: 'missed through hole', refusedWithoutNumericBound: true, persistedUnresolved: true, freshNominalExitMm: 9,
      motions: after.programs.map(program => program.motions), fixtureBodies: 3, exactNcAfterReopen: true,
      operationId: added.operationId, featureId: added.featureId, ncSha256: after.programs.map(program => hash(program.nc)) });
  });

  await t.test('manual pocket region preserves native refusal for unavailable tool, then selected end mill generates', async () => {
    const state = authoring();
    const added = await state.apply({}, 'add-pocket-region', { outer: [[40, 20], [64, 20], [64, 44], [40, 44]], holes: [], top_z: 0, floor_z: -3, toolId: 'not-in-library' });
    assert.equal(added.status, 'applied', added.reason); assert.equal(added.validation.status, 'unresolved');
    assert.equal(state.results.at(-1).export.eligible, false);
    const target = { regionId: added.regionId, operationId: added.operationId };
    const selected = await state.apply(target, 'assign-operation', { toolId: 'em6' });
    assert.equal(selected.status, 'applied', selected.reason); assert.equal(selected.validation.status, 'native_checked', selected.validation.reason);
    checked(state.results.at(-1));
    const before = state.regenerate(); checked(before);
    const saved = state.store.save(); state.store.reopen(saved); const after = state.regenerate();
    assert.deepEqual(after.programs.map(program => program.nc), before.programs.map(program => program.nc));
    assert.equal(state.store.document.regions.find(region => region.id === added.regionId).geometry.definition.kind, 'polygon');
    assert.deepEqual(state.store.document.snapshots, state.initialSnapshots); assert.deepEqual(state.store.document.setups[0].fixtures, state.initialFixtures);
    cases.push({ name: 'manual pocket', unavailableToolPersistedUnresolved: true, selectedToolId: 'em6', nativeToolValidation: true,
      motions: after.programs.map(program => program.motions), fixtureBodies: 3, exactNcAfterReopen: true,
      operationId: added.operationId, regionId: added.regionId, ncSha256: after.programs.map(program => hash(program.nc)) });
  });

  for (const kind of ['facing', 'roughing', 'pocket', 'contour']) await t.test(`${kind} pass overrides reach built native fields, change NC and reset to inherited paths after reopen`, async () => {
    const state = authoring();
    let operationId;
    if (kind === 'facing' || kind === 'roughing') {
      state.store.transact('Enable actual ordered milling prefix', draft => {
        for (const operation of draft.operations) {
          const opKind = effectiveValue(operation, 'kind')?.value;
          operation.enabled = opKind === 'facing' || kind === 'roughing' && opKind === 'roughing';
          if (opKind === 'facing') setOverride(operation, 'toolId', 'em6');
          if (opKind === kind) operationId = operation.id;
        }
      });
    } else {
      const added = await state.apply({}, `add-${kind}-region`, { outer: [[40, 20], [64, 20], [64, 44], [40, 44]],
        ...(kind === 'pocket' ? { top_z: 0 } : {}), floor_z: -3, toolId: 'em6' });
      assert.equal(added.status, 'applied', added.reason); assert.equal(added.validation.status, 'native_checked', added.validation.reason);
      operationId = added.operationId;
    }
    const target = { operationId };
    const builtOperation = () => state.jobs.at(-1).tasks.flatMap(task => task.manifest.operations).find(operation => operation.id === operationId);
    const passValue = (operation, field) => kind === 'roughing' && field === 'stepover_mm' ? operation.clearing.stepover_mm : operation[field];
    const baseline = state.regenerate(); checked(baseline);
    const baselineBuilt = structuredClone(builtOperation());
    const baselineNC = baseline.programs.map(program => program.nc);
    let previousNC = baselineNC;
    const fields = { stepdown_mm: kind === 'facing' ? 0.4 : kind === 'roughing' ? 2 : 0.7,
      ...(kind !== 'contour' ? { stepover_mm: kind === 'roughing' ? 3 : 1.1 } : {}) };
    const edits = [];
    for (const [field, value] of Object.entries(fields)) {
      const applied = await state.apply(target, 'set-operation-parameters', { [field]: String(value) });
      assert.equal(applied.status, 'applied', applied.reason); assert.equal(applied.validation.status, 'native_checked', applied.validation.reason);
      assert.equal(state.store.generated, null, 'Prefix checks must not become final accepted output');
      const built = builtOperation(); assert.equal(built.kind, kind); assert.equal(passValue(built, field), value);
      assert.deepEqual(effectiveValue(state.store.document.operations.find(operation => operation.id === operationId), field), { value, origin: 'user' });
      const result = state.results.at(-1); checked(result);
      const nc = result.programs.map(program => program.nc);
      assert.notDeepEqual(nc, previousNC, `${kind}/${field} must change the actual native path`);
      const prefix = state.jobs.at(-1).plan.setups[0].operations.map(operation => operation.id);
      assert.equal(prefix.at(-1), operationId);
      if (kind === 'roughing') assert.equal(prefix.length, 2, 'Roughing must retain its actual facing predecessor');
      edits.push({ field, value, nativeBuiltValue: passValue(built, field), ncSha256: nc.map(hash),
        motions: result.programs.map(program => program.motions), orderedPrefix: prefix });
      previousNC = nc;
    }
    if (kind === 'contour') {
      const calls = state.jobs.length;
      const rejected = await state.apply(target, 'set-operation-parameters', { stepover_mm: 1 });
      assert.equal(rejected.status, 'unavailable'); assert.equal(rejected.code, 'INVALID_EDIT'); assert.equal(state.jobs.length, calls);
      assert(!Object.hasOwn(builtOperation(), 'stepover_mm'));
    }
    state.store.reopen(state.store.save());
    assert.equal(state.editor.describe(target).validation.status, 'not_validated');
    for (const field of Object.keys(fields)) {
      const reset = await state.apply(target, 'reset-field', { scope: 'operation', field });
      assert.equal(reset.status, 'applied', reset.reason); assert.equal(reset.validation.status, 'native_checked', reset.validation.reason);
      const layers = state.store.document.operations.find(operation => operation.id === operationId).values[field];
      assert(!layers || !Object.hasOwn(layers, 'user') && !Object.hasOwn(layers, 'tool'));
      assert.equal(passValue(builtOperation(), field), passValue(baselineBuilt, field));
    }
    const restored = state.regenerate(); checked(restored);
    assert.deepEqual(restored.programs.map(program => program.nc), baselineNC, 'Reset must restore native inheritance and exact baseline NC');
    assert.deepEqual(state.store.document.snapshots, state.initialSnapshots); assert.deepEqual(state.store.document.setups[0].fixtures, state.initialFixtures);
    cases.push({ name: `${kind} pass parameters`, operationId, edits, resetAfterReopenRestoresNativeInheritance: true,
      inheritedStepdownMm: passValue(baselineBuilt, 'stepdown_mm'), ...(kind !== 'contour' ? { inheritedStepoverMm: passValue(baselineBuilt, 'stepover_mm') } : {}),
      baselineNcSha256: baselineNC.map(hash), resetNcSha256: restored.programs.map(program => hash(program.nc)),
      prefixEvidenceNeverAcceptedForExport: true, immutableToolsAndFixturesPreserved: true });
  });

  await t.test('a pocket stepover remains explicitly resettable after switching to contour and reopening', async () => {
    const state = authoring();
    const added = await state.apply({}, 'add-pocket-region', { outer: [[40, 20], [64, 20], [64, 44], [40, 44]], holes: [], top_z: 0, floor_z: -3, toolId: 'em6' });
    const target = { regionId: added.regionId, operationId: added.operationId };
    const passes = await state.apply(target, 'set-operation-parameters', { stepover_mm: 1.1 });
    assert.equal(passes.validation.status, 'native_checked', passes.validation.reason);
    const changed = await state.apply(target, 'assign-operation', { kind: 'contour' });
    assert.equal(changed.status, 'applied'); assert.equal(changed.validation.status, 'unresolved');
    assert.match(changed.validation.reason, /stepover_mm is not supported/);
    assert.equal(state.store.generated, null);
    state.store.reopen(state.store.save());
    const descriptor = state.editor.describe(target);
    assert(!descriptor.actions.find(action => action.id === 'set-operation-parameters').fields.some(field => field.key === 'stepover_mm'));
    assert(descriptor.actions.find(action => action.id === 'reset-field').fields.find(field => field.key === 'field').options.some(option => option.value === 'stepover_mm'));
    const reset = await state.apply(target, 'reset-field', { scope: 'operation', field: 'stepover_mm' });
    assert.equal(reset.validation.status, 'native_checked', reset.validation.reason);
    const built = state.jobs.at(-1).tasks.flatMap(task => task.manifest.operations).find(operation => operation.id === added.operationId);
    assert.equal(built.kind, 'contour'); assert(!Object.hasOwn(built, 'stepover_mm'));
    assert.equal(effectiveValue(state.store.document.operations.find(operation => operation.id === added.operationId), 'stepover_mm'), null);
    checked(state.results.at(-1));
    cases.push({ name: 'pocket to contour stale stepover repair', operationId: added.operationId,
      staleOverridePersistsUnresolvedUntilReset: true, resetAfterReopenRestoresContourGeneration: true, nativeContourHasNoStepover: true });
  });
  for (const name of moduleNames) assert.equal(hash(await readFile(new URL(name, import.meta.url))), moduleHashes[name]);
  assert.equal(hash(await readFile(path.join(site, 'step2cam/step2cam_bg.wasm'))), build.wasm_sha256);
  const report = { artifact: site, kernelSourceSha256: build.kernel_source_sha256, wasmSha256: build.wasm_sha256, bindingsSha256: build.bindings_sha256,
    engineBuildId: build.engine_build_id, sourceStepSha256: sample.source.sha256, moduleHashes, cases,
    limitations: ['Actual WASM under Node with frozen source-bound extraction fixtures; no browser, UI or live source extraction was exercised.',
      'The declared incoming stock and three fixture solids are modeled examples; no physical machining or measured clearance is established.',
      'Edit validation is derived and never replaces final ProjectStore generation/export acceptance.'] };
  await writeFile(process.env.CHIPWISE_FEATURE_PROOF_OUTPUT ?? '/private/tmp/chipwise-feature-edits-native-proof.json', JSON.stringify(report, null, 2) + '\n');
});
