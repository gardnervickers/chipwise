import test from 'node:test';
import assert from 'node:assert/strict';
import { jobSummary } from '../contracts/jobsum.js';
import { Manifest } from '../contracts/manifest.js';

test('once timed, changes are the ones the job clock charges for', () => {
  const job = {setups:[{id:'s1', ops:[{toolNumber:1, timeBreakdown:{toolChange:8}}, {toolNumber:4, timeBreakdown:{toolChange:8}}, {toolNumber:4, timeBreakdown:{toolChange:0}}]}]};
  assert.equal(jobSummary({manifest:{}, job}).changes, 2);
});

// The open count reads which features the program targets, never the stock.
const targets = (featureKinds, holeKinds) => ({featureKinds, faces:[], edges:[], ...(holeKinds ? {holeKinds} : {})});
const manifest = new Manifest({
  commands:[{methods:[{kind:'slotting'}, {kind:'drill'}, {kind:'thread'}]}],
  featureKinds:[{id:'slot', label:'Slot', address:'features', generic:false}, {id:'hole', label:'Hole', address:'features', generic:false}],
  toolpathKinds:[
    {id:'slotting', name:'Slot', schema:{targets:targets(['slot'])}},
    {id:'drill', name:'Drill', schema:{targets:targets(['hole'], ['any'])}},
    {id:'thread', name:'Thread mill', schema:{targets:targets(['hole'], ['threaded'])}},
  ],
});
const features = new Map([['s1', [
  {id:'a', kind:'slot'}, {id:'b', kind:'slot'},
  {id:'plain', kind:'hole', holeKinds:[]}, {id:'tapped', kind:'hole', holeKinds:['threaded']},
]]]);
const summary = (...ops) => jobSummary({manifest, job:{setups:[{id:'s1', ops}]}, features});
const op = (kind, ids, more = {}) => ({id:`${kind}-${ids}`, kind, status:'generated', targets:{features:ids}, ...more});

test('a feature a toolpath in the program targets drops out, before any stock is known', () => {
  assert.equal(summary().openFeatures, 4);
  // Planned or still planning, with no simulation: assignment alone counts.
  assert.equal(summary(op('slotting', ['a', 'b'])).openFeatures, 2);
  assert.equal(summary(op('slotting', ['a', 'b'], {status:'planning'})).openFeatures, 2);
  assert.deepEqual(summary(op('slotting', ['a'])).open, [{setup:'s1', n:3}]);
});

test('a drilled hole stays open for its thread until a thread toolpath targets it', () => {
  const slots = op('slotting', ['a', 'b']);
  const drilled = summary(slots, op('drill', ['plain', 'tapped']));
  assert.equal(drilled.openFeatures, 1);
  const done = summary(slots, op('drill', ['plain', 'tapped']), op('thread', ['tapped']));
  assert.equal(done.openFeatures, 0);
  assert.deepEqual(done.open, []);
});

test('a switched-off or failed toolpath leaves its features open', () => {
  for (const more of [{enabled:false}, {status:'refused'}, {status:'blocked'}]) {
    assert.equal(summary(op('slotting', ['a', 'b'], more)).openFeatures, 4, JSON.stringify(more));
  }
  const slots = op('slotting', ['a', 'b']);
  assert.equal(summary(slots, op('drill', ['plain', 'tapped']), op('thread', ['tapped'], {enabled:false})).openFeatures, 1);
});
