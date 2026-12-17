// Stock placement is authored on model axes and displayed on setup axes when they align.
import assert from 'node:assert/strict';
import test from 'node:test';
import { barSize, boxRows, boxStock, minimumExtra, orientPlacement, alignStock, resizeStockPreview, stockFaceRate, stockMargins, stockRotation, setupValueProblem, defaultBarAxis, lineAxis, needsPartBody, reimportLines, rotaryWords, roundDiameter, roundStock, stockKind, toModel, toSetup } from '../contracts/setuppanel.js';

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

const bounds = {min:[-10, -5, 2], max:[10, 10, 22]};

test('a total extra and a placement survive dimension mode changes and reopen', () => {
  const extra = {mode:'box', extra:[4, 4, 5], placement:[
    {anchor:'center', offset:0}, {anchor:'center', offset:0}, {anchor:'plus', offset:1},
  ]};
  const absolute = JSON.parse(JSON.stringify(boxStock(extra, bounds, 'fixed')));
  assert.deepEqual(absolute.size, [24, 19, 25]);
  assert.deepEqual(boxStock(absolute, bounds, 'rel'), extra);
  assert.deepEqual(stockMargins(absolute.size[2] - 20, absolute.placement[2]), [4, 1]);
  absolute.size[2] = 30;
  assert.deepEqual(stockMargins(absolute.size[2] - 20, absolute.placement[2]), [9, 1]);
  assert.deepEqual([-1, 1].map(sign => stockFaceRate(absolute.placement[2], sign)), [1, 0]);
});

test('asymmetric legacy allowances survive a different axis edit in a flipped setup', () => {
  const legacy = {mode:'offset', sides:2, bottom:4, top:1};
  const box = boxStock(legacy, bounds);
  const rows = boxRows(legacy, bounds, FLIP);
  assert.deepEqual(stockMargins(rows[2].value, rows[2].place), [1, 4]);
  box.extra[rows[0].k] = 6;
  assert.deepEqual(stockMargins(box.extra[2], box.placement[2]), [4, 1]);
  const front = boxRows(box, bounds, FRONT);
  assert.deepEqual(stockMargins(front[1].value, front[1].place), [4, 1]);
  const aligned = alignStock(rows[2].value, rows[2].place, 'minus');
  assert.deepEqual(orientPlacement(aligned, -1), {anchor:'plus', offset:0});
  assert.deepEqual(stockMargins(rows[2].value, aligned), [0, 5]);
  assert.deepEqual(alignStock(6, aligned, 'minus'), aligned);
  assert.deepEqual(alignStock(6, aligned, 'plus', 4, 1), {anchor:'plus', offset:1});
  assert.deepEqual(alignStock(6, aligned, 'center', 4, 1), {anchor:'center', offset:1});
});

test('a centered offset changes sign when flipped and an oblique setup uses model axes', () => {
  const tilted = [[Math.SQRT1_2, Math.SQRT1_2, 0], [-Math.SQRT1_2, Math.SQRT1_2, 0], [0, 0, 1]];
  const stock = {mode:'box', extra:[0, 8, 10], placement:[
    {anchor:'center', offset:0}, {anchor:'minus', offset:2}, {anchor:'center', offset:-4},
  ]};
  assert.equal(stockRotation(tilted), null);
  assert.deepEqual(boxRows(stock, bounds, tilted), boxRows(stock, bounds, I));
  const row = boxRows(stock, bounds, FLIP)[2];
  assert.deepEqual(row.place, {anchor:'center', offset:4});
  assert.equal(minimumExtra(row.place), 8);
  assert.deepEqual([-1, 1].map(sign => stockFaceRate(row.place, sign)), [0.5, 0.5]);
});

test('drag resizes the authored dimension without moving its anchored face', () => {
  const base = {min:[-10, -5, -2], max:[10, 10, 23]};
  const drag = {i:2, value:25, min:21, rate:1, lowRate:1, highRate:0, base};
  assert.deepEqual(resizeStockPreview(drag, 5), {box:{min:[-10, -5, -7], max:base.max}, value:30});
  assert.deepEqual(resizeStockPreview(drag, -10), {box:{min:bounds.min, max:base.max}, value:21});

  const centered = {...drag, i:0, value:4, min:0, rate:0.5, lowRate:0.5, highRate:0.5};
  assert.deepEqual(resizeStockPreview(centered, 1), {box:{min:[-11,-5,-2], max:[11,10,23]}, value:6});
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
