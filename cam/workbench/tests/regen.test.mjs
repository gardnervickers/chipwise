// Changing a toolpath's kind, and the job clock while a plan is being made.
import assert from 'node:assert/strict';
import test from 'node:test';

import { Manifest } from '../contracts/manifest.js';
import { buildDocument } from '../contracts/document.js';
import { Timeline } from '../contracts/timeline.js';
import { changeKind, withoutCarriedTargets } from '../contracts/proposals.js';

const manifest = new Manifest({
  toolpathKinds: [
    {id:'k1', name:'Spiral', schema:{fields:[{key:'stepdown', label:'Stepdown', editable:true}, {key:'spiral', label:'Spiral pitch', editable:true}]}},
    {id:'k2', name:'Clear', schema:{targets:{featureKinds:['pocket']}, fields:[{key:'stepdown', label:'Stepdown', editable:true}, {key:'engagement', label:'Engagement', editable:true}]}},
  ],
  featureKinds: [{id:'pocket', label:'Pocket', address:'features'}, {id:'fillet', label:'Fillet', address:'features'}], entityKinds:{setup:{label:'Setup', fields:[]}},
});

test('changing kind keeps targets, the chosen tool and shared settings', () => {
  const op = {id:'a', kind:'k1', targets:{features:['p1']}, toolId:'t7', toolSource:'override',
    params:{stepdown:{value:3, source:'override'}, spiral:{value:1, source:'override'}, engagement:{value:9, source:'calc'}}};
  const {commands, kept, reset} = changeKind(manifest, 's1', op, 'k2');
  assert.deepEqual(commands, [
    {action:'add', body:{kind:'k2', setup:'s1', after:'a', targets:{features:['p1']}, toolId:'t7', params:{stepdown:3}}},
    {action:'delete', target:'a'},
  ]);
  assert.deepEqual(kept, ['what it cuts', 'its tool', 'Stepdown']);
  assert.deepEqual(reset, ['Spiral pitch']);
});

test('changing kind drops features the new kind does not cut, and says so', () => {
  const features = [{id:'p1', kind:'pocket'}, {id:'f1', kind:'fillet'}, {id:'f2', kind:'fillet'}, {id:'f3', kind:'fillet'}];
  const op = {id:'a', kind:'k1', targets:{features:['p1', 'f1', 'f2']}};
  const {commands, kept, dropped} = changeKind(manifest, 's1', op, 'k2', features);
  assert.deepEqual(commands[0].body.targets, {features:['p1']});
  assert.deepEqual(kept, ['what it can cut']);
  assert.deepEqual(dropped, ['Fillet ×2']);
  const none = changeKind(manifest, 's1', {id:'a', kind:'k1', targets:{features:['f1']}}, 'k2', features);
  assert.equal(none.commands[0].body.targets, undefined);
  assert.deepEqual(none.dropped, ['Fillet']);
});

test('a kind that cannot reach the old picks is tried again cutting its defaults (#48)', () => {
  // An Outside profile's outer walls are not walls Finish walls can reach.
  const op = {id:'a', kind:'k1', targets:{faces:['face-9', 'face-11']}, params:{stepdown:{value:3, source:'override'}}};
  const {commands} = changeKind(manifest, 's1', op, 'k2');
  assert.deepEqual(withoutCarriedTargets(commands), [
    {action:'add', body:{kind:'k2', setup:'s1', after:'a', params:{stepdown:3}}},
    {action:'delete', target:'a'},
  ]);
  // Nothing carried, nothing to try again.
  assert.equal(withoutCarriedTargets(changeKind(manifest, 's1', {id:'a', kind:'k1', targets:{}}, 'k2').commands), null);
});

test('changing kind leaves an automatic tool and empty targets to the new kind', () => {
  const {commands, kept} = changeKind(manifest, 's1', {id:'a', kind:'k1', toolId:'t1', toolSource:'auto', targets:{}}, 'k2');
  assert.deepEqual(commands[0].body, {kind:'k2', setup:'s1', after:'a'});
  assert.deepEqual(kept, []);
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
