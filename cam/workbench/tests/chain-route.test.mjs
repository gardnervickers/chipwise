// Directed chain picking on small edge coupons whose route lengths are known
// in closed form. Travel direction is read back through chainPreview's Start
// and End labels, the convention the resolver and the preview share.
import assert from 'node:assert/strict';
import test from 'node:test';
import { chainPath, chainPreview } from '../contracts/chains.js';
import { closingChoices, floorEdges, openWallRuns, planClosedContourPick, planContourLoopPick, planEdgePick } from '../src/lib/chainRoute.ts';

// Edges between numbered vertices at the given points, optionally bent
// through intermediate points.
const coupon = (at, list) => list.map(([n, a, b, ...via]) => ({id:`edge-${n}`, vertices:[a, b], faces:['face-1'], points:[at[a], ...via, at[b]]}));
const ends = (edges, chain) => Object.fromEntries(chainPreview(edges, chain).labels.filter(l => l.text !== 'Stock side').map(l => [l.text, l.at]));
const length = (edges, ids) => ids.reduce((sum, id) => {
  const p = edges.find(e => e.id === id).points;
  return sum + p.slice(1).reduce((s, q, i) => s + Math.hypot(...q.map((x, k) => x - p[i][k])), 0);
}, 0);
const open = (edges, ids, reversed = false) => ({...chainPath(edges, ids), reversed});

test('both joining and closing a cylindrical floor stay on its radius across a shorter side wall', () => {
  // The setup rotates a displaced model Z axis to work X. The interior
  // sample of edge 4 leaves that cylinder even though both ends lie on it.
  const setup = {frame:{originModel:[1,2,3], rotation:[[0,0,1],[1,0,0],[0,1,0]]},
    rotaryAxis:{point:[3,6,8], direction:[0,0,-1]}};
  const at = [[0,5,4], [8,5,4], [8,2,7], [0,2,7]];
  const d = 3 / Math.SQRT2;
  const edges = coupon(at, [[0,0,1], [1,1,2,[8,2+d,4+d]], [2,2,3], [3,3,0], [4,1,0,[4,6,4]], [5,1,2,[8,3.5,5.5]]]);
  const initial = open(edges, ['edge-0']);
  const constrained = floorEdges(edges, initial.edges, setup, .01);
  assert.deepEqual(planEdgePick(edges, initial, [], null).path, ['edge-4']);
  assert.deepEqual(planEdgePick(edges, initial, ['edge-3'], 'edge-2').path, ['edge-5','edge-2']);
  assert.deepEqual(planEdgePick(constrained, initial, ['edge-3'], 'edge-2').path, ['edge-1','edge-2']);
  assert.deepEqual(planEdgePick(constrained, initial, [], null).path, ['edge-1','edge-2','edge-3']);
  assert.equal(planEdgePick(constrained, initial, ['edge-2'], null), null);
  assert.equal(floorEdges(edges, initial.edges, setup, .01), constrained);
  assert.equal(floorEdges(edges, [], setup, undefined), edges);
  assert.equal(floorEdges(edges, [], {}, .01), edges);
  const shifted = {...setup, rotaryAxis:{...setup.rotaryAxis, point:[4,6,8]}};
  assert.equal(planEdgePick(floorEdges(edges, initial.edges, shifted, .01), initial, [], null), null);
});

test('separate rims of one floor share a radial band and a bad edge can still be removed', () => {
  const setup = {rotaryAxis:{point:[0,0,0], direction:[0,1,0]}};
  const at = [[5,0,0], [5,1,0], [5.019,2,0], [5.019,3,0], [5.021,2,0], [5.021,3,0]];
  const edges = coupon(at, [[0,0,1], [1,2,3], [2,4,5]]);
  assert.deepEqual(floorEdges(edges, ['edge-0'], setup, .01).map(e => e.id), ['edge-0','edge-1']);
  const invalid = open(edges, ['edge-2']);
  const editable = floorEdges(edges, ['edge-0','edge-2'], setup, .01);
  assert.equal(planEdgePick(editable, invalid, ['edge-0'], 'edge-2').remove, true);
});

// A run along X from v0 to v1 to v2, with a bent detour and a two-edge dogleg
// from v1 to v2, a spur at each end, and an edge on its own.
const line = {0:[0,0,0], 1:[10,0,0], 2:[20,0,0], 3:[15,1,0], 4:[30,0,0], 5:[-5,0,0], 8:[0,40,0], 9:[5,40,0]};
const run = (detour) => coupon(line, [
  [0,0,1], [1,1,2,...detour], [2,1,3], [3,3,2], [4,2,4], [5,0,5], [9,8,9],
]);

// A full circle of radius r about (x, y, z) as one edge from a vertex to itself.
const circle = (n, v, r, x = 0, y = 0, z = 5) => ({id:`edge-${n}`, vertices:[v, v],
  points:Array.from({length:25}, (_, i) => [x + r * Math.cos(i * Math.PI / 12), y + r * Math.sin(i * Math.PI / 12), z])});
// Ways an edge's samples can fail to draw it.
const undrawable = {
  'no samples':undefined, 'one sample':[[0,0,0]], 'empty':[], 'NaN':[[10,0,0],[NaN,0,0]],
  'infinite':[[10,0,0],[Infinity,0,0]], 'planar':[[10,0],[15,1]], 'zero length':[[10,0,0],[10,0,0]],
  'not points':[[10,0,0],'15,1,0'],
};
const spoil = (edges, id, points) => edges.map(e => e.id === id ? {...e, points} : e);

test('a contour pick takes one exact planar loop and excludes both open and ambiguous routes', () => {
  const rim = square([]).slice(0, 4);
  const diagonal = square([])[4];
  const hole = circle(5, 5, 1, 4, 4, 0);
  const edges = [...rim, diagonal, hole];
  const ids = rim.map(e => e.id);
  const plane = {shape:'plane', normal:[0,0,1], wires:[ids, [hole.id]]};
  const axis = [0,0,1];
  const pick = (id, faces = [plane], reserved = []) => planClosedContourPick(edges, reserved, id, faces, axis);

  // A declared border wins over a branch that belongs to no level trim.
  for (const id of ids) {
    const result = pick(id, [plane, {...plane, wires:[ids.slice().reverse()]}]);
    assert.deepEqual(result.plan?.path, ids);
    assert.deepEqual(result.plan?.chain, {edges:ids, closed:true, reversed:false});
  }
  assert.deepEqual(pick(hole.id).plan?.path, [hole.id]);
  assert.deepEqual(pick(ids[0], [plane], [ids[2]]), {reason:'reserved'});
  assert.deepEqual(pick(ids[0], [plane], [hole.id]).plan?.path, ids);
  const other = {...plane, wires:[[ids[0], ids[1], diagonal.id]]};
  assert.deepEqual(pick(ids[0], [plane, other], [diagonal.id]), {reason:'ambiguous'});

  // Without face trims, a closed degree-two component is still decisive.
  assert.deepEqual(planClosedContourPick(rim, [], ids[0], [], axis).plan?.path, ids);
  assert.deepEqual(pick(diagonal.id, []), {reason:'ambiguous'});
  assert.deepEqual(planClosedContourPick(rim.slice(0, 3), [], ids[1], [], axis), {reason:'open'});
  assert.deepEqual(planClosedContourPick(rim, [], ids[1], [plane], [1,0,0]), {reason:'open'});
});

test('the first pick is taken as picked, and a circle is a closed chain', () => {
  const edges = [...run([]), circle(7, 7, 3)];
  assert.deepEqual(planEdgePick(edges, null, [], 'edge-4'), {path:['edge-4'], chain:{edges:['edge-4'], closed:false, reversed:false}, remove:false});
  assert.deepEqual(planEdgePick(edges, null, [], 'edge-7'), {path:['edge-7'], chain:{edges:['edge-7'], closed:true, reversed:false}, remove:false});
  assert.deepEqual(planEdgePick(edges, {edges:[], closed:false, reversed:false}, [], 'edge-7')?.chain.closed, true);
  assert.equal(planEdgePick(edges, null, ['edge-4'], 'edge-4'), null);
  assert.equal(planEdgePick(edges, null, [], 'edge-99'), null);
  assert.equal(planEdgePick(edges, null, [], null), null);
});

test('a hovered edge routes by total edge length, not by edge count', () => {
  // Bent detour 2·√89 ≈ 18.9 mm against the dogleg 2·√26 ≈ 10.2 mm.
  const bent = run([[15,8,0]]);
  const chain = open(bent, ['edge-0']);
  const pick = planEdgePick(bent, chain, [], 'edge-4');
  assert.deepEqual(pick.path, ['edge-2', 'edge-3', 'edge-4']);
  assert.ok(length(bent, ['edge-2', 'edge-3']) < length(bent, ['edge-1']));
  assert.deepEqual(ends(bent, pick.chain), {Start:[0,0,0], End:[30,0,0]});
  // A straight detour is 10 mm, shorter than the dogleg, so one edge wins.
  const straight = run([]);
  assert.deepEqual(planEdgePick(straight, chain, [], 'edge-4').path, ['edge-1', 'edge-4']);
  // Hovering the detour itself takes only it, even where it is long.
  assert.deepEqual(planEdgePick(bent, chain, [], 'edge-1').path, ['edge-1']);
});

test('routes leave from whichever end is nearer and keep the travel direction', () => {
  const edges = run([]);
  for (const reversed of [false, true]) {
    const chain = open(edges, ['edge-0'], reversed);
    const [from, to] = reversed ? [[10,0,0],[0,0,0]] : [[0,0,0],[10,0,0]];
    assert.deepEqual(ends(edges, chain), {Start:from, End:to});
    // Growing from v1 and from v0 moves only that end of the trip.
    const ahead = planEdgePick(edges, chain, [], 'edge-4');
    assert.deepEqual(ends(edges, ahead.chain), reversed ? {Start:[30,0,0], End:[0,0,0]} : {Start:[0,0,0], End:[30,0,0]});
    const behind = planEdgePick(edges, chain, [], 'edge-5');
    assert.deepEqual(behind.path, ['edge-5']);
    assert.deepEqual(ends(edges, behind.chain), reversed ? {Start:[10,0,0], End:[-5,0,0]} : {Start:[-5,0,0], End:[10,0,0]});
    // The lowest end vertex changed sides, so the flag flips to keep travel.
    assert.equal(behind.chain.reversed, !reversed);
  }
});

test('a route never branches the chain, crosses its vertices, or uses other chains', () => {
  const edges = run([[15,8,0]]);
  // v1 is inside the chain v0 - v1 - v3, so the detour from it would branch.
  const chain = open(edges, ['edge-0', 'edge-2']);
  assert.equal(planEdgePick(edges, chain, [], 'edge-1'), null);
  assert.deepEqual(planEdgePick(edges, chain, [], 'edge-4').path, ['edge-3', 'edge-4']);
  // With the dogleg held by another chain the long detour is the only way.
  const short = open(edges, ['edge-0']);
  assert.deepEqual(planEdgePick(edges, short, ['edge-2'], 'edge-4').path, ['edge-1', 'edge-4']);
  assert.equal(planEdgePick(edges, short, ['edge-2', 'edge-1'], 'edge-4'), null);
  assert.equal(planEdgePick(edges, short, ['edge-4'], 'edge-4'), null);
  // Disconnected topology is never joined.
  assert.equal(planEdgePick(edges, short, [], 'edge-9'), null);
  // The same edge list with a new reservation recomputes, then recovers.
  assert.deepEqual(planEdgePick(edges, short, [], 'edge-4').path, ['edge-2', 'edge-3', 'edge-4']);
  assert.deepEqual(planEdgePick(edges, short, ['edge-3'], 'edge-4').path, ['edge-1', 'edge-4']);
  assert.deepEqual(planEdgePick(edges, short, [], 'edge-4').path, ['edge-2', 'edge-3', 'edge-4']);
});

test('a route enters the hovered edge so it never comes back to its own vertex', () => {
  // From tip v1: a 1 mm edge to v2, a 1 mm edge on to v3, and the hovered
  // 5 mm arc from v3 back to v2. Through v3 first would re-enter v2.
  const at = {0:[-1,0,0], 1:[0,0,0], 2:[1,0,0], 3:[1,1,0]};
  const edges = coupon(at, [[0,0,1], [1,1,2], [2,2,3], [3,3,2,[3,0,0],[3,1,0]]]);
  const pick = planEdgePick(edges, open(edges, ['edge-0']), [], 'edge-3');
  assert.deepEqual(pick.path, ['edge-1', 'edge-3']);
  assert.deepEqual(ends(edges, pick.chain), {Start:[-1,0,0], End:[1,1,0]});
});

// A 10 mm square v0 v1 v2 v3 with a diagonal edge-4 from v0 to v2, bent out
// to the given points.
const square = (bend) => coupon({0:[0,0,0], 1:[10,0,0], 2:[10,10,0], 3:[0,10,0]},
  [[0,0,1], [1,1,2], [2,2,3], [3,3,0], [4,0,2,...bend]]);
const far = [[30,-10,0],[30,30,0]];

test('equal routes resolve the same way whatever the edge order, without closing', () => {
  const edges = square(far);
  // edge-2 is 20 mm from v1 by edge-1 and from v0 by edge-3.
  const chain = open(edges, ['edge-0']);
  const pick = planEdgePick(edges, chain, [], 'edge-2');
  assert.deepEqual(pick.path, ['edge-1', 'edge-2']);
  assert.equal(pick.chain.closed, false);
  assert.deepEqual(planEdgePick(edges.slice().reverse(), chain, [], 'edge-2'), pick);
  assert.deepEqual(planEdgePick(edges, open(edges, ['edge-0'], true), [], 'edge-2').path, pick.path);
});

test('an edge joining both ends closes the chain in its travel direction', () => {
  const edges = square(far);
  for (const reversed of [false, true]) {
    const pick = planEdgePick(edges, open(edges, ['edge-0', 'edge-1', 'edge-2'], reversed), [], 'edge-3');
    assert.deepEqual(pick, {path:['edge-3'], chain:{edges:['edge-0','edge-1','edge-2','edge-3'], closed:true, reversed}, remove:false});
  }
  // A closed chain takes nothing more.
  const loop = chainPath(edges, ['edge-0','edge-1','edge-2','edge-3']);
  assert.equal(planEdgePick(edges, loop, [], 'edge-4'), null);
  assert.equal(planEdgePick(edges, loop, [], null), null);
});

test('Auto close takes the shortest route between the ends', () => {
  // Around the square is 20 mm; the bent diagonal is longer.
  const bent = square(far);
  for (const reversed of [false, true]) {
    const pick = planEdgePick(bent, open(bent, ['edge-0', 'edge-1'], reversed), [], null);
    // The route runs on from the end of travel.
    assert.deepEqual(pick, {path:reversed ? ['edge-3', 'edge-2'] : ['edge-2', 'edge-3'], chain:{edges:['edge-0','edge-1','edge-2','edge-3'], closed:true, reversed}, remove:false});
  }
  // A straight diagonal is 10·√2 mm, shorter than 20 mm.
  const straight = square([]);
  const chain = open(straight, ['edge-0', 'edge-1']);
  assert.deepEqual(planEdgePick(straight, chain, [], null).path, ['edge-4']);
  assert.deepEqual(planEdgePick(straight, chain, ['edge-4'], null).path, ['edge-2', 'edge-3']);
  assert.equal(planEdgePick(straight, chain, ['edge-4', 'edge-3'], null), null);
  // Two parallel edges between the same vertices close into a loop.
  const pair = coupon({0:[0,0,0], 1:[10,0,0]}, [[0,0,1], [1,1,0,[5,5,0]]]);
  assert.deepEqual(planEdgePick(pair, open(pair, ['edge-0']), [], null).chain, {edges:['edge-0','edge-1'], closed:true, reversed:false});
});

test('an area can close on either level wire sharing an edge, or by the short wall route', () => {
  // One straight edge shared by two triangular trims. The wall shortcut
  // dips 1 mm below their common plane.
  const edges = coupon({0:[0,0,4], 1:[8,0,4], 2:[5,12,4], 3:[2,-14,4], 4:[0,0,3], 5:[8,0,3]},
    [[0,0,1], [1,1,2], [2,2,0], [3,1,3], [4,3,0], [5,0,4], [6,4,5], [7,5,1]]);
  const ids = (...ns) => ns.map(n => `edge-${n}`);
  const left = ids(0,1,2), right = ids(0,3,4), wall = ids(0,7,6,5);
  const plane = (normal, wire) => ({shape:'plane', normal, wires:[wire]});
  const a = plane([0,0,1], left), b = plane([0,0,-1], right), side = plane([0,1,0], wall);
  const faces = [a, b, side];
  const up = [0,0,1];
  for (const reversed of [false, true]) {
    const seed = open(edges, ids(0), reversed);
    const choices = closingChoices(edges, seed, [], faces, up);
    assert.deepEqual(choices, [
      {chain:{edges:left, closed:true, reversed}, rim:true},
      {chain:{edges:right, closed:true, reversed}, rim:true},
      {chain:{edges:wall, closed:true, reversed}, rim:false},
    ]);
    assert.deepEqual(closingChoices(edges, seed, [], [b,a,a,side], up), choices);
    // Reserving a seam leaves the shorter triangle as both rim and
    // shortest route. Its edges should appear once.
    assert.deepEqual(closingChoices(edges, seed, ids(6), faces, up), choices.slice(0,2));
    assert.deepEqual(closingChoices(edges, seed, ids(1), faces, up), choices.slice(1));
    assert.deepEqual(closingChoices(edges, seed, ids(1,4,6), faces, up), []);
    assert.deepEqual(closingChoices(edges, seed, [], faces), choices.slice(-1));
    assert.deepEqual(closingChoices(edges, seed, [], [{...a,shape:'other'}, plane(up,ids(0,1)), plane(up,ids(0,5,6,6,7))], up), choices.slice(-1));
    assert.deepEqual(closingChoices(spoil(edges,'edge-1',undefined), seed, [], faces, up), choices.slice(1));
  }
  // Once an explicit pick has turned down a seam neither top rim can
  // replace it, and a closed draft offers nothing.
  assert.deepEqual(closingChoices(edges, open(edges,ids(0,7)), [], faces, up).map(c => c.rim), [false]);
  assert.deepEqual(closingChoices(edges, open(edges,left), [], faces, up), []);
});

test('a picked edge leaves only when the rest is still one chain', () => {
  const edges = square(far);
  const ids = ['edge-0', 'edge-1', 'edge-2'];
  for (const reversed of [false, true]) {
    const chain = open(edges, ids, reversed);
    assert.equal(planEdgePick(edges, chain, [], 'edge-1'), null);
    const first = planEdgePick(edges, chain, [], 'edge-0');
    assert.deepEqual(first.path, ['edge-0']);
    assert.equal(first.remove, true);
    assert.deepEqual(ends(edges, first.chain), reversed ? {Start:[0,10,0], End:[10,0,0]} : {Start:[10,0,0], End:[0,10,0]});
    const last = planEdgePick(edges, chain, [], 'edge-2');
    assert.deepEqual(ends(edges, last.chain), reversed ? {Start:[10,10,0], End:[0,0,0]} : {Start:[0,0,0], End:[10,10,0]});
  }
  const single = open(edges, ['edge-0']);
  assert.deepEqual(planEdgePick(edges, single, [], 'edge-0'), {path:['edge-0'], chain:null, remove:true});
  const circle = [{id:'edge-7', vertices:[7,7], points:[[0,0,0],[1,1,0],[0,0,0]]}];
  assert.deepEqual(planEdgePick(circle, chainPath(circle, ['edge-7']), [], 'edge-7'), {path:['edge-7'], chain:null, remove:true});
});

test('removing an edge opens a loop where it was, keeping the travel direction', () => {
  const edges = square(far);
  const loop = chainPath(edges, ['edge-0','edge-1','edge-2','edge-3']);
  // Forward is v0 v1 v2 v3; without edge-1 (v1 - v2) it runs v2 v3 v0 v1.
  const forward = planEdgePick(edges, loop, [], 'edge-1');
  assert.equal(forward.chain.closed, false);
  assert.deepEqual(ends(edges, forward.chain), {Start:[10,10,0], End:[10,0,0]});
  const backward = planEdgePick(edges, {...loop, reversed:true}, [], 'edge-1');
  assert.deepEqual(ends(edges, backward.chain), {Start:[10,0,0], End:[10,10,0]});
  assert.deepEqual(backward.chain.edges, forward.chain.edges);
});

test('contour waypoints keep a partial run and decide where cutting back stops', () => {
  const edges = coupon(Object.fromEntries(Array.from({length:9}, (_, n) => [n, [5*n, 0, 0]])),
    Array.from({length:8}, (_, n) => [n, n, n + 1]));
  const pick = (chain, n) => planEdgePick(edges, chain, [], `edge-${n}`, true);
  let chain = pick(null, 3).chain;
  chain = pick(chain, 7).chain;
  chain = pick(chain, 0).chain;
  assert.deepEqual(chain.waypoints, ['edge-3', 'edge-7', 'edge-0']);
  assert.equal(chain.edges.length, 8);
  const pinned = pick(chain, 5);
  assert.equal(pinned.pin, 'add');
  assert.equal(pick(pinned.chain, 5).pin, 'remove');
  const cutBack = pick(pinned.chain, 7);
  assert.deepEqual(cutBack.path, ['edge-6', 'edge-7']);
  assert.deepEqual(cutBack.chain.edges, chain.edges.slice(0, 6));
  assert.deepEqual(cutBack.chain.waypoints, ['edge-3', 'edge-0', 'edge-5']);
  assert.deepEqual(pick(chain, 7).chain.edges, chain.edges.slice(0, 4));
  assert.deepEqual(pick(chain, 0).chain.edges, chain.edges.slice(3));
});

test('a closed contour takes the shortest planar rim that contains its waypoints', () => {
  const edges = coupon({0:[0,0,4], 1:[8,0,4], 2:[4,3,4], 3:[4,-8,4], 4:[4,1,3]},
    [[0,0,1], [1,1,2], [2,2,0], [3,1,3], [4,3,0], [5,1,4], [6,4,0]]);
  const ids = (...ns) => ns.map(n => `edge-${n}`);
  const short = ids(0,1,2), long = ids(0,3,4), offPlane = ids(0,5,6);
  const faces = [{shape:'plane', normal:[0,0,1], wires:[long, short]},
    {shape:'plane', normal:[0,1,0], wires:[offPlane]}];
  const initial = {...chainPath(edges, short), waypoints:ids(0)};
  const pick = (chain, n, reserved = []) => planContourLoopPick(edges, chain, reserved, `edge-${n}`, faces, [0,0,1]);
  const longer = pick(initial, 3);
  assert.deepEqual(longer.chain.edges, long);
  assert.deepEqual(longer.chain.waypoints, ids(0,3));
  assert.equal(pick(longer.chain, 1), null);
  assert.deepEqual(pick(longer.chain, 3).chain, initial);
  assert.equal(pick(initial, 3, ids(4)), null);
  assert.equal(pick(initial, 5), null);
});

test('the cutter-side mark flips while the open chain endpoints stay put', () => {
  const edges = run([]);
  const chain = {...open(edges, ['edge-0']), side:'inside', startExtension:2, endExtension:4};
  const named = chain => Object.fromEntries(chainPreview(edges, chain, false, true, true).labels.map(l => [l.text,l.at]));
  const front = named(chain), back = named({...chain, flipSide:true});
  assert.deepEqual(front.Start, back.Start);
  assert.deepEqual(front.End, back.End);
  assert.ok(front['Cutter side'][1] > 0 && back['Cutter side'][1] < 0);
});

test('every hover on a grid takes a Manhattan-shortest route that keeps one chain', () => {
  // Unit grid n × n. The chain is the edge (0,0)-(1,0). A route to a hovered
  // edge is as long as the Manhattan distance from the nearer chain end to
  // its nearer vertex, plus the edge.
  const n = 30, at = {}, list = [];
  const v = (x, y) => y * n + x;
  for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) at[v(x, y)] = [x, y, 0];
  for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) {
    if (x + 1 < n) list.push([list.length, v(x, y), v(x + 1, y)]);
    if (y + 1 < n) list.push([list.length, v(x, y), v(x, y + 1)]);
  }
  const edges = coupon(at, list);
  const chain = open(edges, ['edge-0']);
  const manhattan = (p) => Math.min(Math.abs(p[0]) + p[1], Math.abs(p[0] - 1) + p[1]);
  for (const edge of edges.slice(1)) {
    const pick = planEdgePick(edges, chain, [], edge.id);
    assert.equal(pick.path.at(-1), edge.id);
    assert.equal(length(edges, pick.path), 1 + Math.min(...edge.points.map(manhattan)), edge.id);
    assert.doesNotThrow(() => chainPath(edges, pick.chain.edges));
    assert.equal(pick.chain.closed, false);
  }
});

test('an edge whose samples cannot draw it is never offered as a first pick', () => {
  for (const [why, points] of Object.entries(undrawable)) {
    assert.equal(planEdgePick(spoil(run([]), 'edge-4', points), null, [], 'edge-4'), null, why);
  }
  // A circle needs positive length too: one point repeated draws nothing.
  const point = {...circle(7, 7, 0), points:Array(25).fill([0,0,5])};
  assert.equal(planEdgePick([point], null, [], 'edge-7'), null);
  assert.deepEqual(planEdgePick([circle(7, 7, 0.01)], null, [], 'edge-7')?.chain, {edges:['edge-7'], closed:true, reversed:false});
  // An ID listed twice names no one edge.
  const twice = [...run([]), {...run([])[4], vertices:[2, 9]}];
  assert.equal(planEdgePick(twice, null, [], 'edge-4'), null);
});

test('a broken shortcut is never free travel: the longer drawn route wins, else none', () => {
  // The dogleg edge-2, edge-3 (2·√26 ≈ 10.2 mm) beats the bent detour edge-1
  // (2·√89 ≈ 18.9 mm) only while both of its edges can be drawn.
  const bent = run([[15,8,0]]);
  const chain = open(bent, ['edge-0']);
  assert.deepEqual(planEdgePick(bent, chain, [], 'edge-4').path, ['edge-2', 'edge-3', 'edge-4']);
  for (const [why, points] of Object.entries(undrawable)) {
    const edges = spoil(bent, 'edge-2', points);
    assert.deepEqual(planEdgePick(edges, chain, [], 'edge-4')?.path, ['edge-1', 'edge-4'], why);
    // With the detour broken as well, nothing reaches edge-4.
    assert.equal(planEdgePick(spoil(edges, 'edge-1', points), chain, [], 'edge-4'), null, why);
    // A broken hovered edge is refused even when a route reaches it.
    assert.equal(planEdgePick(spoil(bent, 'edge-4', points), chain, [], 'edge-4'), null, why);
  }
});

test('Auto close and a closing edge skip edges that cannot be drawn', () => {
  // The straight diagonal (10·√2 mm) beats going round (20 mm) until broken.
  const edges = square([]);
  const chain = open(edges, ['edge-0', 'edge-1']);
  assert.deepEqual(planEdgePick(edges, chain, [], null).path, ['edge-4']);
  for (const [why, points] of Object.entries(undrawable)) {
    const broken = spoil(edges, 'edge-4', points);
    assert.deepEqual(planEdgePick(broken, chain, [], null)?.path, ['edge-2', 'edge-3'], why);
    assert.equal(planEdgePick(spoil(broken, 'edge-3', points), chain, [], null), null, why);
    // The edge joining both ends closes the chain only when it can be drawn.
    const three = open(edges, ['edge-0', 'edge-1', 'edge-2']);
    assert.equal(planEdgePick(spoil(edges, 'edge-3', points), three, [], 'edge-3'), null, why);
  }
});

test('a chain holding an undrawable edge does not grow or close but can give it up', () => {
  for (const [why, points] of Object.entries(undrawable)) {
    const edges = spoil(square(far), 'edge-1', points);
    const chain = open(edges, ['edge-0', 'edge-1']);
    assert.equal(planEdgePick(edges, chain, [], 'edge-2'), null, why);
    assert.equal(planEdgePick(edges, chain, [], 'edge-3'), null, why);
    assert.equal(planEdgePick(edges, chain, [], null), null, why);
    // Removal needs only topology, and keeps the travel direction.
    const kept = planEdgePick(edges, chain, [], 'edge-1');
    assert.deepEqual(kept, {path:['edge-1'], chain:{edges:['edge-0'], closed:false, reversed:false}, remove:true}, why);
    assert.deepEqual(planEdgePick(edges, chain, [], 'edge-0')?.chain.edges, ['edge-1'], why);
    assert.deepEqual(planEdgePick(edges, open(edges, ['edge-1']), [], 'edge-1'), {path:['edge-1'], chain:null, remove:true}, why);
    // A healthy chain is not stopped by a broken edge it does not use.
    assert.deepEqual(planEdgePick(edges, open(edges, ['edge-2']), [], 'edge-3')?.path, ['edge-3'], why);
  }
  // A last edge the model no longer has can still be taken away.
  assert.deepEqual(planEdgePick(square(far), {edges:['edge-40'], closed:false, reversed:false}, [], 'edge-40'), {path:['edge-40'], chain:null, remove:true});
  assert.equal(planEdgePick(square(far), {edges:['edge-0', 'edge-40'], closed:false, reversed:false}, [], 'edge-3'), null);
});

test('a drawn circle is closed: it takes nothing more and leaves whole', () => {
  const edges = [...square(far), circle(7, 7, 4, 5, 5, 0)];
  const ring = planEdgePick(edges, null, [], 'edge-7').chain;
  assert.deepEqual(ring, {edges:['edge-7'], closed:true, reversed:false});
  assert.ok(Math.abs(length(edges, ['edge-7']) - 2 * Math.PI * 4) < 0.2);
  assert.equal(planEdgePick(edges, ring, [], 'edge-0'), null);
  assert.equal(planEdgePick(edges, ring, [], null), null);
  assert.deepEqual(planEdgePick(edges, {...ring, reversed:true}, [], 'edge-7'), {path:['edge-7'], chain:null, remove:true});
  // A circle cannot join an open chain: its vertex would branch.
  const touching = [...square(far), circle(7, 1, 4, 10, -4, 0)];
  assert.equal(planEdgePick(touching, open(touching, ['edge-0']), [], 'edge-7'), null);
});

// A clockwise canonical loop with mixed edge directions. The low vertex
// is on a wall, so the single-mouth case crosses the canonical seam.
function channel(walls, rotate = v => v) {
  const at = [[0,0,0],[0,4,0],[8,4,0],[8,0,0]].map(rotate);
  const edges = coupon(at, [[0,1,0],[1,1,2],[2,3,2],[3,3,0]]);
  const floor = {shape:'plane', normal:rotate([0,0,1]), wires:[edges.map(e => e.id)], outerWireCount:1};
  const faces = new Map([['face-1',floor]]);
  for (const [i, inward] of [[1,0,0],[0,-1,0],[-1,0,0],[0,1,0]].entries()) {
    const wall = 'face-'+(i+2);
    edges[i].faces.push(wall);
    const normal = rotate(walls.includes(i) ? inward : inward.map(x => -x));
    faces.set(wall, {shape:'plane', normal});
  }
  return {edges, faces, floor, runs:() => openWallRuns(edges, faces, 'face-1', rotate([0,0,1]))};
}

test('the open run crosses the trim seam and keeps the cutter over the floor in the tool frame', () => {
  for (const rotate of [v => v, ([x,y,z]) => [z,x,y]]) {
    const {edges,runs} = channel([0,1,3], rotate);
    const [chain] = runs();
    assert.deepEqual(chain, {edges:['edge-1','edge-0','edge-3'], reversed:false, closed:false, side:'inside'});
    assert.deepEqual(ends(edges, chain), {Start:rotate([8,4,0]), End:rotate([8,0,0])});
  }
});

test('a through slot offers its walls separately and a closed pocket offers no open run', () => {
  const {edges,runs} = channel([1,3]);
  const pair = runs();
  assert.equal(pair.length, 2);
  assert.deepEqual(pair.map(c => ends(edges,c)), [
    {Start:[8,4,0], End:[0,4,0]}, {Start:[0,0,0], End:[8,0,0]},
  ]);
  assert.deepEqual(channel([0,1,2,3]).runs(), []);
  assert.deepEqual(channel([]).runs(), []);
});

test('a missing or ambiguous neighbor never silently opens a rim', () => {
  const {edges,faces,floor,runs} = channel([0,1,3]);
  edges[0].faces.push('face-99');
  assert.deepEqual(runs(), []);
  edges[0].faces.pop();
  floor.outerWireCount = 2;
  assert.deepEqual(runs(), []);
  floor.outerWireCount = 1;
  faces.set('face-2', {shape:'cylinder', wires:[['edge-0','edge-9']]});
  floor.adjacent = [{face:'face-2',angleDeg:90}];
  assert.deepEqual(runs(), []);
  edges.push({id:'edge-9', points:[[0,0,-2],[0,0,3]]});
  assert.deepEqual(runs(), []);
  edges.at(-1).points[0][2] = 0;
  assert.equal(runs().length, 1);
});
