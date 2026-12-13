// After an edit the sim restarts from the first toolpath whose path changed,
// and news about a plan the page already has never starts it over.
import assert from 'node:assert/strict';
import test from 'node:test';

import { awaitingChecks, firstChange, pathPrint, planningIsNews, setupsToSimulate, unchangedPrefix } from '../contracts/replan.js';

const path = (...points) => ({positions:new Float32Array(points)});

test('a path keeps its print until a point moves', () => {
  const a = path(0, 0, 5, 10, 0, 5, 10, 0, 5, 10, 10, 5);
  assert.equal(pathPrint(a), pathPrint(path(0, 0, 5, 10, 0, 5, 10, 0, 5, 10, 10, 5)));
  assert.notEqual(pathPrint(a), pathPrint(path(0, 0, 5, 10, 0, 5, 10, 0, 5, 10, 10.5, 5)));
  assert.notEqual(pathPrint(a), pathPrint(path(0, 0, 5, 10, 0, 5)));
  assert.equal(pathPrint({positions:new Float32Array(0)}), '0');
  assert.equal(pathPrint(undefined), '0');
});

test('the sim restarts from the first toolpath that cuts differently or from other stock', () => {
  const order = ['face', 'rough', 'drill', 'finish'];
  const plan = (o, p) => ({order:o, prints:new Map(p)});
  const before = plan(order, [['face', 'a'], ['rough', 'b'], ['drill', 'c'], ['finish', 'd']]);
  // Changing the roughing stepover also changes the finish after it.
  assert.equal(firstChange(order, before, plan(order, [['face', 'a'], ['rough', 'B'], ['drill', 'c'], ['finish', 'D']])), 'rough');
  // A toolpath that is new counts as changed.
  const added = [...order, 'chamfer'];
  assert.equal(firstChange(added, before, plan(added, [...before.prints, ['chamfer', 'e']])), 'chamfer');
  // Nothing changed, nothing to restart.
  assert.equal(firstChange(order, before, plan(order, before.prints)), null);
  // The first plan the page sees has nothing to compare with.
  assert.equal(firstChange(order, null, before), null);
  assert.equal(firstChange(order, plan([], []), before), null);
  // Paths all the same, but cut in another order: the first moved one
  // starts from other stock.
  const swapped = ['face', 'drill', 'rough', 'finish'];
  assert.equal(firstChange(swapped, before, plan(swapped, before.prints)), 'drill');
  // Deleting the face leaves the rough to cut the blank: it is where the
  // new cut starts. Deleting the last toolpath changes nothing still cut.
  const fewer = order.slice(1);
  assert.equal(firstChange(fewer, before, plan(fewer, before.prints)), 'rough');
  const shorter = order.slice(0, 3);
  assert.equal(firstChange(shorter, before, plan(shorter, before.prints)), null);
  // The clock shows one setup: the first of its toolpaths after the change.
  assert.equal(firstChange(['drill', 'finish'], before, plan(order, [...before.prints, ['face', 'A']])), 'drill');
  assert.equal(firstChange(['drill', 'finish'], before, plan(order, [...before.prints, ['finish', 'D']])), 'finish');
});

test('the toolpaths made so far are simulated again only where that shows something new', () => {
  const setupOf = (id) => ({face:'top', rough:'top', drill:'bottom', finish:'bottom'})[id];
  const setups = ['top', 'bottom'];
  const before = {order:['face', 'rough', 'drill', 'finish'], prints:new Map([['face', 'a'], ['rough', 'b'], ['drill', 'c'], ['finish', 'd']])};
  // The shown simulations of each setup play the toolpaths an earlier plan
  // left the same as the one being made.
  const played = (prints) => {
    const same = unchangedPrefix(before, {order:before.order, prints:new Map(prints)});
    return (setup) => new Set(before.order.filter((id) => setupOf(id) === setup && same.has(id)));
  };
  // Made again just as they were: nothing new to show anywhere.
  assert.deepEqual(setupsToSimulate(setups, ['face', 'rough'], setupOf, played([['face', 'a'], ['rough', 'b']])), []);
  assert.deepEqual(setupsToSimulate(setups, ['face', 'rough', 'drill'], setupOf, played([['face', 'a'], ['rough', 'b'], ['drill', 'c']])), []);
  // The rough came out different: its setup, and the next one, which cuts
  // the stock it leaves, once a toolpath of it is made.
  assert.deepEqual(setupsToSimulate(setups, ['face', 'rough'], setupOf, played([['face', 'a'], ['rough', 'B']])), ['top']);
  assert.deepEqual(setupsToSimulate(setups, ['drill', 'face', 'rough'], setupOf, played([['face', 'a'], ['rough', 'B'], ['drill', 'c']])), ['top', 'bottom']);
  // Only the drill is different: the top plays on as it was.
  assert.deepEqual(setupsToSimulate(setups, ['face', 'rough', 'drill'], setupOf, played([['face', 'a'], ['rough', 'b'], ['drill', 'C']])), ['bottom']);
  // A setup with no simulation to show has everything made to show.
  assert.deepEqual(setupsToSimulate(setups, ['face'], setupOf, () => new Set()), ['top']);
  assert.deepEqual(setupsToSimulate(setups, [], setupOf, () => new Set()), []);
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
