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
  setEditing() {}, previewTool() {}, setAxis() {}, emphasize() {}, showPath() {},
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
  const row = {...S.doc.ops.get('first'), readouts:{rotaryIndex:{A:30, B:-45}}};
  opAction(row, 'direction', {value:'angles'});
  await new Promise(setImmediate);
  assert.deepEqual(requests, []);
  opAction(row, 'direction-angle', {axis:'A', value:'60'});
  await new Promise(setImmediate);
  assert.deepEqual(requests, [{kind:'rotary', a:60, b:-45}]);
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
