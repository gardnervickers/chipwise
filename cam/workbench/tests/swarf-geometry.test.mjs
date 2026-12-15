import assert from 'node:assert/strict';
import test from 'node:test';
import { draftEdit } from '../contracts/construct.js';
import { pointOnRail, sameSwarfRails, swapSwarfRails } from '../src/lib/swarfGeometry.ts';

test('guide stations save model points independently of subdivision and parameter sense', () => {
  const lower = [[0, 0, 0], [40, 0, 0]];
  const upper = [[0, 0, 20], [15, 0, 20], [45, 0, 20], [60, 0, 20]];
  assert.deepEqual(pointOnRail(lower, 0.25), [10, 0, 0]);
  assert.deepEqual(pointOnRail(upper, 0.5), [30, 0, 20]);
  assert.deepEqual(pointOnRail(upper, 0.25), pointOnRail(upper.toReversed(), 0.75));
  assert.deepEqual(pointOnRail([upper[0], upper.at(-1)], 0.5), pointOnRail(upper, 0.5));
  assert.equal(pointOnRail(upper, 1.001), null);
});

test('swapping lower and upper changes their roles and carries their physical anchors', () => {
  const chains = [{edges:['edge-3'], closed:false}, {edges:['edge-20'], closed:false, reversed:true}];
  const swarf = {mode:'manual', pairs:[{lower:[10, 0, 0], upper:[30, 0, 20]}]};
  const swapped = swapSwarfRails({faces:[8], swarf}, chains);
  assert.deepEqual(swapped, {faces:[8], chains:chains.toReversed(), swarf:{mode:'manual', pairs:[{lower:[30, 0, 20], upper:[10, 0, 0]}]}});
  assert.equal(sameSwarfRails(chains, swapped.chains), false);
  assert.equal(sameSwarfRails(chains, [chains[0], {...chains[1], reversed:false}]), false);
  assert.equal(sameSwarfRails(chains, structuredClone(chains)), true);
});

test('the first ordered guide persists without switching on an incomplete toolpath', () => {
  const geometry = {
    absence:'required', alternatives:[['primary'], ['lowerGuide','upperGuide'], ['primary','lowerGuide','upperGuide']],
    roles:[
      {id:'primary', label:'Walls', inputs:['faces'], min:1},
      ...['lowerGuide','upperGuide'].map((id) => ({id, inputs:['chain'], min:1, max:1})),
    ],
  };
  const manifest = {kind:() => ({schema:{fields:[], targets:{geometry}}}), fields:() => []};
  const op = {kind:'swarf', enabled:false, targets:{chains:[{edges:['edge-3'], closed:false}]}};
  assert.deepEqual(draftEdit(manifest, op, {enabled:true}), {refused:'Needs geometry'});
  const targets = {...op.targets, chains:[...op.targets.chains, {edges:['edge-20'], closed:false}]};
  assert.deepEqual(draftEdit(manifest, op, {targets}), {body:{targets, enabled:true}});
  const wallAndPair = {...targets, faces:[8]};
  assert.deepEqual(draftEdit(manifest, op, {targets:wallAndPair}), {body:{targets:wallAndPair, enabled:true}});
  assert.deepEqual(draftEdit(manifest, op, {targets:{faces:[8]}}), {body:{targets:{faces:[8]}, enabled:true}});
  assert.deepEqual(draftEdit(manifest, op, {targets:{...op.targets, faces:[8]}}), {body:{targets:{...op.targets, faces:[8]}}});
});
