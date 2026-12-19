// Toolpath edits previewed in place, driven through the real edit, queue
// and transport code against a small in-memory server: a copy of the job
// takes the edits until Apply makes them one change of the job or Discard
// drops them. The server checks If-Match the way the contract states.
import assert from 'node:assert/strict';
import test, { after } from 'node:test';
import { Manifest } from '../contracts/manifest.js';
import { stateOf } from '../contracts/fields.js';
import { typing } from '../src/lib/typing.ts';

globalThis.document = {addEventListener() {}, querySelector() {}};
globalThis.history = {replaceState() {}};
const {S, lensSig, setViewport, toast, toastSig} = await import('../src/app/state.ts');
// The last toast's timer would hold the process open for seconds.
after(() => toast('', false, 0));
const {attach, canRedo, canUndo, chain, enqueue, redo, refresh, saveJob, undo} = await import('../src/app/session.ts');
const {applyPreview, discardPreview, previewEdit} = await import('../src/app/preview.ts');
const {edit, opAction, withPending} = await import('../src/app/edits.ts');
const {click, hover, onPickStep} = await import('../src/app/picking.ts');
const {openTab} = await import('../src/app/inspect.ts');
const {angleInputs, directionIndex, indexA} = await import('../src/app/angle.ts');
const {applyHold} = await import('../src/app/construct.ts');
const {api, previewRefusal, PREVIEW_OPEN} = await import('../src/api.ts');

const view = {
  active:'top', setups:new Map(), tool:{}, layers:{}, picking:false,
  setPicking(on, picker) { this.picking = on; this.activePicker = picker; },
  clearSetups() {}, placeSetup() {}, setPart() {}, setFixtures() {}, layoutMachine() {}, home() {}, setOpen() {}, activate() {},
  setBodyLook() {}, setMarker() {}, showTool() {}, setWorking() {}, setEditing() {}, previewTool() {}, holdTool() {},
  emphasize() {}, setHighlight() {}, setAxis() {}, setErrors() {}, setSnaps() {}, setPlanes() {}, setTurn() {}, setLines() {},
  setPaths() {}, setTimeline() {}, setPlayhead() {}, showPath() {}, putPath() {},
  canvas:{style:{}, getBoundingClientRect:() => ({left:0, top:0})},
  project:([x, y]) => ({x, y}), seen:() => true,
  pick:(x) => x >= 0 ? {face:x} : null,
  undive() {},
};
setViewport(view);
S.manifest = new Manifest({toolpathKinds:[{id:'k', name:'Mill', schema:{fields:[]}}],
  featureKinds:[{id:'edge', address:'edges', generic:true}], entityKinds:{setup:{label:'Setup', fields:[]}}});
Object.assign(api, {
  events:() => ({close() {}}), recent:async () => [], features:async () => [], mesh:async () => null,
  bodies:async () => [], built:async () => [], toolpaths:() => new Promise(() => {}),
});

const STEPOVER = {key:'stepover', label:'Stepover'};
const TOOL = {key:'tool', label:'Tool', widget:'tool'};
const settle = async () => { for (let i = 0; i < 40; i++) await new Promise(setImmediate); };
const clone = (x) => structuredClone(x);

// Jobs by id, each with its undo stack. `hold(key)` stalls the next request
// matching "METHOD /path" until released.
function server(t) {
  const jobs = new Map(), log = [], holds = new Map();
  const planningAxes = new Set();
  let copies = 0;
  const snapshot = (id, rev) => ({jobId:id, rev, planning:false, planRevision:rev, file:{name:'part.step'},
    settings:{machine:{profileId:'mill'}}, readiness:{state:'checking'}, history:{undo:null, redo:null},
    setups:[{id:'top', ops:[
      {id:'rough', name:'Adaptive', kind:'k', toolId:'T7', params:{stepover:1.2}},
      {id:'finish', name:'Parallel', kind:'k', toolId:'T5', params:{stepover:0.4}}]}]});
  const add = (id, rev = 3) => { jobs.set(id, {snap:snapshot(id, rev), past:[], future:[]}); return jobs.get(id); };
  const change = (entry, mutate, label = 'Change') => {
    entry.past.push(entry.snap);
    entry.future = [];
    entry.snap = clone(entry.snap);
    mutate(entry.snap);
    entry.snap.rev++;
    entry.snap.history = {undo:label, redo:null};
    return {job:clone(entry.snap)};
  };
  const op = (snap, id) => snap.setups[0].ops.find((o) => o.id === id);
  const fail = (status, error = 'Conflict') => Response.json({error}, {status});
  async function fetch(url, init = {}) {
    const u = new URL(url), method = init.method ?? 'GET', path = u.pathname;
    const body = typeof init.body === 'string' ? JSON.parse(init.body) : undefined;
    const ifMatch = init.headers?.['If-Match'];
    log.push({method, path, ifMatch, body});
    const held = holds.get(`${method} ${path}`);
    if (held) { holds.delete(`${method} ${path}`); await held.promise; }
    const history = path.match(/^\/api\/(undo|redo)$/);
    if (history) {
      const entry = jobs.get(body.jobId);
      if (!entry) return fail(404, 'No such job');
      if (ifMatch !== String(entry.snap.rev)) return fail(409);
      const [from, to] = history[1] === 'undo' ? [entry.past, entry.future] : [entry.future, entry.past];
      to.push(entry.snap);
      entry.snap = {...clone(from.pop()), rev:entry.snap.rev + 1};
      return Response.json({job:clone(entry.snap)});
    }
    const [, id, tail] = path.match(/^\/api\/jobs\/([^/]+)(.*)$/);
    const entry = jobs.get(decodeURIComponent(id));
    if (!entry) return fail(404, 'No such job');
    if (method === 'GET' && tail === '') return Response.json(clone(entry.snap));
    if (method === 'GET' && tail === '/file') return new Response('{}');
    if (method !== 'GET' && !tail.startsWith('/preview') && ifMatch !== String(entry.snap.rev)) return fail(409);
    if (method === 'POST' && tail === '/preview') {
      if (ifMatch !== String(entry.snap.rev)) return fail(409);
      const copy = `${id}~${++copies}`;
      jobs.set(copy, {snap:{...clone(entry.snap), jobId:copy}, past:[], future:[]});
      return Response.json({jobId:copy, rev:entry.snap.rev, job:jobs.get(copy).snap});
    }
    if (method === 'POST' && tail === '/preview/apply') {
      const copy = jobs.get(body.jobId);
      if (ifMatch !== String(entry.snap.rev) || !copy || copy.snap.rev !== body.rev) return fail(409);
      jobs.delete(body.jobId);
      return Response.json(change(entry, (snap) => { snap.setups = clone(copy.snap.setups); }, 'Preview'));
    }
    if (method === 'DELETE' && tail === '/preview') { jobs.delete(decodeURIComponent(id)); return new Response(null, {status:204}); }
    if (method === 'POST' && tail.endsWith('/axis-preview')) {
      if (planningAxes.delete(id)) return fail(425, 'Still planning');
      const orientation = body.orientation ?? (body.edge
        ? {kind:'tool_axis', axis:[1,0,0], from:{edge:body.edge}}
        : {kind:'tool_axis', axis:[0,1,0], from:{face:body.face}});
      return Response.json({orientation, rev:entry.snap.rev, inTravel:body.face !== 'face-9',
        angles:{A:90}, errorDeg:0.0000061234});
    }
    const opEdit = tail.match(/^\/ops\/([^/]+)$/);
    if (method === 'PATCH' && opEdit) return Response.json(change(entry, (snap) => {
      const o = op(snap, opEdit[1]);
      if (body.toolId) o.toolId = body.toolId;
      if (Object.hasOwn(body, 'orientation')) o.orientation = body.orientation;
      Object.assign(o.params, body.params ?? {});
      for (const key of body.reset ?? []) delete o.params[key];
    }));
    return Response.json(change(entry, () => {}));
  }
  t.mock.method(globalThis, 'fetch', fetch);
  const hold = (key) => { const h = Promise.withResolvers(); holds.set(key, h); return h; };
  const writes = (id) => log.filter((r) => r.method !== 'GET' && (r.path.startsWith(`/api/jobs/${id}/`) || r.body?.jobId === id && !r.path.startsWith('/api/jobs/')));
  return {jobs, log, add, hold, writes, op, planningAxes};
}

async function open(t, rev = 3) {
  const srv = server(t);
  srv.add('job', rev);
  await attach('job');
  await settle();
  return srv;
}
const opOf = (id) => S.doc.ops.get(id);
const target = (id) => ({type:'toolpath', op:opOf(id)});

test('finishing point picks survive the displayed index and support cancel, replace, clear and undo', async (t) => {
  const srv = server(t);
  const base = srv.add('job');
  const setup = base.snap.setups[0];
  setup.frame = {originModel:[28, 3, -11], rotation:[[1,0,0],[0,0,1],[0,-1,0]]};
  const start = {key:'finishStart', label:'Preferred start', pick:'finishPoint', pointRole:'start', type:'compound', step:'linking', core:true, editable:true};
  const end = {...start, key:'finishEnd', label:'Preferred end', pointRole:'end'};
  const manifest = new Manifest({toolpathKinds:[{id:'k', name:'Parallel', schema:{fields:[start, end]}}],
    operationRoute:[{id:'linking', label:'Linking'}]});
  t.mock.method(S.manifest, 'kind', manifest.kind.bind(manifest));
  t.mock.method(S.manifest, 'fields', manifest.fields.bind(manifest));
  const originalRoute = S.manifest.operationRoute;
  S.manifest.operationRoute = manifest.operationRoute;
  t.after(async () => {
    await discardPreview();
    await settle();
    S.manifest.operationRoute = originalRoute;
  });
  const operation = srv.op(base.snap, 'finish');
  operation.orientation = {kind:'rotary', a:90};
  operation.readouts = {selectionFrame:{originModel:[30, 4, -10], rotation:[[0,1,0],[0,0,-1],[-1,0,0]]}};
  const marks = t.mock.method(view, 'setSnaps', () => {});
  t.mock.method(view, 'pick', (x) => x >= 0 ? {face:'face-1', point:{toArray:() => [x, 8, -4]}} : null);
  await attach('job');
  await settle();
  S.selected = 'finish';
  openTab('linking');
  const pick = (field) => opAction(opOf(S.selected), 'value-pick', {key:field.key, pick:field.pick});
  const cancel = () => opAction(opOf('finish'), 'value-pick');
  const at = (x) => ({x, y:1});
  const saved = () => opOf('finish').params;
  assert.equal(view.activePicker ?? null, null);
  pick(start);
  assert.equal(view.activePicker, 'finish/finishStart');
  click(at(-1));
  assert.equal(view.activePicker, 'finish/finishStart');
  assert.equal(S.preview, null);
  hover(at(5));
  assert.equal(lensSig.value.title, 'X 33 · Y 7 · Z -3 mm');
  click(at(5));
  await settle();
  assert.deepEqual(saved().finishStart, {point:[33, 7, -3]});
  assert.equal(view.activePicker, null);
  pick(start);
  hover(at(8));
  cancel();
  assert.equal(lensSig.value, null);
  assert.deepEqual(saved().finishStart, {point:[33, 7, -3]});
  pick(start);
  click(at(8));
  await settle();
  assert.deepEqual(saved().finishStart, {point:[36, 7, -3]});
  pick(end);
  click(at(2));
  await settle();
  assert.deepEqual(saved().finishEnd, {point:[30, 7, -3]});
  const both = marks.mock.calls.findLast(({arguments:[snaps]}) => snaps?.length === 2).arguments[0];
  assert.deepEqual(both.map(({point, kind}) => [point, kind]), [[[8,8,-4], 'faceCentre'], [[2,8,-4], 'edgeMid']]);
  edit(target('finish'), start, null, true);
  await settle();
  assert.equal(saved().finishStart, undefined);
  assert.deepEqual(saved().finishEnd, {point:[30, 7, -3]});
  await undo();
  await settle();
  assert.deepEqual(saved().finishStart, {point:[36, 7, -3]});
  // The unindexed operation has its own preference in the same part frame.
  S.selected = 'rough';
  assert.equal(opOf('rough').orientation, undefined);
  openTab('linking');
  pick(start);
  click(at(4));
  await settle();
  assert.deepEqual(opOf('rough').params.finishStart, {point:[32, 7, -3]});
  assert.deepEqual(saved().finishStart, {point:[36, 7, -3]});
  const writes = srv.writes(S.jobId);
  assert.deepEqual(writes.filter(({method}) => method === 'PATCH').map(({body}) => body), [
    {params:{finishStart:{point:[33, 7, -3]}}},
    {params:{finishStart:{point:[36, 7, -3]}}},
    {params:{finishEnd:{point:[30, 7, -3]}}},
    {reset:['finishStart']},
    {params:{finishStart:{point:[32, 7, -3]}}},
  ]);
});

test('a face direction can be replaced by an edge, flipped, restored, and explicitly cleared', async (t) => {
  const srv = server(t);
  const base = srv.add('job');
  const face = {kind:'tool_axis', axis:[0,0,1], from:{face:'face-1'}};
  const targets = {faces:['face-4']};
  Object.assign(srv.op(base.snap, 'rough'), {orientation:face, targets});
  await attach('job');
  await settle();
  S.selected = 'rough';
  S.cutLive = {op:'rough'};
  S.features.set('top', [{id:'edge-17', kind:'edge', faces:[8], points:[[15,10,0], [35,10,0]]}]);
  const action = (name, args) => opAction(opOf('rough'), name, args);
  const orientation = () => opOf('rough').orientation;
  action('direction-repick');
  assert.equal(S.cutLive, null);
  assert.equal(view.activePicker, 'rough/direction');
  assert.deepEqual(orientation(), face);
  click({x:22, y:11});
  assert.equal(S.orientPick.phase, 'checking');
  await settle();
  const replacement = {kind:'tool_axis', axis:[1,0,0], from:{edge:'edge-17'}};
  assert.deepEqual(orientation(), replacement);
  const job = S.job;
  const stale = {...opOf('rough'), readouts:{rotaryIndex:{A:270}}};
  try {
    S.job = {...job, planning:true};
    assert.equal(indexA(stale), 90, 'the old plan cannot label the replacement edge');
    S.job = {...job, planning:true, rev:job.rev + 1};
    assert.equal(directionIndex(stale), undefined, 'the check is specific to one revision');
    S.job = {...S.job, rotaryAxes:['A', 'C']};
    assert.equal(angleInputs(stale), null, 'a stale pose cannot supply a companion angle');
    assert.deepEqual(angleInputs({...stale, orientation:{kind:'rotary', a:60, c:-15}}), {a:60, c:-15});
    S.job = {...job, planning:false, planRevision:job.rev};
    assert.equal(indexA(stale), 270, 'the published plan owns the actual index');
  } finally {
    S.job = job;
  }
  assert.deepEqual(opOf('rough').targets, targets);
  assert.equal(S.orientPick, null);
  assert.deepEqual(srv.writes(S.jobId).map(({method, ifMatch, body}) => [method, ifMatch, body]), [
    ['POST', '3', {edge:'edge-17'}], ['PATCH', '3', {orientation:replacement}],
  ]);
  assert.deepEqual(srv.op(base.snap, 'rough').orientation, face);

  action('direction-flip');
  await settle();
  const flipped = {...replacement, axis:[-1,0,0]};
  assert.deepEqual(orientation(), flipped);
  action('direction', {value:'angles'});
  action('direction-angle', {axis:'A', value:'20'});
  await settle();
  assert.deepEqual(orientation(), {kind:'rotary', a:20});
  action('direction', {value:'part'});
  await settle();
  assert.deepEqual(orientation(), flipped);
  action('direction', {value:'setup'});
  await settle();
  assert.equal(orientation(), null);
  action('direction', {value:'part'});
  await settle();
  assert.deepEqual(orientation(), flipped);

  action('direction-clear');
  await settle();
  assert.equal(orientation(), null);
  action('direction', {value:'part'});
  assert.equal(S.orientPick.phase, 'ready');
  assert.equal(applyHold().op, 'rough');
  await applyPreview();
  await settle();
  assert.notEqual(S.jobId, 'job', 'Apply keeps a pending pick open');
  action('direction-cancel');
  await applyPreview();
  await settle();
  assert.equal(S.jobId, 'job');
  assert.equal(orientation(), null);
  assert.deepEqual(opOf('rough').targets, targets);
  assert.equal(S.lastAxis.has('rough'), false);
});

test('cancel, an unreachable face, tab change, and stale direction proof preserve the saved direction', async (t) => {
  const srv = server(t);
  const base = srv.add('job');
  const saved = {kind:'tool_axis', axis:[1,0,0], from:{edge:'edge-5'}};
  srv.op(base.snap, 'rough').orientation = saved;
  await attach('job');
  await settle();
  S.selected = 'rough';
  const action = (name) => opAction(opOf('rough'), name);

  action('direction-repick');
  click({x:-1, y:0});
  assert.equal(S.orientPick.phase, 'ready');
  click({x:9, y:0});
  await settle();
  const copy = S.jobId;
  const patches = () => srv.writes(copy).filter((r) => r.method === 'PATCH');
  assert.equal(S.orientPick.phase, 'ready');
  assert.equal(S.preview.steps, 0);
  assert.match(toastSig.value.text, /Out of reach.*0\.00000612° off, at A 90°/);

  const reply = srv.hold(`POST /api/jobs/${copy}/ops/rough/axis-preview`);
  click({x:8, y:0});
  await settle();
  action('direction-cancel');
  assert.equal(view.activePicker, null);
  action('direction-repick');
  reply.resolve();
  await settle();
  assert.equal(S.orientPick.phase, 'ready');
  assert.equal(view.activePicker, 'rough/direction');
  openTab('geometry');
  assert.equal(S.orientPick, null);
  // Mirror mounting the Geometry pane after the tab changes.
  onPickStep(opOf('rough'));
  assert.equal(view.picking, true);
  assert.equal(view.activePicker, null);
  onPickStep(null);
  assert.equal(view.picking, false);
  assert.deepEqual(patches(), []);

  action('direction-repick');
  const patch = srv.hold(`PATCH /api/jobs/${copy}/ops/rough`);
  click({x:8, y:0});
  await settle();
  assert.equal(S.orientPick.phase, 'saving');
  srv.jobs.get(copy).snap.rev++;
  patch.resolve();
  await settle();
  assert.equal(patches()[0].ifMatch, '3');
  assert.deepEqual(opOf('rough').orientation, saved);
  assert.equal(S.preview.steps, 0);
  assert.equal(S.orientPick.phase, 'ready');
  click({x:8, y:0});
  await settle();
  assert.deepEqual(opOf('rough').orientation, {kind:'tool_axis', axis:[0,1,0], from:{face:'face-8'}});
  discardPreview();
  await settle();
  assert.deepEqual(opOf('rough').orientation, saved);
  assert.equal(S.lastAxis.has('rough'), false);
});

test('a direction pick waits for a pending plan and cancelling it stops retries', async (t) => {
  const srv = await open(t);
  S.selected = 'rough';
  const action = (name, args) => opAction(opOf('rough'), name, args);
  srv.planningAxes.add('job~1');
  action('direction', {value:'part'});
  click({x:8, y:0});
  await settle();
  const copy = S.jobId;
  const asks = () => srv.writes(copy).filter((r) => r.path.endsWith('/axis-preview'));
  assert.equal(asks().length, 1);
  assert.equal(S.orientPick.phase, 'checking');
  assert.equal(opOf('rough').orientation, undefined);
  await chain(async () => {});
  assert.equal(asks().length, 2);
  assert.deepEqual(opOf('rough').orientation.from, {face:'face-8'});

  srv.planningAxes.add(copy);
  action('direction-repick');
  click({x:2, y:0});
  await settle();
  assert.equal(asks().length, 3);
  action('direction-cancel');
  await chain(async () => {});
  assert.equal(asks().length, 3);
  assert.equal(S.preview.steps, 1);
  assert.deepEqual(opOf('rough').orientation.from, {face:'face-8'});
  discardPreview();
  await settle();
});

test('the first toolpath edit makes a preview in place; the rest follow it in order and the job takes none', async (t) => {
  const srv = await open(t);
  const base = clone(S.job);
  S.selected = 'finish';
  S.anchor = {op:'finish', t:12, f:0.5};
  S.focus = 'top';
  // Three quick edits: the second and third are made while the copy is being made.
  edit(target('rough'), STEPOVER, 1.0);
  edit(target('rough'), STEPOVER, 1.4);
  edit(target('rough'), TOOL, 'T5');
  assert.equal(withPending(opOf('rough')).toolId, 'T5');
  assert.equal(S.preview.state, 'forking');
  assert.equal(S.jobId, 'job');
  await settle();
  const copy = 'job~1';
  assert.equal(S.jobId, copy);
  assert.deepEqual({...S.preview, baseJob:null}, {baseId:'job', baseRev:3, jobId:copy, baseJob:null, baseCut:null, state:'open',
    applying:false, rejected:0, steps:3, undone:0, labels:['Change Stepover', 'Change Stepover', 'Change Tool']});
  assert.deepEqual(S.preview.baseJob, base);
  const fork = srv.log.find((r) => r.path === '/api/jobs/job/preview');
  assert.equal(fork.ifMatch, '3');
  assert.equal(srv.log.filter(r => r.path === '/api/jobs/job~1').length, 0, 'the fork already returned the snapshot');
  assert.deepEqual(srv.writes(copy).map((r) => [r.method, r.ifMatch, r.body]), [
    ['PATCH', '3', {params:{stepover:1.0}}], ['PATCH', '4', {params:{stepover:1.4}}], ['PATCH', '5', {toolId:'T5'}]]);
  assert.deepEqual(srv.writes('job').map((r) => r.path), ['/api/jobs/job/preview']);
  assert.deepEqual(srv.op(srv.jobs.get('job').snap, 'rough'), {id:'rough', name:'Adaptive', kind:'k', toolId:'T7', params:{stepover:1.2}});
  // The copy is shown: its values, with the view, selection and playhead as they were.
  assert.equal(opOf('rough').params.stepover, 1.4);
  assert.equal(opOf('rough').toolId, 'T5');
  assert.deepEqual([S.selected, S.focus, S.anchor], ['finish', 'top', {op:'finish', t:12, f:0.5}]);
  // Another operation edited is the same preview.
  edit(target('finish'), STEPOVER, 0.3);
  await settle();
  assert.equal(srv.log.filter((r) => r.path.endsWith('/preview')).length, 1);
  assert.equal(S.preview.steps, 4);
  discardPreview();
  await settle();
});

test('Apply makes the preview one change of the job, and one undo takes it back', async (t) => {
  const srv = await open(t);
  S.selected = 'rough';
  edit(target('rough'), STEPOVER, 1.0);
  edit(target('finish'), STEPOVER, 0.3);
  await settle();
  void applyPreview();
  void applyPreview();
  assert.equal(S.preview.applying, true);
  await settle();
  const [apply, duplicate] = srv.log.filter((r) => r.path === '/api/jobs/job/preview/apply');
  assert.equal(duplicate, undefined);
  assert.deepEqual([apply.ifMatch, apply.body], ['3', {jobId:'job~1', rev:5}]);
  assert.equal(S.preview, null);
  assert.equal(S.selected, null);
  assert.equal(S.jobId, 'job');
  assert.deepEqual([S.job.rev, S.job.history.undo], [4, 'Preview']);
  assert.deepEqual([opOf('rough').params.stepover, opOf('finish').params.stepover], [1.0, 0.3]);
  assert.equal(srv.jobs.has('job~1'), false);
  assert.equal(canUndo(), true);
  await undo();
  await settle();
  const back = srv.log.findLast((r) => r.path === '/api/undo');
  assert.deepEqual([back.body, back.ifMatch], [{jobId:'job'}, '4']);
  assert.deepEqual([opOf('rough').params.stepover, opOf('finish').params.stepover], [1.2, 0.4]);
});

test('Discard shows the job exactly as before; an answer still on its way and edits queued behind it are dropped', async (t) => {
  const srv = await open(t, 7);
  const base = clone(S.job);
  edit(target('rough'), STEPOVER, 1.0);
  await settle();
  const held = srv.hold('PATCH /api/jobs/job~1/ops/finish');
  edit(target('finish'), STEPOVER, 0.3);
  edit(target('rough'), TOOL, 'T9');
  await settle();
  discardPreview();
  assert.equal(S.preview, null);
  assert.equal(S.jobId, 'job');
  assert.deepEqual(S.job, base);
  assert.equal(opOf('rough').params.stepover, 1.2);
  held.resolve();
  await settle();
  assert.deepEqual(S.job.setups, base.setups);
  const copy = srv.writes('job~1').map((r) => [r.method, r.path.replace('/api/jobs/job~1', '')]);
  assert.deepEqual(copy, [['PATCH', '/ops/rough'], ['PATCH', '/ops/finish'], ['DELETE', '/preview']]);
  assert.deepEqual(srv.writes('job').map((r) => r.path), ['/api/jobs/job/preview']);
  assert.equal(srv.jobs.has('job~1'), false);
  assert.equal(srv.jobs.get('job').snap.rev, 7);
});

test('while previewing, job and setup writes are refused before they are sent; toolpath edits go to the preview', async (t) => {
  // The rule itself, for the copy, the job it came from and an unrelated job.
  api.previewOpened('c', 'b');
  const ok = (id, tail, method, body) => previewRefusal(id, tail, method, body) === null;
  assert.equal(ok('c', '/ops/rough', 'PATCH'), true);
  assert.equal(ok('c', '/ops', 'POST'), true);
  assert.equal(ok('c', '/ops/rough', 'DELETE'), true);
  assert.equal(ok('c', '/ops/reorder', 'POST'), true);
  assert.equal(ok('c', '/ops/rough/method', 'POST'), true);
  assert.equal(ok('c', '/tools/t1', 'PUT'), true);
  assert.equal(ok('c', '/commands', 'POST', {commands:[{action:'edit'}, {action:'add'}, {action:'delete'}]}), true);
  assert.equal(ok('c', '/commands', 'POST', {commands:[{action:'edit'}, {action:'setupSettings'}]}), false);
  for (const [tail, method] of [['/settings', 'PATCH'], ['/fixtures', 'PUT'], ['/setups', 'POST'], ['/setups/top', 'PATCH'],
    ['/setups/top', 'DELETE'], ['/post', 'POST'], ['/bodies', 'PUT'], ['/model', 'POST'], ['/file', 'PUT'],
    ['/verify/problems/k/accept', 'POST']]) {
    assert.equal(previewRefusal('c', tail, method, {}), PREVIEW_OPEN, `${method} ${tail}`);
  }
  assert.equal(ok('c', '', 'POST', {history:true}), true);
  assert.equal(ok('b', '', 'POST', {history:true}), false);
  assert.equal(ok('b', '/ops/rough', 'PATCH'), false);
  assert.equal(ok('b', '/preview/apply', 'POST'), true);
  assert.equal(ok('b', '/ops/rough/axis-preview', 'POST'), true);
  assert.equal(ok('other', '/settings', 'PATCH'), true);
  assert.equal(ok('c', '', 'GET'), true);
  api.previewClosed('c');
  assert.equal(ok('b', '/settings', 'PATCH'), true);
  assert.equal(ok('c', '/settings', 'PATCH'), true);

  // The same through the queue: a setup change and a post are not sent.
  const srv = await open(t);
  edit(target('rough'), STEPOVER, 1.0);
  await settle();
  const before = srv.log.length;
  await enqueue('Change stock', (id) => api.settings(id, {stock:{}}));
  assert.equal(toastSig.value.text, PREVIEW_OPEN);
  assert.equal(toastSig.value.bad, true);
  await enqueue('Set zero', (id) => api.commands(id, [{action:'setupSettings', target:'top', body:{}}]));
  await assert.rejects(api.post('job~1', {}), {status:423});
  await assert.rejects(api.editOp('job', 'rough', {params:{stepover:2}}), {status:423});
  await saveJob();
  assert.equal(toastSig.value.text, PREVIEW_OPEN);
  assert.deepEqual(srv.log.slice(before).filter((r) => r.method !== 'GET'), []);
  assert.equal(srv.log.slice(before).some((r) => r.path.endsWith('/file')), false);
  // Deleting and switching off a toolpath are part of the preview.
  await enqueue('Switch', (id) => api.editOp(id, 'finish', {enabled:false}));
  assert.equal(srv.writes('job~1').length, 2);
  discardPreview();
  await settle();
  // With no preview, the job takes its own writes again.
  await enqueue('Change stock', (id) => api.settings(id, {stock:{}}));
  assert.equal(srv.writes('job').at(-1).path, '/api/jobs/job/settings');
});

test('Apply refused for a job changed elsewhere keeps the preview; an edit made during Apply previews again on the applied job', async (t) => {
  const srv = await open(t);
  S.selected = 'rough';
  edit(target('rough'), STEPOVER, 1.0);
  await settle();
  // Another tab changes the job.
  srv.jobs.get('job').snap.rev = 9;
  await applyPreview();
  assert.equal(S.preview.state, 'open');
  assert.equal(S.preview.applying, false);
  assert.equal(S.selected, 'rough');
  assert.equal(S.jobId, 'job~1');
  assert.match(toastSig.value.text, /job changed/);
  assert.equal(srv.jobs.get('job').snap.setups[0].ops[0].params.stepover, 1.2);
  // Shown as it was at once, then read again: the other tab's change.
  discardPreview();
  assert.equal(S.job.rev, 3);
  await settle();
  await refresh();
  assert.equal(S.job.rev, 9);

  edit(target('rough'), STEPOVER, 1.1);
  await settle();
  const held = srv.hold('POST /api/jobs/job/preview/apply');
  void applyPreview();
  await settle();
  edit(target('rough'), STEPOVER, 1.3);
  held.resolve();
  await settle();
  assert.equal(S.preview.jobId, 'job~3');
  assert.equal(S.selected, 'rough');
  assert.equal(S.preview.baseRev, 10);
  assert.deepEqual(S.preview.labels, ['Change Stepover']);
  assert.equal(srv.jobs.get('job').snap.setups[0].ops[0].params.stepover, 1.1);
  assert.equal(srv.jobs.get('job~3').snap.setups[0].ops[0].params.stepover, 1.3);
  assert.equal(srv.log.filter((r) => r.path === '/api/jobs/job/preview').at(-1).ifMatch, '10');
  discardPreview();
  await settle();
});

test('Apply leaves the viewport selection or newer toolpath editor in place', async (t) => {
  const srv = await open(t);
  S.selected = 'rough';
  edit(target('rough'), STEPOVER, 1.0);
  await settle();
  const held = srv.hold('POST /api/jobs/job/preview/apply');
  const applying = applyPreview();
  await settle();
  S.selected = 'finish';
  held.resolve();
  await applying;
  assert.equal(S.preview, null);
  assert.equal(S.selected, 'finish');

  edit(target('finish'), STEPOVER, 0.3);
  await settle();
  S.selected = null;
  S.sel = {setup:'top', ids:['face-1']};
  await applyPreview();
  assert.equal(S.preview, null);
  assert.deepEqual(S.sel, {setup:'top', ids:['face-1']});
});

test('a preview that cannot be made leaves the job as it was and sends nothing else', async (t) => {
  const srv = await open(t);
  const base = clone(S.job);
  const original = globalThis.fetch;
  t.mock.method(globalThis, 'fetch', async (url, init) => new URL(url).pathname.endsWith('/preview')
    ? Response.json({error:'Previews are full'}, {status:503}) : original(url, init));
  edit(target('rough'), STEPOVER, 1.0);
  edit(target('rough'), STEPOVER, 1.4);
  await settle();
  assert.equal(S.preview, null);
  assert.equal(S.jobId, 'job');
  assert.deepEqual(S.job, base);
  assert.match(toastSig.value.text, /Could not preview the change: Previews are full/);
  assert.deepEqual(srv.writes('job'), []);
});

test('Discard while the copy is being made deletes it unseen', async (t) => {
  const srv = await open(t);
  const held = srv.hold('POST /api/jobs/job/preview');
  edit(target('rough'), STEPOVER, 1.0);
  await settle();
  discardPreview();
  held.resolve();
  await settle();
  assert.equal(S.jobId, 'job');
  assert.equal(S.preview, null);
  assert.deepEqual(srv.writes('job~1').map((r) => r.method), ['DELETE']);
  assert.equal(srv.jobs.has('job~1'), false);
});

test('undo and redo in a preview step only through its own changes; with all undone, Apply changes nothing', async (t) => {
  const srv = await open(t);
  assert.equal(canUndo(), false);
  edit(target('rough'), STEPOVER, 1.0);
  edit(target('rough'), STEPOVER, 1.4);
  await settle();
  await undo();
  await undo();
  assert.equal(canUndo(), false);
  await undo();
  await settle();
  assert.deepEqual(srv.writes('job~1').filter((r) => r.path === '/api/undo').length, 2);
  assert.equal(opOf('rough').params.stepover, 1.2);
  assert.equal(canRedo(), true);
  await redo();
  await settle();
  assert.equal(opOf('rough').params.stepover, 1.0);
  await undo();
  await settle();
  await applyPreview();
  await settle();
  assert.equal(srv.log.some((r) => r.path.endsWith('/preview/apply')), false);
  assert.deepEqual(srv.writes('job~1').at(-1).method, 'DELETE');
  assert.deepEqual([S.jobId, S.preview, S.job.rev, S.job.history.undo], ['job', null, 3, null]);
});

test('opening another job asks before dropping previewed changes; a lost copy shows the job again', async (t) => {
  const srv = await open(t);
  srv.add('other', 1);
  edit(target('rough'), STEPOVER, 1.0);
  await settle();
  let asked = 0, answer = false;
  globalThis.confirm = () => { asked++; return answer; };
  t.after(() => { delete globalThis.confirm; });
  await attach('other');
  assert.equal(asked, 1);
  assert.equal(S.jobId, 'job~1');
  assert.equal(S.preview.state, 'open');
  answer = true;
  await attach('other');
  await settle();
  assert.equal(S.jobId, 'other');
  assert.equal(S.preview, null);
  assert.equal(srv.jobs.has('job~1'), false);

  // A preview with nothing changed yet goes without asking, once its edit is answered.
  await attach('job');
  const held = srv.hold('PATCH /api/jobs/job~2/ops/rough');
  void previewEdit('Change Stepover', (id) => api.editOp(id, 'rough', {params:{stepover:2}}));
  await settle();
  await attach('other');
  assert.equal(asked, 2);
  assert.equal(S.jobId, 'other');
  assert.equal(srv.jobs.has('job~2'), true);
  held.resolve();
  await settle();
  assert.equal(srv.jobs.has('job~2'), false);
  assert.equal(S.jobId, 'other');

  // The server let the copy go.
  await attach('job');
  edit(target('rough'), STEPOVER, 1.0);
  await settle();
  srv.jobs.delete('job~3');
  edit(target('rough'), STEPOVER, 1.4);
  await settle();
  assert.deepEqual([S.jobId, S.preview, opOf('rough').params.stepover], ['job', null, 1.2]);
  assert.match(toastSig.value.text, /preview ended/);
});

test('Apply queued behind a rejected edit keeps the preview open with the actual cause', async (t) => {
  const srv = await open(t);
  edit(target('rough'), STEPOVER, 1.0);
  await settle();
  void previewEdit('Change side', async () => {
    throw Object.assign(new Error('Selected contours end at different heights'), {status:422});
  });
  await applyPreview();
  await settle();
  assert.equal(S.preview.applying, false);
  assert.equal(toastSig.value.text, 'Selected contours end at different heights');
  assert.equal(srv.log.some((r) => r.path.endsWith('/preview/apply')), false);
  edit(target('rough'), STEPOVER, 0.8);
  await applyPreview();
  await settle();
  assert.equal(S.preview, null);
  assert.equal(opOf('rough').params.stepover, 0.8);
});

test('reopening a numeric field and typing its original value while the first edit is pending restores it', async (t) => {
  const srv = await open(t);
  const shown = () => stateOf(withPending(opOf('rough')).params.stepover).value;
  // Leaving the tab ends one stretch of typing. A new box reads what the
  // inspector shows and suppresses a commit that matches its initial text.
  const enter = (text) => {
    const box = typing(() => ({value:String(shown()), send:t => edit(target('rough'), STEPOVER, Number(t))}));
    box.input(text);
    box.done(text);
  };
  const path = 'PATCH /api/jobs/job~1/ops/rough';
  const first = srv.hold(path);
  enter('0.9');
  await settle();
  const reopened = shown();
  const second = srv.hold(path);
  enter('1.2');
  first.resolve();
  await settle();
  const afterFirst = shown();
  second.resolve();
  await settle();
  const sent = srv.writes('job~1').map(r => r.body.params.stepover);
  const saved = opOf('rough').params.stepover;
  discardPreview();
  await settle();
  assert.deepEqual({sent, reopened, afterFirst, saved}, {sent:[0.9, 1.2], reopened:0.9, afterFirst:1.2, saved:1.2});
});

test('Undo during the first preview edit waits for it and cannot run past the first change', async (t) => {
  const srv = await open(t);
  const held = srv.hold('PATCH /api/jobs/job~1/ops/rough');
  edit(target('rough'), STEPOVER, 0.9);
  await settle();
  const offered = canUndo();
  const first = undo();
  const again = canUndo();
  const extra = undo();
  held.resolve();
  await Promise.all([first, extra]);
  await settle();
  const writes = srv.writes('job~1').map(r => r.path);
  const value = opOf('rough').params.stepover;
  const redoAvailable = canRedo();
  discardPreview();
  await settle();
  assert.deepEqual({offered, again, writes, value, redoAvailable}, {
    offered:true, again:false, writes:['/api/jobs/job~1/ops/rough', '/api/undo'], value:1.2, redoAvailable:true});
});

test('Undo and Redo queued while the copy is being made settle before Apply', async (t) => {
  const srv = await open(t);
  const fork = srv.hold('POST /api/jobs/job/preview');
  edit(target('rough'), STEPOVER, 0.9);
  assert.equal(S.preview.state, 'forking');
  const undoing = undo();
  assert.equal(canUndo(), false);
  assert.equal(canRedo(), true);
  const redoing = redo();
  assert.equal(canRedo(), false);
  const applying = applyPreview();
  fork.resolve();
  await Promise.all([undoing, redoing, applying]);
  assert.deepEqual(srv.writes('job~1').map(r => r.path), ['/api/jobs/job~1/ops/rough', '/api/undo', '/api/redo']);
  assert.equal(S.preview, null);
  assert.equal(opOf('rough').params.stepover, 0.9);
});

test('refusing a pending field edit clears its display and skips history that depended on it', async (t) => {
  const srv = await open(t);
  const answer = Promise.withResolvers();
  const original = globalThis.fetch;
  t.mock.method(globalThis, 'fetch', async (url, init) => init?.method === 'PATCH' && new URL(url).pathname.endsWith('/rough')
    ? answer.promise : original(url, init));
  edit(target('rough'), STEPOVER, 0.9);
  assert.equal(stateOf(withPending(opOf('rough')).params.stepover).value, 0.9);
  const undoing = undo();
  const redoing = redo();
  answer.resolve(Response.json({error:'That stepover is unavailable'}, {status:422}));
  await Promise.all([undoing, redoing]);
  assert.equal(stateOf(withPending(opOf('rough')).params.stepover).value, 1.2);
  assert.deepEqual(srv.writes('job~1'), []);
  assert.equal(canUndo(), false);
  assert.equal(canRedo(), false);
  assert.match(toastSig.value.text, /That stepover is unavailable/);
  discardPreview();
  await settle();
});

test('Undo aimed at a refused edit leaves the preceding accepted edit in place', async (t) => {
  const srv = await open(t);
  edit(target('rough'), STEPOVER, 0.9);
  await settle();
  const answer = Promise.withResolvers();
  const original = globalThis.fetch;
  t.mock.method(globalThis, 'fetch', async (url, init) => init?.method === 'PATCH' && new URL(url).pathname.endsWith('/finish')
    ? answer.promise : original(url, init));
  edit(target('finish'), STEPOVER, 0.3);
  const undoing = undo();
  const redoing = redo();
  answer.resolve(Response.json({error:'That stepover is unavailable'}, {status:422}));
  await Promise.all([undoing, redoing]);
  assert.deepEqual(srv.writes('job~1').map(r => r.path), ['/api/jobs/job~1/ops/rough']);
  assert.equal(opOf('rough').params.stepover, 0.9);
  assert.equal(canUndo(), true);
  assert.equal(canRedo(), false);
  await undo();
  assert.equal(opOf('rough').params.stepover, 1.2);
  discardPreview();
  await settle();
});

test('a field entered just after Apply goes into the next preview', async (t) => {
  const srv = await open(t);
  edit(target('rough'), STEPOVER, 0.9);
  await settle();
  const applying = applyPreview();
  edit(target('rough'), STEPOVER, 1.5);
  assert.equal(stateOf(withPending(opOf('rough')).params.stepover).value, 1.5);
  await applying;
  await settle();
  assert.equal(srv.op(srv.jobs.get('job').snap, 'rough').params.stepover, 0.9);
  assert.equal(S.preview.jobId, 'job~2');
  assert.equal(opOf('rough').params.stepover, 1.5);
  discardPreview();
  await settle();
});

test('geometry toggles show the most recent click through a delayed reply and Apply', async (t) => {
  const srv = await open(t);
  const field = {step:'geometry', key:'reserveHoles', label:'Reserve holes', type:'bool', default:false};
  const pending = () => withPending(opOf('rough')).params.reserveHoles?.value;
  const held = srv.hold('PATCH /api/jobs/job~1/ops/rough');
  edit(target('rough'), field, true);
  await settle();
  assert.equal(pending(), true);
  edit(target('rough'), field, false);
  assert.equal(pending(), false);
  const next = srv.hold('PATCH /api/jobs/job~1/ops/rough');
  const applied = applyPreview();
  held.resolve();
  await settle();
  assert.equal(pending(), false);
  assert.equal(S.preview.applying, true);
  next.resolve();
  await applied;
  assert.equal(opOf('rough').params.reserveHoles, false);
  assert.equal(S.pending.size, 0);
});
