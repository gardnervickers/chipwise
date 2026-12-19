import assert from 'node:assert/strict';
import test from 'node:test';
import { scrubberEnd, scrubberTime } from '../lib/simulation.js';
import {
  AXIS_COLOR, MOVE_STYLES, axisTicks, caseFromHash, caseHash, dataSource, boundSymbol, gateDiff, moveClass,
  mutationProof, playbackAt, readLabData,
} from '../logic.js';

test('Lab rejects stale exports before playback and checks every cutter', () => {
  for (const schema_version of [1, 3, undefined]) {
    assert.throws(() => readLabData({schema_version}), /Export the cases again/);
  }
  const report = {schema_version:2, report:{schema_version:1}};
  assert.equal(readLabData(report), report);
  const tool = {id:'drill', revolved:{profile:{segments:[{kind:'line'}]}}};
  for (const bad of [{}, {revolved:{profile:{segments:[]}}}]) {
    assert.throws(() => readLabData({schema_version:2, tools:[tool, {id:'next', ...bad}]}),
      /Missing cutter profile for next/);
  }
  assert.deepEqual(readLabData({schema_version:2, tools:[tool]}).tools, [tool]);
});

test('canonical motion intentions use distinct path styles', () => {
  const byKind = {
    cut: 'cut', plunge: 'cut', ramp: 'cut',
    lead: 'link', link: 'link', retract: 'link',
    rapid: 'rapid',
  };
  for (const [kind, style] of Object.entries(byKind)) assert.equal(moveClass(kind), style, kind);
  const colors = Object.values(MOVE_STYLES).map(({ color }) => color).concat(AXIS_COLOR);
  assert.equal(new Set(colors).size, colors.length);
  assert.equal(MOVE_STYLES.cut.dash, undefined);
  assert.equal(MOVE_STYLES.link.dash.length, 2);
  assert.notDeepEqual(MOVE_STYLES.link.dash, MOVE_STYLES.rapid.dash);
});

const z = [0, 0, 1];
const y = [0, 1, 0];
const pose = (x, axis) => [x, 0, 0, ...axis];

test('axis ticks skip +Z, continue through short chords, and interpolate a changing axis', () => {
  const timeline = {
    poses: [
      ...pose(-10, z), ...pose(0, z),
      ...pose(0, z), ...pose(3, z),
      ...pose(3, z), ...pose(7, y),
      ...pose(7, y), ...pose(10, y),
      ...pose(12, y), ...pose(17, y),
    ],
    tool: [1, 1, 1, 1, 1],
    source: [0, 1, 1, 1, 2],
    sources: [{ op_id: 'op', span: 0 }, { op_id: 'op', span: 1 }, { op_id: 'next', span: 1 }],
  };
  const ticks = axisTicks(timeline, 5);
  assert.deepEqual(ticks.map(({ tip }) => tip[0]), [0, 5, 10, 12, 17]);
  assert.deepEqual(ticks[0].axis, z);
  assert(ticks[1].axis.every((component, i) => Math.abs(component - [0, Math.SQRT1_2, Math.SQRT1_2][i]) < 1e-12));
  assert.deepEqual(ticks[2].axis, y);
  assert.deepEqual(axisTicks(timeline, 0), []);
});

test('an in-place axis change emits ticks for both orientations', () => {
  const timeline = {
    poses: [...pose(0, z), ...pose(0, y)],
    tool: [1], source: [0], sources: [{ op_id: 'op', span: 0 }],
  };
  assert.deepEqual(axisTicks(timeline, 5), [
    { tip: [0, 0, 0], axis: z }, { tip: [0, 0, 0], axis: y },
  ]);
});

test('the part-frame playhead holds the previous pose across event gaps', () => {
  const timeline = { total_s: 10, times: [1, 3, 5, 8], tool: [1, 2] };
  assert.deepEqual(playbackAt(timeline, 0), { index: 0, time: 0, fraction: 0 });
  assert.deepEqual(playbackAt(timeline, 4), { index: 0, time: 4, fraction: 1 });
  assert.deepEqual(playbackAt(timeline, 6.5), { index: 1, time: 6.5, fraction: 0.5 });
  assert.deepEqual(playbackAt(timeline, 12), { index: 1, time: 10, fraction: 1 });
});

test('the Lab slider reaches the exact endpoint and final move after range serialization', () => {
  const total = 12.345678912345623;
  const timeline = {total_s:total,times:[0,total,total,total],tool:[1,2]};
  const max = scrubberEnd(total);
  assert.ok(max < total);
  assert.deepEqual(playbackAt(timeline,scrubberTime(max,max,0,total)),{index:1,time:total,fraction:1});
  assert.equal(playbackAt(timeline,11).index,0);
});

test('gate deltas match name, metric and direction and preserve missing states', () => {
  const gate = { name: 'gouge', metric: 'gouge_max_mm', bound: 'at_most', value: 0.25, pass: false };
  const baseline = { gates: [{ ...gate, value: 0.125, pass: true }] };
  assert.deepEqual(gateDiff(gate, baseline), { state: 'compared', delta: 0.125, previousPass: true });
  assert.deepEqual(gateDiff({ ...gate, value: 0.125 }, baseline), { state: 'compared', delta: 0, previousPass: true });
  assert.equal(boundSymbol(gate.bound), '≤');
  assert.equal(boundSymbol('at_least'), '≥');
  assert.deepEqual(gateDiff({ ...gate, bound: 'at_least' }, baseline), { state: 'new' });
  assert.deepEqual(gateDiff(gate, null), { state: 'missing' });
  assert.deepEqual(gateDiff({ ...gate, metric: 'gouge_volume_mm3' }, baseline), { state: 'new' });
  assert.deepEqual(gateDiff({ ...gate, value: null }, baseline), { state: 'unavailable', previousPass: true });
});

test('mutation proof distinguishes matched witnesses, mismatches and missed gates', () => {
  const window = { op_id: 'pocket', spans: { start: 2, end: 3 }, items: { start: 1, end: 1 } };
  const matched = { op_id: 'pocket', span: 2, item: 1, point_mm: [8, 9, 10] };
  const mismatch = { ...matched, item: 16 };
  const proof = mutationProof({
    failed_gates: [{ name: 'validation', location: matched }, { name: 'gouge', location: mismatch }],
    checks: [
      { expected: { gate: 'validation', window }, gate_failed: true, location_matched: true },
      { expected: { gate: 'gouge', window }, gate_failed: true, location_matched: false },
      { expected: { gate: 'collisions', window }, gate_failed: false, location_matched: false },
    ],
  });
  assert.deepEqual(proof, [
    { gate: 'validation', window, status: 'matched', location: matched },
    { gate: 'gouge', window, status: 'witness_mismatch', location: mismatch },
    { gate: 'collisions', window, status: 'missed', location: null },
  ]);
});

const id = 'coupon/pocket-box/flat6';

test('live URLs preserve the slash-separated case ID as one route parameter', () => {
  const source = dataSource(`http://localhost:8792/lab/#${id}`);
  const path = 'http://localhost:8792/api/lab/cases';
  assert.equal(source.live, true);
  assert.equal(source.index, path);
  assert.equal(source.detail(id), path + '/coupon%2Fpocket-box%2Fflat6');
  assert.equal(source.report(id, 'full'), source.detail(id) + '/report?tier=full');
  assert.equal(source.volume(id, 'fast'), source.detail(id) + '/volume?tier=fast');
});

test('static URLs accept relative and absolute directories, including query strings', () => {
  const relative = dataSource('https://example.com/site/lab/?data=../captures#coupon/pocket-box/flat6');
  assert.equal(relative.live, false);
  assert.equal(relative.index, 'https://example.com/site/captures/index.json');
  assert.equal(relative.detail(id), 'https://example.com/site/captures/cases/coupon/pocket-box/flat6/case.json');
  assert.equal(relative.report(id, 'full'), 'https://example.com/site/captures/cases/coupon/pocket-box/flat6/report.json');
  const absolute = dataSource('https://example.com/lab/?data=' + encodeURIComponent('https://static.example.net/run/?v=1'));
  assert.equal(absolute.volume(id, 'fast'), 'https://static.example.net/run/cases/coupon/pocket-box/flat6/volume.bin?v=1');
  assert.equal(caseHash(id), '#' + id);
  assert.equal(caseFromHash('#coupon%2Fpocket-box%2Fflat6'), id);
  assert.equal(caseFromHash(caseHash('group/case with spaces')), 'group/case with spaces');
  assert.equal(caseFromHash('#%ZZ'), '');
});
