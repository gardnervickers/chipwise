// Toolpath settings as stacked steps: grouped by the server's step tags, one
// line each when folded, problems open their step.
import assert from 'node:assert/strict';
import test from 'node:test';

import { firstOpen, groupSteps, nextNeeding, problemStep, stepHead, stepLine } from '../ui/opsteps.js';

const route = [
  {id:'tool', label:'Tool'}, {id:'geometry', label:'Geometry', targets:true},
  {id:'heights', label:'Heights'}, {id:'passes', label:'Passes'}, {id:'linking', label:'Linking'},
];
const fields = [
  {key:'toolId', label:'Tool', widget:'tool', step:'tool', core:true},
  {key:'rpm', label:'Spindle', unit:'rpm', type:'number', step:'tool', core:false},
  {key:'stepdown', label:'Stepdown', unit:'mm', type:'number', step:'passes', core:true},
  {key:'stepover', label:'Stepover', unit:'mm', type:'number', step:'passes', core:true},
  {key:'cutDirection', label:'Direction', type:'choice', step:'passes', core:false, choices:[{value:'climb', label:'Climb'}, {value:'conventional', label:'Conventional'}]},
  {key:'rampAngle', label:'Ramp angle', unit:'°', type:'number', step:'linking', core:false},
];

test('fields group by step, core first; geometry shows even with no fields of its own', () => {
  const groups = groupSteps(route, fields);
  assert.deepEqual(groups.map(({step}) => step.id), ['tool', 'geometry', 'passes', 'linking']);
  const passes = groups.find(({step}) => step.id === 'passes');
  assert.deepEqual(passes.core.map((f) => f.key), ['stepdown', 'stepover']);
  assert.deepEqual(passes.more.map((f) => f.key), ['cutDirection']);
  // A step with no core field shows its few fields.
  assert.deepEqual(groups.at(-1).core.map((f) => f.key), ['rampAngle']);
});

test('a folded step reads as one line, changed values included', () => {
  const groups = groupSteps(route, fields);
  const values = {stepdown:{value:2, source:'calc'}, stepover:{value:4.5, source:'calc'}, cutDirection:{value:'conventional', source:'override'}};
  assert.equal(stepLine(groups[2], values), 'Stepdown 2 mm · Stepover 4.5 mm · Conventional');
  assert.equal(stepLine(groups[0], {}, {tool:'T7 · 12 mm flat', isTool:(f) => f.widget === 'tool'}), 'T7 · 12 mm flat');
  assert.equal(stepLine(groups[1], {}, {cuts:'3 features'}), '3 features');
  assert.equal(stepLine(groups[1], {}), 'As planned');
  assert.match(stepHead(groups[2], 2, {open:false, line:'x', dot:true}), /class="dot"[\s\S]*<kbd>3<\/kbd>/);
});

test('a problem opens its step; otherwise the remembered step, else the first', () => {
  const groups = groupSteps(route, fields);
  const refused = {refusal:{actions:[{label:'Use 1 mm', patch:{params:{stepdown:1}}}]}};
  assert.equal(problemStep(groups, refused), 'passes');
  assert.equal(problemStep(groups, {}, {needsTargets:true}), 'geometry');
  assert.equal(problemStep(groups, {refusal:{actions:[{patch:{toolId:'t3'}}]}}), 'tool');
  assert.equal(problemStep(groups, {}), null);
  assert.equal(firstOpen(groups, 'passes', 'tool'), 'passes');
  assert.equal(firstOpen(groups, null, 'linking'), 'linking');
  assert.equal(firstOpen(groups, null, 'gone'), 'tool');
});

test('a finishing act advances to the next step that still needs something', () => {
  const groups = groupSteps(route, fields);
  assert.equal(nextNeeding(groups, 'tool', (id) => id === 'passes'), 'passes');
  assert.equal(nextNeeding(groups, 'passes', (id) => id === 'passes'), null);
});
