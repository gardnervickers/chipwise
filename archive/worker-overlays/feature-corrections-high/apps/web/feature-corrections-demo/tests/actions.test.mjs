// Every correction action through the real createFeatureEdits API, driven the
// way the panel drives it: open, raw input, local evaluation, one apply().
import test from 'node:test';
import assert from 'node:assert/strict';
import { effectiveValue, setOverride } from '../../../../.cache/feature-corrections-context/project/index.js';
import { NATIVE_UNAVAILABLE } from '../fixture.js';
import { harness, protocolEvidence, text } from './helpers.mjs';

const op = (fx, id) => fx.store.document.operations.find((item) => item.id === id);
const feature = (fx, id) => fx.store.document.features.find((item) => item.id === id);

test('add-hole: required fields gate locally, then one intent stores a manual hole that stays unresolved without native evidence', async () => {
  const { fx, fc, c, intents, applied } = harness();
  fc.show({ featureId: 'hole-A' });
  assert.equal(c.open('add-hole'), true);
  const blocked = await c.submit();
  assert.equal(blocked.status, 'blocked');
  assert.deepEqual(blocked.problems.filter((p) => p.missing).map((p) => p.key), ['center', 'diameter', 'top_z', 'bottom_z']);
  assert.equal(intents.length, 0, 'Local gaps never reach apply()');
  assert.match(text(fc.html()), /Still needed: Center, Diameter, Top Z, Bottom Z/);

  c.setPoint('center', 0, '92'); c.setPoint('center', 1, '32');
  c.setValue('diameter', '4.2'); c.setValue('top_z', '-1'); c.setValue('bottom_z', '−11');
  c.setValue('toolId', 'drill4.2');
  assert.match(fc.html(), /Exit clearance/, 'Through holes reveal the exit clearance field');
  assert.match(text(fc.html()), /Exit clearance needed to generate a through hole/, 'Said up front, not as "optional"');
  assert.match(text(fc.html()), /Without it, a through hole is saved but stays unresolved/);
  c.setValue('bottom', 'flat');
  assert.doesNotMatch(fc.html(), /data-key="exit_clear_mm"/, 'Exit clearance is only offered for through holes');
  c.setValue('bottom', 'through');
  const result = await c.submit();

  assert.equal(result.status, 'applied', result.reason);
  assert.deepEqual(intents, [{ token: intents[0].token, action: 'add-hole', values: { center: [92, 32], diameter: 4.2, top_z: -1, bottom_z: -11, bottom: 'through', toolId: 'drill4.2' } }]);
  const added = feature(fx, result.featureId);
  assert.equal(added.geometry.selection, 'manual');
  assert.deepEqual(added.geometry.definition.center, [92, 32]);
  assert.equal(result.validation.status, 'unresolved');
  assert.equal(result.validation.reason, NATIVE_UNAVAILABLE);
  assert.equal(applied.length, 1);
  assert.deepEqual(applied[0].info, { target: { featureId: 'hole-A' }, action: 'add-hole' });
  const page = text(fc.html());
  assert.match(page, /Hole added/);
  assert.match(page, /Saved without machining evidence/);
  assert.match(page, /No native engine artifact is loaded/);
  assert.match(page, /Not export approval and not a physical machining check/);
  assert.equal(fc.inspect().draft, null);
});

test('correct-hole: prefilled current values are not resubmitted; only the changed diameter becomes a user value', async () => {
  const { fx, fc, c, intents } = harness();
  fc.show({ featureId: 'hole-A' });
  c.open('correct-hole');
  const before = c.evaluate();
  assert.deepEqual(before.values, {}, 'Opening a correction changes nothing');
  assert.equal(before.problems[0].nothing, true);
  assert.match(text(fc.html()), /Change at least one value to apply/);
  c.setValue('diameter', '4.2');
  assert.deepEqual(c.evaluate().values, {}, 'Typing the same value is not a change');
  c.setValue('diameter', '5');
  assert.match(text(fc.html()), /Changed from 4.2 mm/);
  assert.match(text(fc.html()), /clears the old exit clearance/);
  const result = await c.submit();
  assert.equal(result.status, 'applied', result.reason);
  assert.deepEqual(intents.at(-1).values, { diameter: 5 });
  assert.deepEqual(effectiveValue(feature(fx, 'hole-A'), 'diameter'), { value: 5, origin: 'user' });
  assert.equal(effectiveValue(feature(fx, 'hole-A'), 'center'), null, 'Untouched center gets no override');
  assert.equal(effectiveValue(op(fx, 'drill-A'), 'toolId').origin, 'auto', 'Untouched tool stays detected');
  const page = text(fc.html());
  assert.match(page, /Diameter feature 5 mm Your value Detected 4.2 mm/);
});

test('add-pocket-region: the boundary editor (rectangle, vertex edits, pasted inner boundary) submits exact setup-local rings', async () => {
  const { fx, fc, c, intents } = harness({ validateNative: protocolEvidence });
  fc.show({});
  c.open('add-pocket-region');
  c.setScratch('rect:outer:', 'x', '10'); c.setScratch('rect:outer:', 'y', '8');
  c.setScratch('rect:outer:', 'w', '-5'); c.setScratch('rect:outer:', 'h', '20');
  assert.equal(c.editRing('outer', null, 'rectangle'), false, 'A negative width is refused locally');
  assert.match(text(fc.html()), /width and height above 0/);
  c.setScratch('rect:outer:', 'w', '30');
  assert.equal(c.editRing('outer', null, 'rectangle'), true);
  c.editRing('outer', null, 'add-vertex', 2);
  c.setCell('outer', null, 2, 0, '45'); c.setCell('outer', null, 2, 1, '18');
  c.editRings('holes', 'add');
  c.setScratch('paste:holes:0', null, '[[18,12],[24,12],[24,20]]');
  assert.equal(c.editRing('holes', 0, 'paste'), true);
  c.setValue('top_z', '0'); c.setValue('floor_z', '-3'); c.setValue('toolId', 'em6');
  const page = fc.html();
  assert.match(page, /class="fc-preview-svg"/, 'Preview is drawn from the typed vertices');
  assert.match(text(page), /Area \d/);
  const result = await c.submit();
  assert.equal(result.status, 'applied', result.reason);
  assert.deepEqual(intents.at(-1).values, {
    outer: [[10, 8], [40, 8], [45, 18], [40, 28], [10, 28]], holes: [[[18, 12], [24, 12], [24, 20]]], top_z: 0, floor_z: -3, toolId: 'em6' });
  const region = fx.store.document.regions.find((item) => item.id === result.regionId);
  assert.deepEqual(region.geometry.definition.holes, [[[18, 12], [24, 12], [24, 20]]]);
  assert.equal(region.geometry.definition.space, 'setup');
  assert.equal(result.validation.status, 'native_checked', 'Protocol fixture reaches the native_checked gate');
  const shown = text(fc.html());
  assert.match(shown, /Native checks ran for this edit/);
  assert.match(shown, /Not export approval/);
  assert.equal(fx.store.generated, null, 'Edit validation never becomes generation authority');
});

test('add-contour-region: top level is optional, floor and boundary are required; arcs pass through as bulge values', async () => {
  const { fx, fc, c, intents } = harness();
  fc.show({});
  c.open('add-contour-region');
  c.setValue('floor_z', '-2');
  let blocked = await c.submit();
  assert.deepEqual(blocked.problems.map((p) => p.key), ['outer']);
  c.setValue('outer', [[0, 0], [20, 0, 0.5], [20, 10], [0, 10]]);
  c.setValue('top_z', '-3');
  blocked = await c.submit();
  assert.equal(blocked.problems[0].key, 'floor_z', 'Floor must sit below the top');
  assert.match(blocked.problems[0].message, /Floor Z must be below Top Z/);
  c.setValue('top_z', '');
  const result = await c.submit();
  assert.equal(result.status, 'applied', result.reason);
  assert.deepEqual(intents.at(-1).values, { outer: [[0, 0], [20, 0, 0.5], [20, 10], [0, 10]], floor_z: -2 });
  assert.equal(effectiveValue(fx.store.document.operations.at(-1), 'kind').value, 'contour');
});

test('assign-operation on a manual region: strategy and floor change; untouched tool and boundary are not resubmitted', async () => {
  const { fx, fc, c, intents } = harness();
  fc.show({ regionId: 'pocket-1' });
  c.open('assign-operation');
  const markup = fc.html();
  assert.match(markup, /role="radiogroup"/, 'Pocket/contour is a segmented choice');
  assert.match(text(markup), /Region geometry/);
  assert.doesNotMatch(markup, /data-key="outer"/, 'Region geometry starts collapsed');
  c.toggle('draft.geometry');
  assert.match(fc.html(), /data-key="outer"/);
  c.setValue('kind', 'contour'); c.setValue('floor_z', '-4');
  const result = await c.submit();
  assert.equal(result.status, 'applied', result.reason);
  assert.deepEqual(intents.at(-1).values, { kind: 'contour', floor_z: -4 });
  assert.equal(effectiveValue(op(fx, 'pocket-op'), 'kind').value, 'contour');
  assert.equal(effectiveValue(op(fx, 'pocket-op'), 'toolId').value, 'em6');
});

test('assign-operation on a drilled hole: tools come from the saved snapshot only; an existing unknown ID stays visible', async () => {
  const { fx, fc, c, intents } = harness();
  fc.show({ operationId: 'drill-A' });
  c.open('assign-operation');
  assert.match(text(fc.html()), /Drill holes · the only strategy with native geometry here/);
  const markup = fc.html();
  assert.doesNotMatch(markup, /<input[^>]*data-key="toolId"/, 'No free-text tool ID entry');
  assert.doesNotMatch(markup, /Enter another saved ID/);
  const offered = [...markup.matchAll(/<option value="([^"]*)"/g)].map((match) => match[1]);
  assert.deepEqual(offered, fx.store.document.snapshots.tools.map((tool) => tool.id));
  c.setValue('toolId', 'em6');
  const result = await c.submit();
  assert.equal(result.status, 'applied', result.reason);
  assert.deepEqual(intents.at(-1).values, { toolId: 'em6' });
  assert.equal(effectiveValue(op(fx, 'drill-A'), 'toolId').value, 'em6');

  // A value saved elsewhere that isn't in the snapshot is shown honestly, not hidden or retyped.
  fx.store.transact('Saved elsewhere', (draft) => setOverride(draft.operations.find((item) => item.id === 'drill-A'), 'toolId', 'spot-90'));
  fc.show({ operationId: 'drill-A' });
  c.open('assign-operation');
  assert.match(fc.html(), /<option value="spot-90" selected>spot-90 \(not in this project’s library\)/);
});

test('suppress-operation lists what stops being cut and stores intent only', async () => {
  const { fx, fc, c, intents } = harness();
  fc.show({ featureId: 'hole-B' });
  const descriptor = fc.inspect();
  assert.ok(descriptor.descriptorToken);
  c.open('suppress-operation');
  const page = text(fc.html());
  assert.match(page, /It stops machining/);
  assert.match(page, /Hole ⌀ 6.6 at X70 Y20/); assert.match(page, /Hole ⌀ 6.6 at X70 Y44/);
  assert.match(page, /The whole operation stops making toolpaths, for everything it machines/);
  assert.match(page, /There is no unsuppress action here\. Only Undo brings it back, and Undo first reverts any edits made after it\./);
  assert.doesNotMatch(page, /Undo restores it/);
  const result = await c.submit();
  assert.equal(result.status, 'applied', result.reason);
  assert.deepEqual(intents.at(-1).values, {});
  assert.equal(op(fx, 'drill-BC').enabled, false);
  assert.equal(result.validation.status, 'intent_only');
  const after = text(fc.html());
  assert.match(after, /Saved as intent only/);
  assert.match(after, /There is no unsuppress action here\. Undo reverts the latest project change; if nothing else has changed since this suppression, that brings the operation back\./);
  assert.doesNotMatch(fc.html(), /data-action="(unsuppress|enable|include)/, 'No invented unsuppress action');
  assert.doesNotMatch(after, /This operation is suppressed/, 'Suppressed state is not inferred from the descriptor');
});

test('reset-field: a correction row offers Reset to detected; the scope follows where your value is', async () => {
  const { fx, fc, c, intents } = harness();
  fc.show({ featureId: 'hole-A' });
  c.open('correct-hole'); c.setValue('diameter', '5'); await c.submit();
  assert.match(fc.html(), /data-fc-act="reset" data-scope="feature" data-field="diameter"/);
  assert.equal(c.open('reset-field', { scope: 'feature', field: 'diameter' }), true);
  assert.match(text(fc.html()), /Diameter on the feature 5 mm → 4.2 mm/);
  assert.match(text(fc.html()), /also clears any exit clearance/);
  const result = await c.submit();
  assert.equal(result.status, 'applied', result.reason);
  assert.deepEqual(intents.at(-1).values, { scope: 'feature', field: 'diameter' });
  assert.deepEqual(effectiveValue(feature(fx, 'hole-A'), 'diameter'), { value: 4.2, origin: 'auto' });

  // A region has operation values only: the reset opens on the operation scope.
  fc.show({ regionId: 'pocket-1' });
  const region = fc.html();
  assert.match(region, /data-field="toolId"[^>]*>Clear your value</, 'No detected tool to go back to');
  assert.doesNotMatch(region, /data-field="toolId"[^>]*>Reset to detected/);
  c.open('reset-field');
  const draft = fc.inspect().draft;
  assert.equal(draft.raw.scope, 'operation');
  assert.equal(draft.raw.field, '', 'More than one value: the choice is left to you');
  c.setValue('field', 'toolId');
  assert.match(text(fc.html()), /no detected value .*Clear value/);
  const cleared = await c.submit();
  assert.equal(cleared.status, 'applied', cleared.reason);
  assert.equal(effectiveValue(op(fx, 'pocket-op'), 'toolId'), null);
});

test('every descriptor field type renders a dedicated control, never a raw JSON editor', () => {
  const { fc, c } = harness();
  fc.show({ featureId: 'hole-A' });
  const seen = new Set();
  const controls = { number: /data-fc-input="value"/, point2: /data-fc-input="point"/, select: /role="radiogroup"|data-fc-input="select"/,
    'tool-id': /data-fc-input="select" data-key="toolId"/, ring: /class="fc-ring"/, rings: /Add inner boundary/ };
  for (const [target, action] of [[{ featureId: 'hole-A' }, 'add-hole'], [{ featureId: 'hole-A' }, 'add-pocket-region'], [{ regionId: 'pocket-1' }, 'reset-field']]) {
    fc.show(target);
    c.open(action);
    const markup = fc.html();
    for (const field of fc.controller.view().entry.draft.action.fields) {
      assert.match(markup, controls[field.type], `${action}.${field.key} (${field.type}) has its control`);
      seen.add(field.type);
    }
    assert.doesNotMatch(markup, /<textarea[^>]*data-key=/, 'No field is edited as a JSON textarea');
    c.cancel();
  }
  assert.deepEqual([...seen].sort(), ['number', 'point2', 'ring', 'rings', 'select', 'tool-id']);
});
