// One edit previewed and planned again: what the server says is the same
// stays on screen as it was, and only what it says changed, or cuts stock
// that changed, is read, simulated and shown as work again. Driven through
// the real session, preview, plan and transport code against a small
// in-memory server and simulation worker. Two setups: `top` cuts face then
// rough, `bottom` cuts drill from the stock top leaves.
//
// Time is the test's: every timer the app sets (polls, debounces, the
// planning ticker) is mocked and runs only when a test moves the clock, so
// nothing depends on how busy the host is. After each test, passed or
// failed, whatever it held is released, the app is put down and its timers
// are dropped; requests that come after go to a server that has nothing.
import assert from 'node:assert/strict';
import test, { after, afterEach, before, beforeEach, mock } from 'node:test';
import { Manifest } from '../contracts/manifest.js';

globalThis.document = {addEventListener() {}, querySelector() {}};
globalThis.history = {replaceState() {}};

// Requests go to the test's server, or nowhere once it is over.
let serve = null;
mock.method(globalThis, 'fetch', (url, init) => serve ? serve(url, init) : Promise.resolve(Response.json({error:'Closed'}, {status:404})));

// The simulation worker: a manifest of each setup's toolpaths, 10 s each,
// of the published plan, or of the toolpaths made so far (`built`).
// `holds` stalls the next request or simulation under a key until the test
// releases it; each is taken once, and `gates` keeps them all to release.
const reads = [], holds = new Map(), gates = new Set();
let model = null;
const held = async (key) => {
  const gate = holds.get(key);
  if (!gate) return;
  holds.delete(key);
  await gate.promise;
};
globalThis.Worker = class {
  #listen = new Map();
  addEventListener(type, f) { this.#listen.set(type, f); }
  terminate() {}
  async postMessage({id, kind, url}) {
    if (kind !== 'manifest') return;
    const u = new URL(url), job = decodeURIComponent(u.pathname.split('/')[3]), setup = u.searchParams.get('setup');
    const rev = Number(u.searchParams.get('rev')), partial = u.searchParams.has('built');
    reads.push(`sim ${job} ${rev} ${setup}${partial ? ' built' : ''}`);
    await held(`sim ${job} ${setup}`);
    const ops = model.opsOf(job, setup).filter((op) => !partial || model.jobs.get(job).built.has(op));
    let t = 0;
    const timeline = {built:partial ? Number(u.searchParams.get('built')) : undefined,
      ops:ops.map((op) => ({id:op, t0:t, t1:t += 10})), total:t, verified:true, problems:[],
      kinematics:{workFromPart:[1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1], rotary:[]}, jointIndex:{}, tools:[]};
    this.#listen.get('message')({data:{id, value:ops.length ? {timeline} : {empty:true}}});
  }
};

const {S, clockSig, setViewport} = await import('../src/app/state.ts');
const {attach, refresh, enqueue} = await import('../src/app/session.ts');
const {applyPreview, discardPreview} = await import('../src/app/preview.ts');
const {planning, seek} = await import('../src/app/plan.ts');
const {clockState, liveStatus, previousTimes} = await import('../src/app/feedback.ts');
const {edit} = await import('../src/app/edits.ts');
const {api} = await import('../src/api.ts');

const viewport = {active:'top', setups:new Map(), tool:{}, layers:{}, picking:false, canRenderVolume:false};
setViewport(new Proxy(viewport, {get:(o, key) => key in o ? o[key] : () => {}}));
S.manifest = new Manifest({toolpathKinds:[{id:'k', name:'Mill', schema:{fields:[]}}], featureKinds:[], entityKinds:{setup:{label:'Setup', fields:[]}}});

const STEPOVER = {key:'stepover', label:'Stepover'};
const clone = (x) => structuredClone(x);
// Turns of the event loop: what is answered without waiting is answered.
const settle = async () => { for (let i = 0; i < 40; i++) await new Promise(setImmediate); };
// Long enough for a toolpath made again the same to be simulated, if it were.
const quiet = async () => { mock.timers.tick(700); await settle(); };
// What is due now and on its way arrives within a bounded number of turns,
// with the clock standing still, so a debounce never fires by accident.
async function until(cond, what) {
  for (let turn = 0; turn < 400; turn++) {
    if (cond()) return;
    mock.timers.tick(0);
    await new Promise(setImmediate);
  }
  assert.fail(`never came: ${what}`);
}

beforeEach(() => mock.timers.enable({apis:['setTimeout', 'setInterval', 'Date'], now:0}));

// Passed or failed: release what is held, drop the preview, let what is
// queued finish against the test's server, then drop every timer left.
afterEach(async () => {
  try {
    // Taken or not: a request already waiting on its gate goes on too.
    for (const gate of gates) gate.resolve();
    gates.clear();
    holds.clear();
    if (S.preview && !S.preview.applying) discardPreview();
    for (let i = 0; i < 10; i++) { mock.timers.tick(5000); await settle(); }
    S.unsubscribe?.();
    S.unsubscribe = null;
  } finally {
    serve = null;
    reads.length = 0;
    mock.timers.reset();
  }
});

// Nothing the app started outlives the tests: no timer keeps the run open
// beyond those the test runner holds itself (a --test-timeout, say).
const timers = () => process.getActiveResourcesInfo().filter((kind) => kind === 'Timeout').length;
let baseline = 0;
before(() => { baseline = timers(); });
after(() => assert.ok(timers() <= baseline, `${timers() - baseline} timers left running`));

function server() {
  const jobs = new Map(), sources = new Map();
  let copies = 0;
  const OPS = {top:['face', 'rough'], bottom:['drill']};
  const opOf = (snap, id) => snap.setups.flatMap((s) => s.ops).find((o) => o.id === id);
  // A toolpath's path follows its stepover.
  const pathOf = (snap, id) => new Float32Array([id.length, opOf(snap, id).params.stepover, 0, 1, 1, 1]);
  const snapshot = (id, rev) => ({jobId:id, rev, planning:false, planRevision:rev, file:{name:'part.step'},
    settings:{machine:{profileId:'mill'}}, readiness:{state:'checking'}, history:{undo:null, redo:null},
    setups:Object.entries(OPS).map(([setup, ops]) => ({id:setup, ops:ops.map((op) => ({id:op, name:op, kind:'k', toolId:'T1',
      status:'generated', playbackTime:10, params:{stepover:1}}))}))});
  model = {jobs, opsOf:(job, setup) => OPS[setup].filter((op) => opOf(jobs.get(job).snap, op).enabled !== false)};
  jobs.set('job', {snap:snapshot('job', 3), built:new Set()});
  const fail = (status) => Response.json({error:'No'}, {status});
  serve = async (url, init = {}) => {
    const path = new URL(url).pathname, method = init.method ?? 'GET';
    const body = typeof init.body === 'string' ? JSON.parse(init.body) : undefined;
    const [, id, tail] = path.match(/^\/api\/jobs\/([^/]+)(.*)$/);
    const entry = jobs.get(decodeURIComponent(id));
    if (!entry) return fail(404);
    await held(`${method} ${path}`);
    if (method === 'GET' && tail === '') return Response.json(clone(entry.snap));
    if (method === 'POST' && tail === '/preview') {
      const copy = `${id}~${++copies}`;
      jobs.set(copy, {snap:{...clone(entry.snap), jobId:copy}, built:new Set()});
      return Response.json({jobId:copy, rev:entry.snap.rev, job:jobs.get(copy).snap});
    }
    if (method === 'POST' && tail === '/preview/apply') {
      const copy = jobs.get(body.jobId).snap;
      const snap = entry.snap = {...clone(copy), jobId:id, rev:entry.snap.rev + 1, planning:true, planRevision:null};
      jobs.delete(body.jobId);
      return Response.json({job:snap});
    }
    if (method === 'DELETE' && tail === '/preview') { jobs.delete(decodeURIComponent(id)); return new Response(null, {status:204}); }
    const opEdit = tail.match(/^\/ops\/([^/]+)$/);
    if (method === 'PATCH' && opEdit) {
      const snap = entry.snap = clone(entry.snap);
      Object.assign(opOf(snap, opEdit[1]).params, body.params);
      Object.assign(snap, {rev:snap.rev + 1, planning:true, planRevision:null});
      for (const op of snap.setups.flatMap((s) => s.ops)) op.status = 'planning';
      entry.built.clear();
      entry.start = 1;
      entry.pass = 0;
      return Response.json({job:clone(snap)});
    }
    return fail(400);
  };
  Object.assign(api, {
    events:(id) => { const source = {close() {}}; sources.set(id, source); return source; },
    recent:async () => [], features:async () => [], mesh:async () => null, bodies:async () => [],
    async toolpaths(id, setup, rev) {
      const {snap} = jobs.get(id);
      reads.push(`toolpaths ${id} ${rev} ${setup}`);
      await held(`toolpaths ${id}`);
      if (snap.planRevision !== rev) throw Object.assign(new Error('Moved on'), {status:409});
      return OPS[setup].map((op) => ({id:op, positions:pathOf(snap, op)}));
    },
    async built(id, rev, op, signal) {
      if (op) model.pathSignal = signal;
      const entry = jobs.get(id);
      if (entry.snap.rev !== rev || !entry.snap.planning) return [];
      const paths = [...entry.built].map((o, i) => ({id:o, positions:pathOf(entry.snap, o),
        result:{builtStart:entry.start, built:entry.start + i}})).filter((o) => !op || o.id === op);
      await held(`built ${op}`);
      return paths;
    },
  });
  const send = (id, event) => sources.get(id).onmessage({data:JSON.stringify(event)});
  const hold = (key) => {
    const gate = Promise.withResolvers();
    holds.set(key, gate);
    gates.add(gate);
    return gate;
  };
  return {
    jobs, send,
    holdRequest:hold,
    holdSim:(job, setup) => hold(`sim ${job} ${setup}`),
    // The planner starts on a toolpath, then makes it.
    retry(id) {
      const entry = jobs.get(id);
      entry.start += entry.built.size;
      entry.pass++;
      entry.built.clear();
    },
    starts(id, op) {
      const entry = jobs.get(id);
      send(id, {type:'phase', rev:entry.snap.rev, phase:'planning', pct:10, op, done:0, total:3, pass:entry.pass, builtStart:entry.start});
    },
    makes(id, op) {
      const entry = jobs.get(id);
      entry.built.add(op);
      send(id, {type:'built', rev:entry.snap.rev, op, pass:entry.pass, builtStart:entry.start});
    },
    publish(id) {
      const {snap} = jobs.get(id);
      Object.assign(snap, {planning:false, planRevision:snap.rev});
      for (const op of snap.setups.flatMap((s) => s.ops)) op.status = 'generated';
      send(id, {type:'rev', rev:snap.rev, state:'ready'});
    },
  };
}

async function open() {
  const srv = server();
  reads.length = 0;
  await attach('job');
  await until(() => S.planDone === 'job:3', 'the job loaded');
  reads.length = 0;
  return srv;
}

const target = (id) => ({type:'toolpath', op:S.doc.ops.get(id)});
const pending = () => Object.fromEntries(S.timeline.spans.map((s) => [s.op, Boolean(s.pending)]));
const rows = () => Object.fromEntries(planning()?.state ?? []);
const simOf = (setup) => S.timeline.setups.find((s) => s.id === setup)?.timeline;

test('a preview opens on the plan in hand; an edit shows as work only where its result is new or its stock changed', async () => {
  const srv = await open();
  const shown = {top:simOf('top'), bottom:simOf('bottom')};
  assert.ok(shown.top && shown.bottom);
  const patch = srv.holdRequest('PATCH /api/jobs/job~1/ops/rough');
  edit(target('rough'), STEPOVER, 2);
  await until(() => S.jobId === 'job~1', 'the copy shown');
  await settle();
  // The copy holds the job's plan: nothing of it is read or simulated again.
  assert.equal(S.jobId, 'job~1');
  assert.deepEqual(reads, []);
  assert.deepEqual([S.planKey, S.planDone], ['job~1:3', 'job~1:3']);
  assert.deepEqual(pending(), {face:false, rough:false, drill:false});
  assert.deepEqual([simOf('top'), simOf('bottom')], [shown.top, shown.bottom]);

  patch.resolve();
  await until(() => S.gen?.rev === 4, 'the edit planned');
  assert.equal(S.job.rev, 4);
  // Nothing is said of a toolpath before the planner is on it.
  assert.deepEqual(rows(), {});
  srv.starts('job~1', 'face');
  await until(() => rows().face, 'face started');
  assert.deepEqual(rows(), {face:'calc'});
  // Face made again just as it was, the planner on rough.
  srv.makes('job~1', 'face');
  srv.starts('job~1', 'rough');
  await until(() => S.gen.prints.has('face') && rows().rough, 'face made');
  await quiet();
  assert.deepEqual(rows(), {rough:'calc'});
  assert.deepEqual(pending(), {face:false, rough:true, drill:true});
  assert.deepEqual(reads, [], 'nothing to simulate again');
  assert.equal(simOf('top'), shown.top);
  // Rough came out different: its setup is simulated as made so far.
  srv.makes('job~1', 'rough');
  srv.starts('job~1', 'drill');
  await until(() => simOf('top')?.partial && rows().drill, 'top simulated so far');  assert.deepEqual(rows(), {rough:'built', drill:'calc'});
  assert.deepEqual(reads, ['sim job~1 4 top built']);
  assert.deepEqual(pending(), {face:false, rough:false, drill:true});
  // Drill comes out the same, but cuts the stock rough left: simulated too.
  srv.makes('job~1', 'drill');
  await until(() => S.gen.prints.has('drill'), 'drill made');
  await quiet();
  await until(() => simOf('bottom')?.partial, 'bottom simulated so far');
  assert.deepEqual(rows(), {rough:'built'});
  assert.deepEqual(reads.slice(1), ['sim job~1 4 bottom built']);
  assert.deepEqual(pending(), {face:false, rough:false, drill:false});

  // Published: read whole once.
  reads.length = 0;
  srv.publish('job~1');
  await refresh();
  await until(() => S.planDone === 'job~1:4', 'the copy loaded');
  assert.deepEqual(reads, ['toolpaths job~1 4 top', 'toolpaths job~1 4 bottom', 'sim job~1 4 top', 'sim job~1 4 bottom']);
  assert.equal(S.planDone, 'job~1:4');
  assert.deepEqual(pending(), {face:false, rough:false, drill:false});
  assert.equal(planning(), null);

  // Discard: the copy's simulations play on only as far as they are the job's.
  reads.length = 0;
  const base = srv.holdRequest('toolpaths job');
  discardPreview();
  await settle();
  assert.equal(S.jobId, 'job');
  assert.deepEqual(pending(), {face:false, rough:true, drill:true});
  base.resolve();
  await until(() => S.planDone === 'job:3', 'the job loaded again');
  assert.deepEqual([S.planDone, S.job.rev], ['job:3', 3]);
  assert.deepEqual(pending(), {face:false, rough:false, drill:false});
  assert.ok(reads.includes('sim job 3 top') && reads.includes('sim job 3 bottom'));
});

test('an edit to the last toolpath leaves everything before it playing as it was', async () => {
  const srv = await open();
  const top = simOf('top');
  edit(target('drill'), STEPOVER, 3);
  await until(() => S.gen?.rev === 4, 'the edit planned');
  for (const op of ['face', 'rough']) { srv.starts('job~1', op); srv.makes('job~1', op); }
  srv.starts('job~1', 'drill');
  await until(() => S.gen.prints.has('face') && S.gen.prints.has('rough') && rows().drill, 'face and rough made');
  await quiet();
  assert.deepEqual(rows(), {drill:'calc'});
  assert.deepEqual(reads, []);
  assert.deepEqual(pending(), {face:false, rough:false, drill:true});
  srv.makes('job~1', 'drill');
  await until(() => simOf('bottom')?.partial, 'bottom simulated so far');
  assert.deepEqual(rows(), {drill:'built'});
  assert.deepEqual(reads, ['sim job~1 4 bottom built']);
  assert.equal(simOf('top'), top, 'the top setup keeps the simulation it had');
  assert.deepEqual(pending(), {face:false, rough:false, drill:false});
  discardPreview();
  await settle();
});

test('a plan published before its toolpaths were heard of waits only on simulating them', async () => {
  const srv = await open();
  edit(target('rough'), STEPOVER, 2);
  await until(() => S.gen?.rev === 4, 'the edit planned');
  const top = srv.holdSim('job~1', 'top');
  srv.publish('job~1');
  await refresh();
  await until(() => reads.includes('sim job~1 4 top'), 'the simulation asked for');  assert.ok(['face', 'rough', 'drill'].every((op) => S.gen?.paths.has(op)), 'every toolpath is made');
  assert.deepEqual(pending(), {face:false, rough:true, drill:true});
  seek(15);
  assert.match(clockSig.value.label, /^Simulating .*rough/);
  top.resolve();
  await until(() => S.planDone === 'job~1:4', 'the copy loaded');
  assert.deepEqual(pending(), {face:false, rough:false, drill:false});
  discardPreview();
  await settle();
});

test('a second edit before the first is planned plays on from what the first made, and its late answers are dropped', async () => {
  const srv = await open();
  edit(target('rough'), STEPOVER, 2);
  await until(() => S.gen?.rev === 4, 'the edit planned');
  srv.makes('job~1', 'face');
  srv.makes('job~1', 'rough');
  await until(() => simOf('top')?.partial, 'top simulated so far');
  const first = simOf('top');
  assert.deepEqual(first.ops.map((o) => o.id), ['face', 'rough']);
  // The bottom's simulation of the first edit is still on its way.
  const late = srv.holdSim('job~1', 'bottom');
  srv.makes('job~1', 'drill');
  await until(() => S.gen.prints.has('drill'), 'drill made');
  await quiet();
  assert.ok(reads.includes('sim job~1 4 bottom built'));
  edit(target('rough'), STEPOVER, 2.5);
  await until(() => S.gen?.rev === 5, 'the second edit planned');
  late.resolve();
  await settle();
  assert.notEqual(S.sims.get('bottom')?.rev, 4, 'the late simulation is not shown');
  // Nothing of the second plan is in: nothing plays as if it were.
  assert.deepEqual(pending(), {face:true, rough:true, drill:true});
  reads.length = 0;
  srv.makes('job~1', 'face');
  await until(() => S.gen.prints.has('face'), 'face made');
  await quiet();
  // Face is the same as the first edit made it: it plays from that simulation.
  assert.equal(simOf('top'), first);
  assert.deepEqual(pending(), {face:false, rough:true, drill:true});
  assert.deepEqual(reads, []);
  discardPreview();
  await settle();
});

test('a retry in the same revision drops the old prefix, late path and stock', async () => {
  const srv = await open(), id = 'job~1';
  edit(target('rough'), STEPOVER, 2);
  await until(() => S.gen?.rev === 4, 'the edit planned');
  srv.makes(id, 'face');
  srv.makes(id, 'rough');
  await until(() => simOf('top')?.built === 2, 'top simulated');
  const latePath = srv.holdRequest('built rough');
  srv.makes(id, 'rough');
  await until(() => !holds.has('built rough'), 'first attempt path requested');
  const lateStock = srv.holdSim(id, 'bottom');
  srv.makes(id, 'drill');
  await until(() => S.gen.prints.has('drill'), 'drill made');
  await quiet();
  assert.ok(!holds.has('sim job~1 bottom'));
  srv.retry(id);
  srv.starts(id, 'face');
  assert.deepEqual(pending(), {face:true, rough:true, drill:true});
  const face = srv.holdRequest('built face');
  const catchUp = srv.holdRequest('built undefined');
  srv.makes(id, 'face');
  srv.makes(id, 'rough');
  await until(() => S.gen.paths.get('rough')?.result.built === 5, 'retry path');
  const replacement = S.gen.paths.get('rough');
  lateStock.resolve();
  latePath.resolve();
  await quiet();
  assert.equal(S.gen.paths.get('rough'), replacement);
  assert.equal(S.gen.paths.has('drill'), false);
  assert.notEqual(S.sims.get('bottom')?.rev, 4);
  assert.equal(reads.filter((r) => r === 'sim job~1 4 top built').length, 1, 'wait for the missing prefix');
  face.resolve();
  catchUp.resolve();
  await until(() => S.gen.prints.has('face'), 'retry face');
  await quiet();
  await until(() => simOf('top')?.built === 5, 'the replacement prefix simulated');
  assert.deepEqual(pending(), {face:false, rough:false, drill:true});
});

test('a missing built event is recovered by reading the complete prefix', async () => {
  const srv = await open(), id = 'job~1';
  edit(target('rough'), STEPOVER, 2);
  await until(() => S.gen?.rev === 4, 'the edit planned');
  await settle();
  srv.jobs.get(id).built.add('face'); // lost event
  srv.makes(id, 'rough');
  await until(() => S.gen.paths.has('rough'), 'rough received');
  assert.equal(S.gen.paths.has('face'), false);
  mock.timers.tick(0);
  await quiet();
  await until(() => simOf('top')?.built === 2, 'the gap repaired and simulated');
  assert.deepEqual(pending(), {face:false, rough:false, drill:true});
});

test('a path received before its setup metadata starts playback once placed', async () => {
  const srv = await open(), id = 'job~1';
  edit(target('rough'), STEPOVER, 2);
  await until(() => S.gen?.rev === 4, 'the edit planned');
  await settle();
  S.doc.opSetup.delete('rough');
  srv.makes(id, 'face');
  srv.makes(id, 'rough');
  await until(() => S.gen.paths.has('rough'), 'rough received');
  await quiet();
  assert.equal(S.gen.placed.has('rough'), false);
  assert.deepEqual(reads, []);
  await refresh();
  await until(() => simOf('top')?.built === 2, 'playback after placement');
});

test('publication fences a different path and all its successors until replay catches up', async () => {
  const srv = await open(), id = 'job~1';
  edit(target('rough'), STEPOVER, 2);
  await until(() => S.gen?.rev === 4, 'the edit planned');
  for (const op of ['face', 'rough', 'drill']) srv.makes(id, op);
  await until(() => S.gen.prints.has('drill'), 'the first paths');
  await quiet();
  assert.equal(simOf('top').built, 3);
  assert.equal(simOf('bottom').built, 3);
  const top = srv.holdSim(id, 'top'), bottom = srv.holdSim(id, 'bottom');
  srv.jobs.get(id).snap.setups[0].ops.find((op) => op.id === 'rough').params.stepover = 3;
  srv.publish(id);
  await refresh();
  await until(() => reads.includes('sim job~1 4 top'), 'published replay');
  assert.deepEqual(pending(), {face:false, rough:true, drill:true});
  top.resolve();
  bottom.resolve();
  await until(() => S.planDone === 'job~1:4', 'the revision loaded');
  assert.deepEqual(pending(), {face:false, rough:false, drill:false});
});

test('the previous clock spans fork, queued edits, discard and the base playback load', async () => {
  const srv = await open();
  S.selected = 'rough';
  const previous = () => assert.deepEqual(clockState(null, 13), {total:30, at:null, tag:'previous'});
  const current = () => assert.equal(clockState(null, 13).at, 13);
  current();
  const patch = srv.holdRequest('PATCH /api/jobs/job~1/ops/rough');
  edit(target('rough'), STEPOVER, 2);
  previous();
  assert.equal(liveStatus().state, 'waiting');
  edit(target('drill'), STEPOVER, 3);
  await until(() => S.jobId === 'job~1', 'the copy shown');
  await settle();
  previous();
  assert.equal(previousTimes(), true);
  const base = srv.holdRequest('toolpaths job');
  discardPreview();
  previous();
  assert.equal(liveStatus().state, 'loading');
  base.resolve();
  await until(() => S.planDone === 'job:3', 'base reloaded');
  current();
  assert.equal(liveStatus(), null);
  assert.equal(previousTimes(), false);
  patch.resolve();
  await settle();
  current();
  assert.equal(S.job.rev, 3);
});

test('failed job-wide edit restores the current clock, even with no preview', async () => {
  await open();
  const rejected = Promise.withResolvers();
  assert.equal(clockState(null, 6).at, 6);
  const sent = enqueue('Stock', () => rejected.promise);
  assert.deepEqual(clockState(null, 6), {total:30, at:null, tag:'previous'});
  rejected.reject(new Error('Stock rejected'));
  await sent;
  assert.equal(clockState(null, 6).at, 6);
  assert.equal(previousTimes(), false);
});

test('late incremental geometry cannot replace a published path during playback loading', async () => {
  const srv = await open();
  edit(target('rough'), STEPOVER, 2);
  await until(() => S.gen?.rev === 4, 'the edit planned');
  const late = srv.holdRequest('built rough');
  srv.makes('job~1', 'rough');
  await until(() => !holds.has('built rough'), 'the incremental path requested');
  const sim = srv.holdSim('job~1', 'top');
  srv.publish('job~1');
  await refresh();
  await until(() => reads.includes('sim job~1 4 top'), 'the published simulation requested');
  assert.equal(model.pathSignal.aborted, true, 'release the superseded response body');
  const published = S.gen.paths.get('rough');
  assert.ok(published);
  late.resolve();
  await settle();
  assert.equal(S.gen.paths.get('rough'), published);
  sim.resolve();
  await until(() => S.planDone === 'job~1:4', 'the revision loaded');
});

test('an asynchronous Apply cannot promote preview playback before the base publishes', async () => {
  const srv = await open();
  edit(target('rough'), STEPOVER, 2);
  await until(() => S.gen?.rev === 4, 'the edit planned');
  srv.publish('job~1');
  await refresh();
  await until(() => S.planDone === 'job~1:4', 'preview loaded');
  assert.equal(clockState(null, 6).at, 6);
  await applyPreview();
  assert.equal(S.jobId, 'job');
  assert.equal(S.job.rev, 4, 'base and preview can have equal revision numbers');
  assert.equal(S.job.planning, true);
  assert.deepEqual(pending(), {face:true, rough:true, drill:true});
  assert.equal(clockState(null, 6).at, null);
  srv.publish('job');
  await refresh();
  await until(() => S.planDone === 'job:4', 'base published');
  assert.deepEqual(pending(), {face:false, rough:false, drill:false});
  assert.equal(clockState(null, 6).at, 6);
});
