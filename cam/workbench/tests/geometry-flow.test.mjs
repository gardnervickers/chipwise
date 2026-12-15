// The Geometry tab's workflows read only the kind's declared geometry
// (schema.targets.geometry) and target caps: the same closed loop is a
// boundary for an area and a guide for a contour, a hole kind adds no
// chain or face set, an editor the workbench lacks is no editor at all,
// and a selection's choices read as chosen only once they are.
import assert from 'node:assert/strict';
import test from 'node:test';

import { applyDraft, capsOf, itemsOf, pickChain, removeRow, startDraft } from '../src/lib/geometryEdit.ts';
import { addsOf, choiceState, currentMode, editorOf, featureModes, geometrySpec, itemChosen, modeLabel, modeWidens, takesPicks } from '../src/lib/geometryFlow.ts';

const AREA = {featureKinds:['pocket'], faces:['floor'], chainKinds:['open', 'closed'], chainClosures:['tangent'], stockContours:true,
  geometry:{editor:'area', label:'Machining boundary', scope:{id:'model', label:'Model'}, featureMode:'pockets'}};
const GUIDE = {faces:['outerContourWall'], chainKinds:['open', 'closed'], chainExtensions:true, chainPlacement:true,
  geometry:{editor:'contour', label:'Contours'}};
const HOLES = {featureKinds:['hole'], faces:['hole'], chainKinds:[], minCount:0,
  geometry:{editor:'holes', label:'Holes', featureMode:'holes'}};
const EDGES = {featureKinds:['chamfer', 'pocket'], edges:['openChain', 'closedLoop'], chainKinds:['open', 'closed'],
  geometry:{editor:'chamfer', label:'Edges', featureMode:'edges'}};
const loop = {edges:['edge-0', 'edge-1', 'edge-2', 'edge-3'], closed:true, reversed:false};

const flow = (t) => {
  const editor = editorOf(geometrySpec(t));
  return {editor, adds:addsOf(editor, capsOf(t)), modes:featureModes(geometrySpec(t), t)};
};

test('one closed loop is a boundary for an area and a guide for a contour, and removing it leaves each empty', () => {
  for (const t of [AREA, GUIDE]) {
    const {adds} = flow(t);
    assert.equal(adds[0], 'chain', t.geometry.label);
    const items = itemsOf({}, null);
    const added = applyDraft({}, items, pickChain(startDraft(items, adds[0]), loop));
    assert.deepEqual(added.targets.chains, [loop]);
    const after = removeRow(added.targets, itemsOf(added.targets, null), {kind:'chain', index:0});
    assert.deepEqual(after.targets, {}, t.geometry.label);
  }
  // A face-first workflow offers the same items in its own order.
  assert.deepEqual(flow({...AREA, geometry:{editor:'surface', label:'Faces'}}).adds, ['faces', 'chain']);
});

test('a face-only workflow offers the direct face choice and no chain', () => {
  const t = {faces:['floor'], geometry:{editor:'surface', label:'Surfaces'}};
  assert.deepEqual(flow(t).adds, ['faces']);
  assert.deepEqual(flow({...t, faces:[]}).adds, []);
});

test('the active item owns the pick, then the buttons reflect explicit inputs even if unresolved', () => {
  const pressed = (targets, draft = null) => flow(AREA).adds.filter((kind) => itemChosen(kind, targets, draft));
  const targets = {faces:['face-99'], chainSource:'missing'};
  assert.deepEqual(pressed(null), []);
  assert.deepEqual(pressed({features:['pocket-2'], stockChains:[loop]}), []);
  assert.deepEqual(pressed({chains:[loop]}), ['chain']);
  assert.deepEqual(pressed({faces:[0]}), ['faces']);
  assert.deepEqual(pressed(targets), ['chain', 'faces']);
  for (const kind of ['faces', 'chain']) {
    const draft = startDraft(itemsOf(targets, null), kind);
    assert.deepEqual(pressed(targets, draft), [kind]);
  }
});

test('a hole kind is picked in its features box and adds no chain or face set, though it takes hole faces', () => {
  const f = flow(HOLES);
  assert.equal(capsOf(HOLES).faces, true);
  assert.deepEqual(f.adds, []);
  assert.deepEqual(f.modes, ['holes']);
  assert.equal(modeLabel('holes'), 'Holes');
  assert.equal(modeWidens('holes'), 'dia');
});

test('edges to break offer Edges, then Pockets only where the kind takes features, and add chains and declared faces', () => {
  const f = flow(EDGES);
  assert.deepEqual(f.modes, ['edges', 'pockets']);
  assert.deepEqual(f.adds, ['chain']);
  assert.deepEqual(flow({...EDGES, featureKinds:[]}).modes, ['edges']);
  // The faces beside a chamfer edge, where the kind declares them.
  assert.deepEqual(flow({...EDGES, faces:['adjacentToChamferEdge']}).adds, ['chain', 'faces']);
  assert.equal(modeWidens('edges'), null);
  assert.equal(modeWidens('pockets'), 'plane');
  assert.equal(modeWidens('faces'), null);
  assert.equal(modeWidens(null), null);
  // A rotary kind with closed loops only still adds chains; faces only when it takes them.
  assert.deepEqual(flow({chainKinds:['closed'], geometry:{editor:'rotary', label:'Wrap'}}).adds, ['chain']);
});

test('the mode in use is the chosen one while the kind offers it, else the first', () => {
  assert.equal(currentMode(['edges', 'pockets'], 'pockets'), 'pockets');
  assert.equal(currentMode(['edges', 'pockets'], 'holes'), 'edges');
  assert.equal(currentMode(['holes'], null), 'holes');
  assert.equal(currentMode([], 'faces'), null);
});

test('a missing or unknown editor, or an unknown mode, is none, never a default', () => {
  for (const geometry of [undefined, null, {}, {editor:'lathe', label:'X'}, {editor:'toString', label:'X'}, {editor:'__proto__', label:'X'}, {editor:7}]) {
    const t = {...AREA, geometry};
    assert.equal(editorOf(geometrySpec(t)), null, JSON.stringify(geometry));
    assert.deepEqual(addsOf(editorOf(geometrySpec(t)), capsOf(t)), []);
  }
  assert.deepEqual(featureModes({editor:'area', label:'B', featureMode:'constructor'}, AREA), []);
  assert.deepEqual(featureModes({editor:'area', label:'B'}, AREA), []);
  assert.equal(takesPicks(AREA), true);
  assert.equal(takesPicks({featureKinds:[], faces:[], edges:[], chainKinds:[]}), false);
});

test('a draft reads nothing chosen until a choice is made, and never picking and its scope at once', () => {
  const base = {draft:true, whole:false, explicit:false, inProgress:false, scope:true};
  // A new draft: neither its picking nor its scope is chosen.
  assert.deepEqual(choiceState(base), {pick:false, scope:false});
  // Its scope chosen, then picking chosen again: an item being picked is picking, not the scope.
  assert.deepEqual(choiceState({...base, whole:true}), {pick:false, scope:true});
  assert.deepEqual(choiceState({...base, whole:true, inProgress:true}), {pick:true, scope:false});
  assert.deepEqual(choiceState({...base, explicit:true}), {pick:true, scope:false});
  // A kind that requires picks offers no scope to choose.
  assert.deepEqual(choiceState({...base, whole:true, scope:false}), {pick:false, scope:false});
  // A saved toolpath with no picks runs on its scope; with picks, or while picking, it does not.
  const saved = {...base, draft:false};
  assert.deepEqual(choiceState(saved), {pick:false, scope:true});
  assert.deepEqual(choiceState({...saved, inProgress:true}), {pick:true, scope:false});
  assert.deepEqual(choiceState({...saved, explicit:true}), {pick:true, scope:false});
  assert.deepEqual(choiceState({...saved, scope:false}), {pick:false, scope:false});
});

test('a saved filter, including one chosen before the tool, alone selects the complete set', () => {
  const base = {draft:true, whole:false, explicit:false, inProgress:false, scope:true};
  assert.deepEqual(choiceState({...base, saved:true}), {pick:false, scope:true});
  assert.deepEqual(choiceState({...base, draft:false, saved:false}), {pick:false, scope:false});
  assert.deepEqual(choiceState({...base, saved:true, inProgress:true}), {pick:true, scope:false});
});
