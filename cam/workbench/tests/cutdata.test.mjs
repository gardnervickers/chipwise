// The toolpath pane's cutting data: the numbers a cut is checked by, with
// their units, and nothing on how the feeds were worked out.
import assert from 'node:assert/strict';
import test from 'node:test';

import { cutData } from '../ui/inspector.js';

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
