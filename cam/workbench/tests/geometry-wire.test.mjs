// The Geometry tab's draft driven through the workbench's actual hover,
// click, key and save handlers on a 10 mm square coupon, with a viewport
// that records what it is asked to draw and a server that answers in turn.
import assert from 'node:assert/strict';
import test from 'node:test';
import { Manifest } from '../contracts/manifest.js';

globalThis.document ??= {addEventListener() {}, querySelector() { return null; }, visibilityState:'hidden', activeElement:null};
globalThis.location ??= {origin:'http://127.0.0.1/'};
const { S, jobState, lensSig, setViewport, toastSig } = await import('../src/app/state.ts');
const { applyPreview } = await import('../src/app/preview.ts');
const { click, featuresBox, hover, onPickStep, operationPartBounds, pickBox, pickChip, pickMode, removeLastPick, startAxialPointPick, targetsOf, untarget } = await import('../src/app/picking.ts');
const { withoutTarget } = await import('../contracts/features.js');
const geo = await import('../src/app/geometry.ts');
const { applyDraft, closeDraft, flipDraftSide, heldFaces, offsetDraft, pickFaces, pickWallRun, placeDraft, reverseDraft, startDraft, wrappedExtent } = await import('../src/lib/geometryEdit.ts');
const { api } = await import('../src/api.ts');
const { opAction } = await import('../src/app/edits.ts');
const { openTab, targetSpec } = await import('../src/app/inspect.ts');
const { deselect, select, toggleMenu } = await import('../src/app/select.ts');
const { onKey } = await import('../src/app/keys.ts');

// A square floor 0..10 in X and Y, its rim as four edges, an upright wall
// face, another floor, and an edge 30 mm away touching nothing.
const at = {0:[0, 0, 0], 1:[10, 0, 0], 2:[10, 10, 0], 3:[0, 10, 0], 4:[40, 0, 0], 5:[50, 0, 0]};
const edge = (n, a, b) => ({id:`edge-${n}`, kind:'edge', vertices:[a, b], faces:['face-1'], points:[at[a], at[b]]});
const face = (id, normal, looks) => ({id, kind:'plane', shape:'plane', faces:[id], normal, looks});
const edges = [edge(0, 0, 1), edge(1, 1, 2), edge(2, 2, 3), edge(3, 3, 0), edge(4, 4, 5)];
const features = [face('face-1', [0, 0, 1], 'up'), face('face-2', [0, 1, 0], 'upright'), face('face-3', [0, 0, 1], 'up'), ...edges];
const points = (...ids) => ids.map((id) => edges.find((e) => e.id === id).points);
const length = (lines) => lines.reduce((sum, [a, b]) => sum + Math.hypot(...a.map((v, i) => v - b[i])), 0);

// Screen pixels are 10 per mm; the pointer is over the given part point.
const pointer = (x, y) => ({x:x * 10, y:y * 10});
const view = {
  active:'top', layers:{}, picking:false, lit:[[], [], []], lines:null, under:null,
  canvas:{getBoundingClientRect:() => ({left:0, top:0}), style:{}},
  pick(x, y) { return this.under == null ? null : {face:this.under, point:{toArray:() => [x/10, y/10, 0]}}; },
  viewRay:(x, y) => ({origin:[x/10, y/10, 20], direction:[0, 0, -1]}),
  project:(p) => ({x:p[0] * 10, y:p[1] * 10}), seen:() => true, markAt:() => null,
  setPicking(on, picker) { this.picking = on; this.activePicker = picker; },
  setHighlight(saved = [], hover = [], draft = []) { this.lit = [saved, hover, draft]; },
  setLines(saved = [], labels = [], draft = [], proposed = [], boundary = []) { this.lines = {saved, labels, draft, proposed, boundary}; },
  undive() {}, setEditing() {}, setAxis() {}, previewTool() {}, holdTool() {}, setBodyLook() {}, setSnaps() {}, setPlanes() {}, setTurn() {}, emphasize() {},
};
setViewport(view);

const primary = (label, options = {}) => ({id:'primary', label, inputs:['faces', 'chain'], chainKinds:['open','closed'], chainExtensions:true, ...options});
const geometry = (editor, label, options = {}, roles = []) => ({editor, label, absence:'required', roles:[primary(label, options), ...roles]});

function open(previewing = true) {
  const op = {id:'trace', kind:'trace', name:'Trace', params:{}, targets:{}};
  const setup = {id:'top', frame:{rotation:[[1, 0, 0], [0, 1, 0], [0, 0, 1]]}, ops:[op]};
  const manifest = new Manifest({
    toolpathKinds:[{id:'trace', name:'Trace floors', schema:{targets:{faces:['floor'], geometry:geometry('trace', 'Curves')}}}],
    featureKinds:[{id:'plane', label:'Plane', address:'faces', generic:true}, {id:'edge', label:'Edge', address:'edges'},
      {id:'bore', label:'Bore', dimensions:'Ø{dia}', address:'features'}],
    operationRoute:[{id:'geometry', label:'Geometry', targets:true}],
  });
  // Geometry is edited in a preview, open here from the start.
  const job = {jobId:'test', rev:1, setups:[setup]};
  Object.assign(S, jobState('test'), {manifest, selected:op.id, job,
    doc:{ops:new Map([[op.id, op]]), opSetup:new Map([[op.id, setup.id]])},
    preview:previewing ? {baseId:'base', baseRev:1, jobId:'test', baseJob:job, state:'open', applying:false, steps:0, undone:0, labels:[]} : null});
  S.features.set(setup.id, features);
  Object.assign(view, {picking:false, lit:[[], [], []], lines:null, under:null});
  lensSig.value = null;
  onPickStep(op);
  return op;
}
const draftOf = (op) => geo.geometryEditor(op).draft;
const start = geo.choosePicking;
const flush = async () => { for (let i = 0; i < 4; i++) await new Promise(setImmediate); };
// What GeometryEditor's Add or Save does with the draft.
const add = (op) => geo.geometryTargets(op, {...applyDraft(targetsOf(op), geo.geometryItems(op), draftOf(op)), applied:draftOf(op)});

test('the tab shows the part and its picks but takes no clicks until an explicit choice starts one item', () => {
  const op = open();
  assert.equal(view.picking, true);
  assert.equal(pickBox(op), null);
  assert.equal(S.cutLive, null);
  click(pointer(5, 0));
  assert.deepEqual(op.targets, {});
  start(op, 'chain');
  assert.equal(pickBox(op), 'geometry');
  // The view names the live draft, whose confirm and cancel stay in the editor.
  assert.deepEqual(pickChip(), {what:'Picking edges', state:'Nothing picked', role:'area', done:false});
  // Another box takes the clicks; the draft waits, then a press on it takes them back.
  S.cutLive = {op:op.id};
  assert.equal(pickBox(op), 'cut');
  geo.resumeGeometry(op);
  assert.equal(pickBox(op), 'geometry');
  assert.equal(S.cutLive, null);
});

for (const option of ['dia', 'plane']) {
  test(`same ${option} lasts only for the current run of feature picks`, () => {
    const op = open();
    opAction(op, 'live-field', {key:''});
    const toggle = () => opAction(op, 'same-' + option, {value:true});
    toggle();
    opAction(op, 'live-field', {key:''});
    assert.deepEqual(S.cutLive, {op:op.id, expand:option});
    opAction(op, 'live-field', {key:'', stop:true});
    assert.equal(S.cutLive, null);
    toggle();
    assert.equal(S.cutLive, null, 'an event from a closed box cannot rearm it');
    opAction(op, 'live-field', {key:''});
    assert.deepEqual(S.cutLive, {op:op.id});
    toggle();
    opAction(op, 'pick-type', {value:'faces'});
    assert.deepEqual(S.cutLive, {op:op.id});
  });
}

test('a chain grows by the shortest route from either open end to the one edge pointed at', () => {
  const op = open();
  start(op, 'chain');
  hover(pointer(5, 0));
  assert.equal(lensSig.value.title, 'Edge');
  assert.deepEqual(view.lines.proposed, points('edge-0'));
  click(pointer(5, 0));
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
  assert.deepEqual(view.lines.draft.slice(0, 1), points('edge-0'));
  assert.deepEqual(view.lit[2], []);
  // The far side: two 10 mm routes tie, either way 20 mm and two edges.
  hover(pointer(5, 10));
  assert.equal(view.lines.proposed.length, 2);
  assert.equal(length(view.lines.proposed), 20);
  assert.ok(view.lines.proposed.some((l) => l === edges[2].points));
  // An edge joined to neither end is refused, and a click on it changes nothing.
  hover(pointer(45, 0));
  assert.equal(lensSig.value.no, 'Not joined to this chain');
  assert.deepEqual(view.lines.proposed, []);
  click(pointer(45, 0));
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
  assert.equal(draftOf(op).message, 'Not joined to this chain');
  click(pointer(10, 5));
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0', 'edge-1']);
  // Auto close offers the two remaining sides; pointing at it, off the
  // part, draws them offered.
  hover(null);
  assert.deepEqual(view.lines.proposed, []);
  const [{chain:closing}] = geo.closingRoutes(op);
  assert.equal(closing.closed, true);
  assert.deepEqual([...closing.edges].sort(), ['edge-0', 'edge-1', 'edge-2', 'edge-3']);
  geo.geometryListHover(op, {chain:closing, closing:true});
  assert.deepEqual(new Set(view.lines.proposed), new Set(points('edge-2', 'edge-3')));
  geo.geometryListHover(op, null);
  // Backspace takes back one click at a time; Esc drops the draft. Nothing was saved.
  assert.equal(removeLastPick(), true);
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
  removeLastPick();
  assert.equal(draftOf(op).chain, null);
  assert.equal(removeLastPick(), true);
  assert.equal(geo.cancelGeometry(op), true);
  assert.equal(draftOf(op), null);
  assert.deepEqual(op.targets, {});
});

test('planar guide and area editors prefer the full rim, and a wall route remains an explicit choice', () => {
  const op = open();
  const targets = S.manifest.kind('trace').schema.targets;
  targets.geometry = geometry('area', 'Area', {planarRims:true});
  const rim = ['edge-0','edge-1','edge-2','edge-3'], wall = ['edge-0','edge-5','edge-6','edge-7'];
  const p = [10,0,-1], q = [0,0,-1];
  const seams = [
    {...edge(5,1,6), points:[at[1],p]},
    {...edge(6,6,7), points:[p,q]},
    {...edge(7,7,0), points:[q,at[0]]},
  ];
  S.features.set('top', [{...features[0], wires:[rim]}, {...features[1], wires:[wall]}, ...edges, ...seams]);
  start(op, 'chain');
  click(pointer(5, 0));
  hover(null);
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
  const routes = geo.closingRoutes(op);
  assert.deepEqual(routes.map(r => r.chain.edges), [rim, wall]);
  for (const editor of ['contour', 'chamfer']) {
    targets.geometry.roles[0].planarRims = ['area', 'contour', 'chamfer'].includes(editor);
    targets.geometry.editor = editor;
    assert.deepEqual(geo.closingRoutes(op), routes, editor);
    assert.deepEqual(draftOf(op).chain, {edges:['edge-0'], closed:false, reversed:false});
  }
  targets.geometry.editor = 'contour';
  for (const {chain, rim} of routes) {
    geo.geometryListHover(op, {chain, closing:true});
    assert.deepEqual(view.lines.proposed, rim ? points('edge-1','edge-2','edge-3') : seams.map(e => e.points));
    geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft:closeDraft(draftOf(op), chain)});
    assert.deepEqual(draftOf(op).chain.edges, chain.edges);
    assert.deepEqual(view.lines.proposed, []);
    geo.geometryHistory(op, false);
    assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
    assert.deepEqual(op.targets, {});
  }
  // A physical index makes the former wall a level rim. Free curves
  // and wrapped or swarf guides keep the original 3D route.
  S.job.setups[0].frame.rotation = [[1,0,0],[0,0,1],[0,-1,0]];
  op.orientation = {kind:'tool_axis',axis:[0,0,1]};
  assert.deepEqual(geo.closingRoutes(op), [{chain:routes[1].chain,rim:true}]);
  op.orientation = null;
  for (const editor of ['trace', 'rotary', 'surface']) {
    targets.geometry.roles[0].planarRims = ['area', 'contour', 'chamfer'].includes(editor);
    targets.geometry.editor = editor;
    assert.deepEqual(geo.closingRoutes(op), [routes[1]], editor);
  }
});

test('with no closed chains taken, Auto close is never offered', () => {
  const op = open();
  S.manifest.kind('trace').schema.targets.geometry.roles[0].chainKinds = ['open'];
  start(op, 'chain');
  click(pointer(5, 0));
  click(pointer(10, 5));
  click(pointer(5, 10));
  assert.equal(draftOf(op).chain.edges.length, 3);
  assert.deepEqual(geo.closingRoutes(op), []);
});

test('seat completion previews only missing sectors, preserves partial picks and undoes as one step', () => {
  const op = open();
  const targets = S.manifest.kind(op.kind).schema.targets;
  targets.geometry = geometry('chamfer', 'Edges', {faceCompletion:'seat'});
  targets.faces = ['surface'];
  const patch = (id, group, degrees) => ({...face('face-' + id, null, 'curved'), shape:'cone', seat:{group, degrees}});
  S.features.set('top', [patch(1,1,90), patch(2,1,90), patch(3,1,180), patch(4,4,180), patch(5,4,180),
    patch(6,6,180), patch(7,6,180)]);
  op.targets = {faces:[1, 'face-4']};
  const offer = {extra:['face-2','face-3','face-5'], spans:[90,180]};
  assert.deepEqual(geo.seatPicks(op), offer);
  const items = geo.geometryItems(op);
  const draft = startDraft(items, 'faces', 0);
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft});
  assert.deepEqual(geo.seatPicks(op), offer);
  geo.geometryListHover(op, {faces:offer.extra});
  assert.deepEqual(view.lit, [offer.extra, [], ['face-1','face-4']]);
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft:pickFaces(draft, offer.extra, heldFaces(items, draft))});
  assert.equal(geo.seatPicks(op), undefined);
  assert.deepEqual(applyDraft(op.targets, items, draftOf(op)).targets.faces, [1, 'face-4', ...offer.extra]);
  geo.geometryHistory(op, false);
  assert.deepEqual(draftOf(op).faces, [1,'face-4']);
  assert.deepEqual(op.targets, {faces:[1,'face-4']});
  geo.cancelGeometry(op);
  op.targets = {faces:[1,2,4], faceSetSizes:[1,2]};
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft:startDraft(geo.geometryItems(op), 'faces', 0)});
  assert.deepEqual(geo.seatPicks(op), {extra:['face-3'], spans:[180]});
  targets.faces = ['floor'];
  assert.equal(geo.seatPicks(op), undefined);
  targets.faces = ['surface'];
  delete targets.geometry.roles[0].faceCompletion;
  targets.geometry.editor = 'surface';
  assert.equal(geo.seatPicks(op), undefined);
});

test('Finish walls shows partial cylinders and completes only their connected stages on request', () => {
  const op = open();
  const targets = S.manifest.kind(op.kind).schema.targets;
  targets.geometry = geometry('contour', 'Walls', {faceCompletion:'cylinder'});
  targets.faces = ['surface'];
  const patch = (id, group, degrees) => ({...face('face-' + id, null, 'curved'),
    shape:'cylinder', radius:3, cylinder:{group, degrees}});
  S.features.set('top', [patch(0,0,90), patch(1,0,270), patch(2,2,180), patch(3,2,180),
    patch(4,4,180), patch(5,4,180)]);
  start(op, 'faces');
  view.under = 'face-0';
  hover(pointer(1, 1));
  assert.equal(lensSig.value.word, '90° face');
  click(pointer(1, 1));
  view.under = 'face-2';
  hover(pointer(5, 5));
  assert.equal(lensSig.value.word, '180° face');
  click(pointer(5, 5));
  hover(null);
  assert.deepEqual(draftOf(op).faces, ['face-0','face-2']);
  const offer = geo.seatPicks(op);
  assert.deepEqual(offer, {extra:['face-1','face-3'], spans:[90,180], cylinders:true});
  geo.geometryListHover(op, {faces:offer.extra});
  assert.deepEqual(view.lit, [offer.extra, [], ['face-0','face-2']]);
  const items = geo.geometryItems(op);
  const draft = draftOf(op);
  assert.deepEqual(applyDraft(op.targets, items, draft).targets.faces, ['face-0','face-2']);
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft:pickFaces(draft, offer.extra, heldFaces(items, draft))});
  assert.equal(geo.seatPicks(op), undefined);
  assert.deepEqual(draftOf(op).faces, ['face-0','face-2','face-1','face-3']);
  geo.geometryHistory(op, false);
  assert.deepEqual(draftOf(op).faces, ['face-0','face-2']);
  op.orientation = {z:{direction:[1,0,0]}};
  assert.equal(geo.seatPicks(op), undefined);
  delete op.orientation;
  delete targets.geometry.roles[0].faceCompletion;
  assert.equal(geo.seatPicks(op), undefined);
  targets.geometry.editor = 'chamfer';
  assert.equal(geo.seatPicks(op), undefined);
});

test('Wrapped Pocket previews tangent ends and saves only the requested face set', async (t) => {
  // The mock acknowledges revisions but never serves a completed plan.
  t.mock.timers.enable({apis:['setTimeout']});
  const op = open();
  const targets = S.manifest.kind(op.kind).schema.targets;
  targets.geometry = geometry('wrapped', 'Pocket floor', {faceCompletion:'wrappedEnds', maxFacesWithChains:1});
  targets.faces = ['surface'];
  const ends = ['face-6','face-2'];
  const floor = {...face('face-0', null, 'curved'), shape:'cylinder', wrappedEnds:{faces:ends, diameter:7.25}};
  S.features.set('top', [face(ends[1], [0,1,0], 'upright'), floor, face(ends[0], [0,0,1], 'up'), features[0]]);
  const sent = [];
  t.mock.method(api, 'commands', async (id, commands) => {
    sent.push(commands[0].body);
    op.targets = structuredClone(commands[0].body.targets);
    return {rev:sent.length + 1};
  });
  const toggle = (ids) => {
    const items = geo.geometryItems(op);
    const draft = draftOf(op) ?? startDraft(items, 'faces', 0);
    geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft:pickFaces(draft, ids, heldFaces(items, draft))});
  };
  start(op,'faces');
  view.under = floor.id;
  click(pointer(1,1));
  hover(null);
  const offer = {diameter:7.25, selected:[], missing:ends};
  assert.deepEqual(geo.wrappedEndPicks(op), offer);
  assert.equal(geo.seatPicks(op), undefined);
  geo.geometryListHover(op, {faces:offer.missing});
  assert.deepEqual(view.lit, [ends, [], [floor.id]]);
  toggle(ends);
  geo.geometryHistory(op, false);
  assert.deepEqual(draftOf(op).faces, [floor.id]);
  add(op);
  await flush();
  assert.deepEqual(sent, [{targets:{faces:[floor.id]}}]);
  assert.deepEqual(geo.wrappedEndPicks(op), offer);
  toggle([ends[1]]);
  const partial = geo.wrappedEndPicks(op);
  assert.deepEqual(partial, {diameter:7.25, selected:[ends[1]], missing:[ends[0]]});
  assert.equal(wrappedExtent(partial), '1 rounded end missing');
  assert.equal(wrappedExtent(geo.wrappedEndPicks(op, null)), 'Cylindrical floor only · 2 ends excluded',
    'leaving Geometry describes the saved face set while the in-progress edit stays available');
  toggle(partial.missing);
  add(op);
  await flush();
  assert.deepEqual(sent[1], {targets:{faces:[floor.id, ends[1], ends[0]]}});
  op.targets = {faces:[2,0,'face-6']};
  const all = geo.wrappedEndPicks(op);
  assert.deepEqual(all, {diameter:7.25, selected:ends, missing:[]});
  assert.equal(wrappedExtent(geo.wrappedEndPicks(op, null)), 'Floor and both rounded ends');
  toggle(all.selected);
  assert.deepEqual(draftOf(op).faces, [0]);
  geo.cancelGeometry(op);
  assert.deepEqual(op.targets.faces, [2,0,'face-6']);
  for (const selection of [{faces:[0,1]}, {faces:[0,2], faceSetSizes:[1,1]}, {faces:[0], chainSource:'other'},
    {faces:[0], chains:[{closed:true, edges:['edge-0']}]}, {faceContours:{faces:[0]}}, {faces:[2,6]}]) {
    op.targets = selection;
    assert.equal(geo.wrappedEndPicks(op), undefined);
  }
  for (const previous of [{chains:[{closed:true, edges:['edge-0']}]}, {faceContours:{faces:[0],loops:'outer'}}]) {
    op.targets = structuredClone(previous);
    start(op,'faces');
    toggle([floor.id]);
    assert.deepEqual(geo.wrappedEndPicks(op), offer);
    toggle(offer.missing);
    assert.deepEqual(applyDraft(op.targets, geo.geometryItems(op), draftOf(op)),
      {targets:{faces:[floor.id, ...ends]}});
    assert.equal(geo.geometryForApply(), null, 'Apply cannot silently replace the previous selection');
    geo.cancelGeometry(op);
    assert.deepEqual(op.targets, previous);
  }
  op.targets = {faces:[0]};
  delete targets.geometry.roles[0].faceCompletion;
  assert.equal(geo.wrappedEndPicks(op), undefined);
});

test('a rejected multi-floor contour stays editable with the exact cause, and Apply stops', async (t) => {
  t.mock.timers.enable({apis:['setTimeout']});
  const op = open();
  S.manifest.kind(op.kind).schema.targets.geometry = geometry('contour', 'Contours', {inputs:['faceContours']});
  const floor = (id, z, rim, hole) => ({...face(id, [0,0,1], 'up'), planePoint:[0,0,z], wires:[[rim],[hole]], outerWireCount:1});
  S.features.set('top', [floor('face-1', -2, 'edge-0', 'edge-1'), floor('face-3', -8, 'edge-2', 'edge-3'), ...edges]);
  start(op, 'faceContours');
  for (const id of ['face-1', 'face-3']) {
    view.under = id;
    click(pointer(5, 5));
  }
  geo.setContourLoops(op, 'outer');
  assert.deepEqual(view.lines.draft, points('edge-0', 'edge-2'));
  const before = draftOf(op);
  const message = 'Chains 1 and 2 have different floors (-2 mm and -8 mm).';
  const commands = t.mock.method(api, 'commands', async () => { throw Object.assign(new Error(message), {status:422}); });
  const apply = t.mock.method(api, 'applyPreview', async () => {});
  await applyPreview();
  assert.deepEqual(commands.mock.calls[0].arguments[1][0].body.targets, {faceContours:{faces:[1,3], loops:'outer'}});
  assert.equal(apply.mock.callCount(), 0);
  assert.equal(S.preview.applying, false);
  assert.equal(S.preview.steps, 0);
  assert.deepEqual(op.targets, {});
  assert.deepEqual(draftOf(op), {...before, message});
  assert.equal(toastSig.value.text, message);
  geo.geometryHistory(op, false);
  assert.deepEqual(draftOf(op).faces, ['face-1']);
  assert.equal(draftOf(op).message, undefined);
  assert.deepEqual(geo.geometryForApply().edit.targets, {faceContours:{faces:[1], loops:'outer'}});
});

test('a single floor click stays single until adding coplanar faces in one undo step', () => {
  const op = open();
  const floor = (id, x, z = -12) => ({...face(id, [0,0,1], 'up'), planePoint:[x, 1, z], z:-12});
  S.features.set('top', [floor('face-1', -25), floor('face-2', 25), floor('face-3', 34), floor('face-4', 43),
    floor('face-5', 62, -12.001), {...floor('face-6', 70), looks:'down', normal:[0,0,-1]},
    {...floor('face-7', 82), looks:'upright'}]);
  op.targets = {faces:[2]};
  assert.deepEqual(geo.coplanarPicks(op), ['face-1', 'face-3', 'face-4']);
  assert.equal(draftOf(op), null);
  op.targets = {faces:[2, 99]};
  assert.deepEqual(geo.coplanarPicks(op), [], 'no implicit repair of missing faces');
  op.targets = {faces:[2]};
  start(op, 'faces');
  assert.deepEqual(geo.coplanarPicks(op), []);
  assert.equal(S.cutLive, null);
  view.under = 'face-1';
  click(pointer(5, 5));
  hover(null);
  const draft = draftOf(op), items = geo.geometryItems(op);
  assert.deepEqual(draft.faces, ['face-1']);
  const extra = geo.coplanarPicks(op);
  assert.deepEqual(extra, ['face-3', 'face-4']);
  geo.geometryListHover(op, {faces:extra});
  assert.deepEqual(view.lit, [extra, [], ['face-1']]);
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft:pickFaces(draft, extra, heldFaces(items, draft))});
  assert.deepEqual(view.lit, [['face-2'], [], ['face-1', ...extra]]);
  assert.deepEqual(geo.coplanarPicks(op), []);
  geo.geometryHistory(op, false);
  assert.deepEqual(draftOf(op).faces, draft.faces);
  geo.geometryHistory(op, true);
  assert.deepEqual(op.targets, {faces:[2]});
  assert.deepEqual(applyDraft(op.targets, items, draftOf(op)).targets, {faces:[2, 'face-1', ...extra], faceSetSizes:[1,3]});
});

test('a saved mixed draft can grow from any selected plane and retains other sets on undo', () => {
  const op = open();
  const floor = (id, z) => ({...face(`face-${id}`, [0,0,1], 'up'), planePoint:[id,0,z]});
  S.features.set('top', [floor(1, -8), floor(2, -3), floor(3, -6), floor(4, -8),
    floor(5, -3), floor(6, -1), floor(7, -3)]);
  op.targets = {faces:[7, '01', 2, 'face-3'], faceSetSizes:[1,3]};
  assert.deepEqual(geo.coplanarPicks(op), [], 'an explicit destination is needed for multiple sets');
  const items = geo.geometryItems(op), draft = startDraft(items, 'faces', 1);
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft});
  const extra = geo.coplanarPicks(op);
  assert.deepEqual(extra, ['face-4', 'face-5']);
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft:pickFaces(draft, extra, heldFaces(items, draft))});
  assert.deepEqual(applyDraft(op.targets, items, draftOf(op)).targets, {faces:[...op.targets.faces, ...extra], faceSetSizes:[1,5]});
  geo.geometryHistory(op, false);
  assert.deepEqual(applyDraft(op.targets, items, draftOf(op)).targets, op.targets);
});

test('an indexed floor is compared in the setup frame and accepted along the current model axis', () => {
  const op = open();
  S.job.setups[0].frame = {rotation:[[1,0,0], [0,0,1], [0,-1,0]], originModel:[13,24,35]};
  const wall = (id, y, z) => ({...face(id, [0,1,0], 'upright'), planePoint:[5,y,z]});
  S.features.set('top', [wall('face-1', 7, 10), wall('face-2', 7, -5), wall('face-3', 6, 10)]);
  op.orientation = {kind:'tool_axis', axis:[0,0,1]};
  start(op, 'faces');
  view.under = 'face-1';
  click(pointer(5, 5));
  assert.deepEqual(geo.coplanarPicks(op), ['face-2']);
  op.orientation = {kind:'tool_axis', axis:[0,0,-1]};
  assert.deepEqual(geo.coplanarPicks(op), []);
  op.orientation = {kind:'rotary', a:90};
  assert.deepEqual(geo.coplanarPicks(op), []);
});

test('faces: only those the toolpath takes, one set saved on Add, a refused save keeps the draft', async (t) => {
  t.mock.timers.enable({apis:['setTimeout']});
  const op = open();
  start(op, 'faces');
  view.under = 'face-2';
  hover(pointer(5, 5));
  assert.equal(lensSig.value.no, 'The floor must face the tool squarely');
  click(pointer(5, 5));
  assert.deepEqual(draftOf(op).faces, []);
  view.under = 'face-1';
  click(pointer(5, 5));
  assert.deepEqual(draftOf(op).faces, ['face-1']);
  assert.deepEqual(view.lit[2], ['face-1']);
  assert.deepEqual(op.targets, {});

  const sent = [];
  api.commands = async (id, commands) => { sent.push(commands); throw Object.assign(new Error('Those faces are not floors.'), {status:422}); };
  const draft = draftOf(op);
  add(op);
  assert.equal(geo.geometrySaving(op), true);
  click(pointer(5, 5));
  assert.deepEqual(draftOf(op).faces, ['face-1'], 'no picks while saving');
  await flush();
  assert.deepEqual(sent, [[{action:'edit', target:'trace', body:{targets:{faces:['face-1']}}}]]);
  assert.equal(geo.geometrySaving(op), false);
  assert.deepEqual(draftOf(op).faces, draft.faces);
  assert.equal(draftOf(op).message, 'Those faces are not floors.');
  assert.deepEqual(op.targets, {});

  api.commands = async (id, commands) => { sent.push(commands); op.targets = commands[0].body.targets; return {rev:2}; };
  add(op);
  await flush();
  assert.equal(draftOf(op), null);
  assert.deepEqual(geo.geometryItems(op).faceSets, [['face-1']]);

  // A second set stays its own set while the host holds exactly these faces.
  start(op, 'faces');
  view.under = 'face-1';
  click(pointer(5, 5));
  assert.equal(draftOf(op).message, 'In another face set');
  view.under = 'face-3';
  click(pointer(5, 5));
  add(op);
  await flush();
  assert.deepEqual(geo.geometryItems(op).faceSets, [['face-1'], ['face-3']]);
  assert.deepEqual(op.targets, {faces:['face-1', 'face-3'], faceSetSizes:[1, 1]});
  assert.deepEqual(view.lit[0], ['face-1', 'face-3']);
  // Pointing at a set in the list shows it alone, even with the rest hidden.
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), hideSaved:true});
  assert.deepEqual(view.lit[0], []);
  geo.geometryListHover(op, {faces:['face-3']});
  assert.deepEqual(view.lit[0], ['face-3']);
  geo.geometryListHover(op, null);
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), hideSaved:false});

  // A planner refusal is an operation result, not an unsaved geometry
  // edit. Even if the plan arrives before save completion on another tab,
  // Apply must not submit the same selection again.
  const saved = startDraft(geo.geometryItems(op), 'faces', 1);
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft:saved});
  add(op);
  onPickStep(null);
  op.refusal = {title:'Nothing to cut on that face.'};
  S.job = {...S.job, rev:2, planRevision:2, planning:false};
  await flush();
  assert.equal(draftOf(op), null);
  assert.equal(geo.geometryForApply(), null);
  assert.equal(op.refusal.title, 'Nothing to cut on that face.');
  assert.deepEqual(op.targets, {faces:['face-1', 'face-3'], faceSetSizes:[1, 1]});
});

test('Apply opens the geometry tab for an unfinished pick on another tab', async (t) => {
  t.mock.timers.enable({apis:['setTimeout']});
  const op = open();
  start(op, 'faces');
  const draft = draftOf(op);
  onPickStep(null);
  S.ostep = {op:op.id, open:'passes'};
  await applyPreview();
  assert.deepEqual(S.ostep, {op:op.id, open:'geometry'});
  assert.equal(draftOf(op), draft);
  assert.equal(S.preview.applying, false);
  assert.equal(S.preview.steps, 0);
});

test('a draft waits while another tab is open and takes clicks again on return', () => {
  const op = open();
  start(op, 'chain');
  click(pointer(5, 0));
  onPickStep(null);
  assert.equal(pickBox(op), null);
  click(pointer(10, 5));
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
  onPickStep(op);
  assert.equal(pickBox(op), 'geometry');
  click(pointer(10, 5));
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0', 'edge-1']);
  assert.deepEqual(op.targets, {});
});

for (const kind of ['faces', 'chain']) {
  test(`an unapplied ${kind} draft waits while another toolpath is open`, (t) => {
    const op = open(false);
    const other = {...op, id:'other'};
    S.doc.ops.set(other.id, other);
    S.doc.opSetup.set(other.id, 'top');
    S.job.setups[0].ops.push(other);
    if (kind === 'faces') {
      const adaptive = {id:'adaptive', name:'Adaptive Roughing', schema:{
        targets:{faces:['floor'], geometry:geometry('area', 'Machining area')},
      }};
      S.manifest.kinds.set(adaptive.id, adaptive);
      op.kind = adaptive.id;
    }
    S.job.planRevision = S.job.rev;
    const plan = S.cut = {rev:S.job.rev};
    const job = structuredClone(S.job);
    const commands = t.mock.method(api, 'commands', async () => assert.fail('Unexpected write'));
    start(op, kind);
    view.under = kind === 'faces' ? 'face-1' : null;
    click(kind === 'faces' ? pointer(5, 5) : pointer(5, 0));
    const draft = draftOf(op);
    assert.deepEqual(kind === 'faces' ? draft.faces : draft.chain.edges, kind === 'faces' ? ['face-1'] : ['edge-0']);

    select(other.id);
    openTab('geometry');
    assert.equal(draftOf(other), null);
    assert.equal(view.lit[2].length, 0);
    assert.equal(view.lines?.draft?.length ?? 0, 0);
    assert.equal(geo.geometryForApply(), null);

    select(op.id);
    openTab('geometry');
    assert.equal(draftOf(op), draft);
    assert.equal(pickBox(op), 'geometry');
    assert.equal(geo.geometryHistory(op, false), true);
    assert.equal(geo.geometryHistory(op, true), true);
    assert.deepEqual(draftOf(op).faces, draft.faces);
    assert.deepEqual(draftOf(op).chain, draft.chain);
    assert.deepEqual(S.job, job);
    assert.equal(S.cut, plan);
    assert.equal(commands.mock.callCount(), 0);
  });
}

test('the features box shows where the kind declares what a click in it takes, and keeps picks it holds', () => {
  const op = open();
  const t = S.manifest.kind('trace').schema.targets;
  t.edges = ['edge'];
  t.geometry = geometry('trace', 'Curves');
  // Chains in the list draw edges: no second, empty edge box.
  assert.equal(featuresBox(op), false);
  op.targets = {edges:['edge-4']};
  assert.equal(featuresBox(op), true);
  op.targets = {features:['pocket-1']};
  assert.equal(featuresBox(op), true);
  op.targets = {faces:['face-1']};
  assert.equal(featuresBox(op), false, 'faces are the list’s face sets');
  t.geometry.roles[0].featureModes = ['edges'];
  assert.equal(featuresBox(op), true, 'edges declared for the box');
  assert.equal(pickMode(op), 'edges');
  delete t.edges;
  t.featureKinds = ['plane'];
  delete t.geometry.roles[0].featureModes;
  assert.equal(featuresBox(op), false, 'features alone do not open a box the kind does not declare');
  t.geometry.roles[0].featureModes = ['pockets'];
  assert.equal(featuresBox(op), true);
});

test('a bore centre works with Same diameter, while Faces keeps the bottom pick', () => {
  const op = open();
  const t = S.manifest.kind('trace').schema.targets;
  Object.assign(t, {featureKinds:['bore'], geometry:geometry('trace', 'Curves', {featureModes:['holes']})});
  const bore = (x, axis) => ({id:'bore-'+x, kind:'bore', dia:2, axis, faces:['wall-'+x],
    opening:{center:[x, 5, 3], radius:1, axis}});
  S.features.set('top', [...features, bore(5, [0, 0, -1]), bore(8, [0, 0, -1]), bore(2, [1, 0, 0])]);
  S.cutLive = {op:op.id, expand:'dia'};
  view.under = 'face-1';
  try {
    hover(pointer(5, 5));
    assert.deepEqual(view.lit[1], ['wall-5', 'wall-8']);
    assert.equal(lensSig.value.word, '2 holes');
    opAction(op, 'same-dia', {value:false});
    hover(pointer(5, 5));
    assert.deepEqual(view.lit[1], ['wall-5']);
    opAction(op, 'same-dia', {value:true});
    hover(null);
    click(pointer(5, 5));
    assert.deepEqual(new Set(targetsOf(op).features), new Set(['bore-5', 'bore-8']));
    S.pending.clear();
    op.targets = {};
    t.geometry.roles[0].featureModes = ['faces'];
    click(pointer(5, 5));
    assert.deepEqual(targetsOf(op).faces, ['face-1']);
  } finally {
    S.cutLive = null;
  }
});

test('an axial point pick captures the opening centre, with Alt taking the point on the part', () => {
  const op = open();
  S.features.set('top', [features[0], {id:'bore-a', kind:'bore', dia:2, axis:[0, 0, -1], faces:['wall-a'],
    opening:{center:[5, 5, 3], radius:1, axis:[0, 0, -1]}}]);
  view.under = 'face-1';
  const points = [];
  startAxialPointPick(op, 'start', (point) => points.push(point));
  hover(pointer(5.5, 5));
  assert.deepEqual(view.lit[1], ['wall-a']);
  click(pointer(5.5, 5));
  assert.deepEqual(points, [[5, 5, 3]]);
  assert.equal(S.valuePick, null);
  startAxialPointPick(op, 'bottom', (point) => points.push(point));
  click({...pointer(5.5, 5), alt:true});
  assert.deepEqual(points, [[5, 5, 3], [5.5, 5, 0]]);
  assert.deepEqual(op.targets, {}, 'picking fills the point draft without publishing an incomplete selection');
});

test('axial Hole Faces picks the actual cylindrical segment on a stepped hole', () => {
  const op = open();
  const target = S.manifest.kind(op.kind).schema.targets;
  Object.assign(target, {faces:['hole'], featureKinds:['bore'], geometry:geometry('holes', 'Holes', {inputs:[], featureModes:['holes']}, [{id:'axial', label:'Holes', inputs:['axialSites'], modes:['faces','sameDiameter']}])});
  const wall = {...face('face-7', [1, 0, 0], 'curved'), shape:'cylinder'};
  S.features.set('top', [wall, {id:'bore-a', kind:'bore', dia:2, axis:[0, 0, -1], faces:['face-7', 'face-8'],
    opening:{center:[5, 5, 3], radius:1, axis:[0, 0, -1]}}]);
  S.cutLive = {op:op.id};
  view.under = 'face-7';
  const pending = {targets:{}, sent:false};
  S.pending.set(op.id, pending);
  click(pointer(6, 5));
  assert.deepEqual(targetsOf(op), {axial:{mode:'faces'}, faces:['face-7']});
  click(pointer(6, 5));
  assert.deepEqual(targetsOf(op), {axial:{mode:'faces'}, empty:true}, 'a second click leaves an explicit empty selection');
});

test('axial rim picking keeps a circular edge as its own seed and rejects straight edges', (t) => {
  const op = open();
  const target = S.manifest.kind(op.kind).schema.targets;
  Object.assign(target, {faces:['hole'], featureKinds:['bore'], geometry:geometry('holes', 'Holes', {inputs:[]},
    [{id:'axial', label:'Holes', inputs:['axialSites'], modes:['faces','sameDiameter','all'], rimEdges:true}])});
  const rim = {id:'edge-9', kind:'edge', axialRim:true, faces:['face-1'], points:[[4, 5, 0], [5, 6, 0], [6, 5, 0]]};
  const wall = {...face('face-1', [1, 0, 0], 'curved'), shape:'cylinder'};
  const hole = {id:'hole-a', kind:'bore', dia:2, axis:[0, 0, -1], faces:[wall.id]};
  S.features.set('top', [wall, hole, rim, edges[0]]);
  view.faceVertices = (id) => id === wall.id ? [...rim.points, [4, 5, -8]] : [];
  t.after(() => { delete view.faceVertices; });
  view.under = wall.id;
  S.pending.set(op.id, {targets:{features:[hole.id], axial:{mode:'sameDiameter', sameTop:true}}, sent:false});
  opAction(op, 'pick-type', {value:'axialRims'});
  hover(pointer(5, 0));
  assert.equal(lensSig.value.no, 'Pick a circular rim at the end of an eligible hole wall');
  click(pointer(5, 0));
  assert.equal(targetsOf(op).edges, undefined);
  hover(pointer(5, 6));
  assert.ok(view.lines.saved.includes(rim.points));
  click(pointer(5, 6));
  assert.deepEqual(targetsOf(op), {features:[hole.id], edges:[rim.id], axial:{mode:'sameDiameter', sameTop:true}});
  assert.equal(pickChip().state, '1 picked');
  click(pointer(5, 6));
  assert.deepEqual(targetsOf(op), {features:[hole.id], axial:{mode:'sameDiameter', sameTop:true}});
});

test('nominal tapping accepts an explicit pilot setting when a bore has no recognized thread', () => {
  const op = open();
  const target = S.manifest.kind(op.kind).schema.targets;
  Object.assign(target, {faces:['hole'], featureKinds:['bore'], holeKinds:['threaded'], nominalHoles:{pilotSetting:'pilot_mm'},
    geometry:geometry('holes', 'Holes', {inputs:[]}, [{id:'axial', label:'Holes', inputs:['axialSites'], modes:['faces','all']}])});
  const wall = {...face('face-1', [1, 0, 0], 'curved'), shape:'cylinder'};
  const hole = {id:'hole-a', kind:'bore', dia:2, axis:[0, 0, -1], faces:[wall.id], holeKinds:[]};
  S.features.set('top', [wall, hole]);
  view.under = wall.id;
  S.pending.set(op.id, {targets:{}, sent:false});
  opAction(op, 'pick-type', {value:'axialFaces'});
  click(pointer(5, 5));
  assert.deepEqual(targetsOf(op), {});
  op.params.pilot_mm = {value:2, source:'override'};
  click(pointer(5, 5));
  assert.deepEqual(targetsOf(op), {faces:[wall.id], axial:{mode:'faces'}});
});

test('a modeled conical seat is a direct seed only when the axial role accepts it', () => {
  const op = open();
  const target = S.manifest.kind(op.kind).schema.targets;
  const axial = {id:'axial', label:'Holes', inputs:['axialSites'], modes:['faces','all'], conicalFaces:false};
  Object.assign(target, {faces:['hole'], featureKinds:['bore'], geometry:geometry('holes', 'Holes', {inputs:[]}, [axial])});
  const seat = {...face('face-1', [1, 0, 0], 'curved'), shape:'cone'};
  const hole = {id:'hole-a', kind:'bore', dia:2, axis:[0, 0, -1], faces:[seat.id]};
  S.features.set('top', [seat, hole]);
  view.under = seat.id;
  S.pending.set(op.id, {targets:{}, sent:false});
  opAction(op, 'pick-type', {value:'axialFaces'});
  click(pointer(5, 5));
  assert.deepEqual(targetsOf(op), {});
  axial.conicalFaces = true;
  click(pointer(5, 5));
  assert.deepEqual(targetsOf(op), {faces:[seat.id], axial:{mode:'faces'}});
});

test('Same diameter after a pick expands the live selection across depths, never across axes or operations', () => {
  const op = open();
  const t = S.manifest.kind(op.kind).schema.targets;
  Object.assign(t, {featureKinds:['bore'], geometry:geometry('holes', 'Holes', {inputs:[], featureModes:['holes']})});
  S.manifest.feature('bore').dimensions = 'Ø{dia} · {depth} deep';
  const bore = (id, dia, depth, axis = [0, 0, -1]) =>
    ({id, kind:'bore', faces:['wall-'+id], axis, dia, depth});
  S.features.set('top', [bore('h1', 3.5, 4), bore('h2', 3.5, 12), bore('side', 3.5, 4, [1, 0, 0]),
    bore('h3', 4, 6), bore('h4', 4, 6), bore('other', 4.01, 6)]);
  op.targets = {features:['other']};
  const latest = {targets:{features:['h1', 'h3']}, sent:false};
  S.pending.set(op.id, latest);
  S.cutLive = {op:op.id};
  try {
    opAction({...op, id:'elsewhere'}, 'same-dia', {value:true});
    assert.deepEqual(latest.targets.features, ['h1', 'h3']);
    opAction(op, 'same-dia', {value:true});
    assert.deepEqual(latest.targets.features, ['h1', 'h3', 'h2', 'h4']);
    opAction(op, 'same-dia', {value:false});
    assert.deepEqual(latest.targets.features, ['h1', 'h3', 'h2', 'h4']);
    latest.targets = {features:['side']};
    opAction(op, 'same-dia', {value:true});
    assert.deepEqual(latest.targets.features, ['side'], 'an ineligible existing seed cannot add active-side holes');
  } finally {
    S.cutLive = null;
    S.pending.clear();
  }
});

test('Same plane faces widens a click only in the mode that offers it, even while still switched on', () => {
  const op = open();
  S.ladder = null;
  const t = S.manifest.kind('trace').schema.targets;
  Object.assign(t, {featureKinds:['plane'], geometry:geometry('trace', 'Curves', {featureModes:['pockets']})});
  // Both floors lie at Z 0.
  view.faceVertices = () => [[0, 0, 0]];
  S.cutLive = {op:op.id, expand:'plane'};
  try {
    view.under = 'face-1';
    hover(pointer(5, 5));
    assert.deepEqual(view.lit[1], ['face-1', 'face-3']);
    assert.equal(lensSig.value.word, '2 faces');
    hover(null);
    click(pointer(5, 5));
    assert.deepEqual(new Set(targetsOf(op).faces), new Set(['face-1', 'face-3']), 'Pockets takes the floor at the same height');
    assert.deepEqual(pickChip(), {what:'Picking pockets', state:'2 faces picked'});
    assert.equal(removeLastPick(), false, 'the face set keeps its own removal control');
    S.pending.clear();
    op.targets = {};
    // A mode with no plane option ignores the switch left on.
    t.geometry.roles[0].featureModes = ['holes'];
    click(pointer(5, 5));
    assert.deepEqual(targetsOf(op).faces, ['face-1']);
  } finally {
    S.cutLive = null;
    delete view.faceVertices;
  }
});

test('a features-box click never takes a face set’s face again or off, and new faces make one new set', () => {
  const op = open();
  S.ladder = null;
  Object.assign(S.manifest.kind('trace').schema.targets, {featureKinds:['plane']});
  // Unsent picks fold into this edit, so no server is needed.
  S.pending.set(op.id, {targets:{faces:[1, 'face-2'], faceSetSizes:[1, 1]}, sent:false});
  S.cutLive = {op:op.id};
  view.under = 'face-1';
  click(pointer(5, 5));
  assert.deepEqual(targetsOf(op), {faces:[1, 'face-2'], faceSetSizes:[1, 1]});
  view.under = 'face-3';
  click(pointer(5, 5));
  assert.deepEqual(targetsOf(op), {faces:[1, 'face-2', 'face-3'], faceSetSizes:[1, 1, 1]});
  // Its chip's × and a kind change keep the other sets as they were.
  untarget(op, [['faces', 'face-2']]);
  assert.deepEqual(targetsOf(op), {faces:[1, 'face-3'], faceSetSizes:[1, 1]});
  const plane = features.find((f) => f.id === 'face-3');
  assert.deepEqual(withoutTarget(S.manifest, {faces:['1', 'face-2', '3'], faceSetSizes:[2, 1]}, plane), {faces:['1', 'face-2']});
  assert.deepEqual(withoutTarget(S.manifest, {faces:['1', 'face-2', '3'], faceSetSizes:[1, 2]}, plane), {faces:['1', 'face-2'], faceSetSizes:[1, 1]});
});

// ---------- the draft's own undo and redo, from the keyboard ----------

// A key through the workbench's key handler: Cmd by default, Ctrl with
// `ctrl`, none with `bare`; `focus` is the kind of element focus is in.
function press(key, {shift = false, ctrl = false, bare = false, focus = null} = {}) {
  const e = {key:shift && key.length === 1 ? key.toUpperCase() : key, shiftKey:shift, ctrlKey:!bare && ctrl, metaKey:!bare && !ctrl, altKey:false, prevented:false,
    target:{closest:(sel) => focus && sel.split(',').includes(focus) ? {} : null}, preventDefault() { this.prevented = true; }};
  onKey(e);
  return e;
}
// The job's own history, as the server is asked for it.
function jobHistory() {
  const asked = [];
  api.history = async (id, which) => { asked.push(which); return {}; };
  return asked;
}

test('Cmd and Ctrl+Z step a chain draft’s picks back and forward, a routed path as one, and never the job’s history', async (t) => {
  t.mock.timers.enable({apis:['setTimeout']});
  const asked = jobHistory();
  const op = open();
  start(op, 'chain');
  // Nothing picked yet: the keys still stay with the draft.
  assert.ok(press('z').prevented);
  press('z', {shift:true});
  assert.equal(draftOf(op).chain, null);
  click(pointer(5, 0));
  // The far side: one click routes two more edges.
  click(pointer(5, 10));
  const routed = draftOf(op).chain.edges;
  assert.equal(routed.length, 3);
  press('z');
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
  assert.deepEqual(view.lines.draft.slice(0, 1), points('edge-0'));
  press('z', {ctrl:true});
  assert.equal(draftOf(op).chain, null);
  press('z', {shift:true});
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
  press('z', {shift:true, ctrl:true});
  assert.deepEqual(draftOf(op).chain.edges, routed);
  // Nothing left to redo: still the draft's key, not the job's.
  press('z', {shift:true});
  assert.deepEqual(draftOf(op).chain.edges, routed);
  // Backspace takes a pick back as Cmd+Z does, and it redoes.
  press('Backspace', {bare:true});
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
  // Typing in a box: its own undo, the draft untouched.
  const typed = press('z', {focus:'input'});
  assert.equal(typed.prevented, false);
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
  press('z', {shift:true});
  assert.deepEqual(draftOf(op).chain.edges, routed);
  // A choice between undo and redo stays; a new pick branches.
  press('z');
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft:{...draftOf(op), chain:{...draftOf(op).chain, startExtension:2}}});
  press('z', {shift:true});
  assert.deepEqual([draftOf(op).chain.edges, draftOf(op).chain.startExtension], [routed, 2]);
  press('z');
  click(pointer(10, 5));
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0', 'edge-1']);
  press('z', {shift:true});
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0', 'edge-1']);
  await flush();
  assert.deepEqual(asked, []);
  assert.deepEqual(op.targets, {});
});

test('the job’s undo answers the keys again wherever no draft is in view', async (t) => {
  t.mock.timers.enable({apis:['setTimeout']});
  const asked = jobHistory();
  const op = open(false);
  start(op, 'chain');
  click(pointer(5, 0));
  click(pointer(10, 5));
  // Another tab open: the draft waits, the job's undo is the key's.
  onPickStep(null);
  press('z');
  await flush();
  assert.deepEqual(asked, ['undo']);
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0', 'edge-1']);
  onPickStep(op);
  press('z');
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
  // Another toolpath open: its keys are the job's.
  const other = {id:'other', kind:'trace', name:'Other', params:{}, targets:{}};
  S.doc.ops.set(other.id, other);
  S.doc.opSetup.set(other.id, 'top');
  S.selected = other.id;
  press('z', {shift:true});
  await flush();
  assert.deepEqual(asked, ['undo', 'redo']);
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
  S.selected = op.id;
  // Esc drops the draft; the next one starts with nothing to redo, and the
  // key stays with it.
  press('Escape', {bare:true});
  assert.equal(draftOf(op), null);
  start(op, 'chain');
  assert.deepEqual([draftOf(op).steps, draftOf(op).redo], [[], []]);
  press('z', {shift:true});
  await flush();
  assert.deepEqual(asked, ['undo', 'redo']);
  // Cancelled: the job's history again.
  geo.cancelGeometry(op);
  press('z', {shift:true});
  await flush();
  assert.deepEqual(asked, ['undo', 'redo', 'redo']);
});

test('face picks undo and redo through toggles; while saving the keys wait, once saved they are the job’s', async (t) => {
  t.mock.timers.enable({apis:['setTimeout']});
  const asked = jobHistory();
  const op = open();
  start(op, 'faces');
  for (const face of ['face-1', 'face-3']) { view.under = face; click(pointer(5, 5)); }
  assert.deepEqual(draftOf(op).faces, ['face-1', 'face-3']);
  press('z');
  assert.deepEqual(draftOf(op).faces, ['face-1']);
  assert.deepEqual(view.lit[2], ['face-1']);
  // Taking face-1 off is a pick: what was undone goes.
  view.under = 'face-1';
  click(pointer(5, 5));
  assert.deepEqual(draftOf(op).faces, []);
  press('z', {shift:true});
  assert.deepEqual(draftOf(op).faces, []);
  press('z');
  assert.deepEqual(draftOf(op).faces, ['face-1']);
  press('z');
  assert.deepEqual(draftOf(op).faces, []);
  press('z', {shift:true});
  assert.deepEqual(draftOf(op).faces, ['face-1']);

  // Saving: no picks and no steps, and still not the job's undo.
  let answer;
  api.commands = (id, commands) => new Promise((resolve) => { answer = () => { op.targets = commands[0].body.targets; resolve({rev:2}); }; });
  add(op);
  press('z');
  assert.deepEqual(draftOf(op).faces, ['face-1']);
  await flush();
  assert.deepEqual(asked, []);
  answer();
  await flush();
  assert.equal(draftOf(op), null);
  assert.deepEqual(op.targets, {faces:['face-1']});
  press('z');
  await flush();
  assert.deepEqual(asked, ['undo']);

  // Editing the saved set starts with nothing to step either way.
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft:startDraft(geo.geometryItems(op), 'faces', 0)});
  press('z');
  press('z', {shift:true});
  await flush();
  assert.deepEqual(draftOf(op).faces, ['face-1']);
  assert.deepEqual(asked, ['undo']);
});


test('rotary machining boundary takes a closed chain only after selecting the drive faces', () => {
  const op = open();
  const spec = S.manifest.kind(op.kind).schema.targets;
  spec.geometry = geometry('rotary', 'Faces', {inputs:['faces'], chainKinds:undefined}, [
    {id:'rotaryBoundary', label:'Machining boundary', inputs:['chain'], chainKinds:['closed'], requires:['primary']},
  ]);
  start(op, 'chain');
  assert.equal(draftOf(op), null);
  op.targets = {faces:[1]};
  start(op, 'chain');
  assert.equal(draftOf(op).kind, 'chain');
  assert.deepEqual(geo.geometryCaps(op).chains, ['closed']);
  click(pointer(5, 0));
  assert.equal(draftOf(op).chain.closed, false);
  assert.deepEqual(targetsOf(op), {faces:[1]}, 'drafting leaves the saved face selection intact');
});

test('compound pick counts use the active input and its latest value through pending resets', () => {
  const op = open();
  const fields = ['avoid', 'boundary', 'containment'].map(widget => ({key:'limit-' + widget, widget, editable:true}));
  S.manifest.kind(op.kind).schema.fields = fields;
  op.targets = {faces:[1,2,3]};
  const rectangle = {minX:0, maxX:10, minY:0, maxY:5};
  const inputs = [
    [{faces:[1,2]}, {faces:[3]}],
    {source:{kind:'edgeLoop', edges:['edge-0','edge-1','edge-2','edge-3']}},
    rectangle,
  ];
  for (const [index, {key}] of fields.entries()) {
    op.params[key] = {value:inputs[index]};
    opAction(op, 'live-field', {key});
    assert.equal(pickChip().state, index === 0 ? '2 picked' : '1 picked');
    S.pending.set(op.id + ':' + key, {value:null, sent:false});
    assert.equal(pickChip().state, 'Nothing picked');
  }
  opAction(op, 'live-field', {key:'limit-avoid'});
  view.under = 'face-1';
  click(pointer(5, 5));
  assert.equal(pickChip().state, '1 picked');
  click(pointer(5, 5));
  assert.equal(pickChip().state, 'Nothing picked');
});

test('linked containment is offered until a machining boundary is authored and vice versa', () => {
  const op = open();
  const boundary = {key:'boundary', widget:'boundary', editable:true, pickList:true};
  const containment = {key:'containment', widget:'containment', editable:true, pickList:true};
  S.manifest.kind(op.kind).schema.fields = [boundary, containment];
  assert.deepEqual(targetSpec(op).lists, [boundary, containment]);
  op.params.boundary = {value:{source:{kind:'silhouette'}}};
  assert.deepEqual(targetSpec(op).lists, [boundary]);
  delete op.params.boundary;
  op.params.containment = {value:{edges:['edge-0','edge-1','edge-2','edge-3']}};
  assert.deepEqual(targetSpec(op).lists, [containment]);
});

test('an indexed rectangle never defaults to stale or zero-angle bounds', () => {
  const op = open();
  const setupBounds = {min:[-5, -4, 0], max:[5, 4, 2]};
  const indexedBounds = {min:[-5, -2, -4], max:[5, 0, 4]};
  S.job.setups[0].partBounds = setupBounds;
  assert.deepEqual(operationPartBounds(op), setupBounds);
  op.orientation = {kind:'rotary', a:90};
  assert.equal(operationPartBounds(op), undefined);
  op.readouts = {selectionFrame:{partBounds:indexedBounds}};
  assert.deepEqual(operationPartBounds(op), indexedBounds);
  S.job.planning = true;
  assert.equal(operationPartBounds(op), undefined);
});

test('stock contours take a separate declared role and preserve the saved scope', () => {
  const op = open();
  const t = S.manifest.kind(op.kind).schema.targets;
  opAction(op, 'pick-loop', {role:'stockOutline'});
  assert.equal(pickBox(op), null, 'undeclared extent cannot take viewport clicks');
  t.geometry.roles.push({id:'stockOutline', label:'Stock contours', inputs:['chain'], chainKinds:['closed']});
  const loop = {edges:['edge-0','edge-1','edge-2','edge-3'], closed:true};
  op.targets = {whole:true, stockChains:[loop]};
  S.pending.set(op.id, {targets:op.targets, sent:false});
  opAction(op, 'pick-loop', {role:'stockOutline'});
  assert.equal(pickBox(op), 'stock');
  assert.deepEqual(pickChip(), {what:'Picking stock contours', state:'1 picked', role:'stock'});
  S.chain.saving = true;
  assert.equal(pickChip().state, 'Saving…');
  S.chain.saving = false;
  opAction(op, 'loop-remove', {index:0, role:'stockOutline'});
  assert.deepEqual(targetsOf(op), {whole:true});
  assert.equal(pickChip().state, 'Nothing picked');
});

test('hole boundaries count their own limits independently of stock loops and seeds', () => {
  const op = open();
  S.manifest.kind(op.kind).schema.targets.geometry.roles.push({id:'holeCenters', label:'Hole boundaries', inputs:['chain']});
  const loop = {edges:['edge-0','edge-1','edge-2','edge-3'], closed:true};
  op.targets = {faces:[1], stockChains:[loop], axial:{mode:'faces', containment:[loop]}};
  S.pending.set(op.id, {targets:op.targets, sent:false});
  opAction(op, 'pick-loop', {role:'holeCenters'});
  assert.deepEqual(pickChip(), {what:'Picking hole boundaries', state:'1 picked', role:'limit'});
  opAction(op, 'loop-remove', {index:0, role:'holeCenters'});
  assert.equal(pickChip().state, 'Nothing picked');
  assert.deepEqual(targetsOf(op), {faces:[1], stockChains:[loop], axial:{mode:'faces'}});
});

test('Tab can choose a hidden lower edge under the visible lip without changing the default pick', t => {
  const op = open();
  const lower = {...edges[0], id:'edge-10', vertices:[20,21], points:[[0,0,-5],[10,0,-5]]};
  const other = {...lower, id:'edge-11', vertices:[22,23], points:[[0,1,-5],[10,1,-5]]};
  S.features.set('top', [lower,other,...features]);
  t.mock.method(view, 'seen', p => p[2] === 0);
  start(op, 'chain');
  hover(pointer(5,0));
  assert.deepEqual(view.lines.proposed, points('edge-0'));
  assert.equal(lensSig.value.step, '1/2 · Tab');
  assert.equal(press('Tab',{bare:true}).prevented,true);
  assert.deepEqual(view.lines.proposed, [lower.points]);
  assert.equal(press('Tab',{bare:true,shift:true}).prevented,true);
  assert.deepEqual(view.lines.proposed, points('edge-0'));
  hover(pointer(5,10));
  assert.equal(press('Tab',{bare:true}).prevented,false);
  hover(pointer(5,0));
  press('Tab',{bare:true});
  click(pointer(5,0));
  assert.deepEqual(draftOf(op).chain.edges,['edge-10']);
});

test('open wall choices respect selected loops, multiple faces and other targets', () => {
  const op = open();
  S.manifest.kind(op.kind).schema.targets.geometry = geometry('contour', 'Contours',
    {inputs:['faceContours','chain'], chainPlacement:true, contourSide:true});
  const walls = [[0,1,0],[1,0,0],[0,-1,0],[1,0,0]].map((normal,i) => face('face-'+(i+4),normal,'upright'));
  const rim = edges.slice(0,4).map((e,i) => ({...e, faces:['face-1',walls[i].id]}));
  const floor = {...features[0], wires:[rim.map(e => e.id),['edge-4']], outerWireCount:1};
  const neighbor = {...features[2], wires:[['edge-4']], outerWireCount:1};
  S.features.set('top', [floor,neighbor,...walls,...rim,edges[4]]);
  start(op, 'faceContours');
  view.under = floor.id;
  click(pointer(5,5));
  assert.deepEqual(geo.wallRuns(op), [], 'the inner loop would be lost');
  geo.setContourLoops(op, 'inner');
  assert.deepEqual(geo.wallRuns(op), []);
  geo.setContourLoops(op, 'outer');
  const [run] = geo.wallRuns(op);
  assert.deepEqual(new Set(run.edges), new Set(['edge-0','edge-2','edge-3']));
  geo.geometryListHover(op, {chain:run});
  assert.deepEqual(view.lines.draft, []);
  assert.ok(view.lines.labels.some(label => label.text === 'Cutter side'));
  geo.geometryListHover(op, null);
  assert.deepEqual(view.lines.draft, points('edge-0','edge-1','edge-2','edge-3'));
  op.targets = {features:['pocket:9']};
  assert.deepEqual(geo.wallRuns(op), []);
  op.targets = {};
  view.under = neighbor.id;
  click(pointer(5,5));
  assert.deepEqual(geo.wallRuns(op), []);
});

function openChannel(raised) {
  const op = open();
  S.manifest.kind(op.kind).schema.targets.geometry = geometry('contour', 'Contours',
    {inputs:['faceContours','chain'], chainPlacement:true, contourSide:true});
  const walls = [[0,1,0],[-1,0,0],[0,-1,0],[1,0,0]].map((normal,i) =>
    face('face-'+(i+4), raised.includes(i) ? normal : normal.map(n => -n), 'upright'));
  const rim = edges.slice(0,4).map((e,i) => ({...e, faces:['face-1',walls[i].id]}));
  const floor = {...features[0], wires:[rim.map(e => e.id)], outerWireCount:1};
  S.features.set('top', [floor,...walls,...rim]);
  return op;
}

test('opposing indexed contour places, flips and reverses a signed offset using the resolved chart', () => {
  const op = openChannel([0]);
  // The nominal request is deliberately different from the authoritative chart.
  op.orientation = {kind:'tool_axis', axis:[0,0,1]};
  op.readouts = {selectionFrame:{rotation:[[1,0,0], [0,-1,0], [0,0,-1]]}};
  const set = (draft) => geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft});
  const marker = () => view.lines.labels.find(label => label.text === 'Cutter side')?.at;
  start(op, 'chain');
  click(pointer(5,0));
  set(offsetDraft(placeDraft(draftOf(op), 'inside'), '-0.25'));
  assert.deepEqual(marker(), [6.5,-4,0]);
  assert.deepEqual(geo.geometryForApply().edit.targets.chains, [draftOf(op).chain]);
  set(flipDraftSide(draftOf(op)));
  assert.deepEqual(marker(), [6.5,4,0]);
  set(reverseDraft(draftOf(op)));
  assert.deepEqual(marker(), [3.5,4,0], 'reverse keeps the same physical cutter side');
  const [saved] = geo.geometryForApply().edit.targets.chains;
  assert.equal(saved.side, 'outside');
  assert.equal(saved.flipSide, true);
  assert.equal(saved.offset, -0.25);
  set(offsetDraft(placeDraft(draftOf(op), 'on'), '0.4'));
  set(reverseDraft(draftOf(op)));
  assert.equal(geo.geometryForApply().edit.targets.chains[0].offset, -0.4);

  const role = S.manifest.kind('trace').schema.targets.geometry.roles[0];
  delete role.chainPlacement;
  assert.equal(geo.geometryForApply(), null, 'an unsupported method still refuses authored placement');
});

test('an indexed contour can pick edges before resolution and waits for the chart to offer a closing rim', async t => {
  const op = openChannel([0]);
  S.manifest.kind('trace').schema.targets.geometry.roles[0].planarRims = true;
  op.orientation = {kind:'rotary', a:180};
  const answer = Promise.withResolvers();
  const preview = t.mock.method(api, 'axisPreview', () => answer.promise);
  start(op, 'chain');
  click(pointer(5,0));
  const set = (draft) => geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft});
  set(placeDraft(draftOf(op), 'outside'));
  assert.deepEqual(geo.closingRoutes(op), []);
  assert.equal(view.lines.labels.some(label => label.text === 'Cutter side'), false);
  assert.equal(preview.mock.callCount(), 1);
  answer.resolve({rev:1, inTravel:true, axis:[0,0,-1]});
  await flush();
  assert.deepEqual(view.lines.labels.find(label => label.text === 'Cutter side').at, [6.5,4,0]);
  const [route] = geo.closingRoutes(op);
  assert.equal(route.rim, true);
  set(closeDraft(draftOf(op), route.chain));
  assert.equal(draftOf(op).chain.side, undefined, 'open and closed side choices have different meanings');
  set(offsetDraft(placeDraft(draftOf(op), 'outside'), '-0.5'));
  const [saved] = geo.geometryForApply().edit.targets.chains;
  assert.equal(saved.closed, true);
  assert.equal(saved.side, 'outside');
  assert.equal(saved.offset, -0.5);
});

test('sideways wall choices use the resolved frame and a stale list choice cannot retarget the draft', () => {
  const op = openChannel([0]);
  // Rotate the coupon from XY into XZ and mount the setup with Y along model Z.
  const rotate = ([x,y,z]) => [x,-z,y];
  S.features.set('top', S.features.get('top').map(f => ({...f,
    ...(f.normal ? {normal:rotate(f.normal)} : {}),
    ...(f.points ? {points:f.points.map(rotate)} : {}),
  })));
  S.job.setups[0].frame = {rotation:[[1,0,0],[0,0,1],[0,-1,0]], originModel:[13,24,35]};
  op.orientation = {kind:'rotary', a:90};
  // Chart Z is model -Z, which is setup -Y and points outward from this floor.
  op.readouts = {selectionFrame:{rotation:[[1,0,0],[0,-1,0],[0,0,-1]]}};
  view.project = (p) => ({x:p[0] * 10, y:p[2] * 10});
  try {
    start(op, 'faceContours');
    view.under = 'face-1';
    click(pointer(5,5));
    const [run] = geo.wallRuns(op);
    assert.deepEqual(run.edges, ['edge-0']);
    geo.geometryListHover(op, {chain:run});
    assert.deepEqual(view.lines.labels.find(label => label.text === 'Cutter side').at, [6.5,0,4]);

    S.job.planning = true;
    assert.deepEqual(geo.wallRuns(op), []);
    geo.geometryListHover(op, {chain:run});
    assert.equal(view.lines.labels.some(label => label.text === 'Cutter side'), false);
    geo.chooseWallRun(op.id, run);
    assert.equal(draftOf(op).kind, 'faceContours');

    S.job.planning = false;
    op.readouts.selectionFrame.rotation = [[1,0,0],[0,1,0],[0,0,1]];
    assert.deepEqual(geo.wallRuns(op), [], 'a floor facing away from the cutter is ineligible');
    geo.chooseWallRun(op.id, run);
    assert.equal(draftOf(op).kind, 'faceContours');

    op.readouts.selectionFrame.rotation = [[1,0,0],[0,-1,0],[0,0,-1]];
    geo.chooseWallRun(op.id, run);
    assert.equal(draftOf(op).kind, 'chain');
    assert.deepEqual(geo.geometryForApply().edit.targets.chains, [run]);
  } finally {
    view.project = (p) => ({x:p[0] * 10, y:p[1] * 10});
  }
});

test('Edges offers both walls of a through channel, and an added wall leaves the other available', () => {
  const op = openChannel([0,2]);
  start(op, 'chain');
  assert.equal(geo.canPickWallRun(op), true);
  geo.setWallPicking(op, true);
  view.under = 'face-1';
  click(pointer(5,5));
  const runs = geo.wallRuns(op);
  assert.deepEqual(new Set(runs.map(r => r.edges.join())), new Set(['edge-0','edge-2']));
  const draft = pickWallRun(draftOf(op), runs[0]);
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft});
  assert.equal(draft.chain.side, 'inside');
  geo.geometryHistory(op, false);
  assert.equal(draftOf(op).chain, null);
  geo.geometryHistory(op, true);
  assert.deepEqual(draftOf(op).chain, draft.chain);
  op.targets = applyDraft(op.targets, geo.geometryItems(op), draftOf(op)).targets;
  geo.cancelGeometry(op);
  start(op, 'chain');
  geo.setWallPicking(op, true);
  click(pointer(5,5));
  assert.deepEqual(geo.wallRuns(op), [runs[1]]);
  const second = pickWallRun(draftOf(op), geo.wallRuns(op)[0]);
  assert.deepEqual(applyDraft(op.targets, geo.geometryItems(op), second).targets.chains, [draft.chain,second.chain]);
});

test('Edges expands a reversed pinned edge into a blind wall run with cutter side preserved over the floor', () => {
  const op = openChannel([0,2,3]);
  start(op, 'chain');
  click(pointer(5,0));
  const reversed = reverseDraft(draftOf(op));
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft:reversed});
  geo.setWallPicking(op, true);
  hover(pointer(10,5));
  assert.equal(view.lines.proposed.length, 0, 'an open lip cannot replace the pin');
  hover(pointer(5,0));
  assert.deepEqual(view.lines.proposed, points('edge-0','edge-2','edge-3'));
  click(pointer(5,0));
  const expanded = draftOf(op).chain;
  assert.deepEqual(new Set(expanded.edges), new Set(['edge-0','edge-2','edge-3']));
  assert.equal(expanded.side, 'outside', 'right of the reversed travel is toward the floor');
  assert.deepEqual(expanded.waypoints, reversed.chain.waypoints);
  geo.geometryHistory(op, false);
  assert.deepEqual(draftOf(op).chain, reversed.chain);
  geo.geometryHistory(op, true);
  assert.deepEqual(draftOf(op).chain, expanded);
});

test('wall mode prefers the available run below a stacked lip and still honors explicit Tab', t => {
  const op = openChannel([0,2,3]);
  const upper = {...edges[0], id:'edge-10', vertices:[20,21], points:[[0,0,5],[10,0,5]], faces:['face-4']};
  S.features.set('top', [upper,...S.features.get('top')]);
  t.mock.method(view, 'seen', p => p[2] === 5);
  start(op,'chain');
  geo.setWallPicking(op,true);
  hover(pointer(5,0));
  assert.deepEqual(view.lines.proposed, points('edge-0','edge-2','edge-3'));
  press('Tab',{bare:true});
  assert.ok(lensSig.value.no);
  press('Tab',{bare:true});
  click(pointer(5,0));
  assert.equal(draftOf(op).chain.edges.length, 3);
});

test('a changed pick under a stationary pointer must be previewed before it can replace a run', t => {
  const op = openChannel([0,2,3]);
  start(op,'chain');
  geo.setWallPicking(op,true);
  hover(pointer(5,0));
  assert.equal(S.geoAim.wallRun.edges.length, 3);
  // Updated topology splits the former continuous run into two separate walls.
  const changed = S.features.get('top').map(f => f.id === 'face-7' ? {...f, normal:[-1,0,0]} : f);
  S.features.set('top', changed);
  click(pointer(5,0));
  assert.equal(draftOf(op).chain, null);
  assert.equal(S.geoAim.wallRun.edges.length, 1);
  click(pointer(5,0));
  assert.deepEqual(draftOf(op).chain.edges, ['edge-0']);
});

test('face picks preview the exact group Tab would add and never include an ineligible peer', () => {
  const op = open();
  const t = S.manifest.kind(op.kind).schema.targets;
  t.geometry.roles[0].purpose = 'surface';
  const first = {...features[0], surfaceKey:3, adjacent:[{face:'face-3', angleDeg:0}]};
  S.features.set('top', [first, {...features[1], surfaceKey:3}, features[2]]);
  start(op, 'faces');
  view.under = first.id;
  const pt = pointer(5,5);
  geo.geometryAim(op, pt);
  assert.equal(lensSig.value.word, 'Finish surface');
  assert.deepEqual(view.lit[1], [first.id]);
  assert.match(lensSig.value.step, /1\/2/);
  geo.geometryAim(op, pt, 1);
  assert.deepEqual(view.lit[1], ['face-1','face-3']);
  assert.match(lensSig.value.title, /tangent faces/);
  click(pt);
  assert.deepEqual(draftOf(op).faces, ['face-1','face-3']);
  assert.equal(draftOf(op).steps.length, 1);
});

test('Face Contours previews the selected wires and never paints the surface as a contact pick', () => {
  const op = open();
  S.manifest.kind(op.kind).schema.targets.geometry = geometry('area','Surfaces', {purpose:'surface', inputs:['faces','faceContours']});
  const floor = {...features[0], wires:[['edge-0','edge-1','edge-2','edge-3'],['edge-4']], outerWireCount:1};
  S.features.set('top', [floor, ...edges]);
  view.under = floor.id;
  start(op, 'faceContours');
  const pt = pointer(5,5);
  hover(pt);
  assert.equal(lensSig.value.word, 'Limit by face outlines');
  assert.deepEqual(view.lit[1], []);
  assert.equal(view.lines.proposed.length, 5);
  click(pt);
  assert.deepEqual(view.lit[2], []);
  geo.setContourLoops(op, 'inner');
  assert.deepEqual(view.lines.draft, points('edge-4'));
  geo.setContourLoops(op, 'outer');
  assert.equal(view.lines.draft.length, 4);
  assert.deepEqual(geo.geometryForApply().edit.targets, {faceContours:{faces:[1], loops:'outer'}});
});

function indexedFloor(t, targets = {faces:['face-1']}) {
  t.mock.timers.enable({apis:['setTimeout']});
  const op = open();
  op.targets = targets;
  S.job.rotaryAxes = ['A'];
  const schema = S.manifest.kind(op.kind).schema;
  schema.app_supported = [{chart:'tilted', axis:'fixed'}];
  schema.targets.geometry = geometry('floor', 'Floor faces', {purpose:'floor', inputs:['faces']});
  start(op, 'faces');
  view.under = 'face-2';
  return op;
}

test('aligning with a new floor submits one checked edit and keeps the old floor until confirmation', async t => {
  const op = indexedFloor(t);
  const orientation = {kind:'tool_axis', axis:[0,1,0], from:{face:2}};
  const preview = t.mock.method(api, 'axisPreview', async () => ({rev:1, inTravel:true, orientation, angles:{A:90}}));
  const write = t.mock.method(api, 'editOp', async () => ({rev:2}));
  click(pointer(5,5));
  assert.deepEqual(draftOf(op).alignment, {face:'face-2', revision:1, replace:true});
  hover(null);
  assert.deepEqual(view.lit[2], ['face-2'], 'the proposed floor stays visible when moving to confirm it');
  assert.equal(geo.geometryForApply(), null, 'Apply must not save the old floor while a change of direction is pending');
  assert.deepEqual(op.targets, {faces:['face-1']});
  assert.equal(geo.geometryHistory(op, false), true);
  assert.equal(draftOf(op).alignment, undefined);
  assert.deepEqual(op.targets, {faces:['face-1']});
  assert.equal(geo.geometryHistory(op, true), true);
  assert.deepEqual(draftOf(op).alignment, {face:'face-2', revision:1, replace:true});
  assert.deepEqual(view.lit[2], ['face-2']);
  assert.equal(preview.mock.callCount(), 0);
  assert.equal(write.mock.callCount(), 0);
  geo.acceptAlignment(op);
  geo.acceptAlignment(op);
  await flush();
  assert.deepEqual(preview.mock.calls.map(c => c.arguments), [['test', op.id, {face:'face-2'}]]);
  assert.deepEqual(write.mock.calls.map(c => c.arguments), [['test', op.id, {orientation, targets:{faces:['face-2']}}, 1]]);
  assert.equal(draftOf(op), null);
  assert.equal(S.preview.steps, 1);
});

test('a failed reach check preserves the picked floor and allows retry on the same revision', async t => {
  const op = indexedFloor(t, {});
  const preview = t.mock.method(api, 'axisPreview', async () => ({rev:1, inTravel:false, errorDeg:15, angles:{A:75}}));
  const write = t.mock.method(api, 'editOp', async () => ({rev:2}));
  click(pointer(5,5));
  assert.equal(draftOf(op).alignment?.replace, false);
  geo.acceptAlignment(op);
  await flush();
  assert.equal(write.mock.callCount(), 0);
  assert.equal(S.preview.steps, 0);
  assert.deepEqual(op.targets, {});
  assert.equal(draftOf(op).alignment?.face, 'face-2');
  S.job.rev++;
  geo.acceptAlignment(op);
  await flush();
  assert.equal(preview.mock.callCount(), 1);
  assert.equal(write.mock.callCount(), 0);
});

test('aligning to a new floor cannot discard other faces, limits, overrides or pending picks', t => {
  const op = indexedFloor(t, {faces:['face-1', 'face-3']});
  click(pointer(5,5));
  assert.equal(draftOf(op).alignment, undefined);
  op.targets = {faces:['face-1'], chains:[{edges:['edge-0']}]};
  click(pointer(5,5));
  assert.equal(draftOf(op).alignment, undefined);
  op.targets = {};
  op.groupOverrides = [{selector:{kind:'faces', faces:[1]}}];
  click(pointer(5,5));
  assert.equal(draftOf(op).alignment, undefined);
  delete op.groupOverrides;
  view.under = 'face-1';
  click(pointer(5,5));
  view.under = 'face-2';
  click(pointer(5,5));
  assert.equal(draftOf(op).alignment, undefined);
  assert.deepEqual(draftOf(op).faces, ['face-1']);
});

test('a picked drive plane reports slope and facing in the tool frame only for contact picks', () => {
  const op = open();
  const role = S.manifest.kind(op.kind).schema.targets.geometry.roles[0];
  role.purpose = 'surface';
  const tilt = face('face-1', [0, Math.SQRT1_2, -Math.SQRT1_2], 'sloped');
  S.features.set('top', [tilt, ...edges]);
  start(op, 'faces');
  view.under = tilt.id;
  geo.geometryAim(op, pointer(5,5));
  assert.match(lensSig.value.title, /Faces away from tool/);
  S.job.setups[0].frame = {rotation:[[1,0,0],[0,1,0],[0,0,1]]};
  op.orientation = {kind:'tool_axis', axis:[0,1,0]};
  geo.geometryAim(op, pointer(5,5));
  assert.match(lensSig.value.title, /45° slope/);
  assert.doesNotMatch(geo.geometryFaceTitle(op, tilt, {...role, purpose:'floor'}), /slope|Faces away/);
  op.orientation = {kind:'tool_axis', axis:[0,1,-1]};
  assert.doesNotMatch(geo.geometryFaceTitle(op, tilt), /slope|Faces away/);
});

test('a face set reports its range in the current index and drops stale or partial slopes', () => {
  const op = open();
  const role = S.manifest.kind(op.kind).schema.targets.geometry.roles[0];
  role.purpose = 'surface';
  S.job.setups[0].frame = {rotation:[[1,0,0],[0,1,0],[0,0,1]]};
  S.features.set('top', [
    face('face-1',[0,1,-1],'sloped'), face('face-2',[0,-1,-1],'sloped'),
    face('face-3',[0,0,-1],'down'), {...face('face-4',[0,0,-1],'down'),shape:'cylinder'},
  ]);
  const pair = [1, 'face-2'];
  assert.equal(geo.geometryFaceDetail(op, pair), '2 facing away from tool');
  op.orientation = {kind:'tool_axis', axis:[0,1,0]};
  assert.equal(geo.geometryFaceDetail(op, pair), '1 facing away from tool');
  op.orientation = {kind:'rotary', a:180};
  op.readouts = {selectionFrame:{rotation:[[1,0,0],[0,-1,0],[0,0,-1]]}};
  assert.equal(geo.geometryFaceDetail(op, pair), '45° slope');
  assert.equal(geo.geometryFaceDetail(op, [...pair, '3']), '0–45° slopes');
  assert.equal(geo.geometryFaceDetail(op, [...pair, 4]), null);
  S.job.planning = true;
  assert.equal(geo.geometryFaceDetail(op, pair), null);
  S.job.planning = false;
  role.purpose = 'floor';
  assert.equal(geo.geometryFaceDetail(op, pair), null);
});

test('the open area draft ignores late boundaries after a side flip, revision change or Cancel', async (t) => {
  const op = open();
  S.manifest.kind('trace').schema.targets.geometry = geometry('area', 'Area', {chainClosures:['tangent','closest']});
  start(op, 'chain');
  click(pointer(5, 0));
  const requests = [];
  t.mock.method(api, 'boundaryPreview', (job, id, targets, rev) =>
    new Promise(done => requests.push({targets, reply:outer => done({rev, components:[{outer, holes:[]}]})})));
  async function ask() {
    const stop = geo.observeBoundary(geo.boundaryRequest(op));
    assert.equal(geo.geometryForApply(), null);
    await new Promise(done => setTimeout(done, 95));
    return stop;
  }
  const up = [at[0], at[1], at[2], at[3]];
  const down = [at[1], at[0], [0,-10,0], [10,-10,0]];
  const first = await ask();
  geo.setGeometryEditor(op, {...geo.geometryEditor(op), draft:reverseDraft(draftOf(op))});
  const second = await ask();
  assert.equal(requests[1].targets.chains[0].reversed, true);
  requests[1].reply(down);
  await flush();
  assert.deepEqual(geo.partScene(op).boundary[0].outer, down);
  requests[0].reply(up);
  await flush();
  assert.deepEqual(geo.partScene(op).boundary[0].outer, down);
  S.job.rev++;
  assert.equal(geo.partScene(op).boundary, undefined);
  first(); second();
  const third = await ask();
  geo.cancelGeometry(op);
  requests[2].reply(up);
  await flush();
  assert.equal(geo.partScene(op).boundary, undefined);
  assert.deepEqual(op.targets, {});
  third();
});

test('a late stock return from a closed tab cannot appear on re-entry', async (t) => {
  const op = open();
  S.manifest.kind('trace').schema.targets.geometry = geometry('area', 'Area', {chainClosures:['tangent','closest']});
  start(op, 'chain');
  click(pointer(5, 0));
  const requests = [];
  t.mock.method(api, 'boundaryPreview', (job, id, targets, rev) =>
    new Promise(done => requests.push(() => done({rev, components:[{outer:[at[0], at[1], at[2]], holes:[]}]}))));
  const started = geo.observeBoundary(geo.boundaryRequest(op));
  t.after(started);
  await new Promise(done => setTimeout(done, 95));
  // The view changes synchronously. The component's layout effect may
  // still be waiting to clean up the old request.
  onPickStep(null);
  requests[0]();
  await flush();
  onPickStep(op);
  assert.equal(geo.partScene(op).boundary, undefined);
  assert.equal(geo.geometryForApply(), null);
});

test('a replan clears visible stock returns before the next response', async (t) => {
  const op = open();
  S.manifest.kind('trace').schema.targets.geometry = geometry('area', 'Area', {chainClosures:['tangent','closest']});
  start(op, 'chain');
  click(pointer(5, 0));
  t.mock.method(api, 'boundaryPreview', async (job, id, targets, rev) =>
    ({rev, components:[{outer:[at[0], at[1], at[2]], holes:[]}]}));
  t.after(geo.observeBoundary(geo.boundaryRequest(op)));
  await new Promise(done => setTimeout(done, 95));
  assert.equal(view.lines.boundary.length, 1);
  S.job.planning = true;
  onPickStep(op);
  assert.deepEqual(view.lines.boundary, []);
  assert.equal(geo.geometryForApply(), null);
  S.job.planning = false;
  onPickStep(op);
  assert.deepEqual(view.lines.boundary, [], 'a ready snapshot cannot revive the retired return');
  assert.equal(geo.geometryForApply(), null);
});

test('the receiving draft refreshes when another open chain from its source changes', async (t) => {
  const op = open();
  S.manifest.kind('trace').schema.targets.geometry = geometry('area', 'Area', {chainClosures:['tangent','closest']});
  op.targets = {chainSource:'source'};
  op.resolvedTargets = {chains:[{closed:false, edges:['edge-0']}, {closed:false, edges:['edge-1']}]};
  geo.reverseSavedChain(op, 0);
  const current = geo.boundaryRequest(op);
  assert.deepEqual(JSON.parse(JSON.stringify(current.edit.targets.chainUses)), [{edges:['edge-0'], reversed:true}]);
  const ask = [];
  t.mock.method(api, 'boundaryPreview', (job, id, targets, rev) =>
    new Promise(done => ask.push(outer => done({rev, components:[{outer, holes:[]}]}))));
  t.after(geo.observeBoundary(current));
  await new Promise(done => setTimeout(done, 95));
  op.resolvedTargets = {chains:[op.resolvedTargets.chains[0], {closed:false, edges:['edge-2']}]};
  const next = geo.boundaryRequest(op);
  assert.deepEqual(next.edit, current.edit);
  assert.notEqual(next.key, current.key);
  t.after(geo.observeBoundary(next));
  await new Promise(done => setTimeout(done, 95));
  ask[0]([at[0], at[1], at[2]]);
  await flush();
  assert.deepEqual(view.lines.boundary, []);
  ask[1]([at[0], at[2], at[3]]);
  await flush();
  assert.deepEqual(view.lines.boundary[0].outer, [at[0], at[2], at[3]]);
  assert.deepEqual(op.targets, {chainSource:'source'});
});

test('editing a closed loop in an area with an open chain waits for the new area', () => {
  const op = open();
  S.manifest.kind('trace').schema.targets.geometry = geometry('area', 'Area', {chainClosures:['tangent','closest']});
  op.targets = {chains:[{closed:false, edges:['edge-0']}, {closed:true, edges:['edge-1','edge-2','edge-3']}]};
  const editor = geo.geometryEditor(op);
  geo.setGeometryEditor(op, {...editor, draft:startDraft(geo.geometryItems(op), 'chain', 1)});
  assert.equal(geo.boundaryOf(op).pending, true);
  assert.equal(geo.geometryForApply(), null);
});

test('Escape closes Display before the editor, then dismissal drops empty capture and pauses real picks', () => {
  const key = () => onKey({key:'Escape', target:{}, preventDefault() {}});
  const op = open();
  start(op, 'chain');
  onPickStep(null);
  toggleMenu('display');
  const preview = S.preview;
  key();
  assert.equal(S.menu, null);
  assert.equal(S.selected, op.id);
  assert.equal(S.preview, preview);
  assert.ok(draftOf(op));
  key();
  assert.equal(S.selected, null);
  assert.equal(draftOf(op), null);

  const reopened = open();
  start(reopened, 'chain');
  click(pointer(5, 0));
  const picked = draftOf(reopened);
  deselect();
  assert.equal(draftOf(reopened), picked);
  S.selected = reopened.id;
  onPickStep(reopened);
  assert.equal(geo.geometryLive(reopened), false);
  geo.resumeGeometry(reopened);
  assert.equal(geo.geometryLive(reopened), true);
  assert.equal(draftOf(reopened), picked);
});
