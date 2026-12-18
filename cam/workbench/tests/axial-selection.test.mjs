import assert from 'node:assert/strict';
import test from 'node:test';
import { axialCapabilities, axialFeatureRows, axialLevels, axialPoint, axialQueryMode, axialRimAtWallEnd, axialSettings, diameterRange, withAxialSettings } from '../src/lib/axialSelection.ts';
import { explicitTargets } from '../contracts/construct.js';

test('resolved axial geometry shows each distinct range once at the displayed precision', () => {
  const site = {feature:'hole', topZ:4, bottomZ:-2, holeTopZ:4, holeBottomZ:-2, segmentTopZ:3.75, segmentBottomZ:-2};
  assert.deepEqual(axialLevels(site), ['Mouth Z 4', 'Base Z -2', 'Segment 3.75 to -2']);
  assert.deepEqual(axialLevels({...site, topZ:3.75}), ['Mouth Z 3.75', 'Base Z -2', 'Whole hole 4 to -2']);
  assert.deepEqual(axialLevels({...site, segmentTopZ:3.999}), ['Mouth Z 4', 'Base Z -2']);
  assert.deepEqual(axialLevels({topZ:1, bottomZ:-9}), ['Z 1 to -9']);
});

test('a circular arc midway along a hole wall is not a rim seed', () => {
  const ring = (z) => [[2, 0, z], [0, 2, z], [-2, 0, z], [0, -2, z]];
  const wall = [...ring(-20), ...ring(0), ...ring(-6)];
  assert.equal(axialRimAtWallEnd(ring(-6), wall, [0, 0, 1]), false);
  assert.equal(axialRimAtWallEnd(ring(0), wall, [0, 0, 1]), true);
  assert.equal(axialRimAtWallEnd(ring(-20), wall, [0, 0, 1]), true);
});

test('rim eligibility uses the indexed tool axis and rejects a non-level edge', () => {
  const rim = [[5, 2, 0], [5, 0, 2], [5, -2, 0]];
  const wall = [...rim, ...rim.map(([, y, z]) => [-8, y, z])];
  assert.equal(axialRimAtWallEnd(rim, wall, [1, 0, 0]), true);
  assert.equal(axialRimAtWallEnd(rim, wall, [0, 0, 1]), false);
  assert.equal(axialRimAtWallEnd(rim, [], [1, 0, 0]), false);
});

test('axial rows preserve identity and host order through equal dimensions', () => {
  const features = [
    {id:'a', dia:6, faces:['face-1'], depth:12, opening:{center:[5, 10, -4]}},
    {id:'b', dia:6, faces:['face-2'], depth:12, opening:{center:[-5, 10, -4]}},
    {id:'seat', dia:10, faces:['face-3'], depth:4, opening:{center:[5, 10, 0]}},
  ];
  const rows = axialFeatureRows(['b', 'seat', 'a'], features);
  assert.deepEqual(rows.map((row) => row.faces), [['face-2'], ['face-3'], ['face-1']]);
  assert.deepEqual(rows.map((row) => row.location), ['X -5 · Y 10 · Z -4', 'X 5 · Y 10 · Z 0', 'X 5 · Y 10 · Z -4']);
  assert.deepEqual(rows.map((row) => row.diameter), ['Ø6 mm', 'Ø10 mm', 'Ø6 mm']);
});

test('an unavailable feature is distinct from a feature list still loading', () => {
  assert.equal(axialFeatureRows(['seed'], undefined)[0].missing, false);
  assert.equal(axialFeatureRows(['seed'], [])[0].missing, true);
  assert.deepEqual(axialFeatureRows([], []), []);
});

test('diameter range accepts inclusive equal bounds and rejects incomplete edits', () => {
  assert.deepEqual(diameterRange('6', '6'), {min:6, max:6});
  assert.deepEqual(diameterRange('0', '6,25'), {min:0, max:6.25});
  for (const bounds of [['', '6'], ['6', ''], ['4', '3'], ['-1', '6'], ['0', '0'], ['4', 'Infinity']]) {
    assert.equal(diameterRange(...bounds), null);
  }
});

test('range edits do not promote matched holes to authored seeds', () => {
  const seed = {features:['pilot'], face_references:[{id:'wall'}]};
  assert.deepEqual(withAxialSettings(seed, {mode:'sameDiameter', sameTop:true}), {...seed, axial:{mode:'sameDiameter', sameTop:true}});
  const range = withAxialSettings(seed, {mode:'diameterRange', range:{min:6, max:6}, sameTop:true, order:'x'});
  assert.deepEqual(range, {axial:{mode:'diameterRange', range:{min:6, max:6}, order:'x'}});
  assert.equal(explicitTargets(range), true);
  assert.equal(explicitTargets(withAxialSettings({}, {mode:'sameDiameter'})), false);
});

test('only the declared axial role supplies modes and specialist capabilities', () => {
  const role = {id:'axial', inputs:['axialSites'], modes:['faces', 'diameterRange', 'all'], conicalFaces:true, rimEdges:true};
  assert.equal(axialCapabilities({roles:[{...role, id:'primary'}]}), undefined);
  assert.equal(axialCapabilities({roles:[{...role, modes:undefined}]}), undefined);
  assert.deepEqual(axialCapabilities({roles:[role]}), role);
  assert.equal(role.modes.includes('points'), false);
});

test('all sites is an explicit query and switching from manual seeds retains containment', () => {
  const loop = {edges:['edge-2'], closed:true};
  const targets = {filter:'allThreads', features:['thread-a'], faces:['face-4'], face_references:[{}],
    edges:['edge-4'], edge_references:[{}], chains:[loop], axial:{mode:'faces', containment:[loop], order:'x'}};
  const selected = withAxialSettings(targets, {...targets.axial, mode:'all', exclude:['thread-a/thread']});
  assert.deepEqual(selected, {axial:{mode:'all', containment:[loop], order:'x', exclude:['thread-a/thread']}});
  assert.equal(axialQueryMode(selected.axial.mode), true);
  assert.equal(explicitTargets(selected), true);
  assert.deepEqual(axialSettings({filter:'allThreads'}, 'allThreads'), {mode:'all'});
  assert.deepEqual(axialSettings({filter:'allHoles'}, 'allThreads'), {mode:'faces'});
});

test('point edits retain identity and require a physically lower explicit tip bottom', () => {
  assert.deepEqual(axialPoint('point-a', ['0', '1.5', '-4', '-16']), {id:'point-a', position:[0, 1.5, -4], bottomZ:-16});
  assert.equal(axialPoint('point-a', ['0', '1.5', '-4', '-4']), null);
  assert.equal(axialPoint('point-a', ['0', '1.5', '-4', '']), null);
  assert.equal(explicitTargets({axial:{mode:'points', points:[]}}), false);
  assert.equal(explicitTargets({axial:{mode:'points', points:[axialPoint('point-a', ['0', '1.5', '-4', '-16'])]}}), true);
});

test('editing an axial query preserves its imported containment loops', () => {
  const containment = [{edges:['edge-1', 'edge-2', 'edge-3'], closed:true}];
  const axial = {mode:'sameDiameter', containment, order:'selection'};
  assert.deepEqual(withAxialSettings({axial}, {...axial, reverse:true}).axial, {...axial, reverse:true});
});

import { limitLoops, withLimitLoops } from '../src/lib/loopTargets.ts';

test('the same loop editor changes only the chosen limit, leaving matching live', () => {
  const rim = {edges:['edge-4'],closed:true};
  const base = {axial:{mode:'sameDiameter',sameTop:true},faces:[3]};
  const bounded = withLimitLoops(base, 'holeCenters', [rim]);
  assert.deepEqual(limitLoops(bounded,'holeCenters'), [rim]);
  assert.deepEqual(limitLoops(bounded,'stockOutline'), []);
  assert.deepEqual(withLimitLoops(bounded,'holeCenters',[]), base);
  const points = withAxialSettings(bounded,{...bounded.axial,mode:'points'});
  assert.equal(points.axial.containment, undefined);
  assert.throws(() => withLimitLoops(points,'holeCenters',[rim]), /hole face/);
  const stock = withLimitLoops({chains:[rim]},'stockOutline',[rim]);
  assert.deepEqual(withLimitLoops(stock,'stockOutline',[]),{chains:[rim]});
});
