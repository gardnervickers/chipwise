// The pick ladder: rungs at a spot, the rung a click starts on, edge
// snapping, chains and grow lines, from feature lists alone.
import assert from 'node:assert/strict';
import test from 'node:test';
import { Matrix4, OrthographicCamera, PerspectiveCamera, Vector3 } from 'three';

import { Manifest } from '../contracts/manifest.js';
import { Ladder, chamferWidth, edgeAngle, faceSlope, nearestOnEdge } from '../contracts/ladder.js';
import { cutsFeature, featureTargets, withTarget, withoutTarget } from '../contracts/features.js';
import { axialRimsShareHole } from '../src/lib/axialSelection.ts';
import { Viewport } from '../view/viewport.js';

const manifest = new Manifest({
  toolpathKinds: [
    {id:'clear', name:'Clear', schema:{targets:{featureKinds:['f1', 'f4'], faces:['planarUp'], edges:[]}}},
    {id:'surf', name:'Surface', schema:{targets:{featureKinds:['any'], faces:['upwardSurface'], edges:['openChain']}}},
    {id:'trace', name:'Trace', schema:{targets:{featureKinds:[], faces:[], edges:['openChain']}}},
    {id:'wrap', name:'Wrap', schema:{targets:{featureKinds:[], faces:['surface'], edges:[]}}},
  ],
  featureKinds: [
    {id:'f1', label:'Bore', dimensions:'Ø{dia} · {depth} deep', address:'features', generic:false},
    {id:'f4', label:'Recess', dimensions:'{depth} deep', address:'features', generic:false},
    {id:'f2', label:'Flat', dimensions:'at Z{z}', address:'faces', generic:true},
    {id:'f3', label:'Corner', dimensions:'', address:'edges', generic:true},
  ],
});

const face = (n, adjacent = []) => ({id:`face-${n}`, kind:'f2', faces:[`face-${n}`], z:0, adjacent});
const tangent = (n) => ({face:`face-${n}`, angleDeg:0});
const crease = (n) => ({face:`face-${n}`, angleDeg:90});

// A recess (faces 1-3) whose floor blends into its wall (1~2), holding a bore
// (faces 3-4), plus three more bores the same size and one that differs.
const features = [
  face(1, [tangent(2), crease(3)]), face(2, [tangent(1)]), face(3, [crease(1)]), face(4), face(5),
  {id:'recess:1', kind:'f4', faces:['face-1', 'face-2', 'face-3', 'face-4'], depth:8},
  {id:'bore:1', kind:'f1', faces:['face-3', 'face-4'], dia:6, depth:10},
  {id:'bore:2', kind:'f1', faces:['face-5'], dia:6, depth:10},
  {id:'bore:3', kind:'f1', faces:['face-6'], dia:6, depth:10},
  {id:'bore:4', kind:'f1', faces:['face-7'], dia:8, depth:10},
  // Two straight edges in line, then one at a corner.
  {id:'edge-1', kind:'f3', faces:['face-1'], size:10, points:[[0, 0, 0], [10, 0, 0]]},
  {id:'edge-2', kind:'f3', faces:['face-1'], size:5, points:[[10, 0, 0], [15, 0, 0]]},
  {id:'edge-3', kind:'f3', faces:['face-1'], size:5, points:[[15, 0, 0], [15, 5, 0]]},
];

test('a face climbs from its feature through the feature that holds it to the single face', () => {
  const ladder = new Ladder(manifest, features);
  const rungs = ladder.rungs('face-3');
  assert.deepEqual(rungs.map((r) => [r.rung, r.feature.id]), [
    ['feature', 'bore:1'], ['parent', 'recess:1'], ['oneFace', 'face-3'],
  ]);
  const blended = ladder.rungs('face-1');
  assert.deepEqual(blended.map((r) => r.rung), ['feature', 'group', 'oneFace']);
  assert.deepEqual(blended[1].feature.faces, ['face-1', 'face-2']);
});

test('the start rung follows the open toolpath', () => {
  const ladder = new Ladder(manifest, features);
  const rungs = ladder.rungs('face-1');
  // Feature-aimed toolpaths start at the feature, and flat-only ones skip
  // the tangent faces, which bend.
  const clear = ladder.options(rungs, 'clear', {});
  assert.equal(clear.rungs[0].rung, 'feature');
  assert.equal(clear.rungs.some((r) => r.rung === 'group'), false);
  // Surface toolpaths start at the face clicked.
  const surf = ladder.options(rungs, 'surf', {});
  assert.equal(surf.rungs[surf.start].rung, 'oneFace');
  // A field already holding single faces starts at a single face.
  const singles = ladder.options(rungs, 'surf', {faces:['face-5']});
  assert.equal(singles.rungs[singles.start].rung, 'oneFace');
  // A toolpath that takes only edges takes nothing here without an edge.
  assert.equal(ladder.options(rungs, 'trace', {}).start, -1);
});

test('a kind that takes faces takes the face a one-face feature stands for', () => {
  const ladder = new Ladder(manifest, features);
  // Bore 2 is all of face 5, so the ladder there holds only the bore.
  const rungs = ladder.rungs('face-5');
  assert.deepEqual(rungs.map((r) => r.feature.id), ['bore:2']);
  const wrap = ladder.options(rungs, 'wrap', {});
  assert.deepEqual(wrap.rungs.map((r) => [r.rung, r.feature.id]), [['oneFace', 'face-5']]);
  assert.equal(wrap.start, 0);
  // A kind that takes the feature keeps it.
  assert.equal(ladder.options(rungs, 'clear', {}).rungs[0].feature.id, 'bore:2');
});

test('a split fillet has independent face picks and a same-surface rung', () => {
  const trims = Array.from({length:8}, (_, n) => ({...face(n), shape:'torus', looks:'curved', surfaceKey:'fillet'}));
  const other = {...face(8), shape:'torus', looks:'curved', surfaceKey:'other'};
  const ladder = new Ladder(manifest, [...trims, other]);
  let targets = {};
  for (const trim of trims) {
    const {rungs, start} = ladder.options(ladder.rungs(trim.id), 'surf', targets);
    assert.equal(rungs[start].feature.id, trim.id);
    targets = withTarget(manifest, targets, rungs[start].feature);
  }
  assert.deepEqual(targets.faces, trims.map((f) => f.id));
  const same = ladder.rungs('face-0').find((r) => r.rung === 'sameSurface');
  assert.deepEqual(featureTargets(manifest, same.feature), targets);
});

test('edges snap within the radius and only on the face under the cursor', () => {
  const ladder = new Ladder(manifest, features);
  const project = ([x, y]) => ({x:x*10, y:y*10, behind:false});
  assert.equal(ladder.nearestEdge(project, 50, 4, 'face-1', 6)?.id, 'edge-1');
  assert.equal(ladder.nearestEdge(project, 50, 9, 'face-1', 6), null);
  assert.equal(ladder.nearestEdge(project, 50, 4, 'face-5', 6), null);
  assert.equal(ladder.nearestEdge(project, 50, 4, undefined, 6)?.id, 'edge-1');
});

test('with a sight test the nearest edge in view wins, on any face', () => {
  const ladder = new Ladder(manifest, features);
  const project = ([x, y]) => ({x:x*10, y:y*10, behind:false});
  // edge-1 is nearer the cursor but hidden; edge-3 runs 5 px off, in view.
  const seen = ([x]) => x > 14;
  assert.equal(ladder.nearestEdge(project, 147, 4, 'face-5', 6, seen)?.id, 'edge-3');
  assert.equal(ladder.nearestEdge(project, 50, 4, 'face-5', 6, seen), null);
  assert.equal(ladder.nearestEdge(project, 50, 4, 'face-5', 6, () => true)?.id, 'edge-1');
});

test('a visible rim on the same hole wins over a closer shelf arc without snapping to a neighbor', () => {
  const edges = [
    {id:'shelf', kind:'f3', axialRim:true, faces:['face-1'], points:[[0, 0, 0], [10, 0, 0]]},
    {id:'hidden-rim', kind:'f3', axialRim:true, faces:['face-1'], points:[[0, 1, 0], [10, 1, 0]]},
    {id:'neighbor-rim', kind:'f3', axialRim:true, faces:['face-2'], points:[[0, 2, 0], [10, 2, 0]]},
    {id:'rim', kind:'f3', axialRim:true, faces:['face-1'], points:[[0, 4, 0], [10, 4, 0]]},
  ];
  const ladder = new Ladder(manifest, [
    {...face(1), shape:'cylinder'}, {...face(2), shape:'cylinder'},
    {id:'bore:1', kind:'f1', faces:['face-1'], dia:6},
    {id:'bore:2', kind:'f1', faces:['face-2'], dia:6},
    ...edges,
  ]);
  const project = ([x, y]) => ({x, y, behind:false});
  const seen = ([, y]) => y !== 1;
  const prefer = (edge, nearest) => edge.id !== 'shelf' && axialRimsShareHole(ladder, nearest, edge);
  assert.equal(ladder.nearestEdge(project, 5, 0, null, 6, seen, prefer)?.id, 'rim');
  assert.equal(ladder.nearestEdge(project, 5, 0, null, 3, seen, prefer)?.id, 'shelf');
  assert.equal(ladder.nearestEdge(project, 5, 2, null, 3, seen, prefer)?.id, 'neighbor-rim');
});

test('a tangent chain runs on through edges in line and stops at a corner', () => {
  const ladder = new Ladder(manifest, features);
  const edge = features.find((f) => f.id === 'edge-1');
  const rungs = ladder.rungs(null, edge);
  assert.deepEqual(rungs.map((r) => r.rung), ['chain', 'oneEdge']);
  const chain = rungs[0].feature;
  assert.deepEqual(chain.edges, ['edge-1', 'edge-2']);
  assert.equal(chain.size, 15);
  assert.deepEqual(featureTargets(manifest, chain), {edges:['edge-1', 'edge-2']});
  const both = withTarget(manifest, {}, chain);
  assert.equal(cutsFeature(both, chain), true);
  assert.equal(cutsFeature({edges:['edge-1']}, chain), false);
  assert.deepEqual(withoutTarget(manifest, both, chain), {});
});

test('only holes grow: more the same size, and those of them at the same start height', () => {
  const ladder = new Ladder(manifest, features);
  const bore = features.find((f) => f.id === 'bore:2');
  const [all, level] = ladder.grow('clear', {features:['bore:2']}, bore);
  assert.deepEqual(all.features.map((f) => f.id), ['bore:1', 'bore:3']);
  assert.equal(all.text, '+ 2 more Ø6 bores');
  assert.equal(level, undefined);
  assert.deepEqual(ladder.grow('clear', {features:['bore:1', 'bore:2', 'bore:3']}, bore), []);
  // Faces and recesses never grow by matching.
  assert.deepEqual(ladder.grow('surf', {faces:['face-1']}, features.find((f) => f.id === 'face-1')), []);
  assert.deepEqual(ladder.grow('clear', {features:['recess:1']}, features.find((f) => f.id === 'recess:1')), []);
  const tiered = new Ladder(manifest, [
    {id:'h1', kind:'f1', faces:['a'], dia:5, depth:4, z:0}, {id:'h2', kind:'f1', faces:['b'], dia:5, depth:4, z:0},
    {id:'h3', kind:'f1', faces:['c'], dia:5, depth:4, z:-6},
  ]);
  const offers = tiered.grow('clear', {features:['h1']}, {id:'h1', kind:'f1', faces:['a'], dia:5, depth:4, z:0});
  assert.deepEqual(offers.map((o) => [o.text, o.features.map((f) => f.id)]), [
    ['+ 2 more Ø5 bores', ['h2', 'h3']], ['+ 1 at this start height', ['h2']],
  ]);
});

test('a pick has an outline loop and a plan-view box for staying inside it', () => {
  // A square floor (face-1) ringed by four edges, with a round hole edge
  // (one edge closing on itself) inside it.
  const sq = [[0, 0], [20, 0], [20, 10], [0, 10]];
  const ring = sq.map((p, i) => ({id:`edge-${i + 1}`, kind:'f3', faces:['face-1', `face-${10 + i}`], vertices:[i, (i + 1) % 4],
    points:[[...p, 0], [...sq[(i + 1) % 4], 0]]}));
  const hole = {id:'edge-9', kind:'f3', faces:['face-1', 'face-20'], vertices:[7, 7], points:[[9, 5, 0], [11, 5, 0], [9, 5, 0]]};
  const floor = face(1);
  const ladder = new Ladder(manifest, [floor, face(20), ...ring, hole]);
  assert.deepEqual(ladder.outline(floor), ['edge-1', 'edge-2', 'edge-3', 'edge-4']);
  assert.deepEqual(ladder.box(floor), {minX:0, maxX:20, minY:0, maxY:10});
  assert.equal(ladder.loopName(['edge-4', 'edge-3', 'edge-2', 'edge-1'])?.id, 'face-1');
  // A closed edge picked on its own is its own loop; an open chain is none.
  assert.deepEqual(ladder.outline(hole), ['edge-9']);
  assert.equal(ladder.outline(ring[0]), null);
});

test('an edge-on face supplies its STEP outer trim and all edges for an envelope', () => {
  const points = [[2, 8, 0], [12, 8, 0], [12, 8, 5], [2, 8, 5]];
  const outer = points.map((p, i) => ({
    id:`edge-${i + 1}`, kind:'f3', faces:['face-1'], vertices:[i, (i + 1) % 4],
    points:[p, points[(i + 1) % 4]],
  }));
  const hole = {id:'edge-9', kind:'f3', faces:['face-1'], vertices:[7, 7],
    points:[[8, 8, 3], [6, 8, 4], [4, 8, 3], [6, 8, 2], [8, 8, 3]]};
  const mask = {...face(1), outerWireCount:1, wires:[outer.map((e) => e.id), [hole.id]]};
  const ladder = new Ladder(manifest, [mask, hole, ...outer]);
  assert.equal(ladder.box(mask), null);
  assert.deepEqual(ladder.boundaryLoop(mask), mask.wires[0]);
  assert.deepEqual(ladder.envelopeEdges(mask), [hole.id, ...mask.wires[0]]);
  assert.equal(ladder.boundaryLoop({faces:['face-1', 'face-3']}), null);
  assert.deepEqual(ladder.boundaryLoop(hole), [hole.id]);
});

test('an edge gives the row angle it runs at across the setup, and an upright edge none', () => {
  assert.equal(edgeAngle([[0, 0, 0], [10, 0, 0]]), 0);
  assert.equal(edgeAngle([[10, 0, 0], [0, 0, 0]]), 0);
  assert.equal(edgeAngle([[0, 0, 0], [0, 5, 0]]), 90);
  assert.equal(edgeAngle([[0, 0, 0], [0, -5, 0]]), 90);
  assert.equal(edgeAngle([[0, 0, 0], [5, 5, -2]]), 45);
  assert.equal(edgeAngle([[0, 0, 0], [-5, 5, 0]]), -45);
  // The longest straight run sets the direction.
  assert.equal(edgeAngle([[0, 0, 0], [0.1, 0.1, 0], [20, 0.1, 0]]), 0);
  assert.equal(edgeAngle([[0, 0, 0], [0, 0, 8]]), null);
});

test('a face gives its slope from flat, whichever way its normal points', () => {
  assert.equal(faceSlope([0, 0, 1]), 0);
  assert.equal(faceSlope([0, 0, -1]), 0);
  assert.equal(faceSlope([1, 0, 0]), 90);
  assert.equal(faceSlope([0, 1, 1]), 45);
  assert.equal(faceSlope([0, 0, 0]), null);
});

test('a start point is the point of the picked edge nearest the cursor, kept as a place along that edge', () => {
  // An L-shaped edge seen from above at 10 pixels per millimetre.
  const points = [[0, 0, -2], [8, 0, -2], [8, 5, -2]];
  const seen = points.map(([x, y]) => ({x:x * 10, y:y * 10, behind:false}));
  // 3 mm along 13 mm of edge, then half-way up its second leg.
  assert.deepEqual(nearestOnEdge(points, seen, 30, 4), {point:[3, 0, -2], at:3 / 13});
  assert.deepEqual(nearestOnEdge(points, seen, 86, 25), {point:[8, 2.5, -2], at:10.5 / 13});
  // Past an end, the end itself.
  assert.deepEqual(nearestOnEdge(points, seen, -20, 0), {point:[0, 0, -2], at:0});
  // A segment behind the camera is not picked.
  assert.equal(nearestOnEdge(points, seen.map((p) => ({...p, behind:true})), 30, 4), null);
});

test('projected edge picks recover physical arc length with either camera and both edge directions', () => {
  const points = [[1, -2, -7], [14, 5, -43], [1, 17, -56]];
  const lengths = points.slice(1).map((p, i) => Math.hypot(...p.map((v, k) => v - points[i][k])));
  const pathLength = lengths[0] + lengths[1];
  const width = 800, height = 600;
  const work = new Matrix4().makeTranslation(-1, 2, 0);
  for (const camera of [new PerspectiveCamera(50, width/height, 1, 500), new OrthographicCamera(-20, 20, 15, -15, 1, 500)]) {
    camera.position.set(1, 2, 1);
    camera.lookAt(0, 0, -25);
    camera.updateMatrixWorld();
    const view = {
      camera, work:{matrixWorld:work},
      canvas:{getBoundingClientRect:() => ({width, height})},
      project:Viewport.prototype.project,
      projectAll:Viewport.prototype.projectAll,
    };
    for (const [leg, fraction] of [[0, 0.5], [1, 0.35]]) {
      const expected = points[leg].map((v, k) => v + fraction*(points[leg+1][k] - v));
      const along = ((leg === 0 ? 0 : lengths[0]) + fraction*lengths[leg]) / pathLength;
      const ndc = new Vector3(...expected).applyMatrix4(work).project(camera);
      const cursor = {x:(ndc.x+1)*width/2, y:(1-ndc.y)*height/2};
      const samePoint = (point) => Math.hypot(...point.map((v, i) => v - expected[i])) < 1e-8;
      for (const reversed of [false, true]) {
        const order = reversed ? [...points].reverse() : points;
        const projected = view.projectAll(order);
        const place = nearestOnEdge(order, projected, cursor.x, cursor.y);
        assert.ok(samePoint(place.point), `${camera.type} leg ${leg} reversed ${reversed}: ${place.point}`);
        assert.ok(Math.abs(place.at - (reversed ? 1-along : along)) < 1e-10);
        const edge = {id:'edge-99', kind:'f3', points:order};
        const ladder = new Ladder(manifest, [edge]);
        const project = (point) => view.project(point);
        assert.equal(ladder.nearestEdge(project, cursor.x, cursor.y, null, 2, samePoint), edge);
        assert.deepEqual(ladder.edgeStack(project, cursor.x, cursor.y, 2, samePoint), [edge]);
      }
    }
  }
});

test('a 45° chamfer 0.5 mm wide reads 0.5 across its edge; level and upright faces are none', () => {
  const n = [Math.SQRT1_2, 0, Math.SQRT1_2];
  const face = [[10, 0, 0], [10.5, 0, -0.5], [10.5, 8, -0.5], [10, 8, 0]];
  assert.equal(chamferWidth(n, face), 0.5);
  assert.equal(chamferWidth([0, 0, 1], face), null);
  assert.equal(chamferWidth([1, 0, 0], face), null);
});

test('a visible opening selects the bore over a blind bottom only in the requested mode', () => {
  const bore = {...features.find((f) => f.id === 'bore:2'),
    opening:{center:[10, 5, -2], axis:[0, 0, -1], radius:3}};
  const ladder = new Ladder(manifest, [...features.filter((f) => f.id !== bore.id), bore, face(12)]);
  const ray = {origin:[10.5, 5, 50], direction:[0, 0, -1]};
  const opening = ladder.openingAt(ray, [10.5, 5, -12]);
  assert.equal(opening, bore);
  assert.equal(ladder.rungs('face-12', null, opening)[0].feature, bore);
  assert.equal(ladder.rungs('face-12')[0].feature.id, 'face-12');
  assert.deepEqual(ladder.rungs('face-5', null, opening).map((r) => r.feature.id), [bore.id]);
  assert.deepEqual(ladder.grow('clear', {features:[bore.id]}, opening)[0].features.map((f) => f.id), ['bore:1', 'bore:3']);
  assert.equal(ladder.openingAt(ray, [10.5, 5, 0]), null); // shielded by a ledge
  assert.equal(ladder.openingAt({...ray, origin:[13.01, 5, 50]}), null);
  assert.equal(ladder.openingAt({origin:[10, 5, -50], direction:[0, 0, 1]}), null);
});

test('through openings work from either end in setup space and do not need a mesh hit', () => {
  const bore = (at, id) => ({kind:'f1', id, faces:[id], dia:4, opening:{
    center:[at, 7, -2], axis:[1, 0, 0], radius:2, exit:[at+10, 7, -2],
  }});
  const a = bore(0, 'a'), b = bore(20, 'b');
  const ladder = new Ladder(manifest, [b, a]);
  const ray = {origin:[-50, 7, -2], direction:[1, 0, 0]};
  assert.equal(ladder.openingAt(ray), a);
  assert.equal(ladder.openingAt({origin:[50, 7, -2], direction:[-1, 0, 0]}), b);
  assert.equal(ladder.openingAt({origin:[50, 6, -2], direction:unitVector(-20, 1, 0)}, [27, 7.15, -2]), b);
  assert.equal(ladder.openingAt({origin:[0, 7, 9], direction:[0, 0, -1]}), null);
  assert.equal(ladder.openingAt({...ray, origin:[40, 7, -2]}), null);
  assert.equal(ladder.rungs(null, null, ladder.openingAt(ray))[0].feature, a);
  assert.equal(new Ladder(manifest, [a, bore(0, 'other')]).openingAt(ray), null);
  function unitVector(...v) { return v.map((x) => x / Math.hypot(...v)); }
});

test('a counterbore floor picks the hole it steps (#346)', () => {
  // Hole 9 is a pilot wall (face 9) under a counterbore wall (face 10); face
  // 11 is the counterbore floor between them, face 12 the top it opens in.
  const cbore = [
    face(9, [crease(11)]), face(10, [crease(11), crease(12)]),
    face(11, [crease(9), crease(10)]), face(12, [crease(10)]),
    {id:'bore:9', kind:'f1', faces:['face-9', 'face-10'], dia:3.4, depth:6.7},
  ];
  const ladder = new Ladder(manifest, cbore);
  assert.deepEqual(ladder.rungs('face-11').map((r) => [r.rung, r.feature.id]), [
    ['feature', 'bore:9'], ['oneFace', 'face-11'],
  ]);
  assert.equal(ladder.options(ladder.rungs('face-11'), 'clear', {}).rungs[0].feature.id, 'bore:9');
  // The top face only meets the hole's mouth, so it stays a face.
  assert.deepEqual(ladder.rungs('face-12').map((r) => r.rung), ['oneFace']);
});
