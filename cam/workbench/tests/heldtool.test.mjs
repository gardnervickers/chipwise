// The tool held at the first cut of the toolpath whose Tool tab is open
// follows the open toolpath as playback moves it; held at a later toolpath,
// it would stand still while the stock before it is cut.
import assert from 'node:assert/strict';
import test from 'node:test';

globalThis.document ??= {addEventListener() {}, querySelector() { return null; }, visibilityState:'hidden'};
globalThis.location ??= {origin:'http://127.0.0.1/'};
const { S, setViewport } = await import('../src/app/state.ts');
const { scrubTo, seek, togglePlay } = await import('../src/app/plan.ts');
const { select, deselect } = await import('../src/app/select.ts');
const { openTab, toolChosen } = await import('../src/app/inspect.ts');

// One setup of two toolpaths, `face` then `finish`, each with a Tool tab;
// `finish` is open on it and nothing plays. Every controller test starts here.
function twoToolpaths() {
  const spans = [{op:'face', setup:'top', t0:0, t1:10}, {op:'finish', setup:'top', t0:10, t1:20}];
  const tool = {key:'toolId', step:'tool', core:true, editable:true, widget:'tool'};
  Object.assign(S, {
    manifest:{kind:() => ({}), fields:() => [tool], operationRoute:[{id:'tool'}]},
    doc:{opSetup:new Map(spans.map(s => [s.op, s.setup])), ops:new Map([['face', {id:'face', kind:'facing', n:1, name:'Face stock'}], ['finish', {id:'finish', kind:'flat_finish', n:2, name:'Finish'}]])},
    job:{setups:[{id:'top', ops:[{id:'face'}, {id:'finish'}]}]},
    timeline:{total:20, limit:20, fence:null, spans, span:(op) => spans.find((s) => s.op === op),
      at:(t) => { const span = spans.find((s) => t < s.t1) ?? spans.at(-1); return {span, setup:span.setup, local:t}; }},
    panel:null, adding:null, sel:null, outlined:'top', selected:'finish', current:'finish', ostep:{op:'finish', open:'tool'},
    playing:false, pausedAt:null, anchor:null, t:0,
  });
}

test('playback moves the held tool to the toolpath it opens', () => {
  const previews = [];
  const planes = [];
  setViewport({setPlanes(value) { planes.push(value); }, setTurn() {},
    active:'top', motion:null, setPlayhead() {}, showPath() {}, previewTool(target) { previews.push(target); }});
  twoToolpaths();
  seek(2);
  assert.deepEqual(planes.at(-1), []);
  assert.equal(S.selected, 'face');
  assert.deepEqual(previews.at(-1), {setup:'top', op:'face'});
});

// A viewport that records what the controllers ask of it; anything else is a no-op.
function recorder() {
  const calls = [];
  const known = {active:'top', motion:null, picking:false, layers:{}, setups:new Map(), pinned:null, revealed:false,
    previewTool(target, selected) { calls.push(['preview', target, selected]); }, holdTool() { calls.push(['hold']); },
    setPlayhead(id, t) { calls.push(['playhead', t]); }, activate(id) { this.active = id; }};
  return {calls, view:new Proxy(known, {get:(o, key) => key in o ? o[key] : () => {}})};
}

test('closing the operation restores the overview, switching away from Tool keeps the same path', () => {
  const {calls, view} = recorder();
  setViewport(view);
  twoToolpaths();
  S.manifest.operationRoute.push({id:'geometry', targets:true});
  select('finish');
  openTab('geometry');
  assert.deepEqual(calls.findLast(([k]) => k === 'preview'), ['preview', null, 'finish']);
  deselect();
  assert.deepEqual(calls.findLast(([k]) => k === 'preview'), ['preview', null, null]);
});

test('following playback, scrubbing and pausing never hold the tool; opening a toolpath does', () => {
  const {calls, view} = recorder();
  setViewport(view);
  twoToolpaths();
  S.playing = true;
  seek(2);
  scrubTo(12);
  togglePlay();
  togglePlay();
  assert.equal(calls.filter(([k]) => k === 'hold').length, 0);
  // Clicked again, even the toolpath already open, after a pause.
  assert.equal(S.playing, false);
  calls.length = 0;
  select('finish');
  assert.deepEqual(calls.map(([k]) => k).filter((k) => k !== 'preview'), ['playhead', 'hold']);
  assert.equal(calls.find(([k]) => k === 'playhead')[1], 10);
  // The hold comes after the preview it holds.
  assert.equal(calls.at(-1)[0], 'hold');
  assert.deepEqual(calls.findLast(([k]) => k === 'preview')[1], {setup:'top', op:'finish'});
});

test('the Tool tab or a tool chosen holds only while paused', () => {
  const {calls, view} = recorder();
  setViewport(view);
  twoToolpaths();
  Object.assign(S, {ostep:{op:'finish', open:'geometry'}, playing:true});
  openTab('tool');
  toolChosen();
  assert.equal(calls.filter(([k]) => k === 'hold').length, 0);
  assert.deepEqual(calls.findLast(([k]) => k === 'preview')[1], {setup:'top', op:'finish'});
  S.playing = false;
  openTab('tool');
  assert.equal(calls.at(-1)[0], 'hold');
  calls.length = 0;
  toolChosen();
  assert.deepEqual(calls.map(([k]) => k), ['hold']);
  // A toolpath not open has nothing to hold.
  S.selected = null;
  calls.length = 0;
  openTab('tool');
  toolChosen();
  assert.deepEqual(calls, []);
});

// The viewport itself, without a renderer: a held tool stands at the open
// toolpath's first cut only until playback or a scrub; from then the tool,
// its pose and its motion are the machine's at the playhead.
const { Viewport } = await import('../view/viewport.js');
const { buildTimeline } = await import('../sim.js');
const THREE = await import('three');

const identity = [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1];
const MOVES = ['cut', 'link', 'rapid', 'plunge'];
// Op `a` cuts with T1; op `b` reaches its first cut with T2 by a link, a
// rapid down and a plunge. `gap` is the tool change's time between them.
function twoOps(gap) {
  const segs = [
    {t0:0, t1:2, from:[0,0,0], to:[20,0,0], kind:1, op:0, tool:0, move:'cut'},
    {t0:2+gap, t1:4+gap, from:[10,40,12], to:[50,10,12], kind:0, op:1, tool:1, move:'link'},
    {t0:4+gap, t1:5+gap, from:[50,10,12], to:[50,10,2], kind:0, op:1, tool:1, move:'rapid'},
    {t0:5+gap, t1:6+gap, from:[50,10,2], to:[50,10,-8], kind:1, op:1, tool:1, move:'plunge'},
    {t0:6+gap, t1:8+gap, from:[50,10,-8], to:[70,10,-8], kind:1, op:1, tool:1, move:'cut'},
  ];
  const column = (name) => segs.map((s) => s[name]);
  return {segs, timeline:buildTimeline({
    total:8+gap, joints:['x','y','z'], kinematics:{kind:'xyz', workFromPart:identity, rotary:[]},
    tools:[{id:'T1'}, {id:'T2'}], problems:[], ops:[{id:'a'}, {id:'b'}],
    segments:{count:segs.length, arc:{index:[], center:[], normal:[], sweep:[]},
      t0:column('t0'), t1:column('t1'), kind:column('kind'), op:column('op'), tool:column('tool'), line:segs.map(() => 1),
      from:segs.flatMap((s) => s.from), to:segs.flatMap((s) => s.to),
      move:segs.map((s) => MOVES.indexOf(s.move)), moves:MOVES, feed:segs.map(() => 500), rpm:segs.map(() => 8000)},
  })};
}

// Where the machine is at t, from the moves alone: along the move under
// way, or at the end of the last one during a tool change.
function machineAt(segs, t) {
  const s = segs.findLast((x) => x.t0 <= t) ?? segs[0];
  const f = Math.min(1, (t - s.t0)/(s.t1 - s.t0));
  return {tip:s.from.map((v, i) => v + (s.to[i] - v)*f), tool:['T1', 'T2'][s.tool], move:t <= s.t1 ? s.move : null};
}

function bareViewport(timeline) {
  const view = Object.create(Viewport.prototype);
  Object.assign(view, {work:new THREE.Group(), fixtures:new THREE.Group(), stage:new THREE.Group(), tool:new THREE.Group(),
    head:new THREE.Object3D(), setups:new Map(), layers:{stock:true, paths:true, fixtures:true}, view:'part', pose:{tip:[0,0,0], axis:[0,0,1]}});
  view.work.matrixAutoUpdate = false;
  view.showTool = (tool) => { view.toolKey = tool ? tool.id : ''; };
  view.setup('top');
  view.active = 'top';
  view.setTimeline('top', timeline);
  return view;
}

const near = (a, b) => a.every((v, i) => Math.abs(v - b[i]) < 1e-9);
// The tool, its tip and its motion are the machine's at t.
function live(view, segs, t) {
  view.setPlayhead('top', t, null);
  const want = machineAt(segs, t);
  assert.ok(near(view.pose.tip, want.tip), `tip at ${t}: ${view.pose.tip} not ${want.tip}`);
  assert.equal(view.toolKey, want.tool, `tool at ${t}`);
  assert.equal(view.motion?.move ?? null, want.move, `motion at ${t}`);
}
// The tool stands at b's first cut, the plunge's start, and nothing moves.
function held(view, t) {
  view.setPlayhead('top', t, null);
  assert.ok(near(view.pose.tip, [50, 10, 2]), `held tip at ${t}: ${view.pose.tip}`);
  assert.equal(view.toolKey, 'T2');
  assert.equal(view.motion, null);
}

for (const gap of [0, 1.5]) {
  test(`playback shows the machine before a toolpath's first cut, its Tool tab open or not (tool change ${gap} s)`, () => {
    const {segs, timeline} = twoOps(gap);
    const view = bareViewport(timeline);
    // Playing through `a` with its Tool tab open; playback opens `b`, and
    // its Tool tab is opened while playing: nothing holds it.
    view.previewTool({setup:'top', op:'a'});
    for (const t of [1, 2, 2 + gap/2]) live(view, segs, t);
    view.previewTool({setup:'top', op:'b'});
    for (const t of [2 + gap + .1, 3 + gap, 4.5 + gap, 5 + gap, 5.5 + gap]) live(view, segs, t);
    // The clock laid out again while playing keeps it so.
    view.setTimeline('top', timeline);
    live(view, segs, 3.2 + gap);
    // A hold made while paused lets go as soon as the playhead moves, with
    // or without a reveal: a replan playing on, a jump to a collision.
    view.setPlayhead('top', 2 + gap, null);
    view.holdTool();
    held(view, 2 + gap);
    for (const t of [2.2 + gap, 2 + gap, 4.5 + gap]) live(view, segs, t);
    view.holdTool();
    held(view, 4.5 + gap);
    view.reveal();
    live(view, segs, 4.5 + gap);
  });

  test(`a toolpath opened while paused, even again, holds its tool at the first cut (tool change ${gap} s)`, () => {
    const {segs, timeline} = twoOps(gap);
    const view = bareViewport(timeline);
    const t0 = 2 + gap;
    // Opened: the playhead goes to its start, its Tool tab shows, and the tool is held.
    view.setPlayhead('top', t0, null);
    view.previewTool({setup:'top', op:'b'});
    view.holdTool();
    held(view, t0);
    // Laid out again or synced again at the same time, it stays held.
    view.setTimeline('top', timeline);
    held(view, t0);
    view.previewTool({setup:'top', op:'b'});
    held(view, t0);
    // Played, then paused: the machine's pose.
    view.reveal();
    for (const t of [t0 + .5, 3.5 + gap]) live(view, segs, t);
    view.reveal();
    live(view, segs, 3.5 + gap);
    // Its row clicked again: back to its start, held again.
    view.setPlayhead('top', t0, null);
    view.previewTool({setup:'top', op:'b'});
    view.holdTool();
    held(view, t0);
    // Another toolpath shown is not held, nor is one shown again without opening it.
    view.previewTool({setup:'top', op:'a'});
    live(view, segs, t0);
    view.previewTool({setup:'top', op:'b'});
    live(view, segs, t0);
    // Nothing previewed, nothing held; past the first cut the playhead has the tool.
    view.previewTool(null);
    view.holdTool();
    assert.equal(view.held, false);
    live(view, segs, t0);
    view.previewTool({setup:'top', op:'b'});
    view.setPlayhead('top', 7 + gap, null);
    view.holdTool();
    live(view, segs, 7 + gap);
  });
}
