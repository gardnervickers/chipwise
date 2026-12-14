// The setup panel shows relative stock in the setup's axes and stores it
// on the model's sides.
import assert from 'node:assert/strict';
import test from 'node:test';
import { barSize, setupValueProblem, defaultBarAxis, lineAxis, needsPartBody, reimportLines, relativeRows, rotaryWords, relativeStock, roundDiameter, roundStock, stockKind, toModel, toSetup } from '../contracts/setuppanel.js';

const I = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
// Flipped over X: setup Y is model -Y, setup Z is model -Z.
const FLIP = [[1, 0, 0], [0, -1, 0], [0, 0, -1]];
// Front face up: setup Z is model -Y, setup Y is model +Z.
const FRONT = [[1, 0, 0], [0, 0, 1], [0, -1, 0]];

test('the first setup asks for the part only when several own solids remain', () => {
  const newJob = {setups:[]};
  const bodies = [{id:'0.1'}, {id:'0.2'}, {id:'1', product:1}];
  assert.equal(needsPartBody(newJob, {bodies}), true);
  assert.equal(needsPartBody({setups:[{id:'top'}]}, {bodies}), false);
  assert.equal(needsPartBody(newJob, {bodies, selection:{part:'0.1'}}), false);
  assert.equal(needsPartBody(newJob, {bodies, selection:{stock:'0.2'}}), false);
  assert.equal(needsPartBody(newJob, {bodies:bodies.slice(1)}), false);
});

test('the default offset reads as centred allowances', () => {
  assert.deepEqual(relativeRows({mode: 'offset', sides: 2, top: 1, bottom: 1}, I),
    [{axis: 'X', side: 'c', amt: 2}, {axis: 'Y', side: 'c', amt: 2}, {axis: 'Z', side: 'c', amt: 1}]);
});

test('a one-sided allowance lands on the model side the setup axis points at', () => {
  const rows = [{axis: 'X', side: 'c', amt: 2}, {axis: 'Y', side: 'p', amt: 3}, {axis: 'Z', side: 'p', amt: 1}];
  // Setup +Y and +Z are model -Y and the bottom when flipped.
  assert.deepEqual(relativeStock(rows, FLIP),
    {mode: 'offset', perSide: {minX: 2, maxX: 2, minY: 3, maxY: 0}, bottom: 1, top: 0});
  assert.deepEqual(relativeRows(relativeStock(rows, FLIP), FLIP), rows);
  // Setup +Z is model -Y with the front face up; setup +Y is the top.
  assert.deepEqual(relativeStock(rows, FRONT),
    {mode: 'offset', perSide: {minX: 2, maxX: 2, minY: 1, maxY: 0}, bottom: 0, top: 3});
});

test('sizes move between setup and model axes', () => {
  assert.deepEqual(toSetup([120, 80, 25], FRONT), [120, 25, 80]);
  assert.deepEqual(toModel([120, 25, 80], FRONT), [120, 80, 25]);
});

test('relative round stock grows the part section, so it follows a changed part', () => {
  const bounds = {min: [0, 0, 0], max: [30, 40, 10]};
  const rel = roundStock({axis: 'z', mode: 'rel', radial: 2, ends: 1}, bounds);
  assert.deepEqual(rel, {mode: 'cylinder', axis: 'z', grow: 2, ends: 1});
  assert.equal(roundDiameter(rel, bounds), 54);
  assert.equal(roundDiameter(rel, {min: [0, 0, 0], max: [60, 80, 10]}), 104);
  // A bar along model X, seen in a setup with the front face up.
  assert.equal(barSize([120, 25, 25], {axis: 'x'}, FRONT), 'Ø25 × 120');
  assert.equal(barSize([25, 25, 120], {axis: 'y'}, FRONT), 'Ø25 × 120');
  assert.deepEqual(stockKind(rel), {kind: 'round', mode: 'rel'});
  const fixed = roundStock({axis: 'z', mode: 'fixed', diameter: 60, length: 5}, bounds);
  assert.equal(fixed.height, 10, 'never shorter than the part');
  assert.deepEqual(stockKind(fixed), {kind: 'round', mode: 'fixed'});
  assert.deepEqual(stockKind({mode: 'offset'}, {selection: {stock: 1}}), {kind: 'body', mode: ''});
});

test('a new version of the model reads as what changed and what loses a pick', () => {
  const names = (kind, id) => kind === 'setup' ? 'Setup 1' : `Op ${id}`;
  const report = {faces: {kept: 20, moved: 1, lost: 2}, edges: {kept: 40, moved: 3, lost: 9},
    size: {before: [120, 80, 25], after: [120, 80, 28]},
    detached: [{kind: 'operation', id: 'a', picks: ['face-3']}, {kind: 'setup', id: 's', picks: ['face-1', 'edge-2']}]};
  assert.deepEqual(reimportLines(report, names), {
    changed: ['Size 120 × 80 × 25 → 120 × 80 × 28 mm', '1 face moved', '2 faces changed shape or gone'],
    detached: ['Op a · Reselect face-3', 'Setup 1 · Reselect face-1, edge-2']});
  assert.deepEqual(reimportLines({detached:[{kind:'body', id:'stock', picks:['1']}]}, names),
    {changed:[], detached:['Stock body selection will be cleared']});
  assert.deepEqual(reimportLines({faces: {kept: 9}, edges: {kept: 9, moved: 1, lost: 0}, size: {before: [1, 2, 3], after: [1, 2, 3]}}, names),
    {changed: ['1 edge changed'], detached: []});
});

test('the A axis says where it comes from and which way it runs', () => {
  assert.equal(rotaryWords({direction: [1, 0, 0], source: 'stock'}), 'The bar · along Model X');
  assert.equal(rotaryWords({direction: [0, -1, 0], source: 'set', edge: 'edge-4'}), 'Edge · along Model Y');
  assert.equal(rotaryWords({direction: [0.6, 0.8, 0], source: 'set', face: 'face-2'}), 'Face · at an angle');
});

test('an explicitly added rotary starts on the stock axis or model X', () => {
  assert.equal(defaultBarAxis({mode:'offset'}), 'x');
  assert.equal(defaultBarAxis({mode: 'cylinder', axis: 'z'}), 'z');
  assert.equal(rotaryWords({source:'unset'}), '');
  assert.equal(lineAxis([0, -1, 0]), 'y');
  assert.equal(lineAxis([0.6, 0.8, 0]), null);
});

test('a moved hole reads as the hole and how far it moved, and a toolpath is listed once', () => {
  const names = (kind, id) => `Op ${id}`;
  const features = [{id: 'h1', kind: 'f1', name: 'Hole Ø5 · 8 deep', faces: ['face-4', 'face-5']}];
  const report = {faces: {kept: 9, moved: 3, lost: 0, movedIds: [4, 5, 6], movedBy: {4: [6, 0, 0]}}, edges: {},
    detached: [{kind: 'operation', id: 'c', picks: ['edge-3']}, {kind: 'operation', id: 'c', picks: ['edge-3']}]};
  assert.deepEqual(reimportLines(report, names, features), {
    changed: ['Hole Ø5 · 8 deep moved +6 mm X', '1 face moved'], detached: ['Op c · Reselect edge-3']});
});

test('a vise grip deeper than the stock is refused with one that fits', () => {
  const setup = {stockSize: [124, 84, 27]};
  assert.deepEqual(setupValueProblem(setup, 'vise.gripDepth', 612), {invalid: 'At most 27 mm: the stock is 27 mm tall.', suggested: 27});
  assert.equal(setupValueProblem(setup, 'vise.gripDepth', 12), null);
  assert.equal(setupValueProblem(setup, 'vise.gripDepth', 0).suggested, 6);
  assert.match(setupValueProblem(setup, 'vise.jawWidth', -3).invalid, /0 or more/);
  assert.equal(setupValueProblem(setup, 'wcs', 'G55'), null);
});

test('resized geometry stays attached and lost selections name their settings', () => {
  const report = {faces:{resizedIds:[4]}, edges:{resizedIds:[5,6]},
    detached:[{kind:'operation', id:'a', picks:['Avoid · face-7','Stock contour 2 · edge-3']}]};
  assert.deepEqual(reimportLines(report, () => 'Finish'), {
    changed:['1 face resized','2 edges resized'],
    detached:['Finish · Reselect Avoid · face-7, Stock contour 2 · edge-3']});
});
