// The machining boundary is an extra limit: its empty choice is no limit,
// and choosing it again hands the value back unset.
import assert from 'node:assert/strict';
import test from 'node:test';

import { compound } from '../contracts/compound.js';

const control = compound.boundary;
const ctx = {bounds:{min:[-10, -5, 0], max:[30, 25, 12]}};
const unset = {value:null};

test('the empty choice is no limit, not a scope', () => {
  assert.deepEqual(control.sources[0], ['none', 'None']);
  assert.ok(!control.sources.some(([key, label]) => key === 'whole' || /whole/i.test(label)));
  assert.equal(control.parts(unset, ctx).mode, 'none');
  assert.deepEqual(control.read({mode:'none'}, unset, ctx), {same:true});
});

test('a silhouette limit is set, edited and reset to none', () => {
  const set = control.read({mode:'silhouette'}, unset, ctx);
  assert.deepEqual(set, {value:{source:{kind:'silhouette'}, mode:'center', offset:0}});
  const saved = {value:set.value};
  assert.equal(control.parts(saved, ctx).mode, 'silhouette');
  assert.deepEqual(control.read({cutter:'overhang', offset:'2,5'}, saved, ctx), {value:{source:{kind:'silhouette'}, mode:'overhang', offset:2.5}});
  assert.deepEqual(control.read({mode:'none'}, saved, ctx), {reset:true});
  assert.deepEqual(control.read({__op:'clear'}, saved, ctx), {reset:true});
  assert.deepEqual(control.read({__op:'clear'}, unset, ctx), {same:true});
});

test('overhang and exterior-only are separate choices and saved outside keeps its meaning', () => {
  const saved = {value:{source:{kind:'silhouette'}, mode:'outside', offset:0}};
  const adaptive = {...ctx, kind:{schema:{targets:{geometry:{roles:[{id:'stockOutline'}]}}}}};
  assert.equal(control.parts(saved, ctx).cutter, 'exterior_only');
  assert.equal(control.parts(saved, adaptive).cutter, 'overhang');
  assert.equal(control.read({offset:'-0.2'}, saved, adaptive).value.mode, 'overhang');
  assert.equal(control.read({offset:'-0.2'}, saved, ctx).value.mode, 'exterior_only');
});

test('a rectangle starts from the part box and refuses an inverted edit', () => {
  const set = control.read({mode:'rectangle'}, unset, ctx);
  assert.deepEqual(set.value.source, {kind:'rectangle', minX:-10, maxX:30, minY:-5, maxY:25});
  const saved = {value:set.value};
  assert.deepEqual(control.read({maxX:'40'}, saved, ctx).value.source.maxX, 40);
  const bad = control.read({minY:'25'}, saved, ctx);
  assert.equal(bad.draft.minY, '25');
  assert.ok(bad.error);
  assert.deepEqual(control.read({mode:'none'}, saved, ctx), {reset:true});
});

test('rectangle defaults wait for the operation bounds, and authored coordinates stay fixed', () => {
  const noFrame = control.read({mode:'rectangle'}, unset, {});
  assert.ok(noFrame.draft && noFrame.error);
  const saved = {value:control.read({mode:'rectangle'}, unset, ctx).value};
  const indexed = {bounds:{min:[-30, -8, 0], max:[10, 4, 25]}};
  assert.equal(control.parts(saved, indexed).minY, -5);
  assert.equal(control.read({mode:'rectangle'}, unset, indexed).value.source.minY, -8);
});

test('a containment box keeps linked model edges and accepts explicit coordinates in their place', () => {
  const containment = compound.containment;
  const edges = ['edge-22', 'edge-13', 'edge-5'];
  const geo = {envelopeEdges:() => edges};
  const picked = containment.toggle(unset, {}, '', geo);
  assert.deepEqual(picked, {edges});
  assert.ok(containment.has({value:picked}, {}, {envelopeEdges:() => [...edges].reverse()}));
  assert.equal(containment.toggle({value:picked}, {}, '', geo), null);
  const manual = {minX:1, maxX:3, minY:-4, maxY:5};
  assert.deepEqual(containment.read(manual, {value:picked}), {value:manual});
  assert.deepEqual(containment.parts({value:manual}), manual);
  assert.deepEqual(containment.read({__op:'clear'}, {value:picked}), {reset:true});
});

test('an edge loop needs a picked loop; a picked one survives a cutter change', () => {
  const none = control.read({mode:'edgeLoop'}, unset, ctx);
  assert.ok(none.draft && none.error);
  const loop = {value:{source:{kind:'edgeLoop', edges:['e1', 'e2', 'e3']}, mode:'inside', offset:0}};
  assert.equal(control.parts(loop, ctx).mode, 'edgeLoop');
  assert.deepEqual(control.read({cutter:'center'}, loop, ctx), {value:{...loop.value, mode:'center'}});
  assert.deepEqual(control.read({mode:'none'}, loop, ctx), {reset:true});
});

test('between limits requires two model references and preserves them through containment edits', () => {
  assert.deepEqual(control.read({mode:'parallelLimits'}, unset, ctx), {same:true});
  const value = {source:{kind:'parallelLimits', picks:['face-12', 'edge-31']}, mode:'inside', offset:0};
  const saved = {value};
  assert.equal(control.parts(saved, ctx).mode, 'parallelLimits');
  assert.deepEqual(control.read({cutter:'center', offset:'0.25'}, saved, ctx),
    {value:{...value, mode:'center', offset:0.25}});
  assert.deepEqual(control.read({mode:'none'}, saved, ctx), {reset:true});
});

test('replacing a limit by picking a new loop keeps the explicit cutter rule and signed offset', () => {
  const old = {value:{source:{kind:'rectangle', minX:0, maxX:10, minY:0, maxY:5}, mode:'overhang', offset:-0.4}};
  const edges = ['edge-11','edge-23','edge-5'];
  const geo = {boundaryLoop:() => edges};
  const picked = control.toggle(old, {}, '', geo);
  assert.deepEqual(picked, {source:{kind:'edgeLoop',edges}, mode:'overhang', offset:-0.4});
  assert.equal(control.toggle({value:picked}, {}, '', geo), null);
  assert.equal(control.toggle(unset, {}, '', geo).mode, 'inside');
});
