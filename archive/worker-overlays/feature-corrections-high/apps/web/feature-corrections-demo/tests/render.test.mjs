// What the panel says: source facts vs manual intent, meaningful unavailable
// reasons, honest validation scope, escaping, and the pure helpers behind it.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createFeature, createGeometryReference, createOperation, createSetup, setOverride } from '../../../../.cache/feature-corrections-context/project/index.js';
import * as module from '../../src/ui/feature-corrections.js';
import { analysis } from '../fixture.js';
import { harness, protocolEvidence, text } from './helpers.mjs';

const { esc, evaluateDraft, parseNumber, parsePasted, ringFindings } = module.__testing;
const OVERCLAIM = /\bverified\b|\bapproved\b|\bsafe to (run|cut|machine)\b|\bready to run\b|\bguaranteed?\b/i;

test('the host API is small: createFeatureCorrections and contextKeyFor, plus a test-only namespace', () => {
  assert.deepEqual(Object.keys(module).sort(), ['__testing', 'contextKeyFor', 'createFeatureCorrections']);
});

test('recognition is a frame-free read-only summary: no model-frame location or axis, no raw ID, no record dump', async () => {
  const { fc, c } = harness();
  fc.show({ featureId: 'hole-A' });
  let page = text(fc.html());
  assert.match(page, /From recognition Recognized feature Read-only ⌀ 4\.2 mm · 10 mm deep · Through/);
  assert.match(page, /Read-only ⌀ 4\.2 mm · 10 mm deep · Through Position isn’t repeated here\./);
  assert.doesNotMatch(page, /model coordinates|frame/i, 'No implementation jargon');
  for (const raw of [/Location/, /Axis/, /holes:31/, /Full record/, /Confidence/, /20, 20, −1/]) assert.doesNotMatch(page, raw);
  assert.match(page, /Your intent Nothing corrected here yet\. Machining uses the detected values\./);
  assert.doesNotMatch(fc.html(), /data-fc-input/, 'Facts have no inputs');

  c.open('correct-hole');
  page = text(fc.html());
  assert.doesNotMatch(page, /Location|Axis|holes:31/, 'Setup-coordinate inputs never sit next to raw model positions');
  c.setValue('diameter', '5'); c.setValue('toolId', 'em6'); await c.submit();
  page = text(fc.html());
  assert.match(page, /Diameter feature 5 mm Your value Detected 4\.2 mm/);
  assert.match(page, /Tool operation em6 Your value Detected drill4\.2/);
  assert.match(page, /Corrections 2 manual/);
  assert.match(page, /Detected values in use · \d+/);
  assert.match(page, /Recognized feature Read-only ⌀ 4\.2 mm/, 'Recognition facts are unchanged by corrections');
});

test('the "add missed" entry shows only the add actions; elsewhere they sit behind one disclosure', () => {
  const { fc, c } = harness();
  fc.show({});
  let page = text(fc.html());
  assert.match(page, /Add what recognition missed Add explicit missed hole/);
  for (const noise of [/From recognition/, /Your intent/, /Not available here/]) assert.doesNotMatch(page, noise);
  fc.show({ featureId: 'hole-A' });
  page = fc.html();
  assert.match(page, /data-name="add" aria-expanded="false"/);
  assert.doesNotMatch(page, /data-action="add-hole"/);
  c.toggle('add');
  assert.match(fc.html(), /data-action="add-hole"/);
});

test('manual geometry shows as entered intent: holes declare clearance explicitly, regions preview their boundary', async () => {
  const { fc, c } = harness();
  fc.show({});
  c.open('add-hole');
  c.setPoint('center', 0, '30'); c.setPoint('center', 1, '12'); c.setValue('diameter', '3'); c.setValue('top_z', '0'); c.setValue('bottom_z', '-11');
  const added = await c.submit();
  fc.show({ featureId: added.featureId, operationId: added.operationId });
  let page = text(fc.html());
  assert.match(page, /From recognition No recognized feature is linked to this selection\./);
  assert.match(page, /Hole you entered Manual Center X 30, Y 12 mm Diameter 3 mm Z range 0 to −11 mm Bottom Through Exit clearance not declared/);
  assert.match(page, /Setup top coordinates, mm\./);

  fc.show({ regionId: 'pocket-1' });
  page = fc.html();
  assert.match(text(page), /Region you entered Manual/);
  assert.match(text(page), /Boundary 4 vertices Inner none Space Setup top, mm/);
  assert.match(page, /class="fc-preview mini"><svg class="fc-preview-svg"/);
});

test('unavailable selections say what happened and what to do; retry is offered only where it can help', () => {
  const { fx, fc, c } = harness();
  const cases = [
    [{ featureId: 'hole-lost' }, /The recognized feature can’t be found The current recognition no longer contains the feature this item refers to\. Select the operation that machines it/, 'Source features ID holes:99 is missing', 'UNRESOLVED_SELECTION'],
    [{ featureId: 'ghost' }, /This item isn’t in the project now It may have been removed by Undo\. Select another item\./, 'Unknown durable featureId', 'TARGET_UNAVAILABLE'],
  ];
  for (const [target, plain, reason, code] of cases) {
    fc.show(target);
    const page = text(fc.html());
    assert.match(page, plain); assert.match(page, new RegExp(reason)); assert.match(page, new RegExp(code));
    assert.doesNotMatch(fc.html(), /data-fc-act="refresh"/, 'Repeating the same describe would not help here');
    assert.doesNotMatch(fc.html(), /data-fc-act="open"/, 'No actions are offered against an unavailable selection');
  }
  fx.store.transact('Second setup', (draft) => {
    draft.setups.push(createSetup({ id: 'side' }));
    draft.operations.push(createOperation({ id: 'side-op', setupId: 'side', values: { kind: { auto: 'facing' } } }));
  });
  fc.show({ operationId: 'side-op' });
  assert.match(text(fc.html()), /Setup doesn’t match Choose the setup this item belongs to, then check again\. The operation belongs to another setup SETUP_UNAVAILABLE Check again/);
  fx.setSetup('missing');
  fc.show({ featureId: 'hole-A' });
  assert.match(text(fc.html()), /Select an existing setup before editing features/);
  fx.setSetup('top');
  fx.redetect({ ...analysis, binding: { source_sha256: 'd'.repeat(64), part: 0 } });
  fc.show({ featureId: 'hole-A' });
  assert.match(text(fc.html()), /Recognition doesn’t match this part Run recognition for the current source and part, then check again\. Current recognition belongs to a different source or selected part/);
  fx.redetect();
  assert.equal(c.refresh(), true, 'Check again re-describes');
  assert.ok(fc.inspect().descriptorToken);
});

test('unavailable actions use plain requirement and next-step copy; the backend wording is behind Details', () => {
  const { fx, fc, c } = harness();
  fc.show({ featureId: 'hole-B' });
  assert.match(text(fc.html()), /Not available here · 2/);
  c.toggle('unavailable');
  let page = text(fc.html());
  assert.match(page, /Correct this hole Only a hole with its own drilling operation in this setup can be corrected here\. If it is drilled together with other holes, select that operation to change their tool\. “Add explicit missed hole” \(under Add what recognition missed\) adds a separate hole, but the grouped operation still drills the detected one; suppressing that operation stops every hole in it\. Details/);
  assert.match(page, /Reset one field to automatic Nothing here can be reset from this panel\./);
  // The advice names the real button and section the panel shows.
  assert.equal(fx.editor.describe({ featureId: 'hole-B' }).actions.find((action) => action.id === 'add-hole').label, 'Add explicit missed hole');
  assert.match(fc.html(), /data-name="add"[^>]*>.*Add what recognition missed/s);
  assert.doesNotMatch(page, /grouped or shared targets require explicit separate intent/, 'Backend wording starts collapsed');
  c.toggle('why:correct-hole');
  assert.match(text(fc.html()), /Hole correction requires one enabled single-feature hole operation in the selected setup; grouped or shared targets require explicit separate intent\./);
  assert.equal(c.open('correct-hole'), false);
  page = text(fc.html());
  assert.match(page, /Correct this hole: not available for this selection Only a hole with its own drilling operation/);
  assert.doesNotMatch(page, /suppressed/i, 'Nothing is inferred about why');
});

test('validation copy is scoped and never claims approval: unresolved, intent only, protocol native_checked', async () => {
  const pages = [];
  const add = async (validateNative) => {
    const { fc, c } = harness({ validateNative });
    fc.show({});
    c.open('add-pocket-region');
    c.setValue('outer', [[10, 10], [30, 10], [30, 20], [10, 20]]); c.setValue('top_z', '0'); c.setValue('floor_z', '-2');
    await c.submit();
    pages.push(text(fc.html()));
    return { fc, c };
  };
  await add('unavailable');
  await add('missing');
  const { fc, c } = await add(protocolEvidence);
  fc.show({ featureId: 'hole-B' }); c.open('suppress-operation'); await c.submit();
  pages.push(text(fc.html()));
  fc.show({ operationId: 'face-1' });
  pages.push(text(fc.html()));

  assert.match(pages[0], /Saved without machining evidence No native engine artifact is loaded in this demo/);
  assert.match(pages[1], /Saved without machining evidence Native validation is unavailable; intent is stored without machining evidence\./);
  assert.match(pages[2], /Native checks ran for this edit Selected operations generated with declared continuous checks and post readback in the ordered setup prefix; this is not export approval\./);
  assert.match(pages[2], /This setup only, operations in order up to the edited one\./);
  assert.match(pages[3], /Saved as intent only The edited operation is disabled; its intent is stored without requesting machining evidence\./);
  assert.doesNotMatch(pages[4], /Saved as intent only|Latest correction/, 'Another target’s latest validation is not shown as this item’s status');
  pages.pop();
  for (const page of pages) {
    assert.match(page, /Not export approval and not a physical machining check/);
    assert.doesNotMatch(page, OVERCLAIM);
  }
});

test('limitations are available in full on request, plus the approval boundary', () => {
  const { fx, fc, c } = harness();
  fc.show({ featureId: 'hole-A' });
  const { limitations } = fx.editor.describe({ featureId: 'hole-A' });
  assert.equal(limitations.length, 4);
  assert.ok(!limitations.some((line) => fc.html().includes(esc(line))), 'Collapsed by default');
  c.toggle('limits');
  for (const line of limitations) assert.ok(fc.html().includes(esc(line)), line);
  assert.match(text(fc.html()), /Not export approval and not a physical machining check/);
});

test('every interpolated value is escaped: IDs, tool names, reasons, host labels and typed input', async () => {
  const evil = '"><img src=x onerror=alert(1)>';
  const { fx, fc, c } = harness({ bind: { label: () => '<script>alert(2)</script>' } });
  fx.store.transact('Hostile names', (draft) => {
    draft.snapshots.tools.push({ id: evil, name: '<script>alert(3)</script>' });
    draft.features.push(createFeature({ id: evil, origin: 'detected', geometry: createGeometryReference(draft.source, { entityKeys: ['<svg onload=alert(4)>'] }) }));
    draft.operations.push(createOperation({ id: `op${evil}`, setupId: 'top', featureIds: [evil], values: { kind: { auto: 'holes' } } }));
    setOverride(draft.operations.find((op) => op.id === 'drill-A'), 'toolId', '<b onclick=alert(5)>');
  });
  const pages = [];
  fc.show({ featureId: evil }); pages.push(fc.html());
  fc.show({ operationId: 'drill-A' }); pages.push(fc.html());
  c.open('assign-operation'); pages.push(fc.html());
  c.cancel(); fc.show({ featureId: 'hole-A' }); c.open('correct-hole'); c.setValue('diameter', '<i>typed</i>"'); pages.push(fc.html());
  c.cancel(); fc.show({ operationId: 'drill-A' }); c.open('suppress-operation'); pages.push(fc.html());
  for (const page of pages) {
    assert.doesNotMatch(page, /<img|<script|<svg onload|<b onclick|<i>typed/);
  }
  assert.match(pages[0], /Source features ID &lt;svg onload=alert\(4\)&gt; is missing/);
  assert.match(pages[1], /&lt;b onclick=alert\(5\)&gt;/);
  assert.match(pages[2], /&lt;b onclick=alert\(5\)&gt; \(not in this project’s library\)/);
  assert.match(pages[3], /value="&lt;i&gt;typed&lt;\/i&gt;&quot;"/);
  assert.match(pages[4], /&lt;script&gt;alert\(2\)&lt;\/script&gt;/);
});

test('ARIA state attributes are explicit true/false strings', () => {
  const { fc, c } = harness();
  fc.show({ featureId: 'hole-A' });
  c.open('correct-hole');
  const values = [...fc.html().matchAll(/aria-(?:expanded|checked)="([^"]*)"/g)].map((match) => match[1]);
  assert.ok(values.length > 4);
  assert.ok(values.every((value) => value === 'true' || value === 'false'), values.join(','));
});

test('clearing every inner boundary of a manual region submits an explicit empty list', async () => {
  const { fx, fc, c, intents } = harness();
  fc.show({});
  c.open('add-pocket-region');
  c.setValue('outer', [[0, 0], [40, 0], [40, 30], [0, 30]]); c.setValue('holes', [[[10, 10], [20, 10], [20, 20]]]);
  c.setValue('top_z', '0'); c.setValue('floor_z', '-2');
  const added = await c.submit();
  fc.show({ regionId: added.regionId });
  c.open('assign-operation'); c.toggle('draft.geometry');
  assert.match(text(fc.html()), /Inner boundary 1 3 vertices/);
  c.editRings('holes', 'remove', 0);
  assert.deepEqual(c.evaluate().values, { holes: [] });
  const result = await c.submit();
  assert.equal(result.status, 'applied', result.reason);
  assert.deepEqual(intents.at(-1).values, { holes: [] });
  assert.deepEqual(fx.store.document.regions.find((region) => region.id === added.regionId).geometry.definition.holes, []);
});

test('pure helpers: numbers, pasted vertices, ring findings and inclusion rules', () => {
  assert.deepEqual(parseNumber('4.2'), { value: 4.2 });
  assert.deepEqual(parseNumber('−11'), { value: -11 });
  assert.deepEqual(parseNumber(' -0 '), { value: 0 });
  assert.deepEqual(parseNumber('1e3'), { value: 1000 });
  assert.deepEqual(parseNumber(''), { empty: true });
  for (const bad of ['abc', '0x10', '1,5', '2e7', 'NaN', 'Infinity']) assert.ok(parseNumber(bad).error, bad);

  assert.deepEqual(parsePasted('10, 10\n40 10\n40;30\n'), { points: [[10, 10], [40, 10], [40, 30]] });
  assert.deepEqual(parsePasted('[[0,0],[1,0,0.5],[1,1]]'), { points: [[0, 0], [1, 0, 0.5], [1, 1]] });
  assert.match(parsePasted('1,2\n3,4').error, /at least 3/);
  assert.match(parsePasted('1,2\nx,4\n5,6').error, /Line 2/);
  assert.match(parsePasted('[[0,0],').error, /JSON/);

  const square = [[0, 0, 0], [10, 0, 0], [10, 10, 0], [0, 10, 0]];
  assert.deepEqual(ringFindings(square), { area: 100, notes: [] });
  assert.deepEqual(ringFindings([[0, 0, 0], [10, 10, 0], [10, 0, 0], [0, 10, 0]]).notes, ['The boundary encloses no area.', 'Boundary edges cross each other.']);
  assert.deepEqual(ringFindings(square, [[[20, 20, 0], [25, 20, 0], [25, 25, 0]]]).notes, ['Inner boundary 1 isn’t fully inside the boundary.']);
  // The bulge on a vertex bends the edge that leaves it.
  const semicircle = ringFindings([[0, 0, 1], [10, 0, 0], [5, 0, 0]]);
  assert.ok(Math.abs(semicircle.area - Math.PI * 25 / 2) < 0.5, `bulge 1 is a half circle (${semicircle.area})`);

  const draft = (fields, raw) => ({ actionId: 'x', action: { fields }, raw, edited: new Set(Object.keys(raw)) });
  const current = { key: 'floor_z', type: 'number', required: false, value: -3 };
  assert.deepEqual(evaluateDraft(draft([current], { floor_z: '-3' })).values, {});
  assert.deepEqual(evaluateDraft(draft([current], { floor_z: '' })).values, {}, 'Blanking a current value is not a change');
  assert.deepEqual(evaluateDraft(draft([current], { floor_z: '-4' })).values, { floor_z: -4 });
  const unsupported = { key: 'future', type: 'matrix', required: true };
  assert.match(evaluateDraft(draft([unsupported], { future: '' })).problems[0].message, /can’t be edited in this panel/);
});
