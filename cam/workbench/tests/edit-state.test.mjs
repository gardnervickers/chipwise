// Exercise the real controllers with an in-memory clock and no WebGL.
import assert from 'node:assert/strict';
import test from 'node:test';
import { Manifest } from '../contracts/manifest.js';
import { buildDocument } from '../contracts/document.js';
import { Timeline } from '../contracts/timeline.js';

globalThis.document = {addEventListener() {}, querySelector() {}};
const {S, setViewport} = await import('../src/app/state.ts');
const {loadIssues, select, setFocus, syncIssues} = await import('../src/app/select.ts');
const {opAction} = await import('../src/app/edits.ts');
const {seek, planning} = await import('../src/app/plan.ts');
const {api} = await import('../src/api.ts');
const view = {
  active:'top', setups:new Map(), setErrors() {}, layers:{}, picking:false, setBodyLook() {}, setSnaps() {}, setPlanes() {}, setLines() {}, setTurn() {},
  setEditing() {}, previewTool() {}, holdTool() {}, setAxis() {}, emphasize() {}, showPath() {},
  activate(id) { this.active = id; },
  setPlayhead(id) { this.active = id; },
};
setViewport(view);
S.manifest = new Manifest({toolpathKinds:[{id:'k', name:'Mill', schema:{fields:[]}}], featureKinds:[], entityKinds:{setup:{label:'Setup', fields:[]}}});
const op = (id) => ({id, kind:'k', name:id, playbackTime:5});
S.jobId = 'test';
S.job = {jobId:'test', rev:3, planRevision:null, planning:true, settings:{}, rotaryAxes:['A', 'B'],
  setups:[{id:'top', ops:[op('first')]}, {id:'bottom', ops:[op('second'), op('copy')]}]};
S.doc = buildDocument(S.manifest, S.job);
S.timeline = Timeline.fromDocument(S.doc, new Map(), {
  preview:{pending:new Set(['second', 'copy']), seconds:() => 5, guess:() => 5},
});

test('a row past the playback fence opens in its own setup and stays there on a rebuild', () => {
  assert.ok(S.timeline.limit < S.timeline.span('second').t0);
  select('second');
  assert.equal(S.current, 'first');
  assert.equal(S.selected, 'second');
  assert.equal(S.anchor.op, 'second');
  assert.equal(view.active, 'bottom');
  seek(0, true, false);
  assert.equal(view.active, 'bottom');
  assert.equal(S.selected, 'second');
  // Scrubbing to the operation already under the clock still follows it.
  seek(0);
  assert.equal(S.selected, 'first');
  assert.equal(view.active, 'top');
});

test('a duplicate opens the copy unless a later row click took precedence', async () => {
  const response = () => ({op:{id:'copy'}, job:{jobId:'test', rev:2}});
  api.duplicateOp = async () => response();
  select('second');
  opAction(S.doc.ops.get('second'), 'duplicate');
  await new Promise(setImmediate);
  assert.equal(S.selected, 'copy');
  assert.equal(S.anchor.op, 'copy');
  opAction(S.doc.ops.get('copy'), 'duplicate');
  select('first');
  await new Promise(setImmediate);
  assert.equal(S.selected, 'first');
  assert.equal(S.fresh, null);
});

test('opening a row in another focused setup keeps the clicked operation', () => {
  setFocus('top');
  select('copy');
  assert.equal(S.selected, 'copy');
  assert.equal(S.focus, 'bottom');
  assert.equal(view.active, 'bottom');
  setFocus(null);
});

test('opening Angles does not replan, editing A preserves B', async () => {
  const requests = [];
  api.axisPreview = async (_id, _op, body) => {
    requests.push(body.orientation);
    return {inTravel:true, ...body};
  };
  api.editOp = async () => ({job:{jobId:'test', rev:2}});
  // An angle is a toolpath edit: here made in a preview already open.
  S.preview = {baseId:'base', baseRev:1, jobId:'test', baseJob:S.job, state:'open', applying:false, steps:0, undone:0, labels:[]};
  const row = {...S.doc.ops.get('first'), readouts:{rotaryIndex:{A:30, B:-45}}};
  opAction(row, 'direction', {value:'angles'});
  await new Promise(setImmediate);
  assert.deepEqual(requests, []);
  opAction(row, 'direction-angle', {axis:'A', value:'60'});
  await new Promise(setImmediate);
  assert.deepEqual(requests, [{kind:'rotary', a:60, b:-45}]);
  S.preview = null;
});

test('a reused plan clears loading and invalidates in-flight issues from the old revision', async () => {
  const old = Promise.withResolvers();
  api.issues = () => old.promise;
  const pending = loadIssues();
  S.job = {...S.job, rev:4, planRevision:2, planning:false};
  S.ready = 4;
  assert.equal(planning(), null);
  S.menu = 'issues';
  api.issues = async () => ({rev:4, issues:[]});
  syncIssues();
  old.resolve({rev:3, issues:[{title:'Stale'}]});
  await pending;
  assert.equal(S.issues.rev, 4);
  assert.deepEqual(S.issues.issues, []);
});

test('Stock after toolpath holds the exact end of each side and its setup across a rebuild', async () => {
  const {StockVolume} = await import('../view/volume.js');
  const {rebuildTimeline, stockAfterSpan} = await import('../src/app/plan.ts');
  S.job = {...S.job, rev:5, planRevision:4, planning:false};
  S.gen = null;
  S.menu = null;
  S.doc = buildDocument(S.manifest, S.job);
  S.sims.clear();
  S.volumes.clear();
  Object.assign(view, {
    setLayer(id, on) { this.layers[id] = on; },
    setHeat(on) { for (const {volume} of this.setups.values()) volume.setHeat(on); },
    reveal() { this.revealed = true; }, undive() {},
    setPlayhead(id, t) { this.active = id; this.setups.get(id).volume.setTime(t); },
  });
  for (const setup of S.doc.setups) {
    const ops = setup.ops.map(({id}, i) => ({id, t0:i * 5, t1:i * 5 + 5}));
    const timeline = {ops, count:ops.length, total:ops.length * 5, t0:ops.map(x => x.t0), t1:ops.map(x => x.t1)};
    const volume = Object.assign(new StockVolume(), {timeline, pitch:{x:1,y:1,z:1},
      removal:[1, 3, 65535], classification:[0,0,0], timeScale:.5});
    S.sims.set(setup.id, {timeline, rev:5});
    S.volumes.set(setup.id, volume);
    view.setups.set(setup.id, {volume});
  }
  rebuildTimeline();
  S.playing = true;
  view.layers.stock = false;
  for (const id of ['first','second','copy']) {
    const setup = S.doc.opSetup.get(id);
    const volume = S.volumes.get(setup);
    opAction(S.doc.ops.get(id), 'stock-after');
    rebuildTimeline();
    assert.equal(S.playing, false);
    assert.equal(S.current, id);
    assert.equal(S.selected, id);
    assert.equal(view.active, setup);
    assert.equal(view.layers.stock && view.revealed && volume.heat, true);
    assert.equal(volume.time, id === 'copy' ? 10 : 5);
    assert.equal(volume.stockAt(0), false);
    assert.equal(volume.stockAt(1), id !== 'copy');
    assert.equal(volume.stockAt(2), true);
  }
  seek(5);
  assert.equal(S.current, 'second', 'ordinary scrubbing follows the next toolpath');
  S.sims.get('top').rev--;
  assert.equal(stockAfterSpan('first'), null);
  S.volumes.delete('bottom');
  assert.equal(stockAfterSpan('second'), null);
});
