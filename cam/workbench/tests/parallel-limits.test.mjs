import assert from 'node:assert/strict';
import test from 'node:test';
import { limitLine, limitOverlay, limitPair } from '../src/lib/parallelLimits.ts';

const setup = {originModel:[31, 4, 10], rotation:[[1, 0, 0], [0, 1, 0], [0, 0, 1]]};
const index = {...setup, rotation:[[1, 0, 0], [0, 0, 1], [0, -1, 0]]};
const face = {shape:'plane', normal:[1, 0, 0], planePoint:[-25, 5, 7]};
const edge = {points:[[-13, 2, -10], [-13, 2, 12]]};
const stock = {min:[-103, -24, -16], max:[-1, 9, 16]};

test('indexed model picks resolve the same two walls at the shifted work origin', () => {
  const first = limitLine(face, setup, index);
  const second = limitLine(edge, setup, index);
  assert.deepEqual(limitPair(first, second), [-25, -13]);
  assert.match(limitLine(edge, setup, setup), /projects to a point/);
  assert.match(limitLine({...edge, points:[edge.points[0], [-12, 2, 0], edge.points[1]]}, setup, index), /straight edge/);
  assert.match(limitPair(first, limitLine({...face, normal:[0, 0, 1]}, setup, index)), /must be parallel/);
  assert.match(limitPair(first, first), /same line/);
});

test('the open preview distinguishes picked walls from cutter-center limits', () => {
  const first = limitLine(face, setup, index);
  const second = limitLine(edge, setup, index);
  const inside = limitOverlay(first, second, stock, 'inside', 0.25, 2);
  assert.deepEqual(inside.lines, [[[-25, -24, 16], [-25, 9, 16]], [[-13, -24, 16], [-13, 9, 16]]]);
  assert.deepEqual(inside.centers.map(row => row[0][0]), [-22.75, -15.25]);
  assert.deepEqual(limitOverlay(first, second, stock, 'center', 0.25, 2).centers.map(row => row[0][0]), [-25.25, -12.75]);
  assert.deepEqual(limitOverlay(first, second, stock, 'overhang', 0.25, 2).centers.map(row => row[0][0]), [-27.25, -10.75]);
  assert.equal(limitOverlay(first, null, stock, 'inside', 0, 2).lines.length, 1);
  assert.equal(limitOverlay(first, second, stock, 'inside', 0, 9).centers.length, 0);
});
