import assert from 'node:assert/strict';
import test from 'node:test';
import { Manifest } from '../contracts/manifest.js';

globalThis.document = {addEventListener() {}, querySelector() {}};
globalThis.history = {replaceState() {}};
const {S, setViewport} = await import('../src/app/state.ts');
const {apply, attach, dropPreview, enqueue, onEvent, showJob} = await import('../src/app/session.ts');
const {inspectCutGaps, inspectTarget, surfacePatchPreview} = await import('../src/app/machiningTarget.ts');
const {api} = await import('../src/api.ts');
const turn = () => new Promise(setImmediate);

setViewport({
  active:'top', setups:new Map(), tool:{}, layers:{}, picking:false,
  clearSetups() {}, placeSetup() {}, setPart() {}, setFixtures() {}, layoutMachine() {}, home() {}, setOpen() {},
  setBodyLook() {}, setMarker() {}, showTool() {}, setWorking() {}, setEditing() {}, previewTool() {}, holdTool() {},
  emphasize() {}, setHighlight() {}, setAxis() {}, setErrors() {}, setSnaps() {}, setPlanes() {}, setTurn() {}, setLines() {},
  setPaths() {}, setTimeline() {}, setPlayhead() {}, showPath() {}, putPath() {},
});
S.manifest = new Manifest({toolpathKinds:[{id:'k', name:'Mill', schema:{fields:[]}}], featureKinds:[],
  entityKinds:{setup:{label:'Setup', fields:[]}}});
Object.assign(api, {
  events:() => ({close() {}}), recent:async () => [], features:async () => [], mesh:async () => null,
  bodies:async () => [], built:async () => [], toolpaths:() => new Promise(() => {}),
});

function resolvedTarget(overrides = {}) {
  return {operation:'hole', setup:'top', kind:'drill', tool:'drill6', summary:'4 holes · Ø6 mm',
    groups:[
      {facts:[{label:'Diameter', value:6, unit:'mm'}, {label:'Wall leave', value:0, unit:'mm'}]},
      {label:'Holes 1–3', facts:[{label:'Depth', value:8, unit:'mm'}]},
      {label:'Hole 4', facts:[{label:'Depth', value:11.625, unit:'mm'}]},
    ], ...overrides};
}

function targetSnapshot(jobId, rev, target) {
  return {jobId, rev, planRevision:rev, planning:false, file:{name:'part.step'},
    settings:{machine:{profileId:'mill'}},
    setups:[{id:'top', ops:[{id:'hole', name:'Drill', kind:'k', readouts:{machiningTarget:target}}]}],
  };
}

const activeTarget = () => inspectTarget(S.doc.ops.get('hole'));
const planOp = (rev, pass, op = 'hole') => onEvent({type:'phase', phase:'planning', rev, pass, op, pct:0});
const proposeTarget = (rev, pass, target) => onEvent({type:'target', rev, pass, op:target.operation, target});

test('a target belongs to the active attempt and its retained snapshot, including a refusal', async t => {
  t.mock.timers.enable({apis:['setTimeout','setInterval','Date']});
  const old = resolvedTarget();
  api.job = async id => targetSnapshot(id, 1, old);
  await attach('targets');
  S.selected = 'hole';
  assert.deepEqual(activeTarget(), {target:old, provisional:false});

  const draft = resolvedTarget({summary:'5 holes · Ø6 mm'});
  proposeTarget(2, 0, draft);
  assert.equal(activeTarget()?.target, old, 'a target without matching progress has no effect');
  onEvent({type:'rev', rev:2, state:'planning'});
  assert.equal(activeTarget(), null, 'the prior target goes away as soon as the edit revision is announced');
  planOp(2, 0);
  assert.equal(activeTarget(), null, 'last revision readouts do not follow changed inputs');
  proposeTarget(2, 0, resolvedTarget({setup:'back'}));
  assert.equal(activeTarget(), null, 'the same op ID on another setup is insufficient');
  proposeTarget(2, 0, draft);
  assert.deepEqual(activeTarget(), {target:draft, provisional:true});

  planOp(2, 0, 'next');
  proposeTarget(2, 0, old);
  assert.equal(activeTarget()?.target, draft, 'later operations do not alter a resolved target from this attempt');
  planOp(2, 1);
  assert.equal(activeTarget(), null, 'retry has no inherited target');
  planOp(2, 0);
  proposeTarget(2, 0, old);
  assert.equal(activeTarget(), null, 'late progress and target from the overtaken pass stay hidden');
  const retry = resolvedTarget({summary:'5 holes · Ø6 mm · Through'});
  proposeTarget(2, 1, retry);
  assert.deepEqual(activeTarget(), {target:retry, provisional:true});
  S.selected = 'next';
  assert.equal(activeTarget(), null);
  S.selected = 'hole';

  onEvent({type:'rev', rev:2, state:'ready'});
  assert.equal(activeTarget(), null);
  proposeTarget(2, 1, retry);
  assert.equal(activeTarget(), null, 'the ready event closes the attempt before its snapshot arrives');
  const final = resolvedTarget({summary:'5 holes · Ø6 mm · Backed'});
  const held = targetSnapshot('targets', 2, final);
  Object.assign(held.setups[0].ops[0], {status:'refused', refusal:{title:'No safe entry'}});
  apply(held);
  assert.deepEqual(activeTarget(), {target:final, provisional:false}, 'a retained target is independent of cutting status');
  onEvent({type:'rev', rev:2, state:'error', phase:'verifying'});
  assert.deepEqual(activeTarget(), {target:final, provisional:false}, 'a verification error leaves the resolved target available');
  apply(targetSnapshot('targets', 3, undefined));
  assert.equal(activeTarget(), null, 'there need not be a target for a retained operation');

  planOp(4, 0);
  proposeTarget(4, 0, draft);
  assert.deepEqual(activeTarget(), {target:draft, provisional:true});
  onEvent({type:'rev', rev:4, state:'error', message:'Planning failed'});
  planOp(4, 0);
  proposeTarget(4, 0, retry);
  assert.equal(activeTarget(), null, 'a failed attempt cannot revive on a delayed event');
});

test('queued edits mask older targets and a discarded preview retires its stream', async t => {
  t.mock.timers.enable({apis:['setTimeout','setInterval','Date']});
  const base = targetSnapshot('target-base', 1, resolvedTarget());
  const sources = new Map();
  t.mock.method(api, 'events', id => {
    const source = {close() {}};
    sources.set(id, source);
    return source;
  });
  t.mock.method(api, 'discardPreview', async () => {});
  api.job = async () => base;
  await attach(base.jobId);
  S.selected = 'hole';
  const copy = 'target-preview';
  const preview = S.preview = {
    state:'open', jobId:copy, baseId:base.jobId, baseRev:base.rev, baseJob:base,
    baseCut:null, applying:false, steps:0, undone:0, labels:[],
  };
  showJob(targetSnapshot(copy, 1, resolvedTarget()), true);
  const source = sources.get(copy);
  const firstReply = Promise.withResolvers();
  const one = enqueue('Change depth', () => firstReply.promise);
  await turn();
  assert.equal(activeTarget(), null);
  const draft = resolvedTarget({summary:'5 holes'});
  planOp(2, 0);
  proposeTarget(2, 0, draft);
  assert.deepEqual(activeTarget(), {target:draft, provisional:true}, 'the running edit can preview its new revision');

  const secondReply = Promise.withResolvers();
  const two = enqueue('Change allowance', () => secondReply.promise);
  assert.equal(activeTarget(), null, 'a later queued edit hides the first edit’s proposal');
  firstReply.resolve({job:targetSnapshot(copy, 2, draft)});
  await one;
  await turn();
  assert.equal(activeTarget(), null, 'the first reply does not satisfy the second edit');
  planOp(3, 0);
  proposeTarget(3, 0, draft);
  assert.deepEqual(activeTarget(), {target:draft, provisional:true});
  source.onerror();
  assert.equal(activeTarget(), null, 'stream loss removes the transient readout');
  planOp(3, 0);
  proposeTarget(3, 0, draft);
  assert.equal(activeTarget()?.provisional, true);
  dropPreview(preview, false);
  assert.equal(source.onmessage, null);
  assert.equal(activeTarget()?.provisional, false);
  assert.equal(activeTarget()?.target, base.setups[0].ops[0].readouts.machiningTarget);
  secondReply.resolve({job:targetSnapshot(copy, 3, draft)});
  await two;
  assert.equal(activeTarget()?.target, base.setups[0].ops[0].readouts.machiningTarget);
});

test('cut gaps follow only the focused completed revision, including a refusal', async t => {
  t.mock.timers.enable({apis:['setTimeout','setInterval','Date']});
  const snapshot = (id, rev) => {
    const job = targetSnapshot(id, rev);
    const op = job.setups[0].ops[0];
    op.status = 'refused';
    op.readouts.cutOmissions = {count:1, causes:[{code:'plan.finish_stock',count:1}]};
    return job;
  };
  api.job = async id => snapshot(id, 11);
  await attach('gaps');
  S.selected = 'hole';
  const old = S.doc.ops.get('hole');
  assert.ok(inspectCutGaps(old));
  S.pendingFields.set('hole:stepover', {value:0.5});
  assert.equal(inspectCutGaps(old), false);
  S.pendingFields.clear();
  S.selected = 'other';
  assert.equal(inspectCutGaps(old), false);
  S.selected = 'hole';
  onEvent({type:'rev', rev:12, state:'planning'});
  assert.equal(inspectCutGaps(old), false);
  apply(snapshot('gaps', 12));
  assert.equal(inspectCutGaps(old), false);
  assert.ok(inspectCutGaps(S.doc.ops.get('hole')));
  apply(targetSnapshot('gaps', 13));
  assert.equal(inspectCutGaps(S.doc.ops.get('hole')), false);
});

test('reused plans show the current surface and omissions until the next edit starts', async t => {
  t.mock.timers.enable({apis:['setTimeout','setInterval','Date']});
  const mesh = {vertices:[[0, 0, 1], [1, 0, 1], [0, 2, 1]], triangles:[[0, 1, 2]]};
  const target = resolvedTarget({kind:'parallel', surfacePatchCount:1, surfacePatchMesh:mesh});
  const snapshot = rev => {
    const job = targetSnapshot('reuse', rev, target);
    job.planRevision = 3;
    const op = job.setups[0].ops[0];
    op.status = 'generated';
    op.readouts.cutOmissions = {count:1, causes:[{code:'plan.finish_stock',count:1}]};
    return job;
  };
  api.job = async () => snapshot(3);
  await attach('reuse');
  S.selected = 'hole';
  const previous = S.doc.ops.get('hole');
  apply(snapshot(5));
  S.geometryTab = 'hole';
  const current = S.doc.ops.get('hole');
  assert.equal(inspectTarget(previous), null);
  assert.equal(inspectCutGaps(previous), false);
  assert.equal(surfacePatchPreview(inspectTarget(current)), mesh);
  assert.ok(inspectCutGaps(current));
  onEvent({type:'rev', rev:6, state:'planning'});
  assert.equal(inspectTarget(current), null);
  assert.equal(inspectCutGaps(current), false);
});

test('surface patches follow Geometry and only the current target attempt', async t => {
  t.mock.timers.enable({apis:['setTimeout','setInterval','Date']});
  const mesh = {vertices:[[0, 0, 2], [1, 0, 2], [0, 1, 3]], triangles:[[0, 1, 2]]};
  const target = resolvedTarget({kind:'parallel', surfacePatchCount:1, surfacePatchMesh:mesh});
  api.job = async id => targetSnapshot(id, 1, target);
  await attach('patches');
  S.selected = 'hole';
  const activePatches = () => surfacePatchPreview(activeTarget());
  assert.equal(activePatches(), null);
  S.geometryTab = 'hole';
  assert.equal(activePatches(), mesh);
  S.playing = true;
  assert.equal(activePatches(), null);
  S.playing = false;
  S.pendingFields.set('hole:openingMode', {value:'protect'});
  assert.equal(activePatches(), null);
  S.pendingFields.clear();

  onEvent({type:'rev', rev:2, state:'planning'});
  assert.equal(activePatches(), null);
  planOp(2, 0);
  const nextMesh = {...mesh, triangles:[[1, 2, 0]]};
  proposeTarget(2, 0, {...target, surfacePatchMesh:nextMesh});
  assert.equal(activePatches(), nextMesh);
  planOp(2, 1);
  assert.equal(activePatches(), null);
  apply(targetSnapshot('patches', 2, {...target, surfacePatchMesh:undefined}));
  S.geometryTab = 'hole';
  assert.equal(activeTarget().target.surfacePatchCount, 1);
  assert.equal(activePatches(), null);
});
