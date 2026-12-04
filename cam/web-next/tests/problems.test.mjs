import assert from 'node:assert/strict';
import test from 'node:test';

import { acceptanceScope, blocksPosting, hasProblemMove, problemList, refusalSetupPoint, selectionProblems, simulationProblems } from '../ui.js';

test('a refusal jump uses the coordinates of the operation’s displayed setup', () => {
  const op = {id:'finish',refusal:{at:{frame:'setup',xyz:[1,2,-3]}}};
  assert.deepEqual(refusalSetupPoint(op),[1,2,-3]);
  op.refusal.at.frame = 'model';
  assert.equal(refusalSetupPoint(op),undefined);
});

test('simulation findings keep anonymous and untimed locations and preserve acceptance', () => {
  const s = {
    simSetup:'setup-1', verified:true, step:'paths',
    timeline:{problems:[
      {kind:'gouge',t:4,title:'Timed anonymous gouge'},
      {kind:'gouge',title:'Untimed anonymous gouge'},
      {kind:'left',id:16,t:5,line:20,severity:'error'},
      {kind:'left',id:17,title:'Untimed stock finding'},
    ]},
    verification:{problems:[
      {kind:'left',id:16,accepted:true,severity:'error'},
      {kind:'left',id:18,t:8,title:'Verification time'},
      {kind:'holder',title:'Anonymous holder finding'},
    ]},
  };
  const findings = simulationProblems(s);
  assert.equal(findings.length,6);
  assert.equal(new Set(findings.map(({id}) => String(id))).size,6);
  assert.deepEqual(simulationProblems(s),findings);
  assert.deepEqual(findings.filter(({anonymous}) => anonymous).map(({t}) => t),[4,undefined,undefined]);
  assert.deepEqual(findings.filter(({t}) => Number.isFinite(t)).map(({t}) => t),[4,5,8]);
  const accepted = findings.find(({id}) => id === 16);
  assert.equal(accepted.line,20);
  assert.equal(accepted.simOnly,false);
  assert.equal(blocksPosting(accepted),false);
  assert.match(problemList(s,'inspector',findings),/Accepted/);
});

test('simulation findings use posted setup coordinates and transform verification-only witnesses', () => {
  const setup = 'bottom';
  const state = {
    step:'paths', simSetup:setup,
    job:{setups:[
      {id:'top',ops:[],frame:{originModel:[0,0,0],rotation:[[1,0,0],[0,1,0],[0,0,1]]}},
      {id:setup,ops:[],frame:{originModel:[-10,0,0],rotation:[[1,0,0],[0,-1,0],[0,0,-1]]}},
    ]},
    timeline:{problems:[{id:1,setup,t:1,xyz:[11,-2,-3]}]},
    verification:{problems:[
      {id:1,setup,xyz:[1,2,3],accepted:true},
      {id:2,setup,xyz:[4,5,6],bounds:{min:[2,4,6],max:[4,5,8]},regionSize:[2,1,2],
        regionRings:[[[2,4,6],[4,4,6],[4,5,6]]]},
    ]},
  };
  const [posted,verification] = simulationProblems(state);
  assert.deepEqual(posted.xyz,[11,-2,-3]);
  assert.equal(posted.accepted,true);
  assert.deepEqual(verification.xyz,[14,-5,-6]);
  assert.deepEqual(verification.bounds,{min:[12,-5,-8],max:[14,-4,-6]});
  assert.deepEqual(verification.regionSize,[2,1,2]);
  assert.deepEqual(verification.regionRings,[[[12,-4,-6],[14,-4,-6],[14,-5,-6]]]);
  // The job-wide Readiness drawer names a location in its finding's setup even before a jump.
  assert.deepEqual(simulationProblems({...state,step:'setup',simSetup:'top'})[1].xyz,[14,-5,-6]);
});

test('focused findings retain their own time, place and actions across operation and setup selection', () => {
  const s = {step:'paths',op:'finish',simSetup:'top',job:{rev:7,setups:[
    {id:'top',ops:[{id:'face'},{id:'finish'}]}, {id:'bottom',ops:[{id:'back'}]},
  ]},verified:true,verification:{rev:7,problems:[
    {id:3,op:'finish',kind:'left',severity:'note',text:'Remaining material',xyz:[5,6,7]},
    {id:4,op:'back',kind:'limit',text:'Bottom travel limit'},
    {id:5,nearestOp:{id:'face'},kind:'collision',text:'Facing holder contact'},
    {id:6,setup:'top',kind:'note',text:'Top setup note',accepted:true},
  ]},timeline:{ops:[{id:'finish',t0:58,t1:902}],problems:[
    {id:2,op:'finish',kind:'gouge',severity:'error',t:251,line:52,xyz:[1,2,-3]},
  ]}};
  const focused = () => problemList(s,'focus',selectionProblems(s));
  const op = focused();
  assert.deepEqual(selectionProblems(s).map(({id}) => id),[2,3]);
  assert.match(op,/Jump to 3:13/);
  assert.match(op,/data-action="problem-code" [^>]*data-value="2"[^>]*>Open in G-code/);
  assert.match(op,/data-action="problem" [^>]*data-value="3"[^>]*>Show location/);
  assert.match(op,/data-action="accept" [^>]*data-value="3"[^>]*>Accept this note/);
  assert.doesNotMatch(op,/data-action="accept" [^>]*data-value="2"|Top setup note|Facing holder|Bottom travel/);
  s.op = null;
  assert.deepEqual(selectionProblems(s).map(({id}) => id),[2,3,5,6]);
  assert.match(focused(),/Jump to 4:11/);
  assert.match(focused(),/Accepted/);
  // Shortcuts in Post and Job setup still reach findings outside the last focused operation.
  for (const step of ['setup','post']) {
    assert.deepEqual(selectionProblems({...s,step,op:'face',timeline:null}).map(({id}) => id),[3,5,6]);
  }
  s.verification.rev--;
  assert.deepEqual(selectionProblems(s),[]);
});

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
  assert.match(inspector, /Near Ø6 mm hole · Op 3 Drill Ø6 mm/);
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
