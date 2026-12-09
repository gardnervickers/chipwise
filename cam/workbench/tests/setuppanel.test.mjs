// The setup panel shows relative stock in the setup's axes and stores it
// on the model's sides.
import assert from 'node:assert/strict';
import test from 'node:test';
import { barSize, setupValueProblem, chuckHtml, defaultBarAxis, lineAxis, signHtml, reimportLines, relativeRows, rotaryWords, relativeStock, roundDiameter, roundStock, stockKind, toModel, toSetup } from '../ui/setuppanel.js';

const I = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
// Flipped over X: setup Y is model -Y, setup Z is model -Z.
const FLIP = [[1, 0, 0], [0, -1, 0], [0, 0, -1]];
// Front face up: setup Z is model -Y, setup Y is model +Z.
const FRONT = [[1, 0, 0], [0, 0, 1], [0, -1, 0]];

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
    detached: ['Op a: 1 pick to make again', 'Setup 1: 2 picks to make again']});
  assert.deepEqual(reimportLines({faces: {kept: 9}, edges: {kept: 9, moved: 1, lost: 0}, size: {before: [1, 2, 3], after: [1, 2, 3]}}, names),
    {changed: ['1 edge changed'], detached: []});
});

test('the A axis says where it comes from and which way it runs', () => {
  assert.equal(rotaryWords({direction: [1, 0, 0], source: 'suggested', suggestedFrom: 'bar'}), 'The bar · along Model X');
  assert.equal(rotaryWords({direction: [0, -1, 0], source: 'set', edge: 'edge-4'}), 'Edge · along Model Y');
  assert.equal(rotaryWords({direction: [0.6, 0.8, 0], source: 'set', face: 'face-2'}), 'Face · at an angle');
});

test('a turning setup is held in a chuck, with or without the tailstock', () => {
  const chuck = {diameter: 125, length: 60, grip: 10, tailstock: true, tailstockDiameter: 40, tailstockLength: 80};
  const html = chuckHtml(chuck);
  assert.match(html, /data-v="tail" aria-pressed="true"/);
  assert.match(html, /data-sp-num="chuck.tailstockLength" value="80"/);
  assert.doesNotMatch(chuckHtml({...chuck, tailstock: false}), /tailstockLength/);
});

test('which way A+ turns says when nobody has checked it', () => {
  assert.match(signHtml({value: 1, source: 'machine', verified: false}), /sp-hint warn">Seen from the tailstock. From the machine profile, not yet checked/);
  assert.match(signHtml({value: -1, source: 'job', verified: true}), /data-v="-1" aria-pressed="true"[\s\S]*Set for this job\./);
  assert.equal(signHtml(null), '');
});

test('a part goes on the 4th axis as a bar along the axis that reaches most holes, or along its round stock', () => {
  const candidates = [{axis: 'x', length: 50, holesReached: 1, holes: 2}, {axis: 'y', length: 36, holesReached: 2, holes: 2},
    {axis: 'z', length: 36, holesReached: 0, holes: 2}];
  assert.equal(defaultBarAxis(candidates, {mode: 'offset'}), 'y');
  assert.equal(defaultBarAxis(candidates.map((c) => ({...c, holesReached: 0})), {mode: 'offset'}), 'x');
  assert.equal(defaultBarAxis(candidates, {mode: 'cylinder', axis: 'z'}), 'z');
  assert.equal(lineAxis([0, -1, 0]), 'y');
  assert.equal(lineAxis([0.6, 0.8, 0]), null);
});

test('a moved hole reads as the hole and how far it moved, and a toolpath is listed once', () => {
  const names = (kind, id) => `Op ${id}`;
  const features = [{id: 'h1', kind: 'f1', name: 'Hole Ø5 · 8 deep', faces: ['face-4', 'face-5']}];
  const report = {faces: {kept: 9, moved: 3, lost: 0, movedIds: [4, 5, 6], movedBy: {4: [6, 0, 0]}}, edges: {},
    detached: [{kind: 'operation', id: 'c', picks: ['edge-3']}, {kind: 'operation', id: 'c', picks: ['edge-3']}]};
  assert.deepEqual(reimportLines(report, names, features), {
    changed: ['Hole Ø5 · 8 deep moved +6 mm X', '1 face moved'], detached: ['Op c: 1 pick to make again']});
});

test('a vise grip deeper than the stock is refused with one that fits', () => {
  const setup = {stockSize: [124, 84, 27]};
  assert.deepEqual(setupValueProblem(setup, 'vise.gripDepth', 612), {invalid: 'At most 27 mm: the stock is 27 mm tall.', suggested: 27});
  assert.equal(setupValueProblem(setup, 'vise.gripDepth', 12), null);
  assert.equal(setupValueProblem(setup, 'vise.gripDepth', 0).suggested, 6);
  assert.match(setupValueProblem(setup, 'vise.jawWidth', -3).invalid, /0 or more/);
  assert.equal(setupValueProblem(setup, 'wcs', 'G55'), null);
});
