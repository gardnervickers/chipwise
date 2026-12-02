import assert from 'node:assert/strict';
import test from 'node:test';
import { featuresPanel, targetControls, targetDraft, targetPatch, targetRow } from '../target-panel.js';

const state = {features:[
  {id:'face-1',kind:'face',name:'Top',tags:['top']},
  {id:'edge-2',kind:'edge',name:'Rim',tags:['outer']},
]};

test('automatic finishing masks start empty even when recognition lists faces', () => {
  const op = {targets:{faces:['face-1']},planFaces:[]};
  assert.deepEqual(targetRow(state,op,'parallel'),{key:'faces',label:'Faces',value:'Whole part (auto)',changed:false,editable:true});
  assert.deepEqual(targetDraft(state,op,'faces'),{});
});

test('the resting count reflects resolved contact faces and edits retain authored pick types', () => {
  const op = {targets:{edges:['edge-2']},targetsAuthored:true,planFaces:['face-1','face-3']};
  assert.equal(targetRow(state,op,'waterline').value,'2 faces');
  const draft = targetDraft(state,op,'faces');
  assert.deepEqual(draft,op.targets);
  draft.edges.length = 0;
  assert.deepEqual(targetPatch({initial:op.targets,draft,changed:true}),{targets:null});
  delete op.planFaces;
  assert.match(targetRow(state,op,'waterline').value,/unresolved/);
  assert.deepEqual(targetDraft(state,op,'faces'),{edges:['edge-2']});
});

test('an unresolved saved filter can be explicitly reset without a matched face', () => {
  const op = {targets:{filter:'allHoleEdges'},resolvedTargets:{},targetsAuthored:true};
  const initial = targetDraft(state,op,'faces');
  const panel = {...targetRow(state,op,'parallel'),initial,draft:initial};
  assert.equal(targetPatch(panel),null);
  assert.deepEqual(targetPatch({...panel,draft:{},clearRequested:true}),{targets:null});
  assert.deepEqual(targetPatch({...panel,draft:{faces:['face-1']},clearRequested:true}),{targets:{faces:['face-1']}});
});

test('clearing automatic contour walls leaves the existing selection at its default', () => {
  const op = {targets:{faces:['face-1']},targetsAuthored:false};
  const initial = targetDraft(state,op,'walls');
  const panel = {...targetRow(state,op,'contour'),initial,draft:{},clearRequested:true};
  assert.equal(targetPatch(panel),null);
});

test('the contour picker lists setup-local rim edges and their outer walls', () => {
  const active = {features:[...state.features,
    {id:'edge-3',kind:'edge',name:'Contour rim',tags:['outer','contour-edge']},
    {id:'face-4',kind:'face',name:'Planar face',tags:['outer-wall']}]};
  const edges = featuresPanel(active,{},'allOuterTopEdges','','contour');
  assert.match(edges,/data-bind="target-row:edge-3"/);
  assert.doesNotMatch(edges,/data-bind="target-row:(edge-2|face-)/);
  const walls = featuresPanel(active,{},'outerContourWalls','','contour');
  assert.match(walls,/data-bind="target-row:face-4"/);
  assert.doesNotMatch(walls,/data-bind="target-row:(face-1|edge-2)"/);
});

test('native face and edge IDs from saved edits match picker IDs', () => {
  const op = {targets:{faces:[17],edges:['2']},targetsAuthored:true};
  assert.deepEqual(targetDraft(state,op,'faces'),{faces:['face-17'],edges:['edge-2']});
});

test('editing a filtered target uses server-resolved IDs and compares selections as sets', () => {
  const op = {id:'contour',targets:{filter:'allOuterTopEdges'},resolvedTargets:{edges:['edge-2','edge-3']}};
  const initial = targetDraft(state,op,'walls');
  assert.deepEqual(initial,{edges:['edge-2','edge-3']});
  assert.equal(targetPatch({initial,draft:{edges:['edge-3','edge-2']}}),null);
  assert.deepEqual(targetPatch({initial,draft:{edges:['edge-3'],faces:[]}}),{targets:{edges:['edge-3']}});
  const html = targetControls(state,op,{key:'walls',mode:'Edges',draft:initial});
  assert.match(html,/data-action="remove-pick"[^>]*data-value="edge-2"/);
  assert.match(html,/data-bind="target-row:edge-2" checked/);
  assert.doesNotMatch(html,/Whole part/);
});
