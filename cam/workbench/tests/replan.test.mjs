// After an edit the sim restarts from the first toolpath whose path changed,
// and news about a plan the page already has never starts it over.
import assert from 'node:assert/strict';
import test from 'node:test';

import { awaitingChecks, firstChanged, pathPrint, planningIsNews, unchangedPrefix } from '../contracts/replan.js';

const path = (...points) => ({positions:new Float32Array(points)});

test('a path keeps its print until a point moves', () => {
  const a = path(0, 0, 5, 10, 0, 5, 10, 0, 5, 10, 10, 5);
  assert.equal(pathPrint(a), pathPrint(path(0, 0, 5, 10, 0, 5, 10, 0, 5, 10, 10, 5)));
  assert.notEqual(pathPrint(a), pathPrint(path(0, 0, 5, 10, 0, 5, 10, 0, 5, 10, 10.5, 5)));
  assert.notEqual(pathPrint(a), pathPrint(path(0, 0, 5, 10, 0, 5)));
  assert.equal(pathPrint({positions:new Float32Array(0)}), '0');
  assert.equal(pathPrint(undefined), '0');
});

test('the sim restarts from the first toolpath that came out different', () => {
  const order = ['face', 'rough', 'drill', 'finish'];
  const before = new Map([['face', 'a'], ['rough', 'b'], ['drill', 'c'], ['finish', 'd']]);
  // Changing the roughing stepover also changes the finish after it.
  const after = new Map([['face', 'a'], ['rough', 'B'], ['drill', 'c'], ['finish', 'D']]);
  assert.equal(firstChanged(order, before, after), 'rough');
  // A toolpath that is new counts as changed.
  assert.equal(firstChanged([...order, 'chamfer'], before, new Map([...before, ['chamfer', 'e']])), 'chamfer');
  // Nothing changed, nothing to restart.
  assert.equal(firstChanged(order, before, new Map(before)), null);
  // The first plan the page sees has nothing to compare with.
  assert.equal(firstChanged(order, new Map(), after), null);
  // A deleted toolpath is not a place to restart from.
  const fewer = new Map(before); fewer.delete('face');
  assert.equal(firstChanged(order, before, fewer), null);
});

test('an earlier simulation plays on up to the first toolpath that is not the same', () => {
  const before = {order:['face', 'rough', 'drill', 'finish'], prints:new Map([['face', 'a'], ['rough', 'b'], ['drill', 'c'], ['finish', 'd']])};
  // The new plan has made face and rough again just as they were, and drill differently.
  const making = {order:before.order, prints:new Map([['face', 'a'], ['rough', 'b'], ['drill', 'C']])};
  assert.deepEqual([...unchangedPrefix(before, making)], ['face', 'rough']);
  // Not made yet: the earlier simulation stops there too.
  assert.deepEqual([...unchangedPrefix(before, {order:before.order, prints:new Map([['face', 'a']])})], ['face']);
  // Made the same but cut later: it starts from other stock, so it is not the same.
  const swapped = {order:['rough', 'face', 'drill', 'finish'], prints:before.prints};
  assert.deepEqual([...unchangedPrefix(before, swapped)], []);
  // A toolpath added before drill changes what drill cuts.
  const added = {order:['face', 'rough', 'spot', 'drill', 'finish'], prints:new Map([...before.prints, ['spot', 'e']])};
  assert.deepEqual([...unchangedPrefix(before, added)], ['face', 'rough']);
  // Nothing changed: all of it plays.
  assert.equal(unchangedPrefix(before, {order:before.order, prints:new Map(before.prints)}).size, 4);
  assert.equal(unchangedPrefix(before, null).size, 0);
});

test('progress for a plan already loaded is old news', () => {
  // Nothing loaded yet: everything is news.
  assert.equal(planningIsNews(4, null), true);
  // The edit's plan (rev 5) came back with the edit and is loaded; its last
  // progress events and an in-flight snapshot arrive after.
  assert.equal(planningIsNews(5, 5), false);
  assert.equal(planningIsNews(4, 5), false);
  // The next edit is news again.
  assert.equal(planningIsNews(6, 5), true);
});

test('what the check found is fetched once for each simulation playing without it', () => {
  const sims = new Map([
    ['top', {rev:4, timeline:{verified:false}}],
    // Already has the check's findings.
    ['side', {rev:4, timeline:{verified:true}}],
    // Of an earlier plan, kept playing: its check is not this plan's.
    ['back', {rev:3, timeline:{verified:false}}],
    // Toolpaths made so far, while the plan is still being made.
    ['left', {rev:4, timeline:{verified:false}, partial:true}],
    // Asked already; a check that failed has nothing to add.
    ['right', {rev:4, timeline:{verified:false}, asked:true}],
  ]);
  assert.deepEqual(awaitingChecks(sims, 4), ['top']);
  assert.deepEqual(awaitingChecks(new Map(), 4), []);
});
