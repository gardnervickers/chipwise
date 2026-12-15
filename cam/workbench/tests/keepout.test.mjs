// The keep-out editor says which coordinates it uses, flags a block that
// touches nothing, and quick edits build on each other (#50).
import assert from 'node:assert/strict';
import test from 'node:test';

import { clearOfEverything, inWork, itemsAfter } from '../contracts/items.js';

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

test('a seated plate follows the incoming stock, including after a flip and a quick edit', () => {
  const side = {...setup, stockBounds:{min:[0, 0, -32], max:[125, 60, 0]},
    frame:{originModel:[0, 60, 0], rotation:[[1,0,0],[0,-1,0],[0,0,-1]]}};
  const [plate] = itemsAfter([], side, {op:'add', preset:'fixture-plate'}).items;
  // Model Z 42 to 47 means work Z −47 to −42 before seating.
  const saved = {...plate, zMin:42, zMax:47};
  const shown = inWork(saved, side);
  assert.deepEqual([shown.zMin, shown.zMax], [-37, -32]);
  assert.equal(clearOfEverything(saved, side), false);
  const edited = itemsAfter([saved], side, {id:plate.id, part:'z0', value:'-40'}).items[0];
  assert.deepEqual([edited.zMin, edited.zMax], [32, 40]);
  assert.equal(edited.seat, 'stockBottom');
  const next = {...side, stockBounds:{min:[0,0,-29], max:[125,60,0]}};
  assert.equal(inWork(edited, next).zMin, -37);
});

test('clamps follow stock top while a free keep-out keeps both Z limits', () => {
  const [clamp] = itemsAfter([], setup, {op:'add', preset:'toe-clamps'}).items;
  const taller = {...setup, stockBounds:{min:[0,0,-20], max:[100,60,3]}};
  const shown = inWork(clamp, taller);
  assert.deepEqual([shown.zMin, shown.zMax], [3, 18]);
  const [free] = itemsAfter([], setup, {op:'add', preset:'keep-out'}).items;
  const lower = itemsAfter([free], taller, {id:free.id, part:'z0', value:'-47'}).items;
  const [moved] = itemsAfter(lower, taller, {id:free.id, part:'z1', value:'-42'}).items;
  const box = inWork(moved, taller);
  assert.deepEqual([box.zMin, box.zMax], [-47, -42]);
  assert.equal(clearOfEverything(moved, taller), true);
});

test('a gap follows incoming stock and quick edits use the new seat without moving other fixtures', () => {
  const [plate] = itemsAfter([], setup, {op:'add', preset:'fixture-plate'}).items;
  const items = itemsAfter([plate], setup, {op:'add', preset:'toe-clamps'}).items;
  const old = {...setup, fixtures:{items:[{id:plate.id, zMax:-20}]}};
  const edit = (id, value) => itemsAfter(items, old, {id, part:'stockBottomGap', value});
  for (const invalid of ['-1', 'Infinity', '', 'NaN']) assert.ok(edit(plate.id, invalid).error);
  assert.ok(edit(items[1].id, '2').error);
  const lowered = edit(plate.id, '2,5').items;
  assert.deepEqual(lowered, [{...plate, stockBottomGap:2.5}, ...items.slice(1)]);
  const work = inWork(lowered[0], old);
  assert.deepEqual([work.zMin, work.zMax], [-37.5, -22.5]);
  const thicker = itemsAfter(lowered, old, {id:plate.id, part:'z0', value:'-41'}).items;
  const next = {...setup, stockBounds:{min:[0,0,-12], max:[100,60,0]}};
  const moved = inWork(thicker[0], next);
  assert.deepEqual([moved.zMin, moved.zMax], [-33, -14.5]);
  assert.equal(clearOfEverything(thicker[0], next), true);
  const spacer = block([30, 30], [8, 8], [-14.5, -12]);
  assert.equal(clearOfEverything(thicker[0], next, [], [...thicker, spacer]), false);
  assert.equal(clearOfEverything(thicker[0], next, [], [...thicker, {...spacer, setup:'other'}]), true);
});

test('a remounted plate uses the work-frame thickness before applying the gap', () => {
  const h = Math.SQRT1_2;
  const side = {...setup, frame:{rotation:[[h,0,h],[0,1,0],[-h,0,h]]}};
  const plate = {...block([0,0],[8,8],[-8,0]), frame:'model', seat:'stockBottom', stockBottomGap:2};
  const work = inWork(plate, side);
  assert.equal(work.zMax, -22);
  assert.ok(Math.abs(work.zMin - (-22 - 16*h)) < 1e-9);
});
