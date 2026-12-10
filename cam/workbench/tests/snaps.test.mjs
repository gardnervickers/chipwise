import assert from 'node:assert/strict';
import test from 'node:test';

import { boxSnaps, nearestSnap, originWords, sameOrigin, setupSnaps, shiftWords, snapOrigin } from '../contracts/snaps.js';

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

test('part edges snap at their ends, middles and round centres', async () => {
  const { circumcentre, edgeSnaps, partSnapsNear } = await import('../contracts/snaps.js');
  assert.deepEqual(circumcentre([1, 0, 5], [0, 1, 5], [-1, 0, 5]).map((v) => +v.toFixed(9)), [0, 0, 5]);
  assert.equal(circumcentre([0, 0, 0], [1, 1, 1], [2, 2, 2]), null);
  const half = (sign) => Array.from({length:9}, (_, i) => {
    const a = Math.PI * i / 8;
    return [10 + 5*Math.cos(a), 20 + sign*5*Math.sin(a), -1];
  });
  const edges = [
    {id:'e1', kind:'edge', faces:['f1', 'f2'], points:[[0, 0, 0], [10, 0, 0]]},
    {id:'e2', kind:'edge', faces:['f1', 'f3'], points:[[10, 0, 0], [10, 6, 0]]},
    {id:'h1', kind:'edge', name:'Hole Ø10 top edge @Z-1', dia:10, faces:['f1', 'f9'], points:half(1)},
    {id:'h2', kind:'edge', name:'Hole Ø10 top edge @Z-1', dia:10, faces:['f1', 'f9'], points:half(-1)},
  ];
  const snaps = edgeSnaps(edges);
  const at = (p) => snaps.find((s) => s.point.every((v, i) => Math.abs(v - p[i]) < 1e-6));
  assert.equal(at([10, 0, 0]).label, 'Edge end');
  assert.deepEqual(at([10, 0, 0]).faces.sort(), ['f1', 'f2', 'f3']);
  assert.equal(at([5, 0, 0]).label, 'Edge middle');
  // The two halves of a hole edge give one centre.
  const centres = snaps.filter((s) => s.label === 'Hole Ø10 top centre');
  assert.equal(centres.length, 1);
  assert.ok(Math.hypot(centres[0].point[0] - 10, centres[0].point[1] - 20) < 1e-6);
  // A whole hole edge, closed on itself, has its centre too.
  const ring = Array.from({length:13}, (_, i) => [3*Math.cos(Math.PI*i/6), 3*Math.sin(Math.PI*i/6), -4]);
  const whole = edgeSnaps([{id:'h3', kind:'edge', name:'Hole Ø6 top edge @Z-4', dia:6, faces:['f5'], points:ring}]);
  assert.ok(whole.some((s) => s.label === 'Hole Ø6 top centre' && Math.hypot(s.point[0], s.point[1]) < 1e-6));
  // Near face f3 only its edges' points show, plus every hole centre.
  const near = partSnapsNear(snaps, 'f3');
  assert.ok(near.some((s) => s.label === 'Hole Ø10 top centre'));
  assert.ok(near.every((s) => s.faces.includes('f3') || s.label.endsWith('centre')));
  assert.ok(!near.some((s) => s.label === 'Edge middle' && s.point[0] === 5));
});
