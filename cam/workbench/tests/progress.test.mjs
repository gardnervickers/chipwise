// While a plan is made the pill names the toolpath and how long it has
// taken; it never shows a percentage, and a published plan reads as loading.
import assert from 'node:assert/strict';
import test from 'node:test';

import { elapsed, planText, publishedPlan, rowStates, rowText } from '../contracts/progress.js';

const names = {rough:'Rough stock', face:'Face stock'};
const name = (id) => names[id];

test('the pill names the toolpath being made, and its time once it is slow', () => {
  const plan = {current:'rough', index:1, total:24, since:0};
  assert.equal(planText(plan, null, name, 2000), 'Planning 2 of 24 · Rough stock');
  assert.equal(planText(plan, null, name, 83000), 'Planning 2 of 24 · Rough stock · 1:23');
  assert.equal(planText({...plan, current:'gone'}, null, name, 1000), 'Planning 2 of 24 · toolpath');
});

test('before any toolpath, the pill says the step, never a percentage', () => {
  const plan = {current:null, index:0, total:24};
  assert.equal(planText(plan, {phase:'features', pct:100, rev:1}, name), 'Finding features');
  assert.equal(planText(plan, {phase:'reading', pct:0, rev:1}, name), 'Reading the part');
  assert.equal(planText(plan, {phase:'planning', pct:0, rev:1}, name), 'Planning toolpaths');
  assert.equal(planText(plan, null, name), 'Planning toolpaths');
  assert.doesNotMatch(planText(plan, {phase:'feeds', pct:100, rev:1}, name), /%/);
});

test('a plan the server published reads as loading until it is in hand', () => {
  assert.ok(publishedPlan({phase:'planning', pct:100, rev:2}, 0, 2));
  assert.ok(publishedPlan(null, 2, 2));
  assert.ok(!publishedPlan({phase:'planning', pct:99, rev:2}, 1, 2));
  // The features step finishing is not the plan finishing.
  assert.ok(!publishedPlan({phase:'features', pct:100, rev:2}, 0, 2));
  // An older revision's plan says nothing about this one.
  assert.ok(!publishedPlan({phase:'planning', pct:100, rev:1}, 1, 2));
  assert.equal(planText({loading:true, current:null}, {phase:'planning', pct:100, rev:2}, name), 'Loading toolpaths');
});

// Rows while one edit to `drill` is planned. Every toolpath has a result
// from the plan shown, except `spot`, just added.
const order = ['face', 'rough', 'drill', 'spot', 'finish'];
const before = new Map([['face', 'a'], ['rough', 'b'], ['drill', 'c'], ['finish', 'd']]);
const kept = (id) => before.has(id);
const rows = (at, now, {loading = false} = {}) => {
  const i = at ? order.indexOf(at) : order.length;
  return Object.fromEntries(rowStates(order, {current:at, loading, made:(id) => order.indexOf(id) < i, kept, now:new Map(now), before}));
};

test('a row says the planner is on it or what came out different, never just that the planner went past', () => {
  // Nothing in yet: only the toolpath being made says so, and the new one waits.
  assert.deepEqual(rows('face', []), {face:'calc', spot:'queued'});
  // Past face and rough, their paths not in: their rows stay as they were.
  assert.deepEqual(rows('drill', []), {drill:'calc', spot:'queued'});
  // In and made again just as they were: still nothing to say.
  assert.deepEqual(rows('drill', [['face', 'a'], ['rough', 'b']]), {drill:'calc', spot:'queued'});
  // The edited toolpath came out different; the one after it is being made.
  assert.deepEqual(rows('spot', [['face', 'a'], ['rough', 'b'], ['drill', 'C']]), {drill:'built', spot:'calc'});
  // A new toolpath has no result to keep: once past, it is made, path or not.
  assert.deepEqual(rows('finish', [['face', 'a'], ['rough', 'b'], ['drill', 'C']]), {drill:'built', spot:'built', finish:'calc'});
  // A change upstream changes what comes after it, and says so as each is in.
  assert.deepEqual(rows(null, [['face', 'A'], ['rough', 'b'], ['drill', 'C'], ['spot', 'e'], ['finish', 'd']]),
    {face:'built', drill:'built', spot:'built'});
  // Published but not in hand: rows with a result wait for their new path
  // as they were; one with none is made, or loading if not even that is known.
  assert.deepEqual(rows(null, [['face', 'a']], {loading:true}), {spot:'built'});
  assert.deepEqual(Object.fromEntries(rowStates(order, {current:null, loading:true, made:() => false, kept, now:new Map(), before})), {spot:'loading'});
  // The first plan: nothing kept, so every row says where it is.
  assert.deepEqual(Object.fromEntries(rowStates(order, {current:'rough', made:(id) => id === 'face', kept:() => false, now:new Map(), before:undefined})),
    {face:'built', rough:'calc', drill:'queued', spot:'queued', finish:'queued'});
});

test('a toolpath row says where it is, with its time while slow', () => {
  assert.equal(rowText('calc'), 'Calculating…');
  assert.equal(rowText('calc', '6:40'), 'Calculating… 6:40');
  assert.equal(rowText('queued'), 'Waiting');
  assert.equal(rowText('built'), 'Calculated');
  assert.equal(rowText('loading'), 'Loading…');
  assert.equal(elapsed({current:'rough', since:0}, 4000), '');
  assert.equal(elapsed({current:'rough', since:0}, 400000), '6:40');
  assert.equal(elapsed({current:null, since:0}, 400000), '');
});
