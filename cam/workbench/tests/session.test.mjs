// Exercise the session controller and its transport without a WebGL context.
import assert from 'node:assert/strict';
import test from 'node:test';
import {Manifest} from '../contracts/manifest.js';
import {pill} from '../contracts/status.js';

globalThis.document = {addEventListener() {}, querySelector() {}};
globalThis.history = {replaceState() {}};
const {S, setViewport, startSig, clockSig} = await import('../src/app/state.ts');
const {apply, attach, create, enqueue, hideStart, onEvent, refresh, showStart} = await import('../src/app/session.ts');
const {planning} = await import('../src/app/plan.ts');
const {api, ApiError} = await import('../src/api.ts');
const turn = () => new Promise(setImmediate);
const viewport = {
  active:'top', setups:new Map(), tool:{}, layers:{}, picking:false,
  clearSetups() {}, placeSetup() {}, setPart() {}, setFixtures() {}, layoutMachine() {}, home() {}, setOpen() {},
  setBodyLook() {}, setMarker() {}, showTool() {}, setWorking() {}, setEditing() {}, previewTool() {}, holdTool() {},
  emphasize() {}, setHighlight() {}, setAxis() {}, setErrors() {}, setSnaps() {}, setPlanes() {}, setTurn() {}, setLines() {},
  setPaths() {}, setTimeline() {}, setPlayhead() {}, showPath() {}, putPath() {},
};
setViewport(viewport);
S.manifest = new Manifest({toolpathKinds:[{id:'k', name:'Mill', schema:{fields:[]}}], featureKinds:[], entityKinds:{setup:{label:'Setup', fields:[]}}});
Object.assign(api, {
  events:() => ({close() {}}), recent:async () => [], features:async () => [], mesh:async () => null,
  bodies:async () => [], built:async () => [], toolpaths:() => new Promise(() => {}),
});
function snapshot(jobId, rev = 1, planning = true) {
  return {jobId, rev, planning, planRevision:planning ? null : 1,
    file:{name:'part.step'}, settings:{machine:{profileId:'mill'}},
    readiness:{state:planning ? 'working' : 'checking'},
    setups:[{id:'top', ops:[{id:'hole', name:'Drill', kind:'k', playbackTime:4}]}]};
}

test('Open sends saved jobs as JSON. A missing STEP can be supplied and retried without losing the job', async t => {
  const saved = {engine:{step:{filename:'part.step', sha256:'abc'}}};
  const file = new File([JSON.stringify(saved)], 'part.chipwise.JSON');
  const replies = [404, 422, 200, 200];
  const bodies = [];
  t.mock.method(globalThis, 'fetch', async (_url, {body}) => {
    bodies.push(body);
    const status = replies.shift();
    return Response.json(status === 200 ? {jobId:'saved'} :
      {error:'Supply the original STEP', details:{file:{name:'part.step', sha256:'abc'}}}, {status});
  });
  api.job = async id => snapshot(id, 1, false);
  showStart();
  await create(file);
  assert.deepEqual(JSON.parse(bodies[0]), {saved});
  assert.equal(startSig.value.missing.name, 'part.step');
  await create(new File(['wrong'], 'wrong.step'));
  assert.equal(startSig.value.missing.name, 'part.step');
  await create(new File(['correct'], 'part.step'));
  for (const body of bodies.slice(1)) assert.deepEqual(JSON.parse(body.get('saved')), saved);
  assert.equal(bodies[2].get('file').name, 'part.step');
  assert.equal(S.jobId, 'saved');
  assert.equal(startSig.value.open, false);
  assert.equal(startSig.value.missing, undefined);
  await create(file);
  assert.deepEqual(JSON.parse(bodies[3]), {saved});
});

test('invalid JSON and cancellation leave the original job open', async () => {
  api.job = async id => snapshot(id, 1, false);
  await attach('saved');
  showStart();
  await create(new File(['{'], 'bad.json'));
  assert.match(startSig.value.note, /saved job/);
  const pending = Promise.withResolvers();
  const attempt = create({name:'delayed.json', text:() => pending.promise});
  hideStart();
  pending.resolve('{}');
  await attempt;
  assert.equal(S.jobId, 'saved');
  assert.equal(startSig.value.open, false);
});

test('switching jobs resets the clock and issues even with overlapping IDs and late edits and partial paths', async t => {
  t.mock.timers.enable({apis:['setTimeout','Date'], now:100000});
  const built = Promise.withResolvers();
  const edit = Promise.withResolvers();
  t.mock.method(api, 'built', id => id === 'old' ? built.promise : Promise.resolve([]));
  api.job = async id => snapshot(id);
  await attach('old');
  const oldEdit = enqueue('Old', () => edit.promise);
  await turn();
  S.timeline.total = 1928;
  S.issues = {asked:1, issues:[{title:'Wrapped pocket collision'}]};
  S.axisAngles.set('hole', {A:90});
  S.lastAxis.set('hole', {A:90});
  S.playing = true;
  clockSig.value = {t:123, playing:true, motion:{}, label:'Old job'};
  await attach('next');
  let ran = false;
  const next = enqueue('Next', async () => { ran = true; return {job:snapshot('next')}; });
  await turn();
  assert.equal(ran, true);
  assert.equal(S.jobId, 'next');
  assert.equal(S.playing, false);
  assert.equal(clockSig.value.t, 0);
  assert.equal(S.timeline.total, 4);
  assert.equal(S.issues, null);
  assert.equal(S.axisAngles.size + S.lastAxis.size, 0);
  built.resolve([{id:'hole'}]);
  edit.resolve({job:snapshot('old', 2, false)});
  assert.equal(await oldEdit, undefined);
  assert.equal((await next).job.jobId, 'next');
  assert.equal(S.gen.paths.size, 0);
  assert.equal(S.job.jobId, 'next');
  apply(snapshot('next', 1, false));
});

test('reconciliation recovers a lost ready event and a failed read of a reused plan', async t => {
  // Capture requests explicitly so a missed event cannot be masked by
  // another timer firing in the same tick.
  const timers = new Set();
  t.mock.method(globalThis, 'setTimeout', (fire, delay) => {
    const timer = {fire, delay};
    timers.add(timer);
    return timer;
  });
  t.mock.method(globalThis, 'clearTimeout', timer => timers.delete(timer));
  const poll = async () => {
    assert.equal(timers.size, 1);
    const [timer] = timers;
    assert.equal(timer.delay, 3000);
    timers.delete(timer);
    await timer.fire();
  };
  api.job = async id => snapshot(id, 2);
  await attach('cycle');
  // Only the outstanding snapshot remains. No ready event will ask for the plan.
  S.phase = {type:'phase', phase:'planning', rev:2, pct:100};
  assert.equal(planning().loading, true);
  let reads = 0;
  api.job = async id => {
    if (++reads === 1) throw new ApiError('Temporarily unavailable', 503);
    return snapshot(id, 2, false);
  };
  await poll();
  assert.equal(reads, 1);
  assert.equal(S.offline, 'Temporarily unavailable');
  await poll();
  assert.equal(S.offline, null);
  assert.equal(S.published, 2);
  assert.equal(S.job.planRevision, 1);
  // A stale edit response and a delayed progress notification must not
  // restart revision 2 after its reused plan was published.
  apply(snapshot('cycle', 2));
  onEvent({type:'phase', phase:'planning', rev:2, op:'hole'});
  assert.equal(planning(), null);
  assert.equal(pill(S.job).text, 'Checking toolpaths');
  assert.equal(timers.size, 0);
  assert.equal(reads, 2);
});

test('failed planning ends progress, rejects late events and allows a later edit', async t => {
  t.mock.timers.enable({apis:['setTimeout','Date'], now:100000});
  api.job = async id => snapshot(id, 3);
  await attach('failed');
  const failed = {...snapshot('failed', 3), planning:false, planError:{op:'hole', message:'Missing peck distance'}};
  api.job = async () => failed;
  await refresh();
  apply(snapshot('failed', 3));
  onEvent({type:'phase', phase:'planning', rev:3, op:'hole'});
  assert.equal(S.gen, null);
  assert.equal(planning(), null);
  assert.equal(pill(S.job).text, failed.planError.message);
  await enqueue('Cycle', async id => ({job:snapshot(id, 4, false)}));
  assert.equal(S.published, 4);
  assert.equal(planning(), null);
});

test('a ready event during a stalled read is retained and the plan survives the read timeout', async t => {
  t.mock.timers.enable({apis:['setTimeout','Date'], now:100000});
  api.job = async id => snapshot(id, 5);
  await attach('stalled');
  let reads = 0;
  api.job = (id, signal) => {
    if (++reads === 1) return new Promise((_resolve, reject) => {
      signal.addEventListener('abort', () => reject(signal.reason));
    });
    return Promise.resolve(snapshot(id, 5, false));
  };
  const stalled = refresh();
  onEvent({type:'rev', state:'ready', rev:5});
  t.mock.timers.tick(15000);
  await stalled;
  assert.match(S.offline, /timed out/);
  assert.equal(reads, 1);
  t.mock.timers.tick(1);
  await turn();
  assert.equal(reads, 2);
  assert.equal(S.published, 5);
  assert.equal(planning(), null);
  assert.equal(S.offline, null);
});

test('Duplicate at angle opens each copy and applies the chosen angle to it alone', async t => {
  const {opAction} = await import('../src/app/edits.ts');
  const {activeDial, commitAngle} = await import('../src/app/angle.ts');
  const schema = S.manifest.kind('k').schema;
  schema.app_supported = [{chart:'tilted', axis:'fixed'}];
  t.after(() => { delete schema.app_supported; });
  // The first angle is previewed: the copies after it are made in the
  // preview, which holds the same operations under its own id.
  let job = {...snapshot('indexed', 1, false), rotaryAxes:['A']};
  const ops = () => job.setups[0].ops;
  const publish = (operations, op, id) => {
    job = {...job, rev:job.rev + 1, setups:[{...job.setups[0], ops:operations}]};
    return {job:{...job, jobId:id}, op};
  };
  const sources = [], previews = [];
  t.mock.method(api, 'job', async (id) => ({...job, jobId:id}));
  t.mock.method(api, 'preview', async (id, rev) => { previews.push([id, rev]); return {jobId:'indexed~1', rev, job:{...job, jobId:'indexed~1'}}; });
  t.mock.method(api, 'discardPreview', async () => {});
  t.mock.method(api, 'axisPreview', async (_id, _op, {orientation}) => ({
    rev:job.rev, inTravel:true, orientation,
    dial:{direction:[1,0,0], point:[0,0,0], sign:1, table:true, travel:null},
  }));
  t.mock.method(api, 'duplicateOp', async (id, source) => {
    sources.push([id, source]);
    const copy = {...ops().find(op => op.id === source), id:'copy' + ops().length};
    return publish([...ops(), copy], copy, id);
  });
  t.mock.method(api, 'editOp', async (id, target, patch) => {
    const edited = {...ops().find(op => op.id === target), ...patch};
    return publish(ops().map(op => op.id === target ? edited : op), edited, id);
  });
  await attach('indexed');
  for (const angle of [90, 180, 270]) {
    const copy = 'copy' + ops().length;
    opAction(ops().at(-1), 'duplicate-angle');
    await turn();
    assert.equal(activeDial()?.op, copy);
    commitAngle(angle);
    await turn();
    assert.equal(ops().at(-1).orientation.a, angle);
    // The dial stays on the copy, settled, though the first angle opened the preview.
    assert.deepEqual([activeDial()?.op, activeDial()?.pending, activeDial()?.saved], [copy, null, angle]);
  }
  assert.deepEqual(sources, [['indexed', 'hole'], ['indexed~1', 'copy1'], ['indexed~1', 'copy2']]);
  assert.deepEqual(previews, [['indexed', 2]]);
  assert.equal(S.preview.steps, 5);
  assert.deepEqual(ops().map(op => op.orientation?.a ?? 0), [0,90,180,270]);
  const {discardPreview} = await import('../src/app/preview.ts');
  discardPreview();
  assert.equal(S.jobId, 'indexed');
});

test('assembly product picks review lost body roles and ignore superseded comparisons and opens', async t => {
  const {pickProduct, useModel} = await import('../src/app/session.ts');
  t.mock.method(api, 'job', async id => snapshot(id, 1, false));
  await attach('assembly');
  // Even before the first setup, a picked body can be lost.
  S.job.setups = [];
  S.doc.ops.clear();
  S.bodies = {selection:{stock:'1'}};
  const first = Promise.withResolvers();
  const switching = Promise.withResolvers();
  const report = {detached:[{kind:'body', id:'stock', picks:['1']}]};
  const calls = [];
  t.mock.method(api, 'reimport', async (_id, model, apply) => {
    calls.push([model.product, apply]);
    if (apply) return switching.promise;
    if (calls.length === 1) return first.promise;
    return {report};
  });
  const stalled = pickProduct(1, 'Block');
  await pickProduct(1, 'Block');
  first.reject(new Error('obsolete comparison'));
  await stalled;
  assert.deepEqual(calls, [[1,false],[1,false]]);
  assert.equal(S.reimport.report, report);
  const applying = useModel();
  await attach('other');
  switching.resolve({jobId:'block'});
  assert.equal(await applying, false);
  assert.equal(S.jobId, 'other');
  assert.equal(S.reimport, null);
});

test('job fragments switch the edit target, reject stale replies and restore a declined address', async t => {
  const {openAddress} = await import('../src/app/session.ts');
  const root = {inert:false};
  const oldLocation = globalThis.location;
  globalThis.location = {hash:'#job=original'};
  document.getElementById = () => root;
  t.after(() => {
    globalThis.location = oldLocation;
    delete document.getElementById;
    S.geometryEditors.clear();
  });
  t.mock.method(history, 'replaceState', (_, __, hash) => { location.hash = hash; });
  const pending = Promise.withResolvers();
  api.job = async id => {
    if (id === 'slow') return pending.promise;
    if (id === 'missing') throw new Error('Missing job');
    return snapshot(id, 1, false);
  };
  await attach('original');
  location.hash = '#job=slow';
  const slow = openAddress();
  assert.equal(root.inert, true);
  location.hash = '#job=new';
  await openAddress();
  pending.resolve(snapshot('slow'));
  await slow;
  assert.equal(root.inert, false);
  assert.equal(S.jobId, 'new');
  let target;
  await enqueue('edit', async id => { target = id; return {job:snapshot(id, 2, false)}; });
  assert.equal(target, 'new');
  location.hash = '#job=missing';
  await openAddress();
  assert.equal(location.hash, '#job=new');
  assert.equal(S.jobId, 'new');
  hideStart();
  const draft = {kind:'faces'};
  S.geometryEditors.set('hole', {editor:{draft}});
  location.hash = '#job=original';
  await openAddress();
  assert.equal(location.hash, '#job=new');
  assert.equal(S.geometryEditors.get('hole').editor.draft, draft);
  assert.equal(root.inert, false);
  const previousConfirm = globalThis.confirm;
  globalThis.confirm = () => true;
  t.after(() => { globalThis.confirm = previousConfirm; });
  location.hash = '#job=original';
  await openAddress();
  assert.equal(S.jobId, 'original');
  assert.ok(S.doc.ops.has('hole'), 'the other job uses the same operation id');
  assert.equal(S.geometryEditors.size, 0);
});

test('using another model version drops geometry drafts even when operation ids are preserved', async t => {
  const {useModel} = await import('../src/app/session.ts');
  const {geometryEditor, setGeometryEditor} = await import('../src/app/geometry.ts');
  const {idleEditor, itemsOf, startDraft} = await import('../src/lib/geometryEdit.ts');
  t.mock.method(api, 'job', async id => snapshot(id, 1, false));
  t.mock.method(api, 'reimport', async () => ({jobId:'new-model'}));
  const previousConfirm = globalThis.confirm;
  globalThis.confirm = () => true;
  t.after(() => { globalThis.confirm = previousConfirm; });
  await attach('original-model');
  const op = S.doc.ops.get('hole');
  const draft = {...startDraft(itemsOf(op.targets, null), 'faces'), faces:[1]};
  setGeometryEditor(op, {...idleEditor, draft});
  S.reimport = {product:0, name:'Updated part', report:{}};
  assert.equal(await useModel(), true);
  assert.equal(S.jobId, 'new-model');
  assert.ok(S.doc.ops.has('hole'));
  assert.equal(geometryEditor(S.doc.ops.get('hole')).draft, null);
});

test('a late setup geometry reply cannot replace the newer scene', async t => {
  const job = (id, rev) => {
    const value = snapshot(id, rev, false);
    value.setups[0].frame = {originModel:[rev, 0, 0]};
    return value;
  };
  const previousFeatures = Promise.withResolvers();
  t.mock.method(api, 'job', async id => job(id, 1));
  t.mock.method(api, 'mesh', async (_id, _what, _setup, rev) => rev);
  t.mock.method(api, 'features', async (_id, _setup, rev) =>
    rev === 2 ? previousFeatures.promise : [rev]);
  const parts = [];
  t.mock.method(viewport, 'setPart', (_setup, payload) => parts.push(payload));

  await attach('setup-scene');
  await turn();
  apply(job('setup-scene', 2));
  await turn();
  apply(job('setup-scene', 3));
  await turn();
  const key = S.sceneKey;
  assert.ok(key);
  previousFeatures.resolve([2]);
  await turn();
  assert.deepEqual(parts, [1, 3]);
  assert.deepEqual(S.features.get('top'), [3]);
  assert.equal(S.sceneKey, key);
});
