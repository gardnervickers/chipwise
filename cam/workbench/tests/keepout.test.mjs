// The keep-out editor says which coordinates it uses, flags a block that
// touches nothing, and quick edits build on each other (#50).
import assert from 'node:assert/strict';
import test from 'node:test';

import { clearOfEverything, itemsAfter } from '../contracts/items.js';

const setup = {id:'top', wcs:'G54', stockBounds:{min:[0, 0, -20], max:[100, 60, 0]},
  fixtures:{items:[{id:'jaw', name:'Parallel', kind:'box', center:[50, -10], size:[100, 8], zMin:-25, zMax:-18}]}};
const block = (center, size = [10, 10], z = [-5, 5]) => ({id:'b', name:'Pad', kind:'box', center, size, zMin:z[0], zMax:z[1], setup:'top'});

test('two quick edits both stick when the second builds on the first', () => {
  const start = [block([50, 30])];
  const first = itemsAfter(start, setup, {id:'b', part:'x', value:'40'}).items;
  const second = itemsAfter(first, setup, {id:'b', part:'w', value:'20'}).items;
  assert.deepEqual(second[0].center, [40, 30]);
  assert.deepEqual(second[0].size, [20, 10]);
});

test('placing a block puts it beside the chosen side of the stock and keeps its size', () => {
  const start = [block([50, 30], [20, 10])];
  const left = itemsAfter(start, setup, {op:'place', id:'b', at:'left'}).items[0];
  assert.deepEqual([left.center, left.size], [[-20, 30], [20, 10]]);
  const back = itemsAfter(start, setup, {op:'place', id:'b', at:'back'}).items[0];
  assert.deepEqual(back.center, [50, 75]);
  assert.ok(itemsAfter(start, setup, {op:'place', id:'b', at:'up'}).error);
});

test('an item added in one setup leaves the other setup\'s items alone', () => {
  const bottom = {...setup, id:'bottom'};
  const mine = itemsAfter([block([50, 30])], bottom, {op:'add', preset:'toe-clamps'}).items;
  assert.deepEqual(mine.map((item) => item.setup), ['top', 'bottom', 'bottom']);
  const removed = itemsAfter(mine, bottom, {op:'remove', id:mine[1].id}).items;
  assert.deepEqual(removed.map((item) => item.setup), ['top', 'bottom']);
});
