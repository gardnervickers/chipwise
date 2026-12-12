// One toolpath played alone: the clock stays on it, stops exactly at its
// end whatever starts at the same instant, starts it again from the stock
// before it, and hands back to the whole job at the same place without
// skipping or repeating a danger. The strip, ruler and zoom are checked on
// hand-made moves, short and dense.
import assert from 'node:assert/strict';
import test from 'node:test';

globalThis.document ??= {addEventListener() {}, querySelector() { return null; }, visibilityState:'hidden'};
globalThis.location ??= {origin:'http://127.0.0.1/'};
const { S, clockSig, jobState, setViewport } = await import('../src/app/state.ts');
const { onTick, rebuildTimeline, scoped, scopable, seek, setScope, scrubTo, togglePlay } = await import('../src/app/plan.ts');
const { select } = await import('../src/app/select.ts');
const { bars, following, opClock, panned, ruler, runAt, runsOf, stamp, within, zoomed, MIN_VIEW } = await import('../src/lib/scope.ts');

// Two setups. `top`: `a` then `b`, 10 s each with the same tool, so `b`
// starts the instant `a` ends; `bottom`: `c`, 5 s, starting the instant
// `b` ends. Job clock: a [0,10], b [10,20], c [20,25]. `errors` adds
// findings on a toolpath at its own times. Each setup in `simulated` has
// its simulation (one cutting move per toolpath); the others have only
// the snapshot's times.
function snapshot({errors = {}, change = 0, drop = null, off = null, simulated = ['top', 'bottom']} = {}) {
  const op = (id, n, playbackTime, setup) => ({id, n, name:id.toUpperCase(), playbackTime, setup, enabled:id !== off,
    timeBreakdown:id === 'b' ? {toolChange:change} : {}, errors:(errors[id] ?? []).map((t, i) => ({text:`${id} ${i}`, t}))});
  const all = [op('a', 1, 10, 'top'), op('b', 2, 10, 'top'), op('c', 3, 5, 'bottom')].filter((o) => o.id !== drop);
  const setups = ['top', 'bottom'].map((id) => ({id, ops:all.filter((o) => o.setup === id),
    entity:{id:`setup:${id}`, type:'setup'}, fixture:{id:`fixture:${id}`, type:'fixture'}}));
  S.job = {rev:3, planRevision:3, setups};
  S.doc = {setups, ops:new Map(all.map((o) => [o.id, o])), opSetup:new Map(all.map((o) => [o.id, o.setup]))};
  S.sims.clear();
  for (const setup of setups) {
    if (!simulated.includes(setup.id)) continue;
    let t = 0;
    const ops = setup.ops.filter((o) => o.enabled).map((o) => ({id:o.id, t0:t, t1:t += o.playbackTime}));
    S.sims.set(setup.id, {rev:3, timeline:simOf(ops, ops.map((o, k) => [k, o.t0, o.t1, 'cut']))});
  }
}

let shown, activated, known;
const viewport = () => known;
function start(opts) {
  shown = []; activated = 0;
  known = {active:'top', motion:null, transition:null, setups:new Map(), pinned:null,
    activate(id) { this.active = id; activated++; },
    setPlayhead(id, t, op) { if (this.pinned && this.pinned !== id) return; this.active = id; shown.push([id, t, op]); }};
  setViewport(new Proxy(known, {get:(o, key) => key in o ? o[key] : () => {}}));
  Object.assign(S, jobState('job'), {manifest:{kind:() => ({}), fields:() => [], operationRoute:[], library:() => []}, firstPlan:false, speed:1});
  snapshot(opts);
  rebuildTimeline();
}

const last = () => shown.at(-1);
function play() {
  togglePlay();
  for (let frame = 0; S.playing && frame < 100; frame++) onTick(.5);
  assert.equal(S.playing, false, 'playback stopped');
  return S.t;
}

test('entering keeps the instant, the setup, the selection and the camera', () => {
  start();
  S.selected = 'a';
  seek(13, false, false);
  const before = shown.length;
  setScope(true);
  assert.equal(S.scope, 'b');
  assert.equal(S.t, 13);
  assert.equal(S.selected, 'a');
  assert.equal(activated, 0);
  assert.deepEqual(shown.slice(before), [['top', 13, 'b']]);
});

test('each end stops exactly on its toolpath done, and Play starts it over from the stock before it', () => {
  // A same-tool boundary, a setup boundary and the job's end.
  for (const [op, t0, t1, setup] of [['a', 0, 10, 'top'], ['b', 10, 20, 'top'], ['c', 20, 25, 'bottom']]) {
    start();
    seek(t0 + 1);
    setScope(true);
    assert.equal(S.scope, op);
    assert.equal(play(), t1, `${op} stops at its end`);
    const local = setup === 'top' ? t1 : t1 - 20;
    assert.deepEqual(last(), [setup, local, op], `${op} shows itself done, not what starts next`);
    assert.equal(S.current, op);
    togglePlay();
    assert.equal(S.t, t0);
    assert.equal(S.playing, true);
    assert.deepEqual(last(), [setup, setup === 'top' ? t0 : 0, op], 'from the stock left before it');
    // Scrubbing and keys stay inside it.
    scrubTo(t1 + 100);
    assert.equal(S.t, t1);
    scrubTo(-5);
    assert.equal(S.t, t0);
  }
});

test('back to the job at the same place; Play goes on through the job', () => {
  start();
  seek(15);
  setScope(true);
  assert.equal(play(), 20);
  setScope(false);
  assert.equal(S.scope, null);
  assert.equal(S.t, 20);
  assert.deepEqual(last(), ['top', 20, 'b'], 'still shows b done');
  assert.equal(play(), 25, 'the job plays on into the next setup');
  assert.ok(shown.some(([id, t, op]) => id === 'bottom' && op === 'c' && t > 0));
});

test('dangers: its own stop it, another at the same instant waits for the job, none twice', () => {
  // b has one at its end (20); c has one at its start, the same instant.
  start({errors:{b:[10], c:[0]}});
  seek(12);
  setScope(true);
  assert.equal(play(), 20);
  assert.equal(S.hotError, 'b:0');
  // Shown, Play at the end starts b over; it stops there again on the next pass.
  togglePlay();
  assert.equal(S.t, 10);
  for (let frame = 0; S.playing && frame < 100; frame++) onTick(.5);
  assert.equal(S.t, 20);
  assert.equal(S.hotError, 'b:0');
  setScope(false);
  assert.equal(play(), 20, 'the job stops at c\'s danger at the same instant');
  assert.equal(S.hotError, 'c:0');
  assert.equal(play(), 25, 'and then neither again');
});

test('opening another toolpath while one plays alone plays that one alone, in any setup', () => {
  for (const focus of [null, 'top']) {
    start();
    if (focus) { S.focus = focus; rebuildTimeline(); }
    seek(15);
    setScope(true);
    S.scopeView = [1, 2];
    select('c');
    assert.equal(S.scope, 'c');
    assert.equal(S.scopeView, null);
    assert.equal(S.focus, focus && 'bottom', 'a setup worked in follows too');
    assert.equal(scoped()?.op, 'c');
    assert.equal(S.t, S.timeline.span('c').t0);
  }
  start();
  seek(15);
  select('a');
  assert.equal(S.scope, null, 'the whole job stays the whole job');
});

test('only a toolpath its setup has simulated can play alone', () => {
  // `bottom` has only the snapshot's times for `c`: a clock, not a replay.
  start({simulated:['top']});
  seek(22);
  assert.equal(S.current, 'c');
  assert.equal(scopable(), false);
  setScope(true);
  assert.equal(S.scope, null);
  seek(12);
  assert.equal(scopable(), true);
  // Opening `c` while `b` plays alone plays the whole job from `c`.
  setScope(true);
  select('c');
  assert.equal(S.scope, null);
  assert.equal(S.t, 20);
  // A switched-off toolpath has no time at all.
  start({off:'a'});
  seek(15);
  setScope(true);
  select('a');
  assert.equal(S.scope, null);
});

test('only the simulation the clock plays counts: one it set aside never does, an unchanged prefix does, a newer one plays', async () => {
  const { simFor } = await import('../src/app/plan.ts');
  for (const entered of [false, true]) {
    start();
    seek(2);
    if (entered) setScope(true);
    const old = S.sims.get('top').timeline;
    // A partial simulation of an older revision, with no plan to show it
    // the same as this one: the clock lays `top` out from the snapshot.
    S.sims.get('top').partial = true;
    S.job.rev++;
    rebuildTimeline();
    assert.equal(S.timeline.setups[0].timeline, undefined);
    assert.equal(scopable(), false);
    assert.equal(simFor(S.timeline.span('a')), null, 'no moves drawn from it');
    if (entered) {
      assert.equal(S.scope, 'a', 'still the toolpath played, waiting');
      assert.equal(scoped(), null);
      togglePlay();
      assert.equal(S.playing, false);
    } else {
      setScope(true);
      assert.equal(S.scope, null);
    }
    // The newer simulation arrives.
    const fresh = simOf([{id:'a', t0:0, t1:10}, {id:'b', t0:10, t1:20}], [[0, 0, 4, 'rapid'], [0, 4, 10, 'cut'], [1, 10, 20, 'cut']]);
    S.sims.set('top', {rev:S.job.rev, timeline:fresh});
    rebuildTimeline();
    if (!entered) setScope(true);
    assert.equal(scoped()?.op, 'a');
    assert.equal(simFor(scoped()), fresh);
    assert.notEqual(simFor(scoped()), old);
    assert.equal(S.t, 2);
  }
  // An older plan's simulation still plays what the new plan left the same
  // (`a`); what changed (`b`) waits behind the fence.
  start();
  const sim = S.sims.get('top');
  sim.cut = {order:['a', 'b', 'c'], prints:new Map([['a', 'A'], ['b', 'B'], ['c', 'C']])};
  S.cut = {order:['a', 'b', 'c'], prints:new Map([['a', 'A'], ['b', 'B2'], ['c', 'C']])};
  S.job.rev++;
  S.sims.get('bottom').rev = S.job.rev;
  rebuildTimeline();
  assert.equal(simFor(S.timeline.span('a')), sim.timeline);
  assert.equal(S.timeline.span('b').pending, true);
  seek(3);
  assert.equal(scopable(), true);
  seek(12);
  assert.ok(S.t < 10 && S.current === 'a', 'the playhead waits before the fence');
  S.current = 'b';
  assert.equal(scopable(), false, 'what changed cannot play alone');
});

test('another setup, its fixture, adding to it or another toolpath\'s finding plays the whole job there', async () => {
  const { openAdder, openPanel, showSetup } = await import('../src/app/select.ts');
  const { showMark } = await import('../src/app/plan.ts');
  const ways = [
    ['setup panel', () => openPanel({kind:'setup', id:'bottom', tab:'wcs'})],
    ['setup row', () => showSetup('bottom')],
    ['fixture', () => select('fixture:bottom')],
    ['adding', () => openAdder('bottom')],
    ['finding', () => showMark('c:0')],
  ];
  for (const [name, go] of ways) {
    start({errors:{c:[1]}});
    seek(15);
    setScope(true);
    assert.equal(play(), 20);
    go();
    assert.equal(S.scope, null, name);
    assert.equal(viewport().active, 'bottom', name);
    assert.ok(S.t >= 20 && S.t <= 21, `${name}: ${S.t}`);
    // Play now runs the job on, not b over again.
    togglePlay();
    onTick(.5);
    assert.ok(S.t > 20, name);
  }
  // Its own setup keeps it.
  for (const go of [() => showSetup('top'), () => openAdder('top')]) {
    start();
    seek(15);
    setScope(true);
    go();
    assert.equal(S.scope, 'b');
  }
});

test('a danger of the toolpath before, at this one\'s start, does not hold it', () => {
  start({errors:{a:[10]}});
  seek(10);
  setScope(true);
  assert.equal(S.scope, 'b', 'at a\'s end in the job the playhead is on b');
  assert.equal(play(), 20);
  assert.equal(S.hotError, null);
});

test('a new clock keeps the toolpath and its place; gone, off or out of the setup worked in, the job plays', () => {
  start();
  seek(15);
  setScope(true);
  snapshot({change:2});
  rebuildTimeline();
  assert.equal(S.scope, 'b');
  assert.deepEqual([S.timeline.span('b').t0, S.t], [12, 17], 'the same way through b');
  for (const [opts, focus] of [[{drop:'b'}, null], [{off:'b'}, null], [{}, 'bottom']]) {
    start();
    seek(15);
    setScope(true);
    snapshot(opts);
    S.focus = focus;
    rebuildTimeline();
    assert.equal(S.scope, null, JSON.stringify({opts, focus}));
    assert.equal(scoped(), null);
  }
  // A new job starts on the whole job.
  start();
  seek(3);
  setScope(true);
  Object.assign(S, jobState('other'));
  assert.equal(S.scope, null);
});

test('a toolpath still being made waits, then plays alone again', () => {
  start();
  seek(15);
  setScope(true);
  // b made again: its time is a guess behind the fence until it is made.
  const setups = new Map(['top', 'bottom'].map((id) => [id, {paths:{seconds:() => 10, setTimes() {}}}]));
  const vp = {active:'top', motion:null, transition:null, setups, activate() {}, setPlayhead() {}};
  setViewport(new Proxy(vp, {get:(o, key) => key in o ? o[key] : () => {}}));
  S.gen = {rev:4, paths:new Map([['a', {}], ['c', {}]]), placed:new Set(), prints:new Map(), guess:new Map([['b', 10]]), scale:new Map()};
  rebuildTimeline();
  assert.equal(S.timeline.span('b').pending, true);
  assert.equal(S.scope, 'b', 'still the toolpath played');
  assert.equal(scoped(), null);
  assert.equal(S.current, 'b');
  assert.equal(scopable(), false, 'nor can it be chosen');
  togglePlay();
  assert.equal(S.playing, false, 'nothing to play until b is made');
  S.gen = null;
  rebuildTimeline();
  assert.equal(scoped()?.op, 'b');
  assert.ok(S.t >= 10 && S.t <= 20);
});

// A setup simulation of `ops` ({id, t0, t1}) made of `segments`
// ([op index, t0, t1, move]); by default `a` [0,4] then `b` [4,6].
function sim(segments) {
  return simOf([{id:'a', t0:0, t1:4}, {id:'b', t0:4, t1:6}], segments);
}
function simOf(ops, segments) {
  const moves = ['rapid', 'cut', 'link', 'plunge'];
  return {ops, moves, total:ops.at(-1)?.t1 ?? 0, count:segments.length, problems:[],
    op:Int32Array.from(segments.map((s) => s[0])), t0:Float64Array.from(segments.map((s) => s[1])), t1:Float64Array.from(segments.map((s) => s[2])),
    move:Int8Array.from(segments.map((s) => moves.indexOf(s[3]))), feed:new Float64Array(segments.length).fill(500), actual:null, rpm:new Float64Array(segments.length).fill(9000)};
}
const SEGMENTS = [[0, 0, 1, 'rapid'], [0, 1, 2, 'cut'], [0, 2, 3, 'cut'], [0, 3, 3.5, 'link'], [0, 3.5, 4, 'cut'], [1, 4, 5, 'plunge'], [1, 5, 6, 'cut']];

test('the move at a toolpath\'s end is its own last move: the view is told whose instant it is', () => {
  start();
  const timeline = sim(SEGMENTS);
  S.sims.set('top', {timeline, rev:3});
  rebuildTimeline();
  // The view's contract: the move at setup time t on the toolpath it is
  // given, its last at its end and its first at its start.
  const told = [];
  const vp = {active:'top', motion:null, transition:null, setups:new Map(), activate() {},
    setPlayhead(id, t, op) {
      told.push([id, t, op]);
      const k = timeline.ops.findIndex((o) => o.id === op);
      const i = [...timeline.op.keys()].find((j) => timeline.op[j] === k && timeline.t0[j] <= t && t <= timeline.t1[j]);
      this.motion = i == null ? null : {move:timeline.moves[timeline.move[i]], feed:500, actual:500, rpm:9000};
    }};
  setViewport(new Proxy(vp, {get:(o, key) => key in o ? o[key] : () => {}}));
  seek(1);
  setScope(true);
  assert.equal(play(), 4);
  assert.deepEqual(told.at(-1), ['top', 4, 'a']);
  assert.equal(clockSig.value.motion.move, 'cut');
  // The whole job at the same instant plays on: it is b's start.
  setScope(false);
  togglePlay();
  assert.deepEqual(told.at(-1), ['top', 4, 'b']);
  assert.equal(clockSig.value.motion.move, 'plunge');
  assert.deepEqual(runsOf(timeline, 'a', 0), [{t0:0, t1:1, move:'rapid'}, {t0:1, t1:3, move:'cut'}, {t0:3, t1:3.5, move:'link'}, {t0:3.5, t1:4, move:'cut'}]);
  assert.deepEqual(runsOf(timeline, 'b', 4), [{t0:0, t1:1, move:'plunge'}, {t0:1, t1:2, move:'cut'}]);
  assert.deepEqual(runsOf(timeline, 'gone', 0), []);
});

test('the clock places an exact start or end of every toolpath exactly, however the times add up', async () => {
  const { Timeline } = await import('../contracts/timeline.js');
  // Decimal times binary floats cannot hold, tool changes between, and a
  // second setup after them: each toolpath's start on the job clock comes
  // from sums that round.
  for (const [lengths, changes] of [[[0.1, 0.2, 0.3], [0, 0.7, 0.1]], [[1.1, 2.2, 3.3, 0.7], [0.3, 0, 1.9, 0.01]], [[0.07, 13.13], [0, 0]]]) {
    let local = 0;
    const ops = lengths.map((d, k) => ({id:`o${k}`, timeBreakdown:{toolChange:changes[k]}, t0:local, t1:local += d}));
    const first = ops.slice(0, 2), second = ops.slice(2);
    const shift = (list) => { const t = list[0]?.t0 ?? 0; return list.map((o) => ({...o, t0:o.t0 - t, t1:o.t1 - t})); };
    const setups = [{id:'one', ops:first}, {id:'two', ops:shift(second)}];
    const doc = {setups, ops:new Map(ops.map((o) => [o.id, o]))};
    const sims = new Map(setups.map((s) => [s.id, {timeline:{ops:s.ops.map(({id, t0, t1}) => ({id, t0, t1})), total:s.ops.at(-1)?.t1 ?? 0}}]));
    const clock = Timeline.fromDocument(doc, sims);
    for (const span of clock.spans) {
      const start = clock.at(span.t0), end = clock.at(span.t1, span.op);
      assert.equal(start.span.op, span.op, `${span.op} starts on itself`);
      assert.equal(start.local, span.local0, `${span.op} starts exactly at ${span.local0}`);
      assert.equal(end.span.op, span.op);
      assert.equal(end.local, span.local1, `${span.op} ends exactly at ${span.local1}`);
    }
  }
});

test('runs split at gaps and empty moves; the run at a time', () => {
  const timeline = sim([[0, 0, 1, 'cut'], [0, 1.5, 2, 'cut'], [0, 2, 2, 'link'], [0, 2, 3, 'cut'], [1, 4, 6, 'cut']]);
  const runs = runsOf(timeline, 'a', 0);
  assert.deepEqual(runs, [{t0:0, t1:1, move:'cut'}, {t0:1.5, t1:3, move:'cut'}]);
  assert.deepEqual([0, .99, 1.2, 1.5, 2.9, 3].map((t) => runAt(runs, t)), [0, 0, -1, 1, 1, -1]);
});

test('the strip: exact edges when short, bounded and conserved when dense', () => {
  const runs = [{t0:0, t1:1, move:'rapid'}, {t0:1, t1:3, move:'cut'}, {t0:3.5, t1:4, move:'link'}];
  assert.deepEqual(bars(runs, 0, 4, 400), [{x0:0, x1:100, move:'rapid'}, {x0:100, x1:300, move:'cut'}, {x0:350, x1:400, move:'link'}]);
  // Zoomed into the middle, only what is in view, from the window's left.
  assert.deepEqual(bars(runs, 2.5, 3.75, 100), [{x0:0, x1:40, move:'cut'}, {x0:80, x1:100, move:'link'}]);
  // 200 000 alternating moves of 1 ms and 3 ms: each pixel takes the
  // longer-lasting kind, and the work and output stay within the width.
  const dense = [];
  for (let i = 0, t = 0; i < 200000; i++) { const d = i % 2 ? .003 : .001; dense.push({t0:t, t1:t + d, move:i % 2 ? 'cut' : 'link'}); t += d; }
  const end = dense.at(-1).t1, started = performance.now();
  const drawn = bars(dense, 0, end, 640);
  assert.ok(performance.now() - started < 500, 'drawn in well under a frame budget per change');
  assert.deepEqual(drawn, [{x0:0, x1:640, move:'cut'}]);
  // Zoomed to 20 ms, every move shows at its own edges.
  const near = bars(dense, 100, 100.02, 2000);
  assert.ok(near.length >= 9 && near.length <= 11, String(near.length));
  for (const r of near) assert.ok(Math.abs((r.x1 - r.x0) - (r.move === 'cut' ? 300 : 100)) <= 1 || r.x0 === 0 || r.x1 === 2000);
  assert.deepEqual(bars([], 0, 1, 100), []);
  assert.deepEqual(bars(runs, 1, 1, 100), []);
});

test('the ruler: labels clear each other at any width; time reads m:ss, or seconds under a minute', () => {
  for (const [a, b] of [[0, .05], [0, 4.59], [127.5, 143.4], [0, 257.4], [0, 7300]]) {
    for (const width of [180, 640, 1600]) {
      const {step, ticks} = ruler(a, b, width);
      assert.ok(ticks.length >= 1 && ticks.length <= width / 20, `${a}-${b}@${width}: ${ticks.length}`);
      for (let i = 1; i < ticks.length; i++) {
        assert.ok(ticks[i].x - ticks[i - 1].x >= ticks[i].text.length * 6.5 + 14 - 1e-6, 'labels clear');
        assert.ok(Math.abs(ticks[i].t - ticks[i - 1].t - step) < 1e-9);
      }
      assert.ok(ticks[0].t >= a - 1e-9 && ticks.at(-1).t <= b + 1e-9);
    }
  }
  assert.deepEqual(ruler(0, 4.59, 1500).ticks.slice(0, 3).map((t) => t.text), ['0s', '0.2s', '0.4s']);
  // 60 px a second fits "10s" (3 × 6.5 + 14 px) at every second; 30 does not.
  assert.deepEqual(ruler(0, 10, 600).ticks.map((t) => t.text).slice(0, 3), ['0s', '1s', '2s']);
  assert.deepEqual(ruler(0, 10, 300).ticks.map((t) => t.text).slice(0, 3), ['0s', '2s', '4s']);
  assert.ok(ruler(0, 20, 1000).ticks.some((t) => t.text === '10s'), 'whole tens keep their zero');
  assert.equal(ruler(127.5, 143.4, 1500).ticks[0].text, '2:08');
  assert.equal(stamp(134.9, .1), '2:14.9');
  assert.equal(stamp(3725, 1), '1:02:05');
  assert.equal(stamp(.25, .01, false), '0.25s');
  assert.equal(opClock(2.234, 4.59), '2.23 / 4.59 s');
  assert.equal(opClock(134.94, 257.4), '2:14.9 / 4:17.4');
  assert.equal(opClock(9, 4.59), '4.59 / 4.59 s');
});

test('zoom keeps the time under the pointer; pan and play keep the window inside the toolpath', () => {
  const d = 100;
  const v = zoomed(null, d, .25, 40);
  assert.deepEqual(v, [30, 55], 'the focus keeps its place, 40% across');
  assert.deepEqual(zoomed(v, d, 8, 40), null, 'out past the whole toolpath');
  assert.deepEqual(zoomed([0, 10], d, .5, 0), [0, 5], 'at the start edge');
  assert.deepEqual(zoomed([90, 100], d, .5, 100), [95, 100], 'at the end edge');
  const tiny = zoomed([0, 1], d, 1e-6, .5);
  assert.ok(Math.abs(tiny[1] - tiny[0] - MIN_VIEW) < 1e-12, 'never under the finest window');
  // A toolpath shorter than the finest window is shown whole.
  assert.equal(zoomed(null, .004, .5, .002), null);
  assert.deepEqual(panned([30, 55], d, 99), [75, 100]);
  assert.deepEqual(panned([30, 55], d, 0), [0, 25]);
  assert.equal(panned(null, d, 10), null);
  const view = [30, 55];
  assert.equal(following(view, d, 40), view, 'in sight: unchanged');
  assert.deepEqual(following(view, d, 70), [67.5, 92.5]);
  assert.deepEqual(following(view, d, 0), [0, 25], 'played again from the start');
  // A clock laid out again shortens the toolpath: the window stays inside.
  assert.deepEqual(within([80, 95], 50), [35, 50]);
  assert.deepEqual(within([0, 200], 50), [0, 50]);
});
