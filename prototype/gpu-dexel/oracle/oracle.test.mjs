import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { capsuleIntervals, compareResult, initialIntervals, normalize, pointInsideCapsule,
  pointOnRay, runOracle, subtractIntervals, transformPoint, validateRequest } from './oracle.mjs';

const fixtures = JSON.parse(readFileSync(new URL('./fixtures.json', import.meta.url)));
const byId = id => fixtures.cases.find(fixture => fixture.id === id);
const close = (actual, expected, epsilon = 1e-10) => {
  assert.equal(actual.length, expected.length);
  for (let i = 0; i < actual.length; i++) for (let j = 0; j < 2; j++) assert(Math.abs(actual[i][j] - expected[i][j]) < epsilon, `${actual} != ${expected}`);
};

test('sphere roots agree with a separate analytic transverse-radius construction', () => {
  close(capsuleIntervals({axis: 0, u: 1, v: 0}, {start: [3, 0, 0], end: [3, 0, 0], radius: 2}), [[3 - Math.sqrt(3), 3 + Math.sqrt(3)]]);
  assert.deepEqual(capsuleIntervals({axis: 0, u: 2, v: 0}, {start: [3, 0, 0], end: [3, 0, 0], radius: 2}), []);
});

test('finite cylinder and endpoint balls form the continuous capsule including caps', () => {
  const cut = {start: [0, 0, -2], end: [0, 0, 2], radius: 1};
  close(capsuleIntervals({axis: 0, u: 0, v: 0}, cut), [[-1, 1]]);
  close(capsuleIntervals({axis: 2, u: 0, v: 0}, cut), [[-3, 3]]);
  const oblique = {start: [-3, -3, 0], end: [3, 3, 0], radius: 1};
  close(capsuleIntervals({axis: 0, u: 0, v: 0}, oblique), [[-Math.SQRT2, Math.SQRT2]]);
  assert(pointInsideCapsule([0, 0, 2.5], cut));
  assert(!pointInsideCapsule([1.01, 0, 0], cut));
});

test('regularized tangencies remove neither point contacts nor parallel cylinder-wall rays', () => {
  const fixture = byId('parallel-cylinder-wall-tangency');
  const result = runOracle(fixture.input);
  assert.deepEqual(result.rays[0].intervals, [[-5, 5]]);
  assert.deepEqual(result.rays[1].intervals, [[-5, 5]]);
  assert.deepEqual(result.rays[2].intervals, [[-5, -3], [3, 5]]);
  assert(!pointInsideCapsule([1, 0, 0], fixture.input.batches[0][0]));
});

test('box initialization uses all transverse coordinates and each ray axis', () => {
  const stock = {min: [-1, -2, -3], max: [1, 2, 3]};
  assert.deepEqual(initialIntervals(stock, {axis: 0, u: 2, v: -3}), [[-1, 1]]);
  assert.deepEqual(initialIntervals(stock, {axis: 1, u: 1, v: 3}), [[-2, 2]]);
  assert.deepEqual(initialIntervals(stock, {axis: 2, u: 1, v: 2}), [[-3, 3]]);
  assert.deepEqual(initialIntervals(stock, {axis: 2, u: 1, v: 2.01}), []);
  assert.deepEqual(pointOnRay({axis: 1, u: 8, v: 9}, 7), [8, 7, 9]);
});

test('ordered interval subtraction splits, removes and normalizes deterministically', () => {
  assert.deepEqual(subtractIntervals([[-5, 5]], [[-3.5, -2.5], [-.5, .5], [2.5, 3.5]]), [[-5, -3.5], [-2.5, -.5], [.5, 2.5], [3.5, 5]]);
  assert.deepEqual(subtractIntervals([[0, 2], [3, 4]], [[-1, 5]]), []);
  assert.deepEqual(normalize([[2, 3], [0, 2], [5, 5], [8, 9]]), [[0, 3], [8, 9]]);
});

test('capacity failures roll back every ray to the preceding committed batch', () => {
  for (const id of ['capacity-first-batch-refusal', 'capacity-second-batch-rollback', 'transient-capacity-must-refuse']) {
    const input = byId(id).input, saved = JSON.stringify(input), result = runOracle(input);
    assert.equal(result.status, 'refused');
    assert.equal(result.reason, 'segment_capacity');
    const prefix = runOracle({...input, batches: input.batches.slice(0, result.committedBatches)});
    assert.deepEqual(result.rays, prefix.rays);
    assert.equal(result.failedBatch, result.committedBatches);
    assert.equal(JSON.stringify(input), saved);
  }
});

test('cut prefixes differ while completed pure subtraction commutes', () => {
  const base = byId('sphere-splits-material').input;
  const a = {start: [-2, 0, 0], end: [-2, 0, 0], radius: .5};
  const b = {start: [2, 0, 0], end: [2, 0, 0], radius: .5};
  assert.notDeepEqual(runOracle({...base, batches: [[a]]}).rays, runOracle({...base, batches: [[b]]}).rays);
  assert.deepEqual(runOracle({...base, batches: [[a], [b]]}).rays, runOracle({...base, batches: [[b], [a]]}).rays);
});

test('tilted setup fixture is a right-handed rigid transform with baked material-frame cuts', () => {
  const fixture = byId('tilted-setup-material-frame'), frame = fixture.setupFrame;
  const dot = (a, b) => a.reduce((sum, v, i) => sum + v * b[i], 0);
  for (const axis of [frame.xAxis, frame.yAxis, frame.zAxis]) assert(Math.abs(dot(axis, axis) - 1) < 1e-12);
  assert(Math.abs(dot(frame.xAxis, frame.yAxis)) < 1e-12);
  const cross = [frame.xAxis[1] * frame.yAxis[2] - frame.xAxis[2] * frame.yAxis[1], frame.xAxis[2] * frame.yAxis[0] - frame.xAxis[0] * frame.yAxis[2], frame.xAxis[0] * frame.yAxis[1] - frame.xAxis[1] * frame.yAxis[0]];
  assert(Math.abs(dot(cross, frame.zAxis) - 1) < 1e-12);
  for (const endpoint of ['start', 'end']) assert.deepEqual(transformPoint(frame, fixture.localCuts[0][endpoint]), fixture.input.batches[0][0][endpoint]);
});

test('comparison analytically rejects tiny remote spans and holes that sparse samples miss', () => {
  const empty = byId('ordered-repeated-and-empty').input;
  const added = structuredClone(runOracle(empty)); added.rays[0].intervals = [[.123, .1235]];
  assert.throws(() => compareResult(empty, added), /outside expected boundary bands/);
  const full = {...byId('sphere-splits-material').input, batches: []};
  const hole = structuredClone(runOracle(full)); hole.rays[0].intervals = [[-5, .123], [.1235, 5]];
  assert.throws(() => compareResult(full, hole), /outside expected boundary bands/);
  const betweenSamples = structuredClone(runOracle(full)); betweenSamples.rays[0].intervals = [[-5, .15], [.17, 5]];
  assert.throws(() => compareResult(full, betweenSamples), /outside expected boundary bands/);
});

test('comparison allows only oracle-boundary shifts and enforces protocol capacity', () => {
  const input = byId('sphere-splits-material').input, actual = structuredClone(runOracle(input));
  actual.rays[0].intervals[0][0] += .0004;
  assert(compareResult(input, actual).occupancyChecks > 0);
  actual.rays[0].intervals[0][0] += .002;
  assert.throws(() => compareResult(input, actual), /endpoint error/);
  const bounded = {...input, batches: [], intervalCapacity: 1}, tooMany = runOracle(bounded);
  tooMany.rays[0].intervals = [[-5, 4.9991], [4.9992, 5]];
  assert.throws(() => compareResult(bounded, tooMany), /capacity/);
});

test('numerical refusal permission validates exact prefix and cannot excuse changed material', () => {
  const input = byId('parallel-and-near-parallel').input;
  const prefix = runOracle({...input, batches: []});
  const refused = {...prefix, status: 'refused', reason: 'numerical_conditioning', failedBatch: 0};
  assert.throws(() => compareResult(input, refused), /different transaction outcome/);
  assert.equal(compareResult(input, refused, {allowNumericalRefusal: true}).numericalRefusal, true);
  const corrupt = structuredClone(refused); corrupt.rays[0].intervals = [];
  assert.throws(() => compareResult(input, corrupt, {allowNumericalRefusal: true}), /outside expected boundary bands/);
  assert.throws(() => compareResult(input, {...refused, committedBatches: 1}, {allowNumericalRefusal: true}), /invalid numerical refusal prefix/);
});

test('bounded input validation rejects malformed geometry and capacities', () => {
  const input = byId('sphere-splits-material').input;
  for (const mutate of [x => { x.intervalCapacity = 17; }, x => { x.rays[0].axis = 3; }, x => { x.stock.max[0] = x.stock.min[0]; }, x => { x.batches[0][0].radius = 0; }, x => { x.batches[0][0].start[0] = NaN; }, x => { x.batches[0][0].end[0] = .00001; }]) {
    const value = structuredClone(input); mutate(value); assert.throws(() => validateRequest(value));
  }
});

for (const fixture of fixtures.cases) test(`frozen ${fixture.id} agrees with analytic roots and independent occupancy predicates`, () => {
  assert.deepEqual(runOracle(fixture.input), fixture.expected);
  const proof = compareResult(fixture.input, fixture.expected, {tolerance: fixture.toleranceMm});
  assert.equal(proof.maxEndpointErrorMm, 0); assert(proof.occupancyChecks > 0);
});
