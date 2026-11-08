/** Bounded authoring commands. Stored intent and native machining evidence are separate. */
import {
  ProjectStore, canonicalJson, createFeature, createGeometryReference, createOperation,
  createRegion, effectiveValue, generationIssues, newId, projectFingerprint, resetOverride,
  resolvedPlan, setOverride, validateProject,
} from './index.js';
import { createSelection, featureById, resolveSelection } from '../features/index.js';

const copy = value => structuredClone(value);
const own = (value, key) => Object.prototype.hasOwnProperty.call(value, key);
const object = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const digest = value => String(value ?? '').replace(/^sha256:/i, '').toLowerCase();
const HOLE_GEOMETRY = ['center', 'diameter', 'top_z', 'bottom_z', 'bottom'];
const HOLE_FIELDS = [...HOLE_GEOMETRY, 'exit_clear_mm'];
const PASS_FIELDS = ['stepdown_mm', 'stepover_mm'];
const PASS_FIELDS_BY_KIND = { facing: PASS_FIELDS, roughing: PASS_FIELDS, pocket: PASS_FIELDS, contour: ['stepdown_mm'] };
const RESET_FIELDS = [...HOLE_FIELDS, ...PASS_FIELDS, 'centers', 'toolId', 'feed_mm_min', 'spindle_rpm', 'floor_z'];
const LIMITATIONS = [
  'These commands edit machining intent; they do not change the source BRep.',
  'Stored intent can remain unresolved. Native checks do not approve export or physical machining.',
  'Split, merge, arbitrary face reconstruction and targeted re-extraction are unavailable. Re-extraction covers the full selected part.',
  'Tool IDs are saved library choices. Compatibility and cutting feasibility are decided by the native engine.',
  'Blank pass parameters keep existing intent. Use Reset to remove an override; absent values use tool defaults resolved by the engine, not a machining recommendation.',
];

function freeze(value) {
  if (value && typeof value === 'object' && !Object.isFrozen(value)) {
    Object.values(value).forEach(freeze); Object.freeze(value);
  }
  return value;
}
function requireEdit(condition, message, code = 'INVALID_EDIT') {
  if (!condition) { const error = new Error(message); error.code = code; throw error; }
}
const unavailable = (code, reason) => ({ status: 'unavailable', code, reason });
const valueOf = (entity, field) => entity ? effectiveValue(entity, field)?.value : undefined;
const passFieldsFor = operation => own(PASS_FIELDS_BY_KIND, valueOf(operation, 'kind')) ? PASS_FIELDS_BY_KIND[valueOf(operation, 'kind')] : [];
const authored = (entity, field) => ['user', 'tool'].some(origin => own(entity?.values[field] ?? {}, origin));
const related = (operation, target, document) => operation.id === target.operationId
  || (target.featureId && (operation.featureIds.includes(target.featureId)
    || operation.regionIds.some(id => document.regions.find(region => region.id === id)?.featureIds.includes(target.featureId))))
  || (target.regionId && operation.regionIds.includes(target.regionId));

function parseValues(raw = {}) {
  requireEdit(object(raw), 'Edit values must be an object');
  const result = {};
  for (const [key, supplied] of Object.entries(raw)) {
    if (supplied === '' || supplied === undefined || PASS_FIELDS.includes(key) && typeof supplied === 'string' && supplied.trim() === '') continue;
    let value = supplied;
    if (['center', 'outer', 'holes'].includes(key) && typeof value === 'string') {
      try { value = JSON.parse(value); } catch { throw Object.assign(new Error(`${key} must be JSON coordinates`), { code: 'INVALID_EDIT' }); }
    }
    if (['diameter', 'top_z', 'bottom_z', 'floor_z', 'exit_clear_mm', ...PASS_FIELDS].includes(key)) {
      requireEdit(value !== null && typeof value !== 'boolean' && (typeof value === 'number' || typeof value === 'string'), `${key} must be a number`);
      value = Number(value); requireEdit(Number.isFinite(value) && Math.abs(value) <= 1e6, `${key} must be a finite bounded millimeter value`);
      if (key === 'diameter') requireEdit(value > 0, 'diameter must be positive');
      if (key === 'exit_clear_mm') requireEdit(value >= 0, 'exit_clear_mm must be nonnegative');
      if (PASS_FIELDS.includes(key)) requireEdit(value > 0, `${key} must be positive`);
    }
    if (key === 'center') requireEdit(Array.isArray(value) && value.length === 2 && value.every(Number.isFinite), 'center must contain two finite setup-local coordinates');
    if (key === 'outer' || key === 'holes') {
      const ring = vertices => Array.isArray(vertices) && vertices.length > 0 && vertices.every(point => Array.isArray(point) && [2, 3].includes(point.length) && point.every(Number.isFinite));
      requireEdit(key === 'outer' ? ring(value) : Array.isArray(value) && value.every(ring), `${key} must contain finite [x,y] or [x,y,bulge] vertices`);
    }
    if (key === 'bottom') requireEdit(['through', 'flat', 'drill_point', 'unknown'].includes(value), 'Unsupported hole bottom semantics');
    if (['toolId', 'operationId', 'kind', 'scope', 'field'].includes(key)) requireEdit(typeof value === 'string' && value.length > 0, `${key} must be a nonempty string`);
    result[key] = copy(value);
  }
  return result;
}

function contextFor(document, catalog, setupId, target) {
  requireEdit(catalog && digest(catalog.binding?.sourceHash) === digest(document.source.contentHash)
    && catalog.binding?.partId === document.source.selectedPart, 'Current recognition belongs to a different source or selected part', 'SOURCE_UNAVAILABLE');
  const setup = document.setups.find(entity => entity.id === setupId);
  requireEdit(setup, 'Select an existing setup before editing features', 'SETUP_UNAVAILABLE');
  const allowed = ['featureId', 'regionId', 'sourceFeatureId', 'operationId'];
  requireEdit(object(target) && Object.keys(target).every(key => allowed.includes(key)), 'Unknown feature edit target');
  requireEdit(Object.values(target).every(id => typeof id === 'string' && id.length > 0), 'Targets require explicit nonempty durable or source IDs');
  for (const [key, collection] of [['featureId', 'features'], ['regionId', 'regions'], ['operationId', 'operations']]) {
    if (target[key]) requireEdit(document[collection].some(entity => entity.id === target[key]), `Unknown durable ${key}`, 'TARGET_UNAVAILABLE');
  }
  const feature = document.features.find(entity => entity.id === target.featureId);
  const region = document.regions.find(entity => entity.id === target.regionId);
  const operation = document.operations.find(entity => entity.id === target.operationId);
  if (operation) requireEdit(operation.setupId === setupId, 'The operation belongs to another setup', 'SETUP_UNAVAILABLE');
  if (operation && (feature || region)) requireEdit(related(operation, { featureId: feature?.id, regionId: region?.id }, document), 'The operation is unrelated to this feature or region', 'TARGET_UNAVAILABLE');
  const ids = target.sourceFeatureId ? [target.sourceFeatureId] : feature?.geometry?.selection === 'automatic' && feature.geometry.resolution.status === 'resolved' ? feature.geometry.resolution.entityKeys : [];
  const selection = ids.length ? createSelection(catalog, { kind: 'features', ids }) : null;
  const operations = document.operations.filter(op => related(op, target, document));
  return { setup, feature, region, operation, operations, selection };
}

function field(key, label, type, value, required = false, extra = {}) {
  return { key, label, type, required, ...(value === undefined ? {} : { value: copy(value) }), ...extra };
}
function holeFields(context, tools, required) {
  const definition = context.feature?.geometry?.definition;
  const op = context.operation ?? (context.operations?.length === 1 ? context.operations[0] : null);
  const current = key => valueOf(op, key === 'center' ? 'centers' : key) ?? valueOf(context.feature, key) ?? definition?.[key];
  const center = current('center');
  return [field('center', 'Center in setup coordinates', 'point2', Array.isArray(center?.[0]) && center.length === 1 ? center[0] : definition?.center ?? valueOf(context.feature, 'center'), required, { unit: 'mm' }),
    ...['diameter', 'top_z', 'bottom_z'].map(key => field(key, key, 'number', current(key), required, { unit: 'mm' })),
    field('bottom', 'Bottom semantics', 'select', current('bottom') ?? 'through', required, { options: ['through', 'flat', 'drill_point', 'unknown'].map(value => ({ value, label: value })) }),
    // Old clearance is deliberately not offered as a fresh declaration.
    field('exit_clear_mm', 'New declared exit clearance', 'number', undefined, false, { unit: 'mm', min: 0 }),
    field('toolId', 'Saved tool ID', 'tool-id', valueOf(op, 'toolId'), false, { options: tools })];
}
function descriptors(document, context) {
  const tools = document.snapshots.tools.filter(tool => typeof tool.id === 'string').map(tool => ({ value: tool.id, label: tool.name ?? tool.id }));
  const op = context.operation ?? (context.operations.length === 1 ? context.operations[0] : null);
  const passFields = passFieldsFor(op);
  const singleHole = context.feature && context.operations.length === 1 && op?.enabled && op.setupId === context.setup.id
    && op.featureIds.length === 1 && !op.regionIds.length && valueOf(op, 'kind') === 'holes';
  const polygon = context.region?.geometry?.definition?.kind === 'polygon' && context.region.geometry.definition.setupId === context.setup.id;
  const regionFields = [field('outer', 'Outer boundary', 'ring', undefined, true), field('holes', 'Inner boundaries', 'rings', []),
    field('top_z', 'Top level', 'number', undefined, true, { unit: 'mm' }), field('floor_z', 'Floor level', 'number', undefined, true, { unit: 'mm' }),
    field('toolId', 'Saved tool ID', 'tool-id', undefined, false, { options: tools })];
  const action = (id, label, available, fields, reason) => ({ id, label, available: Boolean(available), reason: available ? null : reason, fields });
  const resetOptions = [...new Set([context.feature, op].filter(Boolean).flatMap(entity => RESET_FIELDS.filter(key => authored(entity, key)
    && (entity === op || !PASS_FIELDS.includes(key))
    && (!HOLE_GEOMETRY.includes(key) && key !== 'centers' || singleHole))))].map(value => ({ value, label: value }));
  return [
    action('add-hole', 'Add explicit missed hole', true, holeFields({}, tools, true)),
    action('add-pocket-region', 'Add manual pocket region', true, regionFields),
    action('add-contour-region', 'Add manual contour region', true, regionFields.map(entry => entry.key === 'top_z' ? { ...entry, required: false } : entry)),
    action('correct-hole', 'Correct this hole', singleHole, holeFields(context, tools, false), 'Hole correction requires one enabled single-feature hole operation in the selected setup; grouped or shared targets require explicit separate intent.'),
    action('assign-operation', 'Assign tool or manual region strategy', op?.setupId === context.setup.id, [
      field('toolId', 'Saved tool ID', 'tool-id', valueOf(op, 'toolId'), false, { options: tools }),
      field('kind', 'Strategy', 'select', valueOf(op, 'kind'), false, { options: (polygon ? ['pocket', 'contour'] : [valueOf(op, 'kind')]).filter(Boolean).map(value => ({ value, label: value })) }),
      ...(polygon ? regionFields.filter(entry => entry.key !== 'toolId' && (context.operations.length === 1 || !['outer', 'holes'].includes(entry.key))).map(entry => ({ ...entry, required: false, value: copy(context.region.geometry.definition[entry.key] ?? valueOf(op, entry.key) ?? (entry.key === 'holes' ? [] : null)) })) : []),
    ], 'Select one related operation in this setup; assignment never borrows an unrelated operation geometry.'),
    action('set-operation-parameters', 'Set milling pass parameters', op?.setupId === context.setup.id && passFields.length > 0,
      passFields.map(key => field(key, `${key === 'stepdown_mm' ? 'Stepdown' : 'Stepover'}${valueOf(op, key) === undefined ? ' (tool default)' : ''}`,
        'number', valueOf(op, key), false, { unit: 'mm', min: 0 })),
      'Select a facing, roughing, pocket or contour operation in this setup. Contour accepts stepdown only.'),
    { ...action('suppress-operation', 'Suppress the entire related operation', op?.setupId === context.setup.id && op.enabled, [], 'Select one enabled related operation in this setup.'), affectedFeatureIds: op?.featureIds ?? [], affectedRegionIds: op?.regionIds ?? [] },
    action('reset-field', 'Reset one field to automatic', resetOptions.length > 0, [
      field('scope', 'Override target', 'select', context.feature ? 'feature' : 'operation', true, { options: [context.feature && { value: 'feature', label: 'Feature' }, op && { value: 'operation', label: 'Operation' }].filter(Boolean) }),
      field('field', 'Field', 'select', undefined, true, { options: resetOptions }),
    ], 'No supported user or tool override is present for this target.'),
  ];
}

function invalidateExit(feature, operation) {
  for (const entity of [feature, operation].filter(Boolean)) resetOverride(entity, 'exit_clear_mm');
  if (feature?.geometry?.definition?.kind === 'hole') delete feature.geometry.definition.exit_clear_mm;
}
function applyCommand(document, target, context, action, values) {
  const setupId = context.setup.id;
  let feature = document.features.find(entity => entity.id === target.featureId);
  let region = document.regions.find(entity => entity.id === target.regionId);
  let operation = document.operations.find(entity => entity.id === (context.operation?.id ?? (context.operations.length === 1 ? context.operations[0].id : null)));
  const allow = names => requireEdit(Object.keys(values).every(key => names.includes(key)), 'This action contains unsupported fields');
  const set = (entity, key, value) => setOverride(entity, key, value);
  if (action === 'add-hole') {
    allow([...HOLE_FIELDS, 'toolId']);
    requireEdit(HOLE_GEOMETRY.every(key => own(values, key)), 'An explicit missed hole needs center, diameter, top_z, bottom_z and bottom semantics');
    requireEdit(values.top_z > values.bottom_z, 'Hole top_z must be above bottom_z');
    const definition = { kind: 'hole', units: 'mm', space: 'setup', setupId, ...Object.fromEntries(HOLE_FIELDS.filter(key => own(values, key)).map(key => [key, values[key]])) };
    feature = createFeature({ geometry: createGeometryReference(document.source, { selection: 'manual', definition }) });
    set(feature, 'kind', 'hole'); document.features.push(feature);
    operation = createOperation({ setupId, featureIds: [feature.id] }); set(operation, 'kind', 'holes'); document.operations.push(operation);
    if (own(values, 'toolId')) set(operation, 'toolId', values.toolId);
  } else if (action === 'add-pocket-region' || action === 'add-contour-region') {
    allow(['outer', 'holes', 'top_z', 'floor_z', 'toolId']);
    requireEdit(own(values, 'outer') && own(values, 'floor_z') && (action === 'add-contour-region' || own(values, 'top_z')), 'A manual region needs an explicit boundary and cutting levels');
    region = createRegion({ geometry: createGeometryReference(document.source, { selection: 'manual', definition: { kind: 'polygon', units: 'mm', space: 'setup', setupId, outer: values.outer, holes: values.holes ?? [] } }) });
    document.regions.push(region);
    operation = createOperation({ setupId, regionIds: [region.id] }); set(operation, 'kind', action === 'add-pocket-region' ? 'pocket' : 'contour');
    for (const key of ['top_z', 'floor_z', 'toolId']) if (own(values, key)) set(operation, key, values[key]);
    document.operations.push(operation);
  } else if (action === 'correct-hole') {
    allow([...HOLE_FIELDS, 'toolId']);
    const changesGeometry = HOLE_GEOMETRY.some(key => own(values, key) && canonicalJson(values[key]) !== canonicalJson(valueOf(feature, key) ?? feature.geometry?.definition?.[key] ?? valueOf(operation, key === 'center' ? 'centers' : key)));
    if (changesGeometry) invalidateExit(feature, operation);
    for (const key of HOLE_FIELDS.filter(key => own(values, key))) {
      if (feature.geometry?.definition?.kind === 'hole') feature.geometry.definition[key] = copy(values[key]);
      if (key === 'exit_clear_mm') set(operation, key, values[key]);
      else if (authored(operation, key === 'center' ? 'centers' : key)) set(operation, key === 'center' ? 'centers' : key, key === 'center' ? [values[key]] : values[key]);
      else set(feature, key, values[key]);
    }
    if (own(values, 'toolId')) set(operation, 'toolId', values.toolId);
  } else if (action === 'assign-operation') {
    const polygon = region?.geometry?.definition?.kind === 'polygon';
    allow(polygon ? ['kind', 'toolId', 'outer', 'holes', 'top_z', 'floor_z'] : ['kind', 'toolId']);
    if (own(values, 'outer') || own(values, 'holes')) requireEdit(context.operations.length === 1, 'A shared region boundary cannot be changed by a single-operation assignment', 'SHARED_GEOMETRY');
    if (own(values, 'kind')) {
      requireEdit(polygon ? ['pocket', 'contour'].includes(values.kind) : values.kind === valueOf(operation, 'kind'), 'This strategy has no native geometry conversion', 'UNSUPPORTED_STRATEGY');
      set(operation, 'kind', values.kind);
    }
    for (const key of ['toolId', 'top_z', 'floor_z']) if (own(values, key)) set(operation, key, values[key]);
    for (const key of ['outer', 'holes']) if (own(values, key)) region.geometry.definition[key] = copy(values[key]);
  } else if (action === 'set-operation-parameters') {
    const supported = passFieldsFor(operation);
    allow(supported);
    for (const key of supported) if (own(values, key)) set(operation, key, values[key]);
  } else if (action === 'suppress-operation') {
    allow([]); operation.enabled = false;
  } else if (action === 'reset-field') {
    allow(['scope', 'field']);
    requireEdit(['feature', 'operation'].includes(values.scope) && RESET_FIELDS.includes(values.field), 'Select one supported override origin and field');
    requireEdit(!PASS_FIELDS.includes(values.field) || values.scope === 'operation', 'Pass parameters belong to the selected operation');
    const entity = values.scope === 'feature' ? feature : operation;
    requireEdit(entity && authored(entity, values.field), 'The selected field has no user or tool override', 'NO_OVERRIDE');
    requireEdit(!(entity === feature && feature.geometry?.selection === 'manual' && HOLE_GEOMETRY.includes(values.field)), 'Manual geometry has no automatic baseline to reset', 'NO_AUTOMATIC_GEOMETRY');
    if (HOLE_GEOMETRY.includes(values.field) || values.field === 'centers') requireEdit(feature && context.operations.length === 1 && operation?.featureIds.length === 1 && !operation.regionIds.length, 'Geometry reset requires one explicitly selected feature and its single operation, so old feature and operation clearance can both be invalidated', 'SHARED_GEOMETRY');
    if (HOLE_GEOMETRY.includes(values.field) || values.field === 'centers') invalidateExit(feature, operation);
    resetOverride(entity, values.field);
  }
  return { featureId: feature?.id, regionId: region?.id, operationId: operation?.id, operationIds: operation ? [operation.id] : [] };
}

/** The selected setup's real ordered prefix preserves stock causality. Other
 * unresolved entities remain in the full saved document and do not block edits. */
function validationRequest(candidate, setupId, operationIds) {
  const project = copy(candidate);
  const ordered = project.operations.filter(op => op.setupId === setupId);
  const last = Math.max(...operationIds.map(id => ordered.findIndex(op => op.id === id)));
  project.setups = project.setups.filter(setup => setup.id === setupId);
  project.operations = ordered.slice(0, last + 1);
  const stamp = { requestId: newId('feature-edit-request'), generationId: newId('feature-edit-generation'),
    projectId: project.id, projectRevision: project.revision, projectFingerprint: projectFingerprint(project), sourceHash: project.source.contentHash };
  return freeze({ project, stamp, candidateFingerprint: projectFingerprint(candidate), operationIds: [...operationIds], scope: 'selected_setup_ordered_prefix' });
}
function checkedValidation(response, request) {
  requireEdit(object(response) && response.candidateFingerprint === request.candidateFingerprint, 'Native edit evidence belongs to another candidate', 'STALE_VALIDATION');
  const matches = stamp => stamp && Object.keys(request.stamp).every(key => stamp[key] === request.stamp[key]);
  requireEdit(matches(response.stamp ?? response.result?.stamp), 'Native edit evidence has a stale source or generation stamp', 'STALE_VALIDATION');
  if (typeof response.unavailableReason === 'string') return { status: 'unresolved', scope: request.scope, reason: response.unavailableReason, operationIds: request.operationIds };
  const result = response.result;
  requireEdit(object(result) && matches(result.stamp) && Array.isArray(result.operationOutcomes), 'Native edit evidence lacks bound operation outcomes', 'INVALID_VALIDATION');
  // Reuse canonical resolution rather than inventing a second geometry mapper.
  // Fresh native mesh fields may be additional keys; authoritative resolved
  // intent, scene and operation order must match the actual returned plan.
  const expectedPlan = resolvedPlan(request.project), expectedSetup = expectedPlan.setups[0];
  const actualSetup = result.plan?.setups?.find(setup => setup.id === expectedSetup.id);
  requireEdit(actualSetup && canonicalJson(result.plan.source) === canonicalJson(expectedPlan.source)
    && result.plan.units === 'mm' && result.plan.setups.length === 1
    && Object.keys(expectedSetup).filter(key => key !== 'operations').every(key => canonicalJson(actualSetup[key]) === canonicalJson(expectedSetup[key]))
    && canonicalJson(actualSetup.operations?.map(op => op.id)) === canonicalJson(expectedSetup.operations.map(op => op.id))
    && expectedSetup.operations.every((op, index) => Object.keys(op).every(key => canonicalJson(actualSetup.operations[index][key]) === canonicalJson(op[key]))),
  'Native edit evidence contains a different resolved operation payload or setup scene', 'STALE_VALIDATION');
  const outcomes = result.operationOutcomes;
  const known = new Set(request.project.operations.map(op => op.id));
  requireEdit(outcomes.every(outcome => known.has(outcome.id)) && new Set(outcomes.map(outcome => outcome.id)).size === outcomes.length
    && request.operationIds.every(id => outcomes.some(outcome => outcome.id === id)), 'Native evidence does not cover the exact edited operation IDs', 'INVALID_VALIDATION');
  const selected = outcomes.filter(outcome => request.operationIds.includes(outcome.id));
  const programChecked = program => canonicalJson(program.stamp) === canonicalJson(result.stamp)
    && typeof program.nc === 'string' && program.nc.length > 0 && Number.isSafeInteger(program.motions) && program.motions > 0
    && program.checks?.motion_readback === 'passed' && program.checks?.restricted_linuxcnc_modal_readback === 'passed' && program.checks?.lines_checked > 0
    && program.verification?.fixtureBodies === request.project.setups[0].fixtures.length
    && program.verification?.clearMotions === program.motions && program.verification?.uncertainMotions === 0 && program.uncertainMaterialReports === 0;
  const checked = result.status === 'complete' && selected.every(outcome => outcome.status === 'generated'
    && result.programs?.some(program => program.setup === request.project.setups[0].id && programChecked(program)
      && program.operations?.some(range => range.id === outcome.id && Number.isSafeInteger(range.start) && Number.isSafeInteger(range.end)
        && range.start >= 0 && range.end > range.start && range.end <= program.motions
        && range.start === outcome.motionRange?.start && range.end === outcome.motionRange?.end)));
  return { status: checked ? 'native_checked' : 'unresolved', scope: request.scope, operationIds: request.operationIds,
    reason: checked ? 'Selected operations generated with declared continuous checks and post readback in the ordered setup prefix; this is not export approval.' : result.post_error ?? (result.status === 'complete' ? 'Native generation did not supply complete stamped check and emitted motion-range evidence.' : selected.map(outcome => outcome.reason ?? outcome.error ?? outcome.status).join('; ')),
    outcomes: copy(selected), resultFingerprint: result.resultFingerprint ?? null };
}

/** Tokens are bounded, caller-local string lookup IDs, not security credentials.
 * A single foreground editor writes one ProjectStore. Reopen/undo/edit, catalog
 * replacement, or setup selection invalidates a pending command after any await.
 *
 * validateNative(request) receives {project, stamp, candidateFingerprint,
 * operationIds, scope:'selected_setup_ordered_prefix'}. Resolve that project's
 * plan with its supplied stamp and current detector bindings, then run the real
 * native engine using libraryFromProject(project). Return
 * {stamp, candidateFingerprint, result}, or a source-bound
 * {stamp, candidateFingerprint, unavailableReason} when native evidence cannot
 * be requested. A transport exception rolls back this attempt; a well-bound
 * native refusal stores schema-valid intent with unresolved validation.
 * Missing validateNative also permits unresolved intent, without check claims.
 * Native validation results stay local to this editor and are never persisted.
 */
export function createFeatureEdits({ store, getCatalog, getSetupId, validateNative } = {}) {
  requireEdit(store instanceof ProjectStore && typeof getCatalog === 'function' && typeof getSetupId === 'function', 'Feature edits require a ProjectStore and current catalog/setup getters');
  const tokens = new Map(); let disposed = false; let pending = false; let latest = null;
  const fresh = entry => !disposed && entry.document === store.document && entry.catalog === getCatalog() && entry.setupId === getSetupId()
    && (!entry.selection || resolveSelection(entry.catalog, entry.selection).status === 'resolved');
  return {
    describe(target = {}) {
      let context; let error;
      try { context = contextFor(store.document, getCatalog(), getSetupId(), target); }
      catch (caught) { error = caught; }
      if (error) return freeze({ version: 1, target: copy(target), token: null, facts: [], corrections: [], actions: [], limitations: [...LIMITATIONS, error.message], unavailable: { code: error.code ?? 'TARGET_UNAVAILABLE', reason: error.message } });
      const token = newId('feature-edit');
      tokens.set(token, { document: store.document, catalog: getCatalog(), setupId: getSetupId(), target: copy(target), selection: context.selection });
      while (tokens.size > 32) tokens.delete(tokens.keys().next().value);
      const sourceIds = context.selection?.items.map(item => item.id) ?? [];
      const facts = sourceIds.flatMap(id => {
        const match = featureById(getCatalog(), id);
        return match.status === 'resolved' ? [{ key: `source:${id}`, label: `Source ${id}`, value: copy(match.candidates[0].record), origin: 'source', readOnly: true }] : [];
      });
      if (context.feature?.geometry?.definition) facts.push({ key: 'manual-definition', label: 'Authored geometry', value: copy(context.feature.geometry.definition), origin: 'user', readOnly: true });
      if (context.region?.geometry?.definition) facts.push({ key: 'manual-region', label: 'Authored region', value: copy(context.region.geometry.definition), origin: 'user', readOnly: true });
      const op = context.operation ?? (context.operations.length === 1 ? context.operations[0] : null);
      const corrections = [['feature', context.feature], ['operation', op]].flatMap(([scope, entity]) => entity ? RESET_FIELDS.filter(key => own(entity.values, key)).map(key => ({
        key, label: key, scope, value: effectiveValue(entity, key)?.value ?? null, origin: effectiveValue(entity, key)?.origin ?? null,
        ...(own(entity.values[key], 'auto') ? { automaticValue: copy(entity.values[key].auto) } : {}), canReset: authored(entity, key) && !(scope === 'feature' && entity.geometry?.selection === 'manual' && HOLE_GEOMETRY.includes(key)),
      })) : []);
      return freeze({ version: 1, target: copy(target), token, facts, corrections, actions: descriptors(store.document, context), limitations: LIMITATIONS,
        validation: latest?.document === store.document ? copy(latest.value) : { status: 'not_validated' } });
    },
    async apply(intent) {
      const entry = tokens.get(intent?.token);
      if (!entry || !fresh(entry)) return unavailable('STALE_EDIT', 'The edit selection changed; refresh its descriptor before applying.');
      if (pending) return unavailable('EDIT_PENDING', 'Another feature edit is awaiting native evidence.');
      try {
        const context = contextFor(store.document, entry.catalog, entry.setupId, entry.target);
        const action = descriptors(store.document, context).find(item => item.id === intent.action);
        requireEdit(action?.available, action?.reason ?? 'This action is not supported', 'ACTION_UNAVAILABLE');
        const candidate = copy(store.document), values = parseValues(intent.values);
        const identities = applyCommand(candidate, entry.target, context, intent.action, values);
        validateProject(candidate);
        if (projectFingerprint(candidate) === store.fingerprint) return unavailable('NO_CHANGE', 'This command does not change the stored intent.');
        candidate.revision += 1;
        let validation = { status: 'intent_only', scope: 'selected_setup_ordered_prefix', reason: 'Operation suppression stores intent and invalidates prior generated results.', operationIds: identities.operationIds };
        const enabledTarget = candidate.operations.some(op => op.enabled && identities.operationIds.includes(op.id));
        if (!enabledTarget) validation.reason = 'The edited operation is disabled; its intent is stored without requesting machining evidence.';
        if (intent.action !== 'suppress-operation' && enabledTarget) {
          const request = validationRequest(candidate, entry.setupId, identities.operationIds);
          validation = { status: 'unresolved', scope: request.scope, reason: 'Native validation is unavailable; intent is stored without machining evidence.', operationIds: identities.operationIds };
          const issues = generationIssues(request.project);
          if (issues.length) validation.reason = `Ordered setup prefix has unresolved targets: ${issues.map(issue => `${issue.operationId}/${issue.entityId}: ${issue.reason}`).join('; ')}`;
          else if (typeof validateNative === 'function') {
            pending = true;
            const response = await validateNative(request);
            if (!fresh(entry)) return unavailable('STALE_EDIT', 'The document, source, setup or selection changed while native validation ran.');
            validation = checkedValidation(response, request);
          }
        }
        if (!fresh(entry)) return unavailable('STALE_EDIT', 'The edit context changed before commit.');
        const committed = { id: candidate.id, revision: candidate.revision, fingerprint: projectFingerprint(candidate) };
        store.transact(`Feature edit: ${intent.action}`, draft => Object.assign(draft, candidate));
        tokens.delete(intent.token);
        // Synchronous subscribers may edit, undo/reopen, dispose this editor or
        // apply another command before transact returns. The intent committed,
        // but its evidence cannot describe a replacement document or context.
        const current = !disposed && entry.catalog === getCatalog() && entry.setupId === getSetupId()
          && store.document.id === committed.id && store.revision === committed.revision && store.fingerprint === committed.fingerprint;
        if (current) latest = { document: store.document, value: validation };
        else validation = { status: 'not_validated', scope: validation.scope, operationIds: identities.operationIds,
          reason: 'The edit was applied, but its document or editor context changed during commit; no current validation is claimed.' };
        return { status: 'applied', ...identities, revision: committed.revision, validation };
      } catch (error) { return unavailable(error.code ?? 'VALIDATION_UNAVAILABLE', error.message); }
      finally { pending = false; }
    },
    dispose() { disposed = true; tokens.clear(); latest = null; },
  };
}
