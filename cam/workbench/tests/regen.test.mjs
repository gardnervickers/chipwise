// Changing a toolpath's kind, and the job clock while a plan is being made.
import assert from 'node:assert/strict';
import test from 'node:test';

import { Manifest } from '../contracts/manifest.js';
import { buildDocument } from '../contracts/document.js';
import { Timeline } from '../contracts/timeline.js';
import { changeKind, kindChoice, withoutCarriedTargets } from '../contracts/proposals.js';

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

test('a setting carries over only where it means the same thing in the new kind', () => {
  const m = new Manifest({
    toolpathKinds: [
      {id:'mill', name:'Mill', schema:{fields:[{key:'feed', label:'Cutting', editable:true}, {key:'heights', label:'Heights', editable:true}]}},
      {id:'drill', name:'Drill', schema:{fields:[{key:'feed', label:'Plunge', editable:true}, {key:'heights', label:'Heights', editable:true}]}},
    ],
    featureKinds:[], entityKinds:{setup:{label:'Setup', fields:[]}},
  });
  const heights = {bottom:{from:'modelBottom', offset:0}};
  const op = {id:'a', kind:'mill', targets:{}, params:{feed:{value:4200, source:'override'}, heights:{value:heights, source:'override'}}};
  const {commands, kept, reset} = changeKind(m, 's1', op, 'drill');
  assert.deepEqual(commands[0].body.params, {heights});
  assert.deepEqual(kept, ['Heights']);
  assert.deepEqual(reset, ['Cutting']);
});

test('a preset is its kind with its own settings, which stay with it when you leave', () => {
  const m = new Manifest({
    toolpathKinds: [
      {id:'clear', name:'Clear', schema:{fields:[{key:'strategy', label:'Strategy', editable:true}, {key:'stepdown', label:'Stepdown', editable:true}]}},
      {id:'clear_new', name:'Clear (new)', create:{kind:'clear', params:{strategy:'new'}}, schema:{fields:[]}},
    ],
    featureKinds:[], entityKinds:{setup:{label:'Setup', fields:[]}},
  });
  const plain = {id:'a', kind:'clear', targets:{}, params:{stepdown:{value:2, source:'override'}}};
  assert.equal(kindChoice(m, plain), 'clear');
  const into = changeKind(m, 's1', plain, 'clear_new');
  assert.deepEqual(into.commands[0].body, {kind:'clear', setup:'s1', after:'a', params:{stepdown:2, strategy:'new'}});
  const preset = {id:'b', kind:'clear', targets:{}, params:{strategy:{value:'new', source:'override'}, stepdown:{value:2, source:'override'}}};
  assert.equal(kindChoice(m, preset), 'clear_new');
  const out = changeKind(m, 's1', preset, 'clear');
  assert.deepEqual(out.commands[0].body.params, {stepdown:2});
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
