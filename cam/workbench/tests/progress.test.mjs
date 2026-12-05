// While a plan is made the pill names the toolpath and how long it has
// taken; it never shows a percentage, and a published plan reads as loading.
import assert from 'node:assert/strict';
import test from 'node:test';

import { elapsed, planText, publishedPlan, rowText } from '../contracts/progress.js';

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
