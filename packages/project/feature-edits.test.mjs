import test from 'node:test';
import assert from 'node:assert/strict';
import {
  ProjectStore, createFeature, createGeometryReference, createOperation, createProject,
  createSetup, effectiveValue, identityFrame, projectFingerprint, resolvedPlan, setOverride,
} from './index.js';
import { createFeatureCatalog } from '../features/index.js';
import { createFeatureEdits } from './feature-edits.js';

function fixture(validateNative) {
  const source = { filename: 'frozen.step', contentHash: `sha256:${'a'.repeat(64)}`, selectedPart: '0' };
  const document = createProject({ id: 'feature-edits-test', source,
    snapshots: { tools: [{ id: 'drill4.2', type: 'drill', diameter: 4.2 }, { id: 'em6', type: 'end_mill', diameter: 6 }], profiles: [{ id: 'frozen-profile', data: { preserved: true } }], material: { name: 'fixture' } } });
  document.setups.push(createSetup({ id: 'top', values: { stock: { auto: { min: [0, 0, -11], max: [104, 64, 0] } } }, frame: identityFrame() }));
  document.features.push(createFeature({ id: 'hole-A', origin: 'detected', sourceKey: 'source-hole-A',
    geometry: createGeometryReference(source, { entityKeys: ['holes:31'] }), values: { kind: { auto: 'hole' }, diameter: { auto: 4.2 } } }));
  document.operations.push(createOperation({ id: 'drill-A', setupId: 'top', featureIds: ['hole-A'],
    values: Object.fromEntries(Object.entries({ kind: 'holes', centers: [[20, 20]], diameter: 4.2, top_z: -1, bottom_z: -11, bottom: 'through', exit_clear_mm: 9 }).map(([key, value]) => [key, { auto: value }])) }));
  const analysis = { schema: 1, binding: { source_sha256: 'a'.repeat(64), part: 0 }, faces: [], features: [{ id: 'holes:31', family: 'hole', record: { diameter: 4.2 } }] };
  const store = new ProjectStore(document);
  let catalog = createFeatureCatalog({ analysis }); let setupId = 'top';
  const editor = createFeatureEdits({ store, getCatalog: () => catalog, getSetupId: () => setupId, validateNative });
  return { store, editor, analysis, setCatalog: value => { catalog = value; }, setSetup: value => { setupId = value; } };
}
const hole = { center: [35, 30], diameter: 4.2, top_z: -1, bottom_z: -11, bottom: 'through', toolId: 'drill4.2' };
const intent = (editor, target, action, values = {}) => ({ token: editor.describe(target).token, action, values });
// This response tests protocol/transaction gates only. Real engine proof is in
// feature-edits.native.test.mjs, not established by this fixture callback.
function evidence(request, status = 'complete') {
  return { stamp: request.stamp, candidateFingerprint: request.candidateFingerprint, result: {
    stamp: request.stamp, plan: resolvedPlan(request.project), status, resultFingerprint: 'fixture-only-result',
    operationOutcomes: request.project.operations.filter(op => op.enabled).map(op => ({ id: op.id, status: status === 'complete' ? 'generated' : 'refused', motionRange: { start: 0, end: 1 } })),
    programs: status === 'complete' ? [{ setup: request.project.setups[0].id, stamp: request.stamp, nc: 'fixture-only-NC', motions: 1,
      operations: request.project.operations.filter(op => op.enabled).map(op => ({ id: op.id, start: 0, end: 1 })),
      checks: { motion_readback: 'passed', restricted_linuxcnc_modal_readback: 'passed', lines_checked: 1 },
      verification: { fixtureBodies: request.project.setups[0].fixtures.length, clearMotions: 1, uncertainMotions: 0 }, uncertainMaterialReports: 0 }] : [],
  } };
}

test('descriptors separate immutable recognition facts, override origins and bounded capabilities', () => {
  const { store, editor } = fixture();
  store.transact('Diameter correction', draft => setOverride(draft.features[0], 'diameter', 5));
  const vm = editor.describe({ featureId: 'hole-A', operationId: 'drill-A' });
  assert.equal(typeof vm.token, 'string');
  assert.equal(vm.facts[0].origin, 'source'); assert.equal(vm.facts[0].value.diameter, 4.2);
  const corrected = vm.corrections.find(row => row.scope === 'feature' && row.key === 'diameter');
  assert.deepEqual([corrected.value, corrected.origin, corrected.automaticValue], [5, 'user', 4.2]);
  assert(vm.actions.find(action => action.id === 'correct-hole').available);
  assert(!vm.actions.some(action => ['split', 'merge', 'redetect-subset'].includes(action.id)));
  assert(vm.limitations.some(text => text.includes('native engine')));
  assert.throws(() => { vm.facts[0].value.diameter = 100; }, TypeError);
  editor.dispose();
});

test('a missed through hole without clearance persists unresolved with stable IDs, undo and save/reopen', async () => {
  const { store, editor } = fixture(); const snapshots = structuredClone(store.document.snapshots);
  const command = intent(editor, {}, 'add-hole', hole);
  const result = await editor.apply(command);
  assert.equal(result.status, 'applied'); assert.equal(result.validation.status, 'unresolved');
  const feature = store.document.features.find(item => item.id === result.featureId);
  assert.equal(feature.geometry.definition.bottom, 'through');
  assert(!Object.hasOwn(feature.geometry.definition, 'exit_clear_mm'));
  assert.equal(effectiveValue(store.document.operations.at(-1), 'toolId').origin, 'user');
  assert.deepEqual(store.document.snapshots, snapshots);
  const saved = store.save(), fingerprint = store.fingerprint;
  const reopened = ProjectStore.open(saved);
  assert.equal(reopened.fingerprint, fingerprint); assert.equal(reopened.document.features.at(-1).id, result.featureId);
  assert.equal(reopened.generated, null); assert(!saved.includes('fixture-only-result'));
  assert(store.undo()); assert.equal(store.document.features.length, 1);
  assert(store.redo()); assert.equal(store.document.features.at(-1).id, result.featureId);
  assert.equal((await editor.apply(command)).code, 'STALE_EDIT');
});

test('native requests use the actual ordered prefix while unrelated unresolved later operations survive', async () => {
  let captured;
  const { store, editor } = fixture(request => {
    captured = request;
    return { candidateFingerprint: request.candidateFingerprint, stamp: request.stamp, unavailableReason: 'Prior operation requires repair' };
  });
  store.transact('Unresolved later setup', draft => {
    draft.setups.push(createSetup({ id: 'other' }));
    draft.operations.push(createOperation({ id: 'unrelated-unresolved', setupId: 'other', featureIds: ['missing-feature'] }));
  });
  const result = await editor.apply(intent(editor, {}, 'add-hole', hole));
  assert.equal(result.status, 'applied'); assert.equal(result.validation.status, 'unresolved');
  assert.equal(captured.scope, 'selected_setup_ordered_prefix');
  assert.deepEqual(captured.project.operations.map(op => op.id), ['drill-A', result.operationId]);
  assert.equal(captured.project.operations[0].enabled, true);
  assert.equal(captured.stamp.projectFingerprint, projectFingerprint(captured.project));
  assert.notEqual(captured.candidateFingerprint, captured.stamp.projectFingerprint);
  assert(store.document.operations.some(op => op.id === 'unrelated-unresolved'));
  assert.throws(() => { captured.project.setups[0].frame.origin[0] = 99; }, TypeError);
});

test('native refusal is an unresolved authoring result and never becomes saved generation authority', async () => {
  const { store, editor } = fixture(request => evidence(request, 'refused'));
  const result = await editor.apply(intent(editor, {}, 'add-hole', hole));
  assert.equal(result.status, 'applied'); assert.equal(result.validation.status, 'unresolved');
  assert.equal(store.generated, null);
  assert.equal(editor.describe({ featureId: result.featureId }).validation.status, 'unresolved');
  store.undo(); store.redo();
  assert.equal(editor.describe({ featureId: result.featureId }).validation.status, 'not_validated');
});

test('an edit and undo during validation rejects the old response despite the restored fingerprint', async () => {
  let complete; const { store, editor } = fixture(request => new Promise(resolve => { complete = () => resolve(evidence(request)); }));
  const before = store.fingerprint;
  const pending = editor.apply(intent(editor, {}, 'add-hole', { ...hole, exit_clear_mm: 9 }));
  store.transact('Concurrent edit', draft => setOverride(draft.operations[0], 'toolId', 'em6'));
  store.undo(); assert.equal(store.fingerprint, before);
  complete(); const result = await pending;
  assert.equal(result.code, 'STALE_EDIT'); assert.equal(store.document.features.length, 1);
});

test('synchronous commit subscribers cannot attach checked evidence to a replacement document or editor context', async () => {
  for (const change of ['tool', 'reopen', 'edit-undo', 'catalog', 'setup', 'dispose']) {
    let checkedRequest;
    const state = fixture(request => { checkedRequest = request; return evidence(request); });
    const { store, editor } = state;
    let changed = false;
    store.subscribe(() => {
      if (changed) return;
      changed = true;
      if (change === 'tool' || change === 'edit-undo') {
        store.transact('Subscriber changes checked tool', draft => setOverride(draft.operations.at(-1), 'toolId', 'unchecked-tool'));
        if (change === 'edit-undo') store.undo();
      } else if (change === 'reopen') store.reopen(store.save());
      else if (change === 'catalog') state.setCatalog(createFeatureCatalog({ analysis: state.analysis }));
      else if (change === 'setup') state.setSetup('other');
      else editor.dispose();
    });
    const result = await editor.apply(intent(editor, {}, 'add-hole', { ...hole, exit_clear_mm: 9 }));
    assert.equal(result.status, 'applied', change);
    assert.equal(result.revision, checkedRequest.project.revision, change);
    assert.equal(result.validation.status, 'not_validated', change);
    assert.match(result.validation.reason, /changed during commit/, change);
    assert(!Object.hasOwn(result.validation, 'outcomes'), change);
    assert(store.document.features.some(feature => feature.id === result.featureId), change);
    assert.equal(store.canUndo, change !== 'reopen', change);
    if (change === 'tool') {
      assert.equal(effectiveValue(store.document.operations.at(-1), 'toolId').value, 'unchecked-tool');
      assert.notEqual(store.fingerprint, checkedRequest.candidateFingerprint);
    }
    if (change === 'reopen' || change === 'edit-undo') {
      assert.equal(store.fingerprint, checkedRequest.candidateFingerprint, change);
      assert(store.revision > result.revision, change);
    }
    if (change === 'setup') state.setSetup('top');
    assert.notEqual(editor.describe({ featureId: result.featureId, operationId: result.operationId }).validation?.status, 'native_checked', change);
  }
});

test('an outer commit receipt cannot overwrite a newer synchronous editor validation', async () => {
  const { store, editor } = fixture();
  store.transact('Add another explicitly related operation', draft => {
    draft.operations.push(createOperation({ id: 'drill-B', setupId: 'top', featureIds: ['hole-A'], values: { kind: { auto: 'holes' } } }));
  });
  let nested; let changed = false;
  store.subscribe(() => {
    if (changed) return;
    changed = true;
    nested = editor.apply(intent(editor, { operationId: 'drill-B' }, 'suppress-operation'));
  });
  const outer = await editor.apply(intent(editor, { operationId: 'drill-A' }, 'suppress-operation'));
  const inner = await nested;
  assert.equal(outer.status, 'applied'); assert.equal(outer.validation.status, 'not_validated');
  assert.equal(inner.status, 'applied'); assert.equal(inner.validation.status, 'intent_only');
  assert(outer.revision < inner.revision);
  const current = editor.describe({ operationId: 'drill-B' }).validation;
  assert.equal(current.status, 'intent_only'); assert.deepEqual(current.operationIds, ['drill-B']);
  assert(store.document.operations.every(operation => !operation.enabled));
});

test('reopen, setup change and refreshed catalog invalidate lookup tokens', async () => {
  let complete; const state = fixture(request => new Promise(resolve => { complete = () => resolve(evidence(request)); }));
  const pending = state.editor.apply(intent(state.editor, {}, 'add-hole', hole));
  state.store.reopen(state.store.save()); complete();
  assert.equal((await pending).code, 'STALE_EDIT');
  const command = intent(state.editor, {}, 'add-hole', hole);
  state.setCatalog(createFeatureCatalog({ analysis: state.analysis }));
  assert.equal((await state.editor.apply(command)).code, 'STALE_EDIT');
  const next = intent(state.editor, {}, 'add-hole', hole);
  state.setSetup('other'); assert.equal((await state.editor.apply(next)).code, 'STALE_EDIT');
});

test('parallel duplicate apply is bounded and stale or foreign native outcome evidence rolls back', async () => {
  let complete; const state = fixture(request => new Promise(resolve => { complete = () => resolve(evidence(request)); }));
  const command = intent(state.editor, {}, 'add-hole', hole);
  const first = state.editor.apply(command);
  assert.equal((await state.editor.apply(command)).code, 'EDIT_PENDING'); complete();
  assert.equal((await first).status, 'applied');
  assert.equal((await state.editor.apply(command)).code, 'STALE_EDIT');
  for (const tamper of [response => { response.stamp = { ...response.stamp, generationId: 'foreign' }; }, response => { response.result.operationOutcomes[0].id = 'foreign-op'; }, response => { response.result.plan.setups[0].operations.at(-1).toolId = 'foreign-tool'; }]) {
    const { store, editor } = fixture(request => { const response = evidence(request); tamper(response); return response; });
    const before = store.save(); const result = await editor.apply(intent(editor, {}, 'add-hole', hole));
    assert.equal(result.status, 'unavailable'); assert.equal(store.save(), before);
  }
});

test('corrected hole geometry invalidates old exit evidence before a new declaration', async () => {
  const { store, editor } = fixture(request => evidence(request, 'refused'));
  store.transact('Old clearance', draft => {
    setOverride(draft.features[0], 'exit_clear_mm', 50, 'tool');
    setOverride(draft.operations[0], 'exit_clear_mm', 60);
  });
  let result = await editor.apply(intent(editor, { featureId: 'hole-A', operationId: 'drill-A' }, 'correct-hole', { center: [21, 20] }));
  assert.equal(result.status, 'applied');
  assert.equal(effectiveValue(store.document.features[0], 'exit_clear_mm'), null);
  assert.deepEqual(effectiveValue(store.document.operations[0], 'exit_clear_mm'), { value: 9, origin: 'auto' });
  assert.equal(effectiveValue(store.document.features[0], 'center').origin, 'user');
  result = await editor.apply(intent(editor, { featureId: 'hole-A', operationId: 'drill-A' }, 'correct-hole', { diameter: 5, exit_clear_mm: 0 }));
  assert.equal(result.status, 'applied');
  assert.deepEqual(effectiveValue(store.document.operations[0], 'exit_clear_mm'), { value: 0, origin: 'user' });
});

test('manual definition edits also remove their prior declared through clearance', async () => {
  const { store, editor } = fixture();
  const added = await editor.apply(intent(editor, {}, 'add-hole', { ...hole, exit_clear_mm: 9 }));
  const target = { featureId: added.featureId, operationId: added.operationId };
  const result = await editor.apply(intent(editor, target, 'correct-hole', { center: [36, 30] }));
  assert.equal(result.status, 'applied');
  assert(!Object.hasOwn(store.document.features.at(-1).geometry.definition, 'exit_clear_mm'));
  assert.deepEqual(store.document.features.at(-1).geometry.definition.center, [36, 30]);
  assert.equal((await editor.apply(intent(editor, target, 'reset-field', { scope: 'feature', field: 'center' }))).code, 'NO_AUTOMATIC_GEOMETRY');
});

test('manual polygon boundaries and strategy/tool assignments persist without an alternate tool-fit checker', async () => {
  const { store, editor } = fixture(evidence);
  const added = await editor.apply(intent(editor, {}, 'add-pocket-region', { outer: '[[10,10],[20,10],[20,20],[10,20]]', holes: '[]', top_z: '-1', floor_z: '-3', toolId: 'em6' }));
  assert.equal(added.status, 'applied'); assert.equal(added.validation.status, 'native_checked');
  assert.equal(store.document.regions.at(-1).geometry.definition.space, 'setup');
  const target = { regionId: added.regionId, operationId: added.operationId };
  const changed = await editor.apply(intent(editor, target, 'assign-operation', { kind: 'contour', floor_z: -4, toolId: 'not-in-library' }));
  assert.equal(changed.status, 'applied');
  assert.equal(effectiveValue(store.document.operations.at(-1), 'kind').value, 'contour');
  assert.equal(effectiveValue(store.document.operations.at(-1), 'toolId').value, 'not-in-library');
  assert.equal(store.document.features.length, 1, 'A manual region must not invent a BRep feature');
  assert.equal(ProjectStore.open(store.save()).document.regions.at(-1).id, added.regionId);
});

test('grouped/shared hole edits refuse explicitly; suppression disables the entire selected operation', async () => {
  const { store, editor } = fixture();
  store.transact('Group another feature', draft => { draft.features.push(createFeature({ id: 'hole-B', geometry: createGeometryReference(draft.source) })); draft.operations[0].featureIds.push('hole-B'); });
  const target = { featureId: 'hole-A', operationId: 'drill-A' }, vm = editor.describe(target);
  assert.equal(vm.actions.find(action => action.id === 'correct-hole').available, false);
  assert.equal((await editor.apply({ token: vm.token, action: 'correct-hole', values: { diameter: 8 } })).code, 'ACTION_UNAVAILABLE');
  assert.deepEqual(vm.actions.find(action => action.id === 'suppress-operation').affectedFeatureIds, ['hole-A', 'hole-B']);
  const result = await editor.apply({ token: vm.token, action: 'suppress-operation', values: {} });
  assert.equal(result.validation.status, 'intent_only'); assert.equal(store.document.operations[0].enabled, false);
  assert.equal(store.document.features.length, 2);
});

test('malformed local values and unsupported strategies roll back; bounded field reset preserves other intent', async () => {
  const { store, editor } = fixture(); const before = store.save();
  assert.equal((await editor.apply(intent(editor, {}, 'add-hole', { ...hole, center: [NaN, 2] }))).code, 'INVALID_EDIT');
  assert.equal(store.save(), before);
  const target = { featureId: 'hole-A', operationId: 'drill-A' };
  assert.equal((await editor.apply(intent(editor, target, 'assign-operation', { kind: 'facing' }))).code, 'UNSUPPORTED_STRATEGY');
  store.transact('User values', draft => { setOverride(draft.operations[0], 'toolId', 'em6'); setOverride(draft.operations[0], 'spindle_rpm', 1000); setOverride(draft.operations[0], 'feed_mm_min', 80); });
  const result = await editor.apply(intent(editor, target, 'reset-field', { scope: 'operation', field: 'toolId' }));
  assert.equal(result.status, 'applied'); assert.equal(effectiveValue(store.document.operations[0], 'toolId'), null);
  assert.equal(effectiveValue(store.document.operations[0], 'spindle_rpm').value, 1000);
  const fields = editor.describe(target).actions.find(action => action.id === 'reset-field').fields.find(field => field.key === 'field').options.map(option => option.value);
  assert(fields.includes('spindle_rpm') && fields.includes('feed_mm_min'));
});

test('incomplete or foreign program check evidence never labels saved intent native_checked', async () => {
  for (const tamper of [program => { delete program.stamp; }, program => { delete program.checks; }, program => { program.motions = 0; }, program => { program.operations = []; }]) {
    const { editor } = fixture(request => { const response = evidence(request); tamper(response.result.programs[0]); return response; });
    const result = await editor.apply(intent(editor, {}, 'add-hole', hole));
    assert.equal(result.status, 'applied'); assert.equal(result.validation.status, 'unresolved');
    assert.match(result.validation.reason, /evidence/);
  }
});

test('a missing predecessor binding leaves later valid edits saveable without fabricating native stock', async () => {
  let called = false;
  const { store, editor } = fixture(() => { called = true; throw new Error('This prefix cannot reach native generation'); });
  store.transact('Lost predecessor target', draft => { draft.operations[0].featureIds = ['missing-target']; });
  const result = await editor.apply(intent(editor, {}, 'add-hole', hole));
  assert.equal(result.status, 'applied'); assert.equal(result.validation.status, 'unresolved');
  assert.match(result.validation.reason, /missing target/); assert.equal(called, false);
  assert.equal(store.document.features.length, 2); assert.equal(store.document.operations[0].featureIds[0], 'missing-target');
});

test('tool assignments cannot quietly rewrite a shared region boundary', async () => {
  const { store, editor } = fixture();
  const added = await editor.apply(intent(editor, {}, 'add-pocket-region', { outer: [[0, 0], [10, 0], [10, 10]], top_z: 0, floor_z: -1 }));
  store.transact('Share region explicitly', draft => { draft.operations.push(createOperation({ id: 'second-pocket', setupId: 'top', regionIds: [added.regionId], values: { kind: { user: 'contour' }, floor_z: { user: -2 } } })); });
  const target = { regionId: added.regionId, operationId: added.operationId };
  const vm = editor.describe(target), action = vm.actions.find(action => action.id === 'assign-operation');
  assert(!action.fields.some(field => field.key === 'outer'));
  assert.equal((await editor.apply({ token: vm.token, action: action.id, values: { outer: [[1, 1], [11, 1], [11, 11]] } })).code, 'SHARED_GEOMETRY');
});

test('operation-only geometry resets cannot reuse a feature clearance declaration', async () => {
  const { store, editor } = fixture();
  store.transact('Explicit operation and feature corrections', draft => {
    setOverride(draft.operations[0], 'centers', [[30, 30]]);
    setOverride(draft.operations[0], 'toolId', 'drill4.2');
    setOverride(draft.features[0], 'exit_clear_mm', 12);
  });
  const vm = editor.describe({ operationId: 'drill-A' });
  assert(!vm.actions.find(action => action.id === 'reset-field').fields.find(field => field.key === 'field').options.some(option => option.value === 'centers'));
  assert.equal((await editor.apply({ token: vm.token, action: 'reset-field', values: { scope: 'operation', field: 'centers' } })).code, 'SHARED_GEOMETRY');
  assert.equal(editor.describe({ featureId: 0 }).token, null, 'Array indexes are not stable target IDs');
});

test('disabled operation assignments stay editable without requesting nonexistent native outcomes', async () => {
  let called = false;
  const { store, editor } = fixture(() => { called = true; throw new Error('Disabled operations emit no native outcomes'); });
  store.transact('Suppress', draft => { draft.operations[0].enabled = false; });
  const result = await editor.apply(intent(editor, { operationId: 'drill-A' }, 'assign-operation', { toolId: 'em6' }));
  assert.equal(result.status, 'applied'); assert.equal(result.validation.status, 'intent_only');
  assert.equal(called, false); assert.equal(store.document.operations[0].enabled, false);
  assert.equal(effectiveValue(store.document.operations[0], 'toolId').value, 'em6');
});

test('milling parameter descriptors follow canonical operation support without inventing tool defaults', async () => {
  for (const kind of ['facing', 'roughing', 'pocket', 'contour', 'holes', 'slots', 'wall_finish', 'constructor']) {
    const { store, editor } = fixture(evidence);
    store.transact('Explicit operation kind and raw tool defaults', draft => {
      setOverride(draft.operations[0], 'kind', kind);
      draft.snapshots.tools[0].stepdown_mm = 99; draft.snapshots.tools[0].stepover_mm = 88;
    });
    const target = { operationId: 'drill-A' };
    const action = editor.describe(target).actions.find(action => action.id === 'set-operation-parameters');
    const supported = ['facing', 'roughing', 'pocket', 'contour'].includes(kind);
    assert.equal(action.available, supported, kind);
    assert.deepEqual(action.fields.map(field => field.key), supported ? kind === 'contour' ? ['stepdown_mm'] : ['stepdown_mm', 'stepover_mm'] : [], kind);
    assert(action.fields.every(field => !Object.hasOwn(field, 'value') && /tool default/.test(field.label)), kind);
    if (!supported) {
      assert.equal((await editor.apply(intent(editor, target, 'set-operation-parameters', { stepdown_mm: 0.5 }))).code, 'ACTION_UNAVAILABLE', kind);
      continue;
    }
    const values = { stepdown_mm: '0.75', ...(kind !== 'contour' ? { stepover_mm: '1.25' } : {}) };
    const result = await editor.apply(intent(editor, target, 'set-operation-parameters', values));
    assert.equal(result.validation.status, 'native_checked', result.reason);
    assert.deepEqual(effectiveValue(store.document.operations[0], 'stepdown_mm'), { value: 0.75, origin: 'user' });
    assert.equal(store.generated, null);
    if (kind !== 'contour') assert.deepEqual(effectiveValue(store.document.operations[0], 'stepover_mm'), { value: 1.25, origin: 'user' });
    else assert.equal((await editor.apply(intent(editor, target, 'set-operation-parameters', { stepover_mm: 1 }))).code, 'INVALID_EDIT');
  }
});

test('pass parameter blanks preserve overrides and malformed or unsupported values never commit', async () => {
  const { store, editor } = fixture();
  store.transact('Milling intent', draft => { setOverride(draft.operations[0], 'kind', 'pocket'); setOverride(draft.operations[0], 'stepdown_mm', 1); });
  const target = { operationId: 'drill-A' };
  const before = store.save();
  for (const value of ['', '  ', undefined]) {
    assert.equal((await editor.apply(intent(editor, target, 'set-operation-parameters', { stepdown_mm: value }))).code, 'NO_CHANGE');
    assert.equal(store.save(), before);
  }
  for (const value of [null, true, false, 0, -1, NaN, Infinity, 'bad', '0', '-0.1']) {
    assert.equal((await editor.apply(intent(editor, target, 'set-operation-parameters', { stepdown_mm: value }))).code, 'INVALID_EDIT', String(value));
    assert.equal(store.save(), before);
  }
  assert.equal((await editor.apply(intent(editor, target, 'set-operation-parameters', { peck_mm: 1 }))).code, 'INVALID_EDIT');
  assert.equal(store.save(), before);
  const result = await editor.apply(intent(editor, target, 'set-operation-parameters', { stepdown_mm: '', stepover_mm: '0.8' }));
  assert.equal(result.status, 'applied');
  assert.deepEqual(effectiveValue(store.document.operations[0], 'stepdown_mm'), { value: 1, origin: 'user' });
  assert.deepEqual(effectiveValue(store.document.operations[0], 'stepover_mm'), { value: 0.8, origin: 'user' });
});

test('pass reset after save/reopen removes user and tool layers while preserving automatic values and unsupported strategy repair', async () => {
  const { store, editor } = fixture(evidence);
  store.transact('Authored pocket pass layers', draft => {
    const op = draft.operations[0]; setOverride(op, 'kind', 'pocket');
    for (const [key, auto] of [['stepdown_mm', 1.5], ['stepover_mm', 2.5]]) {
      op.values[key] = { auto, tool: 1.2, user: 0.6 };
    }
  });
  store.reopen(store.save());
  const target = { operationId: 'drill-A' };
  store.transact('Switch to contour with old pocket stepover', draft => setOverride(draft.operations[0], 'kind', 'contour'));
  const descriptor = editor.describe(target);
  assert(!descriptor.actions.find(action => action.id === 'set-operation-parameters').fields.some(field => field.key === 'stepover_mm'));
  assert(descriptor.actions.find(action => action.id === 'reset-field').fields.find(field => field.key === 'field').options.some(option => option.value === 'stepover_mm'));
  for (const [key, auto] of [['stepdown_mm', 1.5], ['stepover_mm', 2.5]]) {
    const result = await editor.apply(intent(editor, target, 'reset-field', { scope: 'operation', field: key }));
    assert.equal(result.status, 'applied');
    assert.deepEqual(store.document.operations[0].values[key], { auto });
    assert.deepEqual(effectiveValue(store.document.operations[0], key), { value: auto, origin: 'auto' });
  }
});

test('pass parameters reuse prefix refusal and disabled-intent policies', async () => {
  let requested;
  const { store, editor } = fixture(request => { requested = request; return evidence(request, 'refused'); });
  store.transact('Milling predecessor and target', draft => {
    setOverride(draft.operations[0], 'kind', 'facing');
    draft.operations.push(createOperation({ id: 'pocket-B', setupId: 'top', featureIds: ['hole-A'], values: { kind: { auto: 'pocket' } } }));
    draft.operations.push(createOperation({ id: 'later-unresolved', setupId: 'top', featureIds: ['missing'] }));
  });
  const target = { operationId: 'pocket-B' };
  const refused = await editor.apply(intent(editor, target, 'set-operation-parameters', { stepdown_mm: 0.5 }));
  assert.equal(refused.status, 'applied'); assert.equal(refused.validation.status, 'unresolved');
  assert.deepEqual(requested.project.operations.map(op => op.id), ['drill-A', 'pocket-B']);
  assert(store.document.operations.some(op => op.id === 'later-unresolved'));
  store.transact('Disable target', draft => { draft.operations.find(op => op.id === 'pocket-B').enabled = false; });
  requested = null;
  const disabled = await editor.apply(intent(editor, target, 'set-operation-parameters', { stepover_mm: 0.75 }));
  assert.equal(disabled.status, 'applied'); assert.equal(disabled.validation.status, 'intent_only'); assert.equal(requested, null);
});
