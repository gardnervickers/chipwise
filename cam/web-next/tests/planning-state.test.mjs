import assert from 'node:assert/strict';
import test from 'node:test';
import { playbackRange } from '../simulation.js';

globalThis.document = {querySelector:() => null};
globalThis.location = new URL('http://127.0.0.1/');
const {Workbench} = await import('../workbench.js');
const {api} = await import('../api.js');
delete globalThis.document;
delete globalThis.location;

test('only the last plan in the edit queue can restore a current display', async (t) => {
  const model = new Workbench();
  const {s} = model;
  t.mock.method(model,'scheduleSync',() => {});
  t.mock.method(model,'sync',async () => {});
  t.mock.method(api,'events',() => ({close() {}}));
  model.jobId = 'job';
  model.listen(undefined,model.epoch);
  const event = (data) => model.stream.onmessage({data:JSON.stringify(data)});
  const job = (rev,ids) => ({rev,planRevision:rev,planning:false,setups:[{id:'top',ops:ids.map((id) => ({id}))}]});
  const first = job(1,['face']);
  Object.assign(s,{step:'paths',simSetup:'top',op:'face',phase:{}});
  model.apply(first);
  s.verification = {rev:1};
  s.verified = true;
  model.lastCheckedJob = first;
  model.useDisplaySetup('top');
  model.setPaths([{id:'face',moves:[]}]);
  const add = Promise.withResolvers(), edit = Promise.withResolvers(), editing = Promise.withResolvers();
  model.enqueue('Add operation',() => add.promise,{after:() => { s.op = 'finish'; }});
  model.enqueue('Edit operation',() => { editing.resolve(); return edit.promise; });
  assert.equal(s.planning,true);
  assert.equal(playbackRange(s).playable,false);
  const second = job(2,['face','finish']);
  add.resolve({rev:2,job:second});
  await editing.promise;
  event({type:'verify',rev:2,pct:100});
  assert.equal(s.planning,true);
  assert.equal(s.op,'finish');
  assert.equal(model.useDisplaySetup('top'),false);
  assert.deepEqual(s.paths.map(({id}) => id),['face']);
  assert.equal(playbackRange(s).playable,false);

  const third = job(3,['face','finish']);
  const settled = new Promise((resolve) => model.addEventListener('change',resolve,{once:true}));
  edit.resolve({rev:3,job:third});
  await settled;
  assert.equal(model.useDisplaySetup('top'),true);
  assert.deepEqual(s.paths,[]);
  assert.equal(s.previousPlan,first);
  assert.equal(playbackRange(s).status,'Checking');
  model.setPaths([{id:'finish',moves:[]}]);
  event({type:'rev',rev:2,state:'planning'});
  assert.equal(model.apply(second),false);
  model.apply({...third,verification:{current:false,error:'Check stopped'}});
  assert.equal(playbackRange(s).status,'Check failed');
  assert.equal(model.useDisplaySetup('top'),false);
  assert.equal(s.paths[0].id,'finish');

  const undo = Promise.withResolvers();
  t.mock.method(api,'history',() => undo.promise);
  model.history('undo');
  assert.equal(s.planning,true);
  assert.equal(playbackRange(s).playable,false);
  const undone = new Promise((resolve) => model.addEventListener('change',resolve,{once:true}));
  undo.resolve({rev:4,job:{...job(4,['face']),planRevision:null}});
  await undone;
  assert.equal(model.useDisplaySetup('top'),true);
  assert.equal(s.op,null);
  assert.equal(playbackRange(s).status,'Plan failed');
  assert.deepEqual(s.paths,[]);
});

test('one stuck episode ends when a refused plan becomes visible', (t) => {
  t.mock.timers.enable({apis:['setTimeout']});
  const model = new Workbench();
  const states = [];
  t.mock.method(model,'clientEvent',(event,fields,rev = model.revFloor) => states.push({event,...fields,rev}));
  model.jobId = 'job';
  const op = {id:'op',n:1,status:'planning'};
  const job = {rev:1,eventLogEnabled:true,planning:true,planRevision:null,setups:[{id:'top',ops:[op]}]};
  model.s.step = 'paths';
  model.apply(job);
  t.mock.timers.runAll();
  model.observePlan();
  t.mock.timers.runAll();
  model.apply({...job,planning:false,planRevision:1,programEmpty:true,
    setups:[{id:'top',ops:[{...op,status:'refused'}]}]});
  model.observeRefusals();
  model.observeRefusals();
  assert.deepEqual(states.map(({event,state}) => [event,state]),[
    ['plan_state','planning'],['stuck_pending','planning'],['plan_state','refused'],['refusal_shown',undefined],
  ]);
  assert.equal(states[1].rev,1);
  assert.equal(states[1].server_planning,true);
  assert.equal(states[3].op_index,1);
  assert.equal(playbackRange(model.s).status,'No path');
});

test('edits follow each other while the plan is running', async (t) => {
  const model = new Workbench();
  t.mock.method(model,'scheduleSync',() => {});
  t.mock.method(model,'sync',async () => {});
  const refetch = t.mock.method(api,'job',async () => assert.fail('waited for a plan'));
  model.jobId = 'job';
  const op = {id:'face',n:1,status:'generated',time:60,params:{feed:1000}};
  const job = (rev,time,planning) => ({rev,planRevision:planning ? null : rev,planning,
    setups:[{id:'top',time,ops:[{...op,time}]}]});
  model.apply(job(1,60,false));
  const prior = model.s.job;
  const submitted = [];
  const edit = (name,rev) => model.enqueue(name,async (id,current) => {
    submitted.push([name,current.rev]);
    return {rev,job:job(rev,60,true),changed:null};
  },{after:() => { if (name === 'material') model.s.materialChange = {prior,before:'Steel'}; }});
  edit('material',2);
  edit('feed',3);
  const drained = new Promise((resolve) => model.addEventListener('change',() => { if (!model.s.pending) resolve(); }));
  await drained;
  assert.deepEqual(submitted,[['material',1],['feed',2]]);
  assert.equal(refetch.mock.callCount(),0);
  assert.equal(model.s.planning,true);
  assert.equal(model.s.materialChange.cycleTime,undefined);
  model.apply(job(3,45,false));
  assert.equal(model.s.planning,false);
  assert.equal(model.s.materialChange.opsRecalculated,1);
  assert.deepEqual(model.s.materialChange.cycleTime,{before:60,after:45});
});
