// The toolpath pane's cutting data: the numbers a cut is checked by, with
// their units, and nothing on how the feeds were worked out.
import assert from 'node:assert/strict';
import test from 'node:test';

import { cutData, positiveLimitProblem, programmedFeeds } from '../src/lib/values.ts';

test('chip load, surface speed and spindle load, with units', () => {
  const readouts = {chipLoad:0.111, chipLoadUnit:'mm/tooth', surfaceSpeed:404.21, mrr:37.8, powerKw:0.68, powerPct:31,
    peakPowerKw:1.87, peakPowerPct:84.99999, operationNotes:['x']};
  assert.deepEqual(cutData(readouts), [['Chip load', '0.111 mm/tooth'], ['Surface speed', '404 m/min'],
    ['Spindle load', '31%'], ['Peak spindle load', '85%']]);
  assert.deepEqual(cutData({chipLoad:0.15, chipLoadUnit:'mm/rev'}), [['Chip load', '0.15 mm/rev']]);
  assert.deepEqual(cutData(undefined), []);
});

test('a drill shows its tip travel beside its full-diameter depth', () => {
  assert.deepEqual(cutData({drillDepths:{tipTravelMm:12.346, fullDiameterMm:10.5}}),
    [['Tip travel · full diameter', '12.35 · 10.5 mm']]);
  assert.deepEqual(cutData({drillDepths:{tipTravelMm:12}}), []);
});

test('a swarf finish shows how far the tool leans and on how many faces it cuts', () => {
  assert.deepEqual(cutData({swarfMaxTiltDeg:12.345, swarfFlankFaces:2}),
    [['Tool tilt', 'up to 12.3°'], ['Flank contact', '2 faces']]);
  assert.deepEqual(cutData({swarfMaxTiltDeg:0, swarfFlankFaces:1}),
    [['Tool tilt', 'up to 0°'], ['Flank contact', '1 face']]);
});


test('a contour shows programmed feeds and their feed per tooth', () => {
  assert.deepEqual(programmedFeeds({finishing:{feedMmMin:4800},
    roughing:{feedMmMin:3600}, slotting:{feedMmMin:2400}}, 8000, 3), [
    ['Spindle', '8000 rpm'], ['Finish feed', '4800 mm/min · 0.2 mm/tooth'],
    ['Roughing feed', '3600 mm/min · 0.15 mm/tooth'], ['Slotting feed', '2400 mm/min · 0.1 mm/tooth'],
  ]);
  assert.deepEqual(cutData({chipLoad:0.045}, true), [['Modeled chip load', '0.045 mm/tooth']]);
  assert.deepEqual(programmedFeeds({}, undefined, 3), []);
});

test('a bore shows its programmed center feed per tooth separately from the modeled chip', () => {
  assert.deepEqual(programmedFeeds({boring:{feedMmMin:69.8625}, ramp:{feedMmMin:54.45}}, 10350, 2), [
    ['Spindle', '10350 rpm'], ['Bore feed', '69.86 mm/min · 0.0034 mm/tooth'],
    ['Ramp feed', '54.45 mm/min · 0.0026 mm/tooth'],
  ]);
  assert.deepEqual(cutData({chipLoad:0.0236}, true), [['Modeled chip load', '0.024 mm/tooth']]);
});

test('a positive finish limit rejects an out-of-range edit and allows reset', () => {
  assert.match(positiveLimitProblem(2, 0.6, 'mm'), /0\.6 mm/);
  assert.match(positiveLimitProblem(0, 0.6, 'mm'), /greater than zero/);
  assert.equal(positiveLimitProblem(0.6, 0.6, 'mm'), null);
  assert.equal(positiveLimitProblem({source:'calc'}, 0.6, 'mm'), null);
});
