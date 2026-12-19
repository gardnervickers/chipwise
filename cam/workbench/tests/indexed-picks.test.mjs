// Exercise the workbench's actual hover, pick ladder and click handler.
// Leave one unsent edit in the queue so clicks update it without a server.
import assert from 'node:assert/strict';
import test from 'node:test';
import { Manifest } from '../contracts/manifest.js';
import { dialAxis, dialGeometry } from '../contracts/angledial.js';

globalThis.document = {addEventListener() {}, querySelector() {}};
const state = await import('../src/app/state.ts');
const { S, jobState, lensSig, setViewport } = state;
const { aimAtCursor, click, facesOf, floorContourProblem, hover, ladderOf, pickName, pickProblem, startOperationPointPick, syncPicking, targetsOf } = await import('../src/app/picking.ts');
const { choosePicking, geometryForApply, geometryEditor, cancelGeometry } = await import('../src/app/geometry.ts');
const { api } = await import('../src/api.ts');

const pointer = {x:0, y:0};
const face = (id, normal, looks) => ({id, name:'Plane', kind:'plane', shape:'plane', faces:[id], normal, looks});
const identity = [[1,0,0], [0,1,0], [0,0,1]];
function picker(features, orientation, rotation = identity) {
  const op = {id:'cut', kind:'floor', orientation};
  const setup = {id:'side', frame:{rotation, originModel:[28, 3, -11]}, ops:[op]};
  const manifest = new Manifest({
    toolpathKinds:[
      {id:'floor', name:'Finish flat faces', schema:{targets:{faces:['floor']}}},
      {id:'wall', name:'Finish walls', schema:{targets:{faces:['wall']}}},
      {id:'hole', name:'Drill', schema:{targets:{featureKinds:['bore']}}},
    ],
    featureKinds:[{id:'plane', address:'faces', generic:true}, {id:'bore', address:'features'}],
    operationRoute:[{id:'geometry', targets:true}],
  });
  Object.assign(S, jobState('test'), {manifest, selected:op.id, cutLive:{op:op.id}, geometryTab:op.id,
    job:{jobId:'test', rev:1, setups:[setup]}, doc:{ops:new Map([[op.id, op]]), opSetup:new Map([[op.id, setup.id]])}});
  S.features.set(setup.id, features);
  S.pending.set(op.id, {targets:{}, sent:false});
  const view = {
    active:setup.id, layers:{}, picking:true,
    setPicking(on, picker) { this.picking = on; this.activePicker = picker; },
    canvas:{getBoundingClientRect:() => ({left:0, top:0}), style:{}},
    pick:() => ({face:S.features.get(setup.id)[0].faces[0]}), markAt:() => null,
    faceVertices:id => S.features.get(setup.id).find(f => f.id === id).vertices,
    setHighlight() {}, setLines() {}, setEditing() {}, setAxis() {}, previewTool() {}, holdTool() {},
    setBodyLook() {}, setSnaps() {}, setPlanes() {}, setTurn() {},
  };
  setViewport(view);
  return op;
}

test('From part at 28° lets the tilted floor be picked only from its outward side', () => {
  const s = Math.sin(28 * Math.PI/180), c = Math.cos(28 * Math.PI/180);
  // This setup's Y is model Z. The tool direction is in model coordinates.
  const tilted = face('face-16', [0,s,c], 'sloped');
  const op = picker([tilted], {kind:'tool_axis', axis:[0,-c,s]}, [[1,0,0], [0,0,1], [0,-1,0]]);
  hover(pointer);
  assert.equal(lensSig.value.no, undefined);
  assert.equal(aimAtCursor(pointer).rungs[0].rung, 'oneFace');
  click(pointer);
  assert.deepEqual(targetsOf(op), {faces:['face-16']});
  // The face is now a face set of the Geometry list: a second click from
  // the features box neither takes it off nor lists it again.
  click(pointer);
  assert.deepEqual(targetsOf(op), {faces:['face-16']});
  S.pending.get(op.id).targets = {};
  assert.equal(tilted.looks, 'sloped');
  for (const orientation of [null, {kind:'tool_axis', axis:[0,c,-s]}]) {
    op.orientation = orientation;
    hover(pointer);
    assert.equal(lensSig.value.no, 'The floor must face the tool squarely');
    click(pointer);
    assert.deepEqual(targetsOf(op), {});
  }
});

test('rotary picks follow the resolved frame, including table sign and hole axis', () => {
  const positive = face('face-9', [0,1,0], 'upright');
  const bounds = {min:[-1,-1,-1], max:[1,1,1]};
  for (const sign of [1, -1]) {
    const dial = dialGeometry({direction:[1,0,0], point:[0,0,0], table:true, sign}, bounds, []);
    const axis = dialAxis(dial, 90);
    assert.ok(Math.abs(axis[1] - sign) < 1e-9);
    const op = picker([positive], {kind:'rotary', a:90});
    op.readouts = {selectionFrame:{rotation:[[1,0,0], [0,0,-sign], axis]}};
    click(pointer);
    assert.deepEqual(targetsOf(op), sign === 1 ? {faces:['face-9']} : {});
    S.pending.get(op.id).targets = {};
    op.kind = 'wall';
    click(pointer);
    assert.deepEqual(targetsOf(op), {});
    S.features.set('side', [face('top', [0,0,1], 'up')]);
    click(pointer);
    assert.deepEqual(targetsOf(op), {faces:['top']});
    S.pending.get(op.id).targets = {};
    op.kind = 'hole';
    const hole = {id:'cross', kind:'bore', dia:5, faces:['side'], axis:[0,-1,0]};
    S.features.set('side', [hole]);
    click(pointer);
    assert.deepEqual(targetsOf(op), {features:['cross']});
    S.pending.get(op.id).targets = {};
    hole.axis = [0,0,1];
    click(pointer);
    assert.deepEqual(targetsOf(op), {});
  }
});

test('an unresolved rotary pick waits for this revision’s physical axis', async t => {
  const op = picker([face('wall', [0,1,0], 'upright')], {kind:'rotary', a:90});
  S.job.planning = true;
  op.readouts = {selectionFrame:{rotation:[[1,0,0], [0,0,-1], [0,1,0]]}};
  hover(pointer);
  assert.equal(lensSig.value.no, 'Waiting for the tool direction');
  click(pointer);
  assert.deepEqual(targetsOf(op), {});
  S.job.planning = false;
  delete op.readouts;
  const responses = [Promise.withResolvers(), Promise.withResolvers()];
  let calls = 0;
  t.mock.method(api, 'axisPreview', () => responses[calls++].promise);
  syncPicking();
  syncPicking();
  assert.equal(calls, 1);
  S.job.rev = 2;
  syncPicking();
  responses[0].resolve({rev:1, inTravel:true, axis:[0,1,0]});
  await new Promise(setImmediate);
  hover(pointer);
  assert.equal(lensSig.value.no, 'Tool direction unavailable');
  click(pointer);
  assert.deepEqual(targetsOf(op), {});
  responses[1].resolve({rev:2, inTravel:true, axis:[0,1,0]});
  await new Promise(setImmediate);
  assert.equal(lensSig.value.no, undefined);
  click(pointer);
  assert.deepEqual(targetsOf(op), {faces:['wall']});
});

test('same plane uses the selected direction for floor height as well as eligibility', () => {
  const level = (id, y, z) => ({...face(id, [0,1,0], 'upright'), vertices:[[0,y,z], [1,y,z+1]]});
  const op = picker([level('first', 2, 5), level('peer', 2, 9), level('deeper', 1, 5)],
    {kind:'tool_axis', axis:[0,1,0]});
  Object.assign(S.manifest.kind('floor').schema.targets, {featureKinds:['pocket'], geometry:{label:'Floors', roles:[{id:'primary', label:'Floors', inputs:['faces'], featureModes:['pockets']}]}});
  S.cutLive.expand = 'plane';
  click(pointer);
  assert.deepEqual(targetsOf(op), {faces:['first','peer']});
});

test('the same physical floor is a face or a pocket handle in a displaced, indexed setup', () => {
  // Setup X is model Y. The tool faces along setup -X, with its origin
  // 2 mm away from the original datum on that axis.
  const floor = {...face('face-7', [-1,0,0], 'upright'), name:'Wall face', planePoint:[-9,4,12], z:12};
  const recess = {id:'recess', kind:'pocket', faces:['face-4','face-5'], floorFaces:[floor.id], floorNormal:[0,-1,0]};
  const op = picker([floor, recess], {kind:'rotary', a:90}, [[0,1,0],[-1,0,0],[0,0,1]]);
  S.manifest.feature('plane').dimensions = 'at Z{z}';
  S.manifest.features.set('pocket', {address:'features', label:'Pocket'});
  Object.assign(S.manifest.kind('floor').schema.targets, {featureKinds:['pocket'],
    geometry:{roles:[{id:'primary', inputs:['faces','faceContours'], featureModes:['pockets'], purpose:'floor'}]}});
  op.readouts = {selectionFrame:{originModel:[28,1,-11], rotation:[[1,0,0],[0,0,1],[0,-1,0]]}};
  assert.equal(pickName(floor), 'Planar face at Z7');
  const ladder = ladderOf('side');
  assert.equal(ladder.rungs(floor.id, null)[0].feature, floor);
  assert.equal(aimAtCursor(pointer).feature, recess);
  click(pointer);
  assert.deepEqual(targetsOf(op), {features:[recess.id]});
  assert.deepEqual(facesOf('side', targetsOf(op)), ['face-4', 'face-5', 'face-7']);
  S.pending.get(op.id).targets = {};
  choosePicking(op, 'faces');
  hover(pointer);
  assert.equal(lensSig.value.word, 'Finish floor');
  click(pointer);
  assert.deepEqual(geometryEditor(op).draft.faces, [floor.id]);
  assert.deepEqual(geometryForApply().edit.targets, {faces:[floor.id]});
  cancelGeometry(op);
  S.cutLive = {op:op.id};
  op.readouts.selectionFrame.rotation = [[1,0,0],[0,0,-1],[0,1,0]];
  S.pickType = null;
  hover(pointer);
  assert.match(lensSig.value.no, /face this pocket floor/);
  click(pointer);
  assert.deepEqual(targetsOf(op), {});
  assert.match(floorContourProblem(op, ladder, floor, 'outer'), /face this pocket floor/);
  assert.equal(floorContourProblem(op, ladder, floor, 'inner'), null);
  op.kind = 'wall';
  assert.equal(floorContourProblem(op, ladder, floor, 'outer'), null);
  assert.equal(floor.name, 'Wall face');
  assert.equal(floor.z, 12);
});

test('an axial pick distinguishes a blind back from a through hole in a remounted setup', () => {
  const feature = {id:'cross', kind:'bore', faces:['face-9'], dia:6, axis:[0,1,0],
    opening:{axis:[1,0,0], exit:null}};
  const op = picker([feature], {kind:'tool_axis', axis:[0,1,0]}, [[0,1,0],[-1,0,0],[0,0,1]]);
  op.kind = 'hole';
  assert.match(pickProblem(op, feature), /Blind hole/);
  op.orientation.axis = [0,-1,0];
  assert.equal(pickProblem(op, feature), null);
  feature.opening.exit = [14,0,0];
  op.orientation.axis = [0,1,0];
  assert.equal(pickProblem(op, feature), null);
});


test('position picks use the resolved index frame and refuse a missing or stale chart', () => {
  const hit = face('top', [0,0,1], 'top');
  const op = picker([hit], {kind:'rotary', a:90}, [[1,0,0], [0,0,1], [0,-1,0]]);
  S.pending.delete(op.id);
  state.viewport.pick = () => ({face:hit.id, point:{toArray:() => [5, 8, -4]}});
  const picks = [];
  const receive = point => picks.push(point);
  startOperationPointPick(op, 'position-input', receive);
  assert.equal(S.valuePick, null);
  assert.deepEqual(picks, []);
  op.readouts = {selectionFrame:{originModel:[30, 4, -10],
    rotation:[[0,1,0], [0,0,-1], [-1,0,0]]}};
  startOperationPointPick(op, 'position-input', receive);
  hover(pointer);
  assert.equal(lensSig.value.title, 'X 3 · Y -7');
  click(pointer);
  assert.deepEqual(picks, [[3, -7]]);
  startOperationPointPick(op, 'position-input', receive);
  S.job.rev += 1;
  hover(pointer);
  click(pointer);
  assert.deepEqual(picks, [[3, -7]]);
  syncPicking();
  assert.equal(S.valuePick, null);
  op.orientation = null;
  startOperationPointPick(op, 'position-input', receive);
  click(pointer);
  assert.deepEqual(picks, [[3, -7], [5, 8]]);
});

test('an indexable operation explains which setting can make the picked plane a floor', () => {
  const f = face('facet', [0,.6,.8], 'sloped');
  const op = picker([f], null);
  S.manifest.kind('floor').schema.app_supported = [{chart:'tilted', axis:'fixed'}];
  S.job.rotaryAxes = ['A'];
  assert.match(pickProblem(op, f), /Tool direction/);
  assert.match(pickProblem(op, {...f, shape:'cylinder', normal:null, looks:'curved'}), /flat floor/);
  op.orientation = {kind:'tool_axis', axis:[0,.6,.8]};
  assert.equal(pickProblem(op, f), null);
  op.kind = 'wall';
  assert.match(pickProblem(op, f), /wall parallel.*Face Contours/);
});
