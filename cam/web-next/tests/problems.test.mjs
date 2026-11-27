import assert from 'node:assert/strict';
import test from 'node:test';

import { blocksPosting, hasProblemMove, problemList } from '../ui.js';

test('matching findings share one summary and keep individually actionable locations', () => {
  const problems = [
    {id:1, kind:'left', severity:'note', text:'Stock remains above the target', xyz:[2.1,3,-4],
      nearestFeature:{id:'hole:1',name:'Ø6 mm hole'}, nearestOp:{id:'drill-1',name:'Drill Ø6 mm'}},
    {id:2, kind:'left', severity:'note', text:'Stock remains above the target', xyz:[3,4,-5], accepted:true},
  ];
  const state = {
    job:{setups:[{ops:[{id:'drill-1',n:3,name:'Drill Ø6 mm'}]}]},
    verification:{problems,problemGroups:[{id:1, severity:'note',locations:[{problem:1},{problem:2}]}]},
    verified:true, problem:1,
  };
  const inspector = problemList(state);
  assert.match(inspector, /Material left · 2 locations/);
  assert.match(inspector, /id="inspector-problem-group-1" open/);
  assert.equal(inspector.match(/Stock remains above the target/g)?.length,1);
  assert.match(inspector, /XYZ 2\.1, 3, -4/);
  assert.match(inspector, /Near Ø6 mm hole · Op 3 Drill Ø6 mm/);
  assert.match(inspector, /data-action="problem" [^>]*data-value="2"[^>]*>Show location/);
  assert.equal(inspector.match(/Accept \(mark OK\)/g)?.length,1);
  assert.match(problemList(state,'dock'), /id="dock-problem-group-1"/);
});

test('shows a possible shank strike as uncertain with the named contact body', () => {
  const state = {verification:{problems:[{
    id:1,kind:'collision',severity:'error',what:'shank',with:'stock',contactStatus:'uncertain',
    moveIndex:7,xyz:[1,2,3],
  }]},verified:true,moves:Array.from({length:8},() => ({op:'op-1'}))};
  const text = problemList(state);
  assert.match(text,/Shank may hit stock/);
  assert.match(text,/Jump to move/);
  assert.doesNotMatch(text,/Accept \(mark OK\)/);
});

test('a material-left blocker remains actionable until accepted', () => {
  const leftover = { id:2, kind:'left', severity:'warning', blocksPost:true, xyz:[2,3,-4] };
  const observed = { id:1, kind:'left', severity:'note', xyz:[1,3,-4] };
  const state = { verified:true, verification:{
    problems:[observed,leftover],
    problemGroups:[{id:1, severity:'warning', locations:[{problem:1},{problem:2}]}],
  } };
  assert.equal(blocksPosting(observed),false);
  assert.equal(blocksPosting(leftover),true);
  const open = problemList(state);
  assert.match(open, /<summary>.*Blocks posting.*Material left/);
  assert.match(open, /data-action="accept" [^>]*data-value="2"[^>]*>Accept remaining material/);
  leftover.accepted = true;
  assert.equal(blocksPosting(leftover),false);
  const accepted = problemList(state);
  assert.doesNotMatch(accepted,/Blocks posting|data-action="accept" [^>]*data-value="2"/);
  assert.match(accepted, /Accepted/);
});

test('a problem uses a timeline move only when it belongs to the current committed operation', () => {
  const state = {verified:true,moves:[{op:'face'},{op:'drill'}]};
  assert.equal(hasProblemMove(state,{op:'drill',moveIndex:1}),true);
  assert.equal(hasProblemMove(state,{op:'drill',moveIndex:0}),false);
  assert.equal(hasProblemMove(state,{op:'drill',moveIndex:2}),false);
  assert.equal(hasProblemMove(state,{op:'drill',moveIndex:null,attemptedMoveIndex:1}),false);
  assert.equal(hasProblemMove({...state,verified:false},{op:'drill',moveIndex:1}),false);
});
