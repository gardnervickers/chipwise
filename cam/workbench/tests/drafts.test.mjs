// Drafts in an edit preview, driven through the real add, edit, queue,
// transport and Apply code against a small in-memory server: a draft plans
// only once its inputs are explicit, the edit that completes or breaks its
// inputs carries its switch on or off, undo and redo keep the two together,
// and Apply waits for every draft and every pick on its way.
import assert from 'node:assert/strict';
import test from 'node:test';
import { Manifest } from '../contracts/manifest.js';
import { pill } from '../contracts/status.js';

globalThis.document = {addEventListener() {}, querySelector() {}, getElementById() {}};
globalThis.history = {replaceState() {}};
const {S, setViewport, toastSig} = await import('../src/app/state.ts');
const {apply, attach, canRedo, canUndo, chain, redo, refresh, undo} = await import('../src/app/session.ts');
const {applyPreview, discardPreview} = await import('../src/app/preview.ts');
const {applyHold, draftNeedsOf, draftOf, draftStatus, draftToolpath} = await import('../src/app/construct.ts');
const {edit, opAction} = await import('../src/app/edits.ts');
const {changeKindOf, openActiveAdder, openAdder, pickKind, select, setFocus} = await import('../src/app/select.ts');
const {setTargets} = await import('../src/app/picking.ts');
const {cancelGeometry, cancelSurfaceAssignment, chooseScope, currentSurfaceAssignment, editorGeometry, geometryEditor, geometryForApply, geometryItems, geometryTargets, setGeometryEditor, startSurfaceAssignment, surfaceGroupsWaiting} = await import('../src/app/geometry.ts');
const {issuesHead} = await import('../src/app/menus.ts');
const {heldFaces, idleEditor, itemsOf, pickFaces, startDraft} = await import('../src/lib/geometryEdit.ts');
const {api} = await import('../src/api.ts');

const noop = () => {};
setViewport(new Proxy({active:'top', setups:new Map(), tool:{}, layers:{}, picking:false, pinned:null}, {
  get:(target, key) => (key in target ? target[key] : noop),
}));
const TOOL = {key:'toolId', label:'Tool', widget:'tool', editable:true};
S.manifest = new Manifest({
  toolpathKinds:[
    {id:'face', name:'Face', schema:{fields:[TOOL], targets:{featureKinds:['pocket'], faces:['planarUp'], edges:[], minCount:0,
      geometry:{label:'Faces', absence:'scope', scope:{id:'model', label:'Setup model'}, roles:[{id:'primary', inputs:['faces']},
        {id:'surfaceGroups', membership:'modelFaces', actions:['machine']}]}}}},
    {id:'slot', name:'Slot', schema:{fields:[TOOL], targets:{featureKinds:['pocket'], faces:['floor'], edges:[], minCount:1,
      geometry:{label:'Slots', absence:'scope', scope:{id:'recognized-slots', label:'All slots', filter:'allSlots'}, roles:[{id:'primary', inputs:['faces','chain']},
        {id:'surfaceGroups', membership:'resolvedGroups', actions:['machine']}]}}}},
    {id:'swarf', name:'Swarf', schema:{fields:[TOOL], targets:{featureKinds:[], faces:['surface'], edges:[], minCount:0, geometry:{label:'Surfaces', absence:'required', roles:[{id:'primary', inputs:['faces']}]}}}},
  ],
  featureKinds:[{id:'pocket', label:'Pocket'}], entityKinds:{setup:{label:'Setup', fields:[]}},
});
Object.assign(api, {
  events:() => ({close() {}}), recent:async () => [], features:async () => [], mesh:async () => null,
  bodies:async () => [], built:async () => [], toolpaths:() => new Promise(() => {}),
});

const settle = async () => { for (let i = 0; i < 60; i++) await new Promise(setImmediate); };
const clone = (x) => structuredClone(x);

// Jobs by id with their undo stacks, as the server keeps them. A new toolpath
// stays empty until the operator selects a cutter.
function server(t) {
  assert.equal(S.preview, null, 'a new server cannot inherit a preview from another test');
  const jobs = new Map(), log = [], holds = new Map();
  const gates = [];
  let copies = 0, made = 0;
  const snapshot = (id, rev) => ({jobId:id, rev, planning:false, planRevision:rev, file:{name:'part.step'},
    settings:{machine:{profileId:'mill'}}, readiness:{state:'ready'}, history:{undo:null, redo:null},
    toolLibrary:[{id:'T5', number:5, name:'8 mm flat'}],
    setups:[{id:'top', ops:[{id:'rough', name:'Rough', kind:'face', toolId:'T7', toolSource:'override', targets:{features:['p1']}, params:{}}]}]});
  const add = (id, rev = 3) => { jobs.set(id, {snap:snapshot(id, rev), past:[], future:[]}); };
  const change = (entry, mutate, label = 'Change') => {
    entry.past.push(entry.snap);
    entry.future = [];
    entry.snap = clone(entry.snap);
    const extra = mutate(entry.snap) ?? {};
    entry.snap.rev++;
    entry.snap.history = {undo:label, redo:null};
    return {job:clone(entry.snap), ...extra};
  };
  const ops = (snap) => snap.setups[0].ops;
  const editOp = (o, body) => {
    if ('toolId' in body) Object.assign(o, {toolId:body.toolId ?? null, toolSource:body.toolId ? 'override' : 'unset'});
    if ('targets' in body) o.targets = body.targets ?? {};
    if ('enabled' in body) o.enabled = body.enabled;
    if (body.reset?.includes('toolId')) Object.assign(o, {toolId:null, toolSource:'unset'});
  };
  const fail = (status, error = 'Conflict') => Response.json({error}, {status});
  async function fetch(url, init = {}) {
    const u = new URL(url), method = init.method ?? 'GET', path = u.pathname;
    const body = typeof init.body === 'string' ? JSON.parse(init.body) : undefined;
    const ifMatch = init.headers?.['If-Match'];
    log.push({method, path, body});
    const held = holds.get(`${method} ${path}`);
    if (held) {
      holds.delete(`${method} ${path}`);
      const refusal = await held.promise;
      if (refusal) return fail(422, refusal);
    }
    const history = path.match(/^\/api\/(undo|redo)$/);
    if (history) {
      const entry = jobs.get(body.jobId);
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
    if (method === 'GET') return Response.json({});
    if (method === 'POST' && tail === '/preview') {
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
    if (ifMatch !== String(entry.snap.rev)) return fail(409);
    if (method === 'POST' && tail === '/commands') return Response.json(change(entry, (snap) => {
      let op;
      for (const c of body.commands) {
        if (c.action === 'add') {
          op = {id:`new${++made}`, name:S.manifest.kindLabel(c.body.kind), kind:c.body.kind, toolId:null, toolSource:'unset', targets:{}, params:{}, enabled:true};
          editOp(op, c.body);
          const rows = snap.setups.find((s) => s.id === c.body.setup).ops;
          const at = c.body.after ? rows.findIndex((o) => o.id === c.body.after) + 1 : rows.length;
          rows.splice(at, 0, op);
        } else if (c.action === 'edit') editOp(ops(snap).find((o) => o.id === c.target), c.body);
        else if (c.action === 'delete') snap.setups[0].ops = ops(snap).filter((o) => o.id !== c.target);
      }
      return op ? {op:{id:op.id}} : {};
    }));
    const one = tail.match(/^\/ops\/([^/]+)(\/duplicate)?$/);
    if (one && method === 'PATCH') return Response.json(change(entry, (snap) => editOp(ops(snap).find((o) => o.id === one[1]), body)));
    if (one && method === 'DELETE') return Response.json(change(entry, (snap) => { snap.setups[0].ops = ops(snap).filter((o) => o.id !== one[1]); }));
    if (one?.[2]) return Response.json(change(entry, (snap) => { ops(snap).push({...clone(ops(snap).find((o) => o.id === one[1])), id:`copy${++made}`}); }));
    return fail(400, `unexpected ${method} ${tail}`);
  }
  t.mock.method(globalThis, 'fetch', fetch);
  const hold = (key) => {
    const h = Promise.withResolvers();
    holds.set(key, h);
    gates.push(h);
    return h;
  };
  t.after(async () => {
    // Every mock reuses the same job ids. Reopening the base of an active
    // preview intentionally keeps that preview. Finish its requests and
    // discard the draft while its own server is still handling fetches.
    for (const gate of gates) gate.resolve();
    await chain(async () => {});
    select(null);
    discardPreview();
    await chain(refresh);
  });
  const sent = (from = 0) => log.slice(from).filter((r) => r.method !== 'GET' && !r.path.endsWith('/preview'));
  return {jobs, log, hold, sent, add};
}

async function open(t) {
  const srv = server(t);
  srv.add('job');
  await attach('job');
  await settle();
  return srv;
}
const opOf = (id) => S.doc.ops.get(id);
const toolEdit = (id, tool = 'T5') => edit({type:'toolpath', op:opOf(id)}, TOOL, tool);
const preview = () => pill(S.job, {preview:true, draft:draftStatus()});

test('setup row appends despite a selection, while toolbar Add inserts after it', async (t) => {
  const srv = await open(t);
  const ids = () => S.job.setups[0].ops.map((o) => o.id);
  draftToolpath('top', 'swarf');
  await settle();
  select('rough');
  openAdder('top');
  pickKind('face');
  await settle();
  assert.deepEqual(ids(), ['rough', 'new1', 'new2']);
  assert.equal(srv.sent().at(-1).body.commands[0].body.after, undefined);
  select('rough');
  openActiveAdder();
  pickKind('swarf');
  await settle();
  assert.deepEqual(ids(), ['rough', 'new3', 'new1', 'new2']);
  assert.equal(srv.sent().at(-1).body.commands[0].body.after, 'rough');
  // Reopen the picker from the setup row while an insertion is pending.
  select('rough');
  openActiveAdder();
  openAdder('top');
  pickKind('face');
  await settle();
  assert.deepEqual(ids(), ['rough', 'new3', 'new1', 'new2', 'new4']);
  discardPreview();
  await settle();
});

test('the active picker cannot carry a stale insertion to another setup or a new selection', async (t) => {
  const srv = server(t);
  srv.add('job');
  srv.jobs.get('job').snap.setups.push({id:'side', ops:[]});
  await attach('job');
  await settle();
  select('rough');
  openActiveAdder();
  setFocus('side');
  assert.equal(S.selected, 'add:side');
  pickKind('swarf');
  await settle();
  assert.deepEqual(srv.sent().at(-1).body.commands[0].body, {kind:'swarf', setup:'side', enabled:false});
  assert.deepEqual(S.job.setups.map((s) => s.ops.map((o) => o.id)), [['rough'], ['new1']]);
  changeKindOf('rough');
  pickKind('swarf');
  assert.equal(S.change.op, 'rough', 'changing kind stays anchored to the named operation');
  select('new1');
  const before = srv.log.length;
  pickKind('face');
  await settle();
  assert.deepEqual(srv.sent(before), [], 'a closed picker cannot submit a late pick');
  discardPreview();
  await settle();
});

test('a new draft waits for its tool and geometry; the last input switches it on in that edit, and undo and redo keep them together', async (t) => {
  const srv = await open(t);
  draftToolpath('top', 'face');
  await settle();
  const id = 'new1';
  assert.equal(S.jobId, 'job~1');
  assert.equal(srv.sent()[0].body.commands[0].body.enabled, false);
  assert.ok(draftOf(opOf(id)));
  assert.deepEqual(draftNeedsOf(opOf(id)), {tool:true, geometry:true});
  // The pill says what it needs, plainly; Apply waits on it.
  assert.deepEqual(preview(), {tone:'', text:'Face: needs a tool and geometry', draft:id});
  assert.deepEqual(applyHold(), {why:'Face: needs a tool and geometry', op:id});
  // A tool alone is not enough: sent as chosen, still off.
  const before = srv.log.length;
  toolEdit(id);
  await settle();
  assert.deepEqual(srv.sent(before).map((r) => r.body), [{toolId:'T5'}]);
  assert.deepEqual(draftNeedsOf(opOf(id)), {tool:false, geometry:true});
  assert.equal(opOf(id).enabled, false);
  // Picks complete it: the same edit switches it on.
  setTargets(opOf(id), {features:['p2']});
  await settle();
  assert.deepEqual(srv.sent(before).at(-1).body.commands, [{action:'edit', target:id, body:{targets:{features:['p2']}, enabled:true}}]);
  assert.equal(opOf(id).enabled, true);
  assert.equal(draftOf(opOf(id)), null);
  assert.equal(applyHold(), null);
  assert.deepEqual(preview(), {tone:'', text:'Nothing to fix'});
  // One undo takes back the picks and the switch-on: a draft again, never on without them.
  await undo();
  await settle();
  assert.deepEqual([opOf(id).enabled, opOf(id).targets, opOf(id).toolId], [false, {}, 'T5']);
  assert.deepEqual(draftNeedsOf(opOf(id)), {tool:false, geometry:true});
  assert.match(applyHold().why, /needs geometry/);
  await redo();
  await settle();
  assert.deepEqual([opOf(id).enabled, opOf(id).targets], [true, {features:['p2']}]);
  assert.equal(applyHold(), null);
  // Undo back past the add, then redo it: still a draft.
  await undo(); await undo(); await undo();
  await settle();
  assert.equal(opOf(id), undefined);
  assert.equal(canUndo(), false);
  await redo();
  await settle();
  assert.deepEqual(draftNeedsOf(opOf(id)), {tool:true, geometry:true});
  await redo(); await redo();
  await settle();
  assert.equal(opOf(id).enabled, true);
  assert.equal(canRedo(), false);
  // Apply: one change of the job, one undo.
  await applyPreview();
  await settle();
  assert.equal(S.preview, null);
  assert.deepEqual([S.jobId, S.job.history.undo], ['job', 'Preview']);
  assert.deepEqual([opOf(id).enabled, opOf(id).toolId, opOf(id).targets], [true, 'T5', {features:['p2']}]);
  assert.equal(srv.log.filter((r) => r.path.endsWith('/preview/apply')).length, 1);
});

test('All slots is a saved choice, replacing it with a pick then clearing never restores all', async (t) => {
  const srv = await open(t);
  draftToolpath('top', 'slot');
  await settle();
  const id = 'new1';
  const filter = {filter:'allSlots'};
  chooseScope(opOf(id));
  await settle();
  assert.deepEqual(srv.sent().at(-1).body.commands[0].body, {targets:filter});
  assert.deepEqual(draftNeedsOf(opOf(id)), {tool:true, geometry:false});
  toolEdit(id);
  await settle();
  assert.deepEqual([opOf(id).enabled, opOf(id).targets], [true, filter]);
  setTargets(opOf(id), {...opOf(id).targets, features:['p2']});
  await settle();
  assert.deepEqual(opOf(id).targets, {features:['p2']});
  chooseScope(opOf(id));
  await settle();
  assert.deepEqual(opOf(id).targets, filter, 'All slots directly replaces a single pick');
  await undo(); await settle();
  assert.deepEqual(opOf(id).targets, {features:['p2']}, 'undo recovers the individual pick');
  setTargets(opOf(id), {});
  await settle();
  assert.deepEqual([opOf(id).enabled, opOf(id).targets], [false, {empty:true}]);
  assert.match(applyHold().why, /needs geometry/);
  chooseScope(opOf(id));
  await settle();
  assert.deepEqual(srv.sent().at(-1).body.commands[0].body, {targets:filter, enabled:true});
  await undo(); await settle();
  assert.deepEqual([opOf(id).enabled, opOf(id).targets], [false, {empty:true}]);
  setTargets(opOf(id), {chains:[{edges:['a']},{edges:['b']}]});
  await settle();
  assert.equal(opOf(id).enabled, true);
  chooseScope(opOf(id));
  await settle();
  assert.deepEqual(opOf(id).targets, filter, 'choosing the named scope replaces its prior primary selection');
  geometryTargets(opOf(id), {targets:null});
  await settle();
  assert.deepEqual(srv.sent().at(-1).body.commands[0].body, {targets:{empty:true}, enabled:false});
  assert.match(applyHold().why, /needs geometry/);
  discardPreview();
  await settle();
});

test('the whole part is an explicit choice: chosen first it rides on the tool, chosen last it switches on alone, and undo asks again', async (t) => {
  const srv = await open(t);
  draftToolpath('top', 'face');
  await settle();
  const id = 'new1';
  let from = srv.log.length;
  chooseScope(opOf(id));
  await settle();
  assert.deepEqual(srv.sent(from).map((r) => r.body.commands[0].body), [{targets:{whole:true}}]);
  assert.deepEqual(draftNeedsOf(opOf(id)), {tool:true, geometry:false});
  toolEdit(id);
  await settle();
  assert.deepEqual(srv.sent(from).map((r) => r.body.commands?.[0].body ?? r.body), [{targets:{whole:true}}, {toolId:'T5', enabled:true}]);
  assert.equal(draftOf(opOf(id)), null);
  await undo();
  await settle();
  assert.deepEqual(draftNeedsOf(opOf(id)), {tool:true, geometry:false});
  await undo();
  await settle();
  assert.deepEqual(draftNeedsOf(opOf(id)), {tool:true, geometry:true});
  assert.equal(opOf(id).enabled, false);
  // Tool first, whole part last: the whole part alone switches it on.
  from = srv.log.length;
  toolEdit(id);
  await settle();
  chooseScope(opOf(id));
  // Waiting for that switch-on, it is still a draft and Apply waits.
  assert.ok(draftOf(opOf(id)));
  assert.ok(applyHold());
  await settle();
  assert.deepEqual(srv.sent(from).map((r) => r.body.commands?.[0].body ?? r.body), [{toolId:'T5'}, {targets:{whole:true}, enabled:true}]);
  assert.equal(applyHold(), null);
  await undo();
  await settle();
  assert.deepEqual([opOf(id).enabled, draftNeedsOf(opOf(id))], [false, {tool:false, geometry:true}]);

  // A kind that offers no scope takes none, whatever its minimum count.
  draftToolpath('top', 'swarf');
  await settle();
  const swarf = 'new2';
  chooseScope(opOf(swarf));
  toolEdit(swarf);
  await settle();
  assert.deepEqual([opOf(swarf).enabled, draftNeedsOf(opOf(swarf))], [false, {tool:false, geometry:true}]);
  // Two drafts: the pill names the first and counts the rest.
  assert.equal(draftStatus().text, 'Face: needs geometry (+1 more)');
  discardPreview();
  await settle();
});

test('unfinished inputs never cut: switching on or copying a draft is refused unsent, and losing an input switches it off in that edit', async (t) => {
  const srv = await open(t);
  draftToolpath('top', 'face');
  await settle();
  const id = 'new1';
  let from = srv.log.length;
  // The right-click menu's switch and copy, or any other route.
  opAction(opOf(id), 'toggle');
  await settle();
  assert.match(toastSig.value.text, /Face: needs a tool and geometry before it is switched on/);
  opAction(opOf(id), 'duplicate');
  await settle();
  assert.match(toastSig.value.text, /before it can be copied/);
  assert.deepEqual(srv.sent(from), []);
  assert.equal(opOf(id).enabled, false);
  // Complete, then the last pick taken away: off again in the same edit.
  toolEdit(id);
  setTargets(opOf(id), {features:['p2']});
  await settle();
  assert.equal(opOf(id).enabled, true);
  from = srv.log.length;
  setTargets(opOf(id), {features:[]});
  await settle();
  assert.deepEqual(srv.sent(from).map((r) => r.body.commands[0].body), [{targets:{features:[], empty:true}, enabled:false}]);
  assert.deepEqual(draftNeedsOf(opOf(id)), {tool:false, geometry:true});
  // With picks and a tool, the tool handed back to the plan: off again.
  setTargets(opOf(id), {features:['p3']});
  await settle();
  from = srv.log.length;
  edit({type:'toolpath', op:opOf(id)}, TOOL, null, true);
  await settle();
  assert.deepEqual(srv.sent(from).map((r) => r.body), [{reset:['toolId'], enabled:false}]);
  assert.deepEqual(draftNeedsOf(opOf(id)), {tool:true, geometry:false});
  // A complete one switched off by hand is the operator's choice: not a draft.
  toolEdit(id);
  await settle();
  opAction(opOf(id), 'toggle');
  await settle();
  assert.deepEqual([opOf(id).enabled, draftOf(opOf(id)), applyHold()], [false, null, null]);
  // Toolpaths of the job keep their own switch: no draft rule applies.
  from = srv.log.length;
  opAction(opOf('rough'), 'toggle');
  await settle();
  assert.deepEqual(srv.sent(from).map((r) => r.body), [{enabled:false}]);
  discardPreview();
  await settle();
});

test('Apply asks again once the edits before it are in: a last input on its way lets it apply, a draft or geometry being picked keeps the preview open', async (t) => {
  const srv = await open(t);
  draftToolpath('top', 'face');
  await settle();
  const id = 'new1';
  toolEdit(id);
  await settle();
  // Apply pressed while unfinished: nothing applied, the draft opens.
  S.selected = 'rough';
  await applyPreview();
  await settle();
  assert.equal(srv.log.some((r) => r.path.endsWith('/preview/apply')), false);
  assert.deepEqual([S.preview.state, S.preview.applying, S.selected], ['open', false, id]);
  assert.match(toastSig.value.text, /Not applied yet\. Face: needs geometry/);
  // Geometry being picked holds it too, whichever toolpath is open.
  setGeometryEditor(opOf('rough'), {...idleEditor, draft:startDraft(geometryItems(opOf('rough')), 'faces')});
  assert.deepEqual(applyHold(), {why:'Rough: add or cancel the geometry being picked', op:'rough'});
  assert.ok(cancelGeometry(opOf('rough')));
  // The last input still on its way when Apply is pressed: Apply waits for it.
  const held = srv.hold('POST /api/jobs/job~1/commands');
  setTargets(opOf(id), {features:['p2']});
  assert.equal(applyHold().why, 'Sending picks');
  const applied = applyPreview();
  await settle();
  assert.equal(S.preview.applying, true);
  held.resolve();
  await applied;
  await settle();
  assert.equal(S.preview, null);
  assert.deepEqual([opOf(id).enabled, opOf(id).targets], [true, {features:['p2']}]);

  // Materially different: the draft deleted before Apply leaves nothing to wait for.
  draftToolpath('top', 'swarf');
  await settle();
  const swarf = opOf('new2');
  edit({type:'toolpath', op:opOf('rough')}, TOOL, 'T5');
  await settle();
  assert.ok(applyHold());
  opAction(swarf, 'delete');
  await settle();
  assert.equal(applyHold(), null);
  await applyPreview();
  await settle();
  assert.equal(S.preview, null);
  assert.deepEqual([opOf('new2'), opOf('rough').toolId], [undefined, 'T5']);
});

test('Apply waits for an in-flight face set save and keeps a refused draft open', async (t) => {
  const srv = await open(t);
  const op = opOf('rough');
  const draft = {...startDraft(itemsOf(op.targets, null), 'faces'), faces:[42]};
  const targets = {faces:['face-42'], faceSets:[1]};
  select(op.id);
  setGeometryEditor(op, {...idleEditor, draft});

  const refused = srv.hold('POST /api/jobs/job~1/commands');
  geometryTargets(op, {targets, applied:draft});
  assert.deepEqual(applyHold(), {why:'Saving geometry', op:op.id, queued:true});
  const firstApply = applyPreview();
  await settle();
  assert.equal(S.preview.applying, true);
  assert.equal(srv.log.some(({path}) => path.endsWith('/preview/apply')), false);
  refused.resolve('Geometry write refused');
  await firstApply;
  assert.equal(S.preview.applying, false);
  assert.match(geometryEditor(op).draft.message, /Geometry write refused/);
  assert.equal(srv.log.some(({path}) => path.endsWith('/preview/apply')), false);

  const accepted = srv.hold('POST /api/jobs/job~1/commands');
  geometryTargets(opOf('rough'), {targets, applied:geometryEditor(op).draft});
  const secondApply = applyPreview();
  await settle();
  assert.equal(S.preview.applying, true);
  accepted.resolve();
  await secondApply;
  assert.equal(S.preview, null);
  assert.deepEqual(opOf(op.id).targets, targets);
});

test('one Apply saves valid picked geometry and applies the preview in order', async (t) => {
  const srv = await open(t);
  const op = opOf('rough');
  select(op.id);
  const draft = startDraft(itemsOf(op.targets, null), 'faces');
  setGeometryEditor(op, {...idleEditor, draft});
  await applyPreview();
  assert.equal(S.preview, null, 'an empty draft remains local');
  assert.equal(srv.log.some(({path}) => path.endsWith('/commands')), false);

  setGeometryEditor(op, {...idleEditor, draft:{...draft, faces:[42]}});
  const refused = srv.hold('POST /api/jobs/job~1/commands');
  const failed = applyPreview();
  await settle();
  refused.resolve('Geometry write refused');
  await failed;
  assert.equal(S.preview.applying, false);
  assert.deepEqual(geometryEditor(op).draft.faces, [42]);
  assert.equal(srv.log.some(({path}) => path.endsWith('/preview/apply')), false);

  await applyPreview();
  assert.equal(S.preview, null);
  assert.deepEqual(opOf(op.id).targets, {...op.targets, faces:[42]});
  assert.equal(srv.log.filter(({path}) => path.endsWith('/preview/apply')).length, 1);
});

test('Apply leaves earlier preview edits open when a queued pick fails', async (t) => {
  const srv = await open(t);
  toolEdit('rough');
  await settle();
  const refused = srv.hold('POST /api/jobs/job~1/commands');
  setTargets(opOf('rough'), {features:['p2']});
  assert.equal(applyHold().queued, true);
  const applying = applyPreview();
  await settle();
  refused.resolve('Geometry write refused');
  await applying;
  assert.deepEqual([S.preview.applying, S.preview.steps, opOf('rough').targets], [false, 1, {features:['p1']}]);
  assert.equal(srv.log.some(({path}) => path.endsWith('/preview/apply')), false);
});

test('a first geometry Apply cannot overwrite a newer job revision', async (t) => {
  const srv = await open(t);
  const op = opOf('rough');
  select(op.id);
  const draft = {...startDraft(itemsOf(op.targets, null), 'faces'), faces:[42]};
  setGeometryEditor(op, {...idleEditor, draft});
  const newer = srv.jobs.get('job').snap;
  newer.rev++;
  newer.setups[0].ops[0].targets = {features:['p2']};
  await applyPreview();
  assert.equal(S.preview.applying, false);
  assert.deepEqual(opOf(op.id).targets, {features:['p2']});
  assert.equal(geometryEditor(op).draft, null);
  assert.match(toastSig.value.text, /job changed/);
  assert.equal(srv.log.some(({path}) => path.endsWith('/commands') || path.endsWith('/preview/apply')), false);
});

test('Apply keeps earlier edits in the preview if an in-flight geometry write fails after leaving its editor', async (t) => {
  const srv = await open(t);
  toolEdit('rough');
  await settle();
  const op = opOf('rough');
  const draft = {...startDraft(itemsOf(op.targets, null), 'faces'), faces:[42]};
  select(op.id);
  setGeometryEditor(op, {...idleEditor, draft});
  const refused = srv.hold('POST /api/jobs/job~1/commands');
  geometryTargets(op, {targets:{faces:['face-42'], faceSets:[1]}, applied:draft});
  const applying = applyPreview();
  select(null);
  assert.equal(geometryEditor(op).draft, draft);
  refused.resolve('Geometry write refused');
  await applying;
  assert.deepEqual([S.preview.applying, S.preview.steps, opOf(op.id).toolId], [false, 1, 'T5']);
  assert.match(geometryEditor(op).draft.message, /Geometry write refused/);
  assert.equal(srv.log.some(({path}) => path.endsWith('/preview/apply')), false);
});

test('operation drafts stay separate through saves, Undo, Redo, deletion and Discard', async (t) => {
  const srv = server(t);
  srv.add('job');
  const base = srv.jobs.get('job').snap;
  base.setups[0].ops.push({...clone(base.setups[0].ops[0]), id:'other', name:'Other', targets:{faces:[5]}});
  await attach('job');
  await settle();
  const draft = (id, face, row = null) => {
    select(id);
    const op = opOf(id);
    const items = geometryItems(op);
    const opened = startDraft(items, 'faces', row);
    const next = pickFaces(opened, [face], heldFaces(items, opened));
    setGeometryEditor(op, {...idleEditor, draft:next});
    return next;
  };
  const picking = (id) => geometryEditor(opOf(id)).draft;
  toolEdit('rough');
  await settle();
  const first = draft('rough', 42);
  const other = draft('other', 6, 0);
  assert.deepEqual(other.faces, [5, 6]);
  assert.equal(geometryForApply(), null, 'two drafts require separate confirmation');
  const before = srv.sent().length;
  await applyPreview();
  assert.equal(srv.sent().length, before);

  select('rough');
  geometryTargets(opOf('rough'), {targets:{faces:[42]}, applied:first});
  select('other');
  await settle();
  assert.equal(picking('rough'), null);
  assert.equal(picking('other'), other);
  assert.deepEqual(opOf('other').targets, {faces:[5]});

  draft('rough', 43, 0);
  await undo();
  assert.deepEqual(opOf('rough').targets, {features:['p1']});
  assert.equal(picking('rough'), null, 'Undo changed the saved geometry being edited');
  assert.equal(picking('other'), other);
  await redo();
  assert.deepEqual(opOf('rough').targets, {faces:[42]});
  assert.equal(picking('rough'), null, 'Redo cannot revive the invalidated draft');
  opAction(opOf('other'), 'delete');
  await settle();
  assert.equal(opOf('other'), undefined);
  await undo();
  assert.equal(picking('other'), null, 'a restored operation does not inherit its deleted draft');

  draft('rough', 44);
  draft('other', 7);
  discardPreview();
  await settle();
  assert.equal(S.preview, null);
  assert.equal(S.geometryEditors.size, 0);
  assert.deepEqual(S.job.setups[0].ops.map(({targets}) => targets), [{features:['p1']}, {faces:[5]}]);
});

test('a different setup can be inspected but moving the draft owner invalidates the pick', async (t) => {
  const srv = server(t);
  srv.add('job');
  const original = srv.jobs.get('job').snap;
  original.setups.push({id:'side', frame:{originModel:[10, 0, 0]}, ops:[
    {...clone(original.setups[0].ops[0]), id:'other'},
  ]});
  await attach('job');
  await settle();
  const rough = opOf('rough');
  select(rough.id);
  const items = geometryItems(rough);
  const opened = startDraft(items, 'faces');
  const draft = pickFaces(opened, [42], heldFaces(items, opened));
  setGeometryEditor(rough, {...idleEditor, draft});
  select('other');
  assert.equal(geometryEditor(opOf('other')).draft, null);
  select(rough.id);
  assert.equal(geometryEditor(rough).draft, draft);
  const moved = {...clone(original), rev:original.rev + 1};
  moved.setups[1].ops.push(moved.setups[0].ops.pop());
  apply(moved);
  assert.equal(geometryEditor(opOf(rough.id)).draft, null);
  assert.equal(geometryForApply(), null);
});

test('a surface row stays available for display during planning and follows the accepted plan afterward', async (t) => {
  const srv = await open(t);
  const initial = srv.jobs.get('job').snap;
  const surface = {label:'Floor at Z−23', selector:{faces:[42]}, params:{additionalAxialStock:0}};
  initial.setups[0].ops[0].geometryGroups = [surface];
  apply(clone(initial));
  const planning = {...clone(initial), rev:initial.rev + 1, planning:true};
  delete planning.setups[0].ops[0].geometryGroups;
  apply(planning);
  const visible = editorGeometry(opOf('rough'), true);
  assert.deepEqual(visible.geometryGroups, [surface]);
  assert.equal(opOf('rough').geometryGroups, undefined);
  const differentKind = {...opOf('rough'), kind:'swarf'};
  assert.equal(editorGeometry(differentKind, true), differentKind);
  const ready = {...clone(planning), planning:false, planRevision:planning.rev};
  ready.setups[0].ops[0].geometryGroups = [{...surface, params:{additionalAxialStock:0.2}}];
  apply(ready);
  assert.equal(editorGeometry(opOf('rough'), false).geometryGroups[0].params.additionalAxialStock, 0.2);
});

test('planning leaves model-based surface assignment available and guards resolved groups', async (t) => {
  const srv = await open(t);
  const initial = srv.jobs.get('job').snap;
  apply({...clone(initial), rev:initial.rev + 1, planning:true, surfaceFaces:[42]});
  const op = opOf('rough');
  select(op.id);
  S.geometryTab = op.id;
  assert.equal(surfaceGroupsWaiting(op), false);
  assert.equal(surfaceGroupsWaiting({...op, kind:'slot'}), true);
  startSurfaceAssignment(op, 'machine');
  assert.ok(currentSurfaceAssignment());
  cancelSurfaceAssignment();
});
test('drafts belong to their preview: Discard and another job forget them', async (t) => {
  const srv = await open(t);
  srv.add('other', 1);
  draftToolpath('top', 'face');
  await settle();
  assert.ok(draftStatus());
  discardPreview();
  await settle();
  assert.deepEqual([S.preview, draftStatus(), applyHold()], [null, null, null]);
  draftToolpath('top', 'face');
  await settle();
  globalThis.confirm = () => true;
  t.after(() => { delete globalThis.confirm; });
  await attach('other');
  await settle();
  assert.deepEqual([S.jobId, S.preview, draftStatus()], ['other', null, null]);
});

test('a preview never claims the job can post: what stands is said, a draft before an empty program, a fault before a draft', () => {
  const job = (readiness, more = {}) => ({rev:2, planRevision:2, setups:[{id:'s', ops:[{id:'a'}]}], readiness, ...more});
  const draft = {op:'d', text:'Face: needs a tool'};
  assert.deepEqual(pill(job({state:'ready'}), {preview:true}), {tone:'', text:'Nothing to fix'});
  assert.deepEqual(pill(job({state:'ready', warnings:1}), {preview:true}), {tone:'warn', text:'1 warning'});
  assert.deepEqual(pill(job({state:'ready', warnings:2, coverage:{leftOut:1}}), {preview:true}), {tone:'warn', text:'1 toolpath is not in the program'});
  for (const p of [pill(job({state:'ready', warnings:3}), {preview:true}), pill(job({state:'ready'}), {preview:true})]) {
    assert.equal(p.post, undefined);
    assert.doesNotMatch(p.text, /post/i);
  }
  // Outside a preview the same jobs still say so.
  assert.deepEqual(pill(job({state:'ready', warnings:1})), {tone:'warn', text:'Can post with 1 warning', post:true});
  // The only toolpath a draft: the empty program is the draft's to say.
  const empty = job({state:'blocked', blockers:[{text:'No toolpaths yet: no strategies are available'}]}, {programEmpty:true});
  assert.deepEqual(pill(empty, {preview:true, draft}), {tone:'', text:'Face: needs a tool', draft:'d'});
  // A blocker of the plan, a failed plan, or no server come first.
  const gouge = job({state:'blocked', blockers:[{text:'Gouge in Rough', target:{op:'a'}}]});
  assert.deepEqual(pill(gouge, {preview:true, draft}), {tone:'bad', text:'Gouge in Rough', target:{op:'a'}});
  assert.equal(pill(job({state:'ready'}, {planError:{message:'Plan failed'}}), {preview:true, draft}).text, 'Plan failed');
  assert.equal(pill(job({state:'ready'}), {preview:true, draft, offline:'Not reachable'}).text, 'Not reachable');
  // Busy and warnings give way to the draft.
  assert.deepEqual(pill(job({state:'checking'}), {preview:true, draft, planning:true}).draft, 'd');
  // The issues list heads the same way.
  assert.equal(issuesHead([], 'ready', true).text, 'Nothing open.');
  assert.equal(issuesHead([{severity:'warn'}], 'ready', true).text, '1 warning');
  assert.equal(issuesHead([{severity:'warn', kind:'leftOut'}], 'ready', true).text, '1 toolpath is not in the program');
  assert.equal(issuesHead([{severity:'blocks-post'}], 'ready', true).text, '1 to fix before posting');
  assert.equal(issuesHead([{severity:'warn'}], 'ready').text, 'Can post with 1 warning');
});
