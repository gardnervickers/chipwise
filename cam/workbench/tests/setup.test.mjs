// A setup's own settings and its keep-out items.
import assert from 'node:assert/strict';
import test from 'node:test';

import { setupSettingsBody } from '../contracts/setup.js';
import { forSetup, inWork, itemsAfter } from '../contracts/items.js';

// The flipped setup: turned 180° about X, zero at model (-60, 40, 25).
const setup = {id:'bottom', origin:{reference:'part', x:'min', y:'min', z:'bottom'},
  stockBounds:{min:[0, 0, -26], max:[124, 84, 0]},
  frame:{originModel:[-60, 40, 25], rotation:[[1, 0, 0], [0, -1, 0], [0, 0, -1]]}};

test('an origin change sends the whole origin with its reference', () => {
  assert.deepEqual(setupSettingsBody(setup, 'origin.x', 'center'), {origin:{x:'center', y:'min', z:'bottom', ref:'part'}});
  assert.deepEqual(setupSettingsBody(setup, 'origin.ref', 'stock'), {origin:{x:'min', y:'min', z:'bottom', ref:'stock'}});
  assert.deepEqual(setupSettingsBody(setup, 'wcs', 'G56'), {wcs:'G56'});
  assert.deepEqual(setupSettingsBody(setup, 'note', null), {note:null});
});

test('a shift goes with the origin and stays through other origin changes', () => {
  assert.deepEqual(setupSettingsBody(setup, 'origin.offset.2', -1.5),
    {origin:{x:'min', y:'min', z:'bottom', ref:'part', offset:[0, 0, -1.5]}});
  const shifted = {...setup, origin:{...setup.origin, offset:[2, 0, 0]}};
  assert.deepEqual(setupSettingsBody(shifted, 'origin.x', 'max'),
    {origin:{x:'max', y:'min', z:'bottom', ref:'part', offset:[2, 0, 0]}});
  // Clearing the last axis of a shift sends no shift at all.
  assert.deepEqual(setupSettingsBody(shifted, 'origin.offset.0', null), {origin:{x:'min', y:'min', z:'bottom', ref:'part'}});
  // A picked point on the part keeps its point when shifted.
  const picked = {id:'top', origin:{custom:[1, 2, 3]}};
  assert.deepEqual(setupSettingsBody(picked, 'origin.offset.1', 4), {origin:{custom:[1, 2, 3], offset:[0, 4, 0]}});
});

test('keep-out items belong to their setup and stay valid boxes', () => {
  assert.ok(forSetup({}, 'top') && forSetup({setup:'top'}, 'top') && forSetup({setup:['a', 'top']}, 'top'));
  assert.ok(!forSetup({setup:'bottom'}, 'top'));
  const {items} = itemsAfter([], setup, {op:'add'});
  assert.equal(items.length, 1);
  assert.equal(items[0].setup, 'bottom');
  assert.ok(items[0].zMin < items[0].zMax && items[0].size.every((v) => v > 0));
  const id = items[0].id;
  // Stored on the part, shown and edited in the setup's work coordinates.
  assert.equal(items[0].frame, 'model');
  const shown = inWork(items[0], setup);
  assert.deepEqual([shown.center[0], shown.size[0], shown.size[1], shown.zMin, shown.zMax], [-40, 20, 30, -26, -3]);
  assert.equal(shown.center[1], 42);
  const wider = itemsAfter(items, setup, {id, part:'w', value:'25'}).items[0];
  assert.equal(inWork(wider, setup).size[0], 25);
  assert.equal(inWork(wider, setup).center[1], 42);
  assert.ok(itemsAfter(items, setup, {id, part:'w', value:'0'}).error);
  assert.ok(itemsAfter(items, setup, {id, part:'z0', value:'99'}).error);
  assert.equal(itemsAfter(items, setup, {op:'remove', id}).items.length, 0);
});

test('a tilted setup keeps its blocks in work coordinates', () => {
  const c = Math.SQRT1_2;
  const tilted = {...setup, frame:{originModel:[0, 0, 0], rotation:[[1, 0, 0], [0, c, -c], [0, c, c]]}};
  const [item] = itemsAfter([], tilted, {op:'add'}).items;
  assert.equal(item.frame, undefined);
  assert.equal(item.center[0], -40);
});
