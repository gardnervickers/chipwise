// Playback paused at a danger goes on past it when Play is pressed, however
// often the snapshot replaces the document or the clock is laid out again
// meanwhile, and stops at every danger it has not shown.
import assert from 'node:assert/strict';
import test from 'node:test';

globalThis.document ??= {addEventListener() {}, querySelector() { return null; }, visibilityState:'hidden'};
globalThis.location ??= {origin:'http://127.0.0.1/'};
const { S, setViewport } = await import('../src/app/state.ts');
const { collisionStops, onTick, rebuildTimeline, togglePlay } = await import('../src/app/plan.ts');

// One setup: `rough` (10 s) with a holder hit 4 s in, then `finish` (10 s)
// with a shank hit at its start and a rapid at its very end, the job's end.
// Each call is a new snapshot's document: new objects, the same findings,
// installed as the session installs it (`session` false: only the clock
// laid out again sees it). `rough` null: its finding is gone.
function snapshot({planRevision = 3, change = 0, rough = 'Holder hits clamp', session = true} = {}) {
  const ops = [
    {id:'rough', n:1, name:'Rough', playbackTime:10, errors:rough == null ? [] : [{text:rough, t:4}]},
    {id:'finish', n:2, name:'Finish', playbackTime:10, timeBreakdown:{toolChange:change},
      errors:[{text:'Shank hits stock', t:0}, {text:'Rapid into stock', t:10}]},
  ];
  S.job = {rev:planRevision, planRevision, setups:[{id:'top', ops}]};
  S.doc = {setups:[{id:'top', ops}], ops:new Map(ops.map((op) => [op.id, op])), opSetup:new Map(ops.map((op) => [op.id, 'top']))};
  if (session) collisionStops();
}

function start() {
  const known = {active:'top', motion:null, transition:null, setups:new Map(), activate(id) { this.active = id; }};
  setViewport(new Proxy(known, {get:(o, key) => key in o ? o[key] : () => {}}));
  Object.assign(S, {manifest:{kind:() => ({}), fields:() => [], operationRoute:[]}, sims:new Map(), volumes:new Map(),
    gen:null, focus:null, firstPlan:false, fresh:null, panel:null, adding:null, sel:null, selected:null, current:null,
    ostep:null, anchor:null, t:0, playing:false, pausedAt:null, stops:null, hotError:null, speed:1});
  snapshot();
  rebuildTimeline();
}

// Play, then run frames until playback stops.
function play() {
  togglePlay();
  for (let frame = 0; S.playing && frame < 50; frame++) onTick(1);
  assert.equal(S.playing, false, 'playback stopped');
  return S.t;
}

test('Play goes on past the danger shown, through new documents and new clocks, to the job end', () => {
  start();
  assert.equal(play(), 4);
  assert.equal(S.hotError, 'rough:0');
  snapshot();
  assert.equal(play(), 10, 'a new document of the same plan: on to the next danger');
  // The clock laid out again: a tool change before `finish` moves its
  // dangers 0.1 s on, a time the playhead's own place cannot hit exactly.
  snapshot({change:0.1});
  rebuildTimeline();
  assert.equal(S.t, 10 + 0.1, 'the playhead stays on the danger shown');
  assert.equal(S.hotError, 'finish:0');
  snapshot({change:0.1});
  assert.equal(play(), S.timeline.total, 'the danger at the job end stops playback');
  assert.equal(S.hotError, 'finish:1');
  snapshot({change:0.1});
  rebuildTimeline();
  togglePlay();
  assert.equal(S.t, 0, 'Play at the end, the last danger shown, starts over');
  assert.equal(S.playing, true);
});

test('a new plan, or another finding where one was shown, is stopped at again', () => {
  start();
  assert.equal(play(), 4);
  snapshot({planRevision:4});
  rebuildTimeline();
  assert.equal(play(), 4, 'the same words from a new plan');
  snapshot({planRevision:4, rough:'Shank hits clamp'});
  assert.equal(play(), 4, 'another finding at the shown one\'s index');
  snapshot({planRevision:4, rough:'Shank hits clamp'});
  assert.equal(play(), 10);
});

test('a danger shown, gone in one snapshot and back in the next, at the same time, is stopped at again', () => {
  for (const relaid of [true, false]) {
    start();
    assert.equal(play(), 4);
    snapshot({rough:null, session:!relaid});
    if (relaid) rebuildTimeline();
    assert.equal(S.t, 4, 'the playhead stays put');
    assert.equal(S.pausedAt, null, 'nothing shown is left to pass');
    snapshot({session:!relaid});
    if (relaid) rebuildTimeline();
    assert.equal(play(), 4, relaid ? 'with the clock laid out again' : 'with the document only replaced');
    assert.equal(S.hotError, 'rough:0');
    snapshot();
    assert.equal(play(), 10, 'shown again, it is passed again');
  }
});
