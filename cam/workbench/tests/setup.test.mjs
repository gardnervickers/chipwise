// A setup's own settings and its keep-out items.
import assert from 'node:assert/strict';
import test from 'node:test';

import { setupSettingsBody } from '../contracts/setup.js';
import { forSetup, itemsAfter } from '../ui/items.js';

const setup = {id:'bottom', origin:{reference:'part', x:'min', y:'min', z:'bottom'},
  stockBounds:{min:[0, 0, -26], max:[124, 84, 0]}};

test('an origin change sends the whole origin with its reference', () => {
  assert.deepEqual(setupSettingsBody(setup, 'origin.x', 'center'), {origin:{x:'center', y:'min', z:'bottom', ref:'part'}});
  assert.deepEqual(setupSettingsBody(setup, 'origin.ref', 'stock'), {origin:{x:'min', y:'min', z:'bottom', ref:'stock'}});
  assert.deepEqual(setupSettingsBody(setup, 'wcs', 'G56'), {wcs:'G56'});
  assert.deepEqual(setupSettingsBody(setup, 'note', null), {note:null});
});

test('keep-out items belong to their setup and stay valid boxes', () => {
  assert.ok(forSetup({}, 'top') && forSetup({setup:'top'}, 'top') && forSetup({setup:['a', 'top']}, 'top'));
  assert.ok(!forSetup({setup:'bottom'}, 'top'));
  const {items} = itemsAfter([], setup, {op:'add'});
  assert.equal(items.length, 1);
  assert.equal(items[0].setup, 'bottom');
  assert.ok(items[0].zMin < items[0].zMax && items[0].size.every((v) => v > 0));
  const id = items[0].id;
  assert.equal(itemsAfter(items, setup, {id, part:'w', value:'25'}).items[0].size[0], 25);
  assert.ok(itemsAfter(items, setup, {id, part:'w', value:'0'}).error);
  assert.ok(itemsAfter(items, setup, {id, part:'z0', value:'99'}).error);
  assert.equal(itemsAfter(items, setup, {op:'remove', id}).items.length, 0);
});
