// Operation inspection follows the same setup and tool-change clocks as
// an ordinary scrub. The labelled cuts below belong to the second setup.
import assert from 'node:assert/strict';
import test from 'node:test';

globalThis.document ??= {addEventListener() {}, querySelector() { return null; }, visibilityState:'hidden'};
globalThis.location ??= {origin:'http://127.0.0.1/'};
const { Timeline } = await import('../contracts/timeline.js');
const { S, jobState, setViewport } = await import('../src/app/state.ts');
const { inspectScope, onTick, scoped, scopeStrip, scrubTo, setScope, togglePlay } = await import('../src/app/plan.ts');
const { bars, opClock } = await import('../src/lib/scope.ts');

// Job time 30 = 12 seconds in the first setup, 7 in the second,
// then an 11 second tool change. Setup time 7. Operation time 0.
function start(segments) {
  Object.assign(S, jobState('inspect'), {speed:1, outlined:'back'});
  const setups = [
    {id:'front', ops:[{id:'first', playbackTime:12}]},
    {id:'back', ops:[{id:'prep'}, {id:'finish', timeBreakdown:{toolChange:11}}, {id:'next'}]},
  ];
  const end = 7 + segments.at(-1)[1];
  const moves = ['rapid', 'ramp', 'cut', 'link', 'retract'];
  const sim = {
    ops:[{id:'prep', t0:0, t1:7}, {id:'finish', t0:7, t1:end}, {id:'next', t0:end, t1:end + 1}],
    total:end + 1, count:segments.length + 2, moves,
    op:[0, ...segments.map(() => 1), 2],
    move:[2, ...segments.map(s => moves.indexOf(s[2])), 2],
    t0:[0, ...segments.map(s => 7 + s[0]), end],
    t1:[7, ...segments.map(s => 7 + s[1]), end + 1],
  };
  S.doc = {setups, ops:new Map(setups.flatMap(s => s.ops.map(o => [o.id, o]))),
    opSetup:new Map(setups.flatMap(s => s.ops.map(o => [o.id, s.id])))};
  S.timeline = Timeline.fromDocument(S.doc, new Map([['back', {timeline:sim}]]));
  const shown = [];
  setViewport({active:'back', reveal() {}, undive() {}, setPlayhead(...args) { shown.push(args); }});
  scrubTo(30);
  setScope(true);
  assert.equal(scoped()?.op, 'finish');
  return shown;
}

test('a short arrival on a 2m53s operation gets a full-resolution strip, Fit keeps playback in place', () => {
  const shown = start([[0, 1, 'rapid'], [1, 2, 'ramp'], [2, 172, 'cut'], [172, 173, 'retract']]);
  scrubTo(110);
  togglePlay();
  inspectScope('entry');
  assert.equal(S.playing, false);
  assert.equal(S.t, 32);
  assert.deepEqual(shown.at(-1), ['back', 9, 'finish']);
  assert.deepEqual(S.scopeView, [0, 5]);
  assert.deepEqual(bars(scopeStrip(scoped()).runs, ...S.scopeView, 800).map(b => b.x1), [160, 320, 800]);
  togglePlay();
  onTick(.025);
  assert.equal(opClock(S.t - 30, 173, true), '0:02.025 / 2:53.000');
  const before = shown.length;
  inspectScope('fit');
  assert.equal(S.scopeView, null);
  assert.equal(S.playing, true);
  assert.equal(shown.length, before);
  inspectScope('exit');
  assert.deepEqual(S.scopeView, [168, 173]);
  assert.deepEqual(shown.at(-1), ['back', 179, 'finish']);
  togglePlay();
  onTick(10);
  assert.deepEqual(shown.at(-1), ['back', 180, 'finish'], 'exact endpoint belongs to finish');
});

test('long approach, dwell, split cutting and late rapid frame the actual Cutting labels', () => {
  const shown = start([[0, 17, 'rapid'], [17, 26, 'ramp'], [31, 35, 'cut'], [35, 60, 'link'],
    [60, 63, 'cut'], [63, 74, 'retract'], [74, 97, 'rapid']]);
  inspectScope('entry');
  assert.deepEqual(S.scopeView, [28.5, 33.5]);
  assert.deepEqual(shown.at(-1), ['back', 38, 'finish']);
  inspectScope('exit');
  assert.deepEqual(S.scopeView, [60.5, 65.5]);
  assert.equal(S.t, 93);
  assert.deepEqual(shown.at(-1), ['back', 70, 'finish']);
});

test('untyped feeds and rapids use just the ends, waiting and whole-job clocks ignore the shortcuts', () => {
  const shown = start([[0, .25, 'rapid'], [.25, 1, null]]);
  assert.equal(scopeStrip(scoped()).cuts, null);
  inspectScope('entry');
  assert.deepEqual(S.scopeView, [0, .5]);
  inspectScope('exit');
  assert.deepEqual(S.scopeView, [.5, 1]);
  assert.equal(S.t, 31);
  assert.deepEqual(shown.at(-1), ['back', 8, 'finish']);
  scoped().pending = true;
  const before = shown.length;
  inspectScope('entry');
  assert.equal(shown.length, before);
  setScope(false);
  inspectScope('entry');
  assert.equal(S.scopeView, null);
  assert.equal(S.t, 31);
});

test('a path shorter than the zoom limit shows its whole extent and seeks to the chosen transition', () => {
  start([[0, .002, 'rapid'], [.002, .006, 'cut'], [.006, .008, 'retract']]);
  inspectScope('entry');
  assert.equal(S.scopeView, null);
  assert.equal(opClock(S.t - 30, .008), '0.002 / 0.008 s');
  inspectScope('exit');
  assert.equal(opClock(S.t - 30, .008), '0.006 / 0.008 s');
});
