import assert from 'node:assert/strict';
import test from 'node:test';
import { blockedArcs, dialAxis, dialGeometry, nearTurn, reachableAt, ringAngle, ringPoint, snapAngle } from '../contracts/angledial.js';

const A = {direction:[1, 0, 0], point:[0, 1, 1], sign:1, table:true, travel:null};
const bounds = {min:[-20, -5, -5], max:[4, 7, 7]};
const at = (degrees) => {
  const a = degrees * Math.PI / 180;
  return [0, Math.sin(a), Math.cos(a)];
};
const equalVector = (actual, expected) => assert.ok(actual.every((v, i) => Math.abs(v - expected[i]) < 1e-9), `${actual} != ${expected}`);

test('the A dial follows table polarity and preserves a full pointer turn', () => {
  const dial = dialGeometry(A, bounds, []);
  equalVector(dial.center, [-8, 1, 1]);
  equalVector(dialAxis(dial, 90), [0, 1, 0]);
  equalVector(dialAxis(dialGeometry({...A, sign:-1}, bounds, []), 90), [0, -1, 0]);
  equalVector(dialAxis(dialGeometry({...A, table:false}, bounds, []), 90), [0, -1, 0]);
  assert.ok(Math.abs(ringAngle(dial, ringPoint(dial, 37.5)) - 37.5) < 1e-9);
  assert.equal(nearTurn(-179, 181), 181);
  assert.equal(nearTurn(1, 358), 361);
  assert.equal(dialGeometry({...A, direction:[0, 0, 1]}, bounds, []), null);
});

test('snap to quadrants and reachable planar normals, with a free modifier', () => {
  const dial = dialGeometry(A, bounds, [{id:'flat', normal:at(37.5)}, {id:'end', normal:[1, 0, 0]}]);
  assert.deepEqual(dial.flats, [{id:'flat', angle:37.5}]);
  assert.equal(snapAngle(dial, 39.8, false), 37.5);
  assert.equal(snapAngle(dial, 39.8, true), 39.8);
  assert.equal(snapAngle(dial, 88, false), 90);
  assert.equal(snapAngle(dial, 359, false), 360);
  const exact = dialGeometry(A, bounds, [{id:'flat', normal:at(36.7342)}]);
  assert.ok(Math.abs(snapAngle(exact, 38, false) - 36.7342) < 1e-9);
});

test('blocked bands agree with reachability across the angle seam', () => {
  assert.deepEqual(blockedArcs([-20, 100]), [[100, 340]]);
  assert.deepEqual(blockedArcs([100, 120]), [[120, 460]]);
  assert.deepEqual(blockedArcs([10, 10]), [[10, 370]]);
  assert.deepEqual(blockedArcs([-180, 180]), []);
  assert.equal(reachableAt([-20, 100], 348), true);
  assert.equal(reachableAt([-20, 100], 180), false);
  assert.equal(reachableAt([-20, 100], 100), true);
  assert.equal(reachableAt(null, 1000), true);
});
