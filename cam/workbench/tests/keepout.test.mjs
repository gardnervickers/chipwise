// The keep-out editor says which coordinates it uses, flags a block that
// touches nothing, and quick edits build on each other (#50).
import assert from 'node:assert/strict';
import test from 'node:test';

import { clearOfEverything, itemsAfter, itemsHtml } from '../ui/items.js';

const setup = {id:'top', wcs:'G54', stockBounds:{min:[0, 0, -20], max:[100, 60, 0]},
  fixtures:{items:[{id:'jaw', name:'Parallel', kind:'box', center:[50, -10], size:[100, 8], zMin:-25, zMax:-18}]}};
const block = (center, size = [10, 10], z = [-5, 5]) => ({id:'b', name:'Pad', kind:'box', center, size, zMin:z[0], zMax:z[1], setup:'top'});

test('the editor names the work coordinates its numbers are in', () => {
  const html = itemsHtml(setup, [block([50, 30])], true);
  assert.match(html, /G54 work coordinates/);
});

test('a block on the stock or the workholding is fine; one clear of both is flagged', () => {
  assert.equal(clearOfEverything(block([50, 30]), setup, setup.fixtures.items), false);
  assert.equal(clearOfEverything(block([50, -10], [10, 10], [-24, -19]), setup, setup.fixtures.items), false);
  // A datum pad typed in model coordinates lands well off the blank.
  const lost = block([-160, 90]);
  assert.equal(clearOfEverything(lost, setup, setup.fixtures.items), true);
  assert.match(itemsHtml(setup, [lost], true), /Touches neither the stock nor the workholding/);
  assert.doesNotMatch(itemsHtml(setup, [block([50, 30])], true), /Touches neither/);
});

test('two quick edits both stick when the second builds on the first', () => {
  const start = [block([50, 30])];
  const first = itemsAfter(start, setup, {id:'b', part:'x', value:'40'}).items;
  const second = itemsAfter(first, setup, {id:'b', part:'w', value:'20'}).items;
  assert.deepEqual(second[0].center, [40, 30]);
  assert.deepEqual(second[0].size, [20, 10]);
});

test('toe clamps go on both ends of this setup\'s stock, a plate under it', () => {
  const square = {...setup, frame:{rotation:[[1,0,0],[0,1,0],[0,0,1]], originModel:[0,0,0]}};
  const clamps = itemsAfter([], square, {op:'add', preset:'toe-clamps'}).items;
  assert.equal(clamps.length, 2);
  assert.deepEqual(clamps.map((item) => [item.kind, item.setup]), [['clamp','top'], ['clamp','top']]);
  assert.deepEqual(clamps.map((item) => item.center[0]), [0, 100]);
  assert.deepEqual(clamps.map((item) => [item.zMin, item.zMax]), [[0, 15], [0, 15]]);
  const [plate] = itemsAfter([], square, {op:'add', preset:'fixture-plate'}).items;
  assert.deepEqual([plate.center, plate.size, plate.zMin, plate.zMax], [[50, 30], [140, 100], -35, -20]);
  assert.equal(plate.seat, 'stockBottom');
  // On a plate with little stock round the part, each clamp's nose stops
  // 3 mm short of the part instead of reaching over it.
  const tight = {...square, partBounds:{min:[10, 5, -20], max:[90, 55, -2]}};
  const noses = itemsAfter([], tight, {op:'add', preset:'toe-clamps'}).items
    .map((item) => [item.center[0] - item.size[0]/2, item.center[0] + item.size[0]/2]);
  assert.deepEqual(noses, [[-33, 7], [93, 133]]);
  assert.match(itemsHtml(square, clamps, true), /Add toe clamps[\s\S]*Add a fixture plate[\s\S]*Add a keep-out block/);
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
