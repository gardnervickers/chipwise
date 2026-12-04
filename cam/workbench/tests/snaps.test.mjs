import assert from 'node:assert/strict';
import test from 'node:test';

import { boxSnaps, nearestSnap, originWords, sameOrigin, setupSnaps, shiftWords, snapOrigin } from '../ui/snaps.js';

const stock = {min:[-2, -2, -25], max:[102, 62, 1]};
const part = {min:[0, 0, -24], max:[100, 60, 0]};

test('each box offers its corners, edge middles, face centres and middle', () => {
  const snaps = boxSnaps(stock, 'stock');
  assert.equal(snaps.length, 27);
  const count = (kind) => snaps.filter((s) => s.kind === kind).length;
  assert.deepEqual([count('corner'), count('edgeMid'), count('faceCentre'), count('boxCentre')], [8, 12, 6, 1]);
  const corner = snaps.find((s) => s.label === 'Stock · top, front-left corner');
  assert.deepEqual(corner.point, [-2, -2, 1]);
  assert.deepEqual(snapOrigin(corner), {x:'min', y:'min', z:'top', ref:'stock'});
  const back = snaps.find((s) => s.label === 'Stock · bottom, back edge middle');
  assert.deepEqual(back.point, [50, 62, -25]);
  assert.deepEqual(back.origin, {x:'center', y:'max', z:'bottom', ref:'stock'});
  assert.deepEqual(snaps.find((s) => s.kind === 'boxCentre').origin, {x:'center', y:'center', z:'center', ref:'stock'});
  // Without a middle Z, only the top and bottom layers are offered.
  assert.equal(boxSnaps(stock, 'stock', {middle:false}).length, 18);
  assert.equal(setupSnaps({stockBounds:stock, partBounds:part}).length, 54);
  assert.deepEqual(setupSnaps({}), []);
});

test('the nearest snap on screen wins, a corner over a centre at the same spot', () => {
  const snaps = [{kind:'faceCentre', ref:'stock'}, {kind:'corner', ref:'part'}, {kind:'edgeMid', ref:'stock'}];
  const screen = [{x:100, y:100}, {x:100, y:100}, {x:110, y:100}];
  assert.equal(nearestSnap(snaps, screen, {x:101, y:100}), 1);
  assert.equal(nearestSnap(snaps, screen, {x:109, y:100}), 2);
  assert.equal(nearestSnap(snaps, screen, {x:200, y:200}), null);
  assert.equal(nearestSnap(snaps, [{x:0, y:0, behind:true}], {x:0, y:0}), null);
});

test('a zero reads as the snap that set it', () => {
  assert.equal(originWords({reference:'stock', x:'min', y:'min', z:'stockTop'}), 'Stock · top, front-left corner');
  assert.equal(originWords({reference:'part', x:'center', y:'center', z:'partTop'}), 'Model · top, centre');
  assert.equal(originWords({reference:'part', x:'max', y:'center', z:'bottom'}), 'Model · bottom, right edge middle');
  assert.equal(originWords({reference:'part', x:'min', y:'min', z:'stockTop'}), 'Model · top, front-left corner, Z at the stock top');
  assert.equal(originWords({reference:'stock', x:'center', y:'center', z:'center'}), 'Stock · middle');
  assert.equal(originWords({custom:[1.23456, 2, -3]}), 'Point on the part · model X1.235 Y2 Z-3');
  assert.ok(sameOrigin({x:'min', y:'min', z:'top', ref:'stock'}, {reference:'stock', x:'min', y:'min', z:'stockTop'}));
  assert.ok(!sameOrigin({x:'min', y:'min', z:'top', ref:'part'}, {reference:'stock', x:'min', y:'min', z:'stockTop'}));
  assert.equal(shiftWords([0, 2, -1.5]), 'Y+2 Z-1.5');
  assert.equal(shiftWords([0, 0, 0]), '');
});
