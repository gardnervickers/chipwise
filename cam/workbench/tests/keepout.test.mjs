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
  assert.match(html, /Positions are in G54 work coordinates, measured from this setup's origin, not the model's\./);
});

test('a block on the stock or the workholding is fine; one clear of both is flagged', () => {
  assert.equal(clearOfEverything(block([50, 30]), setup, setup.fixtures.items), false);
  assert.equal(clearOfEverything(block([50, -10], [10, 10], [-24, -19]), setup, setup.fixtures.items), false);
  // A datum pad typed in model coordinates lands well off the blank.
  const lost = block([-160, 90]);
  assert.equal(clearOfEverything(lost, setup, setup.fixtures.items), true);
  assert.match(itemsHtml(setup, [lost], true), /touches neither the stock nor the workholding.*G54 work coordinates/);
  assert.doesNotMatch(itemsHtml(setup, [block([50, 30])], true), /touches neither/);
});

test('two quick edits both stick when the second builds on the first', () => {
  const start = [block([50, 30])];
  const first = itemsAfter(start, setup, {id:'b', part:'x', value:'40'}).items;
  const second = itemsAfter(first, setup, {id:'b', part:'w', value:'20'}).items;
  assert.deepEqual(second[0].center, [40, 30]);
  assert.deepEqual(second[0].size, [20, 10]);
});
