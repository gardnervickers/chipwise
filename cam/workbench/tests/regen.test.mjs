// The job clock while a plan is being made.
import assert from 'node:assert/strict';
import test from 'node:test';

import { Manifest } from '../contracts/manifest.js';
import { buildDocument } from '../contracts/document.js';
import { Timeline } from '../contracts/timeline.js';

const manifest = new Manifest({
  toolpathKinds: [
    {id:'k1', name:'Spiral', schema:{fields:[{key:'stepdown', label:'Stepdown', editable:true}, {key:'spiral', label:'Spiral pitch', editable:true}]}},
    {id:'k2', name:'Clear', schema:{targets:{featureKinds:['pocket']}, fields:[{key:'stepdown', label:'Stepdown', editable:true}, {key:'engagement', label:'Engagement', editable:true}]}},
  ],
  featureKinds: [{id:'pocket', label:'Pocket', address:'features'}, {id:'fillet', label:'Fillet', address:'features'}], entityKinds:{setup:{label:'Setup', fields:[]}},
});

test('while planning, made toolpaths play and the rest wait behind a fence', () => {
  const job = {rev:5, planRevision:4, planning:true, settings:{}, readiness:{state:'ready', blockers:[], notes:[]},
    setups:[{id:'s1', name:'Top', ops:[{id:'a', kind:'k1', name:'A'}, {id:'b', kind:'k1', name:'B'}]},
      {id:'s2', name:'Bottom', ops:[{id:'c', kind:'k2', name:'C', playbackTime:7}]}]};
  const doc = buildDocument(manifest, job);
  const preview = {pending:new Set(['b', 'c']), seconds:(id) => ({a:10})[id] ?? 0, guess:(op) => ({b:4})[op.id] ?? op.playbackTime ?? 20};
  const tl = Timeline.fromDocument(doc, new Map(), {preview});
  assert.deepEqual(tl.spans.map((s) => [s.op, s.t0, s.t1, Boolean(s.pending)]), [['a', 0, 10, false], ['b', 10, 14, true], ['c', 14, 21, true]]);
  assert.equal(tl.fence, 10);
  assert.ok(tl.limit < 10 && tl.limit > 9.99);
  // One setup on its own: its clock starts at zero.
  const only = Timeline.fromDocument(doc, new Map(), {preview, only:'s2'});
  assert.deepEqual(only.spans.map((s) => [s.op, s.t0, s.t1]), [['c', 0, 7]]);
  assert.equal(only.fence, 0);
});

test('while planning, the last simulation plays what is unchanged and waits at the first change', () => {
  const job = {rev:6, planRevision:5, planning:true, settings:{}, readiness:{state:'ready', blockers:[], notes:[]},
    setups:[{id:'s1', name:'Top', ops:[{id:'a', kind:'k1', name:'A'}, {id:'b', kind:'k1', name:'B'}, {id:'n', kind:'k1', name:'New', playbackTime:3}]},
      {id:'s2', name:'Bottom', ops:[{id:'c', kind:'k2', name:'C', playbackTime:7}]}]};
  const doc = buildDocument(manifest, job);
  const top = {ops:[{id:'a', t0:0, t1:10}, {id:'b', t0:10, t1:15}], total:15};
  const bottom = {ops:[{id:'c', t0:0, t1:7}], total:7};
  // Only a is the same as when these were simulated; the bottom setup starts
  // from the top's stock, so none of it is.
  const sims = new Map([['s1', {timeline:top, same:new Set(['a'])}], ['s2', {timeline:bottom, same:new Set(['a'])}]]);
  const preview = {pending:new Set(['b', 'n', 'c']), seconds:() => 0, guess:(op) => op.playbackTime ?? 20};
  const tl = Timeline.fromDocument(doc, sims, {preview});
  assert.deepEqual(tl.spans.map((s) => [s.op, s.t0, s.t1, Boolean(s.pending)]),
    [['a', 0, 10, false], ['b', 10, 15, true], ['n', 15, 18, true], ['c', 18, 25, true]]);
  assert.equal(tl.fence, 10);
  // Everything the same: the whole simulation plays, and a toolpath added at
  // the end waits for its own.
  const all = new Set(['a', 'b', 'c']);
  const kept = Timeline.fromDocument(doc, new Map([['s1', {timeline:top, same:all}], ['s2', {timeline:bottom, same:all}]]));
  assert.deepEqual(kept.spans.map((s) => [s.op, Boolean(s.pending)]), [['a', false], ['b', false], ['n', true], ['c', false]]);
  assert.equal(kept.fence, 15);
});
