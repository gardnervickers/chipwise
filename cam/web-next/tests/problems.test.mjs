import assert from 'node:assert/strict';
import test from 'node:test';

import { acceptanceScope, blocksPosting, hasProblemMove, problemList } from '../ui.js';

test('matching findings share one summary and keep individually actionable locations', () => {
  const summary = {id:1, kind:'left', severity:'note', text:'Stock remains above the target', count:2, accepted:false};
  const locations = [
    {problem:1, xyz:[2.1,3,-4], accepted:false,nearestFeature:{id:'hole:1',name:'Ø6 mm hole'}, nearestOp:{id:'drill-1',name:'Drill Ø6 mm'}},
    {problem:2, xyz:[3,4,-5], accepted:true},
  ];
  const state = {
    job:{setups:[{ops:[{id:'drill-1',n:3,name:'Drill Ø6 mm'}]}]},
    verification:{problems:[summary],problemGroups:[{id:1, severity:'note',count:2,locations}]},
    verified:true, problem:1,
  };
  const inspector = problemList(state);
  assert.match(inspector, /Material left<\/strong><small>2 locations/);
  assert.match(inspector, /id="inspector-problem-group-left" open/);
  assert.equal(inspector.match(/Stock remains above the target/g)?.length,1);
  assert.match(inspector, /XYZ 2\.1, 3, -4/);
  assert.match(inspector, /Near Ø6 mm hole · Near op 3 Drill Ø6 mm/);
  assert.match(inspector, /data-action="problem" [^>]*data-value="2"[^>]*>Show location/);
  assert.equal(inspector.match(/Accept this note…/g)?.length,1);
  assert.match(problemList(state,'dock'), /id="dock-problem-group-left"/);
});

test('shows a possible shank strike as uncertain with the named contact body', () => {
  const state = {verification:{problems:[{
    id:1,kind:'collision',severity:'error',what:'shank',with:'stock',contactStatus:'uncertain',
    moveIndex:7,xyz:[1,2,3],
  }]},verified:true,moves:Array.from({length:8},() => ({op:'op-1'}))};
  const text = problemList(state);
  assert.match(text,/Shank may hit stock/);
  assert.match(text,/Jump to move/);
  assert.doesNotMatch(text,/Accept this note…/);
});

test('native stock patches share one finding and repair', () => {
  const summary = {id:1, kind:'left', severity:'warning', regionCount:5,
    xyz:[2,3,-4], regionSize:[12,4,1], depth:.4, regionFingerprint:'region-a',
    regionDescription:'Inside floor blend needs a longer Ø4 cutter.',
    fix:{label:'Add op',patch:{kind:'parallel'}}};
  const state = {verified:true,verification:{problems:[summary],
    problemGroups:[{id:1,kind:'left',count:1,regionCount:5,maxThickness:.4,locations:[{problem:1}]}]}};
  const inspector = problemList(state);
  assert.match(inspector,/5 stock patches · up to 0\.4 mm thick/);
  assert.match(inspector,/Inside floor blend needs a longer Ø4 cutter/);
  assert.equal(inspector.match(/Fix: Add op/g)?.length,1);
});

test('a material-left blocker remains actionable until accepted', () => {
  const leftover = { id:2, kind:'left', severity:'warning', blocksPost:true, regionFingerprint:'region-a',
    xyz:[2,3,-4], regionSize:[12,4,1], depth:0.4 };
  const observed = { id:1, kind:'left', severity:'note', xyz:[1,3,-4] };
  const state = { verified:true, verification:{
    problems:[observed,leftover],
    problemGroups:[{id:1, severity:'warning', locations:[{problem:1},{problem:2}]}],
  } };
  assert.equal(blocksPosting(observed),false);
  assert.equal(blocksPosting(leftover),true);
  const open = problemList(state);
  assert.match(open, /<summary>.*Material left.*Blocks posting/);
  assert.match(open, /data-action="accept" [^>]*data-value="2"[^>]*>Accept this region…/);
  assert.match(open, /data-action="problem" [^>]*data-value="2"[^>]*>Zoom to region/);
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


test('stock acceptance describes the selected region and note acceptance names one location', () => {
  const stock = {id:1, kind:'left', severity:'warning', blocksPost:true, regionFingerprint:'region-a',
    setup:'setup-1', text:'Remaining stock near the pocket at X 2, Y 3, Z -4 mm.'};
  const state = {job:{setups:[{id:'setup-1',name:'Top',ops:[]}]}};
  const review = acceptanceScope(state,stock);
  assert.match(review.title,/Top/);
  assert.match(review.description,/near the pocket at X 2, Y 3, Z -4 mm/);
  assert.match(review.description,/clears the posting blocker for this region/);
  assert.equal(review.action,'Accept region');
  const individual = acceptanceScope(state,{id:4,kind:'left',severity:'note',setup:'setup-1',xyz:[1,2,3]});
  assert.match(individual.action,/Accept note #4/);
  assert.match(individual.description,/one location.*Top.*XYZ 1, 2, 3/);
});

test('remaining stock summary gives the footprint, location and thickness of the largest region', () => {
  const region = {id:1,kind:'left',severity:'warning',blocksPost:true,setup:'top',regionFingerprint:'region-a',xyz:[34,-10,-4],regionSize:[12,4,2],depth:0.4};
  const state = {verified:true,verification:{problems:[
    region,{...region,id:2,regionSize:[3,5,4]},{...region,id:3,setup:'bottom',regionSize:[7,6,5]},
  ]}};
  assert.match(problemList(state),/3 regions · Largest footprint 12 × 4 mm at X 34, Y -10 · up to 0.4 mm thick/);
  region.stockReviewChanged = true;
  assert.match(problemList(state),/Stock changed since acceptance/);
});
