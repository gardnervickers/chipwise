// Drive workflow decisions from declared roles, regardless of toolpath kind.
import assert from 'node:assert/strict';
import test from 'node:test';

import { chainRole, geometryRole, guideRoles, primaryRole } from '../contracts/geometry.js';
import { applyDraft, capsOf, itemsOf, pickChain, removeRow, startDraft } from '../src/lib/geometryEdit.ts';
import { addChoices, choiceState, currentMode, featureModes, geometrySpec, itemChosen, itemLabel, modeLabel, modeWidens, selectionMeaning, selectionWord } from '../src/lib/geometryFlow.ts';

const role = (id, label, inputs, fields = {}) => ({id, label, inputs, ...fields});
const kind = (...roles) => ({geometry:{roles}});
const AREA = kind(role('primary', 'Machining area', ['chain', 'faces'], {chainKinds:['open','closed'], chainClosures:['tangent'], featureModes:['pockets']}),
  role('stockOutline', 'Stock contours', ['chain'], {chainKinds:['closed']}));
const CONTOUR = kind(role('primary', 'Contours', ['chain', 'faceContours', 'faces'], {chainKinds:['open','closed'], chainPlacement:true, chainExtensions:true}));
const CHAMFER = kind(role('primary', 'Edges', ['chain','faces'], {chainKinds:['open','closed'], faceCompletion:'seat', featureModes:['edges', 'pockets']}));
const ROTARY = kind(role('primary', 'Faces', ['faces']),
  role('rotaryBoundary', 'Boundary', ['chain'], {chainKinds:['closed'], requires:['primary']}));
const HOLES = kind(role('primary', 'Holes', [], {featureModes:['holes']}),
  role('axial', 'Holes', ['axialSites']), role('holeCenters', 'Hole containment', ['chain'], {chainKinds:['closed']}));
const SWARF = kind(role('primary', 'Walls', ['faces']),
  role('lowerGuide', 'Lower guide', ['chain'], {chainKinds:['open','closed']}),
  role('upperGuide', 'Upper guide', ['chain'], {chainKinds:['open','closed']}));
const loop = {edges:['edge-0', 'edge-1', 'edge-2', 'edge-3'], closed:true, reversed:false};

test('edge choices name the shape required by this role, including optional boundaries', () => {
  const labels = r => addChoices(r).map(k => itemLabel(r, k));
  const pocket = role('primary', 'Floor', ['chain','faces','faceContours'], {chainKinds:['closed']});
  assert.deepEqual(labels(pocket), ['Closed contour','Faces','Face Contours']);
  assert.deepEqual(labels(primaryRole(ROTARY)), ['Faces']);
  assert.deepEqual(labels(chainRole(ROTARY)), ['Closed contour']);
  assert.deepEqual(labels(primaryRole(CONTOUR)), ['Edges','Face Contours','Faces']);
  assert.deepEqual(labels({...pocket, inputs:['chain'], chainKinds:['open']}), ['Open chain']);
});

test('one loop has the capabilities of its named role and does not take another role’s boundary', () => {
  for (const t of [AREA, CONTOUR]) {
    const p = primaryRole(t);
    assert.equal(addChoices(p)[0], 'chain');
    const caps = capsOf(p, chainRole(t));
    assert.deepEqual(caps.chains, ['open','closed']);
    assert.equal(caps.placement, t === CONTOUR);
    const limits = {stockChains:[loop]};
    const items = itemsOf(limits, null);
    const added = applyDraft(limits, items, pickChain(startDraft(items, 'chain'), loop));
    assert.deepEqual(added.targets.chains, [loop]);
    const after = removeRow(added.targets, itemsOf(added.targets, null), {kind:'chain', index:0});
    assert.deepEqual(after.targets, limits);
  }
  assert.equal(geometryRole(AREA, 'stockOutline').label, 'Stock contours');
  assert.equal(geometryRole(CONTOUR, 'stockOutline'), undefined);
});

test('edge, rotary, axial and swarf paths declare their independent inputs and options', () => {
  assert.deepEqual(featureModes(geometrySpec(CHAMFER)), ['edges', 'pockets']);
  assert.equal(primaryRole(CHAMFER).faceCompletion, 'seat');
  assert.deepEqual(addChoices(primaryRole(ROTARY)), ['faces']);
  assert.deepEqual(chainRole(ROTARY).chainKinds, ['closed']);
  assert.deepEqual(chainRole(ROTARY).requires, ['primary']);
  assert.deepEqual(featureModes(geometrySpec(HOLES)), ['holes']);
  assert.deepEqual(addChoices(primaryRole(HOLES)), []);
  assert.equal(chainRole(HOLES), undefined);
  assert.equal(geometryRole(HOLES, 'holeCenters').label, 'Hole containment');
  assert.deepEqual(guideRoles(SWARF).map(({id}) => id), ['lowerGuide', 'upperGuide']);
  assert.deepEqual(addChoices(primaryRole(SWARF)), ['faces']);
  assert.deepEqual(addChoices(chainRole(SWARF)), ['chain']);
  assert.equal(modeLabel('holes'), 'Holes');
  assert.equal(modeWidens('holes'), 'dia');
  assert.equal(modeWidens('pockets'), 'plane');
  assert.equal(modeWidens('edges'), null);
});

test('the active item owns the pick, then the buttons reflect authored inputs even when unresolved', () => {
  const pressed = (targets, draft = null) => addChoices(primaryRole(AREA)).filter((id) => itemChosen(id, targets, draft));
  const targets = {faces:['face-99'], chainSource:'missing'};
  assert.deepEqual(pressed(null), []);
  assert.deepEqual(pressed({features:['pocket-2'], stockChains:[loop]}), []);
  assert.deepEqual(pressed({chains:[loop]}), ['chain']);
  assert.deepEqual(pressed({faces:[0]}), ['faces']);
  assert.deepEqual(pressed(targets), ['chain', 'faces']);
  for (const input of ['faces', 'chain']) {
    const draft = startDraft(itemsOf(targets, null), input);
    assert.deepEqual(pressed(targets, draft), [input]);
  }
});

test('missing roles offer no inferred controls', () => {
  for (const geometry of [undefined, null, {}, {label:'missing roles'}]) {
    const t = {geometry, faces:['floor'], chainKinds:['open']};
    assert.equal(geometrySpec(t), null);
    assert.deepEqual(addChoices(primaryRole(t)), []);
  }
  assert.deepEqual(featureModes(geometrySpec(kind(role('primary', 'Edge', [], {featureModes:['constructor']})))), []);
});

test('the mode stays chosen while offered and scope never appears selected while picking', () => {
  assert.equal(currentMode(['edges', 'pockets'], 'pockets'), 'pockets');
  assert.equal(currentMode(['edges', 'pockets'], 'holes'), 'edges');
  assert.equal(currentMode([], 'faces'), null);
  const base = {scope:true, explicit:false, inProgress:false};
  assert.deepEqual(choiceState(base), {pick:false, scope:true});
  assert.deepEqual(choiceState({...base, scope:false}), {pick:false, scope:false});
  assert.deepEqual(choiceState({...base, inProgress:true}), {pick:true, scope:false});
  assert.deepEqual(choiceState({...base, explicit:true}), {pick:true, scope:false});
});

test('surface contact, machining limits and profiles keep distinct meanings for the same source picks', () => {
  const action = (purpose, input) => selectionWord({purpose}, {}, input, 'pick');
  assert.equal(action('surface', 'faces'), 'Finish surface');
  assert.equal(action('surface', 'chain'), 'Tool inside outline');
  assert.equal(action('surface', 'faceContours'), 'Limit by face outlines');
  assert.equal(action('floor', 'faces'), 'Finish floor');
  assert.equal(action('profile', 'faces'), 'Profile wall');
  assert.equal(action('profile', 'chain'), 'Follow contour');
  assert.equal(action('profile', 'faceContours'), 'Follow face outlines');
  assert.equal(action(null, 'faces'), 'pick');
});

test('only independent axial rows can accept exact rotary boundaries', () => {
  const finish = {purpose:'rotaryFinish'};
  for (const rotaryLayout of ['around', 'along']) for (const linking of ['oneWay', 'zigzag']) {
    const params = {rotaryLayout:{value:rotaryLayout}, linking:{value:linking}};
    const meaning = selectionMeaning(finish, params);
    const clips = rotaryLayout === 'along' && linking === 'zigzag';
    assert.equal(meaning.band, !clips);
    assert.equal(meaning.boundaryProblem === null, clips);
    assert.equal(selectionWord(finish, params, 'faces', 'face'), clips ? 'Finish surface' : 'Set band limits');
    assert.equal(selectionMeaning({purpose:'rotaryBand'}, params).band, true);
    const sector = {...params,rotaryExtent:{value:'sector'}};
    assert.equal(selectionWord(finish, sector, 'faces', 'face'), 'Finish sector');
    assert.match(selectionMeaning(finish, sector).boundaryProblem, /one uninterrupted cylinder/);
  }
});
