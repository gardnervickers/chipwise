import assert from 'node:assert/strict';
import {test} from 'node:test';
import {api,completedPlanProgress} from '../js/api.js';
import {adaptiveCoverageSummary,displayedAdaptiveCoverage,OperationEditor,operationDraftView,requestedRoughingStrategy,roughingStrategyCaption} from '../js/operation-editor.js';

const ctx={jobId:'demo',opId:'rough',rev:4,supported:true};
const base={id:'rough',name:'Rough',toolId:'T1',enabled:true,status:'generated',params:{
  stepdown:{value:2,source:'override'},feed:{value:300,source:'calc'},rpm:{value:8000,source:'calc'},
}};
const result=(op=base)=>({rev:4,opId:'rough',op,baselineSeconds:100,proposedSeconds:75,tools:[],paths:[]});

test('reconnected planning history preserves verified work and accepts same-revision verification results and newer revisions',()=>{
  const job={rev:4}, verification={rev:4,current:true};
  for (const event of [{type:'rev',state:'planning'},{type:'phase',phase:'planning',pct:100},
    {type:'rev',state:'ready'},{type:'verify',pct:0},{type:'phase',phase:'verifying',pct:100}]) {
    assert.equal(completedPlanProgress({...event,rev:4},job,verification),true);
    assert.equal(completedPlanProgress({...event,rev:5},job,verification),false);
    assert.equal(completedPlanProgress({...event,rev:4},job,{rev:3,current:true}),false);
    assert.equal(completedPlanProgress({...event,rev:4},job,{rev:4,current:false}),false);
  }
  assert.equal(completedPlanProgress({type:'verify',pct:100,rev:4},job,verification),false);
  assert.equal(completedPlanProgress({type:'rev',state:'error',rev:4},job,verification),false);
});

test('Automatic shows the actual native path and strategy changes use the usual read-only preview and exact Apply patch',async t=>{
  t.mock.timers.enable({apis:['setTimeout']});
  const current={...base,requestedStrategy:'automatic',effectiveStrategy:'raster',pathStrategy:null,
    params:{strategy:{value:'zigzag',source:'auto'}}};
  const read=t.mock.fn(async(_ctx,{params})=>result({...current,requestedStrategy:params.strategy,
    effectiveStrategy:params.strategy,pathStrategy:params.strategy==='adaptive'?'engagement_front':null}));
  const editor=new OperationEditor(read,()=>{});
  assert.equal(requestedRoughingStrategy(current),'automatic');
  assert.equal(roughingStrategyCaption(current,null),'Using Raster · parallel passes');
  for (const [value,caption] of [['raster','Using Raster · parallel passes'],['offset','Using Offset · nested contours'],['adaptive','Using Adaptive · engagement front']]) {
    editor.change(ctx,current,'params.strategy',{value});
    assert.equal(editor.applicable(ctx),null);
    assert.equal(roughingStrategyCaption(current,editor.draft),'Current path uses Raster · parallel passes');
    assert.equal(requestedRoughingStrategy(operationDraftView(current,editor.draft)),value);
    t.mock.timers.tick(350); await Promise.resolve();
    assert.deepEqual(read.mock.calls.at(-1).arguments[1],{params:{strategy:value}});
    assert.equal(roughingStrategyCaption(current,editor.draft),caption);
    assert.deepEqual(editor.applicable(ctx),{params:{strategy:value}});
    editor.draft.source='current';
    assert.equal(roughingStrategyCaption(current,editor.draft),'Current path uses Raster · parallel passes');
    assert.equal(current.requestedStrategy,'automatic');
    editor.clear();
  }
});

test('strategy receipts distinguish blocked paths, older snapshots, and inherited Adaptive',()=>{
  const adaptive={...base,requestedStrategy:'automatic',effectiveStrategy:'adaptive'};
  assert.equal(roughingStrategyCaption(adaptive,null),'Using Adaptive');
  assert.equal(roughingStrategyCaption({...adaptive,pathStrategy:'disk_front'},null),'Using Adaptive · disk front');
  assert.equal(roughingStrategyCaption({...adaptive,status:'blocked'},null),'Planner selected Adaptive · no generated path');
  assert.equal(roughingStrategyCaption({...adaptive,enabled:false,effectiveStrategy:null},null),'No generated path');
  assert.equal(roughingStrategyCaption({...base,params:{strategy:{value:'zigzag',source:'auto'}}},null),'Generated strategy unavailable');
  assert.equal(requestedRoughingStrategy({...base,params:{strategy:{value:'zigzag',source:'auto'}}}),'automatic');
  assert.equal(requestedRoughingStrategy({...base,params:{strategy:{value:'zigzag',source:'override'}}}),'zigzag');
});

const layer = {tipZMm:-1, ordinaryMaxDeg:64.33, confinedStrokes:0, confinedMaxDeg:null,
  reachableResidualMm2:0, unresolvedResidualMm2:0, unreachableResidualMm2:0, unenteredAreas:[]};
const adaptive = {...base,effectiveStrategy:'adaptive',adaptiveCoverage:{layers:[layer]}};

test('coverage follows the actual current or edited viewport and waits for the matching native result',()=>{
  const offset = {...adaptive,effectiveStrategy:'offset'};
  const draft = {source:'edited',fields:new Map([['params.strategy',{value:'adaptive'}]])};
  for (const op of [offset,{...adaptive,effectiveStrategy:'raster'},{...adaptive,status:'blocked'},
    {...adaptive,adaptiveCoverage:null},{...adaptive,adaptiveCoverage:{layers:[]}}]) {
    assert.equal(displayedAdaptiveCoverage(op,draft),null);
  }
  assert.equal(displayedAdaptiveCoverage(adaptive,draft),adaptive.adaptiveCoverage);
  draft.result = result(adaptive);
  assert.equal(displayedAdaptiveCoverage(offset,draft),adaptive.adaptiveCoverage);
  draft.source = 'current';
  assert.equal(displayedAdaptiveCoverage(offset,draft),null);
  draft.source = 'edited';
  draft.result = result(offset);
  assert.equal(displayedAdaptiveCoverage(adaptive,draft),null);
});

test('Adaptive reports the worst individual Z slice and distinguishes entry-feed confinement from ordinary cut bounds',()=>{
  const summary=adaptiveCoverageSummary({layers:[
    {...layer,tipZMm:-1.5,unresolvedResidualMm2:3,reachableResidualMm2:2,confinedStrokes:2,confinedMaxDeg:177.02,confinedLengthMm:8},
    {...layer,tipZMm:-3.5,unreachableResidualMm2:12,confinedStrokes:1,confinedMaxDeg:154,confinedLengthMm:3.4,
      unenteredAreas:[{reason:'No helix fits'}]},
  ]});
  assert.equal(summary.heading,'Incomplete clearing');
  assert.equal(summary.warning,true);
  assert.equal(summary.residual,'Largest layer residual · 12 mm² at Z -3.5 mm');
  assert.deepEqual(summary.bounds,['Ordinary engagement ≤ 64.4°','Confined engagement ≤ 177.1° at entry feed']);
  assert.ok(summary.details.includes('Reachable · up to 2 mm² at Z -1.5 mm'));
  assert.ok(summary.details.includes('Unresolved · up to 3 mm² at Z -1.5 mm'));
  assert.ok(summary.details.includes('3 confined strokes · 11.4 mm at entry feed.'));
  assert.ok(summary.details.includes('Unentered area at Z -3.5 mm · No helix fits'));
});

test('Adaptive keeps zero stock, sub-hundredth residual, cutter-limited stock and unknown measurements distinct',()=>{
  const zero=adaptiveCoverageSummary({layers:[layer]});
  assert.equal(zero.heading,'No remaining area reported');
  assert.deepEqual(zero.bounds,['Ordinary engagement ≤ 64.4°']);
  assert.deepEqual(zero.details,[]);
  assert.equal(zero.warning,false);
  const outside=adaptiveCoverageSummary({layers:[{...layer,unreachableResidualMm2:.002}]});
  assert.equal(outside.heading,'Stock outside cutter reach');
  assert.equal(outside.residual,'Largest layer residual · <0.01 mm² at Z -1 mm');
  const unknown=adaptiveCoverageSummary({layers:[layer,{...layer,reachableResidualMm2:null}]});
  assert.equal(unknown.warning,true);
  assert.equal(unknown.heading,'Partial coverage report');
  assert.ok(unknown.details.includes('Residual area unavailable on 1 layer.'));
});

test('multiple edits debounce into one revision-bound preview, including reset and tool changes',async t=>{
  t.mock.timers.enable({apis:['setTimeout']});
  const read=t.mock.fn(async()=>result({...base,params:{...base.params,rpm:{value:6700}}}));
  const editor=new OperationEditor(read,()=>{});
  editor.change(ctx,base,'params.stepdown',{value:1.3,raw:'1.30'});
  editor.change(ctx,base,'params.feed',{value:250,raw:'250'});
  editor.change(ctx,base,'params.stepdown',{reset:true});
  editor.change(ctx,base,'toolId',{value:'T2'});
  t.mock.timers.tick(349);
  assert.equal(read.mock.callCount(),0);
  assert.equal(editor.applicable(ctx),null);
  t.mock.timers.tick(1); await Promise.resolve();
  assert.equal(read.mock.callCount(),1);
  const requested=read.mock.calls[0].arguments[1];
  assert.deepEqual(requested,{params:{feed:250},reset:['stepdown'],toolId:'T2'});
  assert.equal(editor.applicable(ctx),requested);
  assert.equal(editor.applicable({...ctx,rev:5}),null);
  const displayed=operationDraftView(base,editor.draft);
  assert.equal(displayed.toolId,'T2');
  assert.equal(displayed.params.rpm.value,6700);
  assert.equal(displayed.params.feed.value,250);
  assert.equal(base.params.feed.value,300);
});

test('a newer keystroke, invalid field, revision change or discard supersedes preview results',async t=>{
  t.mock.timers.enable({apis:['setTimeout']});
  const requests=[];
  const editor=new OperationEditor((_d,_p,signal)=>new Promise(resolve=>requests.push({signal,resolve})),()=>{});
  editor.change(ctx,base,'params.feed',{value:200,raw:'200'});
  t.mock.timers.tick(350);
  editor.change(ctx,base,'params.feed',{value:100,raw:'100'});
  assert.equal(requests[0].signal.aborted,true);
  requests[0].resolve(result()); await Promise.resolve();
  assert.equal(editor.draft.phase,'waiting');
  editor.change(ctx,base,'params.feed',{raw:'-',error:'Enter a number'});
  t.mock.timers.tick(350);
  assert.equal(requests.length,1);
  assert.equal(editor.applicable(ctx),null);
  editor.change(ctx,base,'params.feed',{value:300,raw:'300'});
  assert.equal(editor.draft.phase,'clean');
  editor.change(ctx,base,'name',{value:'Renamed'});
  t.mock.timers.tick(350);
  requests[1].resolve({...result(),rev:6}); await Promise.resolve();
  assert.equal(editor.draft.phase,'failed');
  editor.change(ctx,base,'params.rpm',{value:9000});
  t.mock.timers.tick(350);
  editor.clear();
  requests[2].resolve(result());await Promise.resolve();
  assert.equal(requests[2].signal.aborted,true);
  assert.equal(editor.draft,null);
});

test('skip is an explicit applicable draft, while enabled refused edits remain unapplied', async t=>{
  t.mock.timers.enable({apis:['setTimeout']});
  const editor=new OperationEditor(async(_d,patch)=>result({...base,enabled:patch.enabled??true,status:patch.enabled===false?'disabled':'refused'}),()=>{});
  editor.change(ctx,base,'enabled',{value:false});
  t.mock.timers.tick(350);await Promise.resolve();
  assert.deepEqual(editor.applicable(ctx),{enabled:false});
  editor.change(ctx,base,'enabled',{value:true});
  editor.change(ctx,base,'name',{value:'Refused'});
  t.mock.timers.tick(350);await Promise.resolve();
  assert.equal(editor.applicable(ctx),null);
  const unsupported={...ctx,supported:false,rev:5};
  editor.change(unsupported,base,'name',{value:'New name'});
  assert.equal(editor.draft.phase,'unsupported');
  assert.deepEqual(editor.applicable(unsupported),{name:'New name'});
});

test('edited stock preview resumes paused at the same operation fraction',async t=>{
  t.mock.timers.enable({apis:['setTimeout']});
  const e=new OperationEditor(async()=>result(),()=>{}),d=e.open(ctx,base);
  d.fraction=.41;d.sim=d.playing=true;
  e.change(ctx,base,'params.feed',{value:225});
  assert.equal(d.playing,false);
  assert.equal(d.sim,false);
  t.mock.timers.tick(350);await Promise.resolve();
  assert.equal(d.sim,true);
  assert.equal(d.playing,false);
  assert.equal(d.fraction,.41);
});

test('preview posts a PATCH-shaped draft without mutation and decodes all prior operation feeds',async t=>{
  const chord=Buffer.from(Float32Array.from([0,0,0,10,0,0]).buffer).toString('base64');
  let called;
  t.mock.method(globalThis,'fetch',async(url,init)=>{
    called={url,init};
    return Response.json({...result(),toolpaths:{ops:['face','rough'].map(id=>({id,segments:chord,kinds:['cut'],feedMmMin:[123]}))}});
  });
  const signal=new AbortController().signal;
  const reply=await api.previewOp('a/b','op b',{params:{feed:123}},7,signal);
  assert.equal(called.url,'/api/jobs/a%2Fb/ops/op%20b/preview');
  assert.equal(called.init.method,'POST');
  assert.equal(called.init.headers['If-Match'],'"7"');
  assert.equal(called.init.signal,signal);
  assert.deepEqual(JSON.parse(called.init.body),{params:{feed:123}});
  assert.deepEqual(reply.paths.map(p=>p.id),['face','rough']);
  assert.deepEqual(reply.paths[1].feedMmMin,[123]);
});
