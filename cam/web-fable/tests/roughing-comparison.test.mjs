import assert from 'node:assert/strict';
import { test } from 'node:test';

import { api } from '../js/api.js';
import { areaValue, canCompareRoughing, guidedLaunch, guidedOperation, parseForceLimit, peakReplay, RoughingComparison, roughingPanel, supportsForceLimit, traceBins } from '../js/roughing-comparison.js';

const scope = { jobId:'sample', opId:'pocket-a', rev:5 };
const score = (area, seconds) => ({ peakChipAreaMm2:area, seconds, samples:32, trace:[0, area] });
const baseline = { id:'current', label:'Raster', eligible:true, score:score(0.21, 100), patch:null };
const offset = { id:'offset', label:'Offset clearing', eligible:true, score:score(0.14, 90), patch:{params:{strategy:'offset',rpm:8000}} };
const adaptive = { id:'adaptive', label:'Adaptive', eligible:false, reason:'Leaves stock on the floor', score:null };
const reply = { rev:scope.rev, opId:scope.opId, winner:'offset', lightest:'offset', options:[baseline,offset,adaptive] };

test('only enabled generated operations registered as native roughing get the action', () => {
  for (const id of ['rough3d','pocket','adaptive']) {
    const op = { enabled:true, status:'generated', kind:id };
    const kind = {id,nativeKind:'roughing',roughingComparison:true};
    assert.equal(canCompareRoughing(op,kind), true);
    assert.equal(canCompareRoughing({...op,status:'refused'},kind), false);
    assert.equal(canCompareRoughing({...op,enabled:false},kind), false);
    assert.equal(canCompareRoughing(op,{id,nativeKind:'roughing'}), false);
    assert.equal(canCompareRoughing(op,{...kind,roughingComparison:false}), false);
  }
  assert.equal(canCompareRoughing({enabled:true,status:'generated'},{nativeKind:'slot',roughingComparison:true}), false);
});

test('preview eligibility and revision-bound application are independent', () => {
  const state = new RoughingComparison();
  const run = state.start(scope);
  assert.equal(state.applicable(scope), null);
  state.finish(run,reply);
  assert.equal(run.selected,offset);
  assert.equal(run.alternative,offset);
  assert.deepEqual(state.applicable(scope), {...scope,patch:offset.patch});
  for (const context of [null,{...scope,rev:6},{...scope,jobId:'other'},{...scope,opId:'other'}]) {
    assert.equal(state.applicable(context), null);
  }
  run.selected = adaptive;
  assert.equal(state.applicable(scope), null);
  run.selected = baseline;
  assert.equal(state.applicable(scope), null);
  run.selected = offset;
  run.phase = 'applying';
  assert.equal(state.applicable(scope), null);
});

test('force deep links prioritize an enabled roughing operation with a refused saved limit',()=>{
  const kind={id:'rough3d',nativeKind:'roughing',roughingComparison:true,roughingForceLimit:true};
  const generated={id:'ok',kind:'rough3d',enabled:true,status:'generated'};
  const blocked={...generated,id:'blocked',status:'refused',maxCuttingForceN:250,forceLimit:{status:'refused'}};
  assert.equal(canCompareRoughing(blocked,kind),false);
  assert.equal(canCompareRoughing(blocked,kind,'force'),true);
  assert.equal(guidedOperation([generated,blocked],[kind],'force'),blocked);
  assert.equal(guidedOperation([blocked,generated],[kind],'fast'),generated);
  for(const op of [{...blocked,enabled:false},{...blocked,maxCuttingForceN:null},{...blocked,forceLimit:{status:'verified'}}]) {
    assert.equal(canCompareRoughing(op,kind,'force'),false);
  }
  assert.equal(canCompareRoughing(blocked,{...kind,roughingForceLimit:false},'force'),false);
});

test('a closed or superseded compare cannot publish its old results', () => {
  const state = new RoughingComparison();
  const old = state.start(scope), fresh = state.start({...scope,rev:6});
  assert.ok(old.abort.signal.aborted);
  state.finish(old,reply);
  assert.equal(fresh.phase,'loading');
  assert.throws(() => state.finish(fresh,reply), /revision/);
  state.close();
  assert.ok(fresh.abort.signal.aborted);
  assert.equal(state.applicable(scope), null);
});

test('max-binning preserves brief peaks and missing measurements without unbounded DOM', () => {
  const trace = Array(4000).fill(0);
  trace[173] = 0.000001;
  const bins = traceBins(trace);
  assert.equal(bins.length,80);
  assert.equal(Math.max(...bins),0.000001);
  assert.deepEqual(traceBins([null,NaN,0,0.3]),[null,null,0,0.3]);
  assert.equal(areaValue(0.00004),'0.00004');
  assert.equal(areaValue(null),'—');
});

test('both compare and apply pin If-Match to the measured job revision', async (t) => {
  const calls = [];
  t.mock.method(globalThis, 'fetch', async (url, options) => {
    calls.push({url, method:options.method, rev:options.headers['If-Match'], body:JSON.parse(options.body)});
    return Response.json({});
  });
  api.setRev(33);
  await api.roughingOptions('job/a','op/b',scope.rev,new AbortController().signal);
  await api.roughingOptions('job/a','op/b',scope.rev,new AbortController().signal,250);
  api.setRev(34);
  await api.editOp('job/a','op/b',offset.patch,scope.rev);
  await api.editOp('job/a','op/b',{enabled:false});
  assert.deepEqual(calls,[
    {url:'/api/jobs/job%2Fa/ops/op%2Fb/roughing-options',method:'POST',rev:'"5"',body:{}},
    {url:'/api/jobs/job%2Fa/ops/op%2Fb/roughing-options',method:'POST',rev:'"5"',body:{maxCuttingForceN:250}},
    {url:'/api/jobs/job%2Fa/ops/op%2Fb',method:'PATCH',rev:'"5"',body:offset.patch},
    {url:'/api/jobs/job%2Fa/ops/op%2Fb',method:'PATCH',rev:'"34"',body:{enabled:false}},
  ]);
});

const forceOption = {
  id:'scheduled-current', label:'Raster with scheduled feeds', eligible:true, patch:{maxCuttingForceN:250},
  forceLimit:{limitN:250,peakN:236,peakPoint:[52,3,12],peakMove:1,unlimitedPeakN:482,samples:40,
    seconds:74,unlimitedSeconds:68,minFeedMmMin:81,maxFeedMmMin:600,limitedMotions:14,cuttingMotions:30,
    trace:[200,236,223],feedTrace:[300,81,600],posted:{limitN:250,peakN:243,peakPoint:[56,3,13],peakLine:75,samples:48,
      seconds:74,trace:[0,230,243],feedTrace:[0,599,85],tracePoints:[null,[23,0,0],[56,3,13]]}},
};
const slower = {id:'adaptive',label:'Adaptive',eligible:false,comparisonState:'slower',reason:'Requires at least 9 h.'};
const forceReply = {rev:scope.rev,opId:scope.opId,maxCuttingForceN:250,winner:forceOption.id,options:[baseline,forceOption,slower]};

test('force entry has its own capability and accepts only positive finite newtons', () => {
  const kind = {nativeKind:'roughing',roughingComparison:true};
  assert.equal(supportsForceLimit(kind),false);
  assert.equal(supportsForceLimit({...kind,roughingForceLimit:true}),true);
  assert.equal(parseForceLimit(' +0.85 '),0.85);
  assert.equal(parseForceLimit('2.5e2'),250);
  for (const raw of ['',-5,'0','NaN',Infinity,'0xff','100 N','2,5','1e999']) assert.equal(parseForceLimit(raw),null);
  assert.deepEqual(guidedLaunch(new URLSearchParams('sample=bracket&force=250')),{goal:'force',draft:'250'});
  assert.deepEqual(guidedLaunch(new URLSearchParams('sample=bracket&roughing=1')),{goal:'fast'});
  assert.equal(guidedLaunch(new URLSearchParams('sample=bracket')),null);
});

test('force application requires fresh independent replay and the exact operation-scoped patch', () => {
  const state = new RoughingComparison(), run = state.start(scope,'force',250);
  state.finish(run,forceReply);
  assert.equal(run.selected,forceOption);
  assert.equal(state.applicable(scope).patch,forceOption.patch);
  assert.equal(state.applicable({...scope,rev:6}),null);
  for (const invalid of [baseline,slower,{...forceOption,patch:{maxCuttingForceN:252}},
    {...forceOption,forceLimit:{...forceOption.forceLimit,peakN:251}},
    {...forceOption,forceLimit:{...forceOption.forceLimit,samples:0}},
    {...forceOption,forceLimit:{...forceOption.forceLimit,posted:null}},
    {...forceOption,forceLimit:{...forceOption.forceLimit,posted:{...forceOption.forceLimit.posted,peakN:251}}},
    {...forceOption,forceLimit:null}]) {
    run.selected=invalid;
    assert.equal(state.applicable(scope),null);
  }
  state.editLimit(scope,'250.1');
  assert.equal(run.abort.signal.aborted,true);
  assert.equal(state.applicable(scope),null);
  assert.deepEqual(state.run.options,[]);
  state.finish(run,forceReply);
  assert.equal(state.run.phase,'input');
  const next=state.start(scope,'force',250.1);
  assert.throws(()=>state.finish(next,forceReply),/different force limit/);
});

test('same-revision goals reuse confirmed results and forget a force result when its limit changes', () => {
  const state = new RoughingComparison();
  state.finish(state.start(scope),reply);
  state.finish(state.start(scope,'force',250),forceReply);
  assert.equal(state.restore(scope,'light',null),true);
  assert.equal(state.run.selected,offset);
  assert.equal(state.restore(scope,'force',250),true);
  assert.equal(state.run.selected,forceOption);
  assert.equal(state.restore({...scope,opId:'different'},'force',250),false);
  state.editLimit(scope,'2');
  assert.equal(state.restore(scope,'force',250),false);
  state.close();
  assert.equal(state.restore(scope,'fast',null),false);
});

test('force panel distinguishes replayed, skipped, and unavailable paths', (t) => {
  const saved = globalThis.document;
  globalThis.document = mockDocument();
  t.after(()=>{if (saved) globalThis.document=saved; else delete globalThis.document;});
  const state = new RoughingComparison(), run = state.start(scope,'force',250);
  const render = () => roughingPanel({name:'Pocket'},run,{canApply:Boolean(state.applicable(scope))}).text();
  assert.match(render(),/Scheduling feeds and replaying/);
  state.finish(run,forceReply);
  for (const expected of [/Fastest passing path/,/482 N before scheduling/,/243 N/,/Posted G-code.*line 75/,/250 N limit/,/6 s longer/,/81–600 mm\/min/,/X 56/,/40 sampled positions/,/Use this schedule/]) {
    assert.match(render(),expected);
  }
  run.selected = slower;
  assert.match(render(),/Skipped before force replay/);
  assert.doesNotMatch(render(),/Use this schedule/);
  state.finish(run,{...forceReply,winner:null,options:[baseline,{...forceOption,eligible:false,reason:'Feed falls below minimum'}]});
  assert.match(render(),/No path passed the checks at 250 N/);
  assert.match(render(),/Feed falls below minimum/);
  assert.doesNotMatch(render(),/Use this schedule/);
});

// Exercise the actual dependency-free DOM builder, including accessible option names.
function mockDocument() {
  class Element {
    nodeType=1; style={}; children=[]; attributes={}; handlers={};
    constructor(tag) {this.tag=tag;}
    append(node) {this.children.push(node);}
    setAttribute(name,value) {this.attributes[name]=value;}
    addEventListener(event,handler) {this.handlers[event]=handler;}
    getBoundingClientRect() {return {left:0,width:100};}
    find(testNode) {return testNode(this) ? this : this.children.map(n=>n.find?.(testNode)).find(Boolean);}
    text() {return this.textContent ?? this.children.map(n=>n.text()).join(' ');}
  }
  return {createElement:t=>new Element(t),createElementNS:(_,t)=>new Element(t),
    createTextNode:text=>({nodeType:3,text:()=>text})};
}

test('a progress update edits the mounted status and preserves the focused force input', t => {
  const saved = globalThis.document;
  globalThis.document = mockDocument();
  t.after(()=>{if (saved) globalThis.document=saved; else delete globalThis.document;});
  const run = new RoughingComparison().start(scope,'force',250);
  let paint;
  const panel = roughingPanel({name:'Pocket'},run,{bindProgress: fn => {paint=fn;}});
  const input = panel.find(n=>n.tag==='input');
  globalThis.document.activeElement = input;
  paint({title:'Checking path 2 of 3',candidate:'Offset clearing'});
  assert.match(panel.text(),/Checking path 2 of 3 Offset clearing/);
  assert.equal(panel.find(n=>n.tag==='input'),globalThis.document.activeElement);
});

test('force recovery clearly identifies the nominal uncapped reference and hides ordinary comparison',t=>{
  const saved=globalThis.document;globalThis.document=mockDocument();
  t.after(()=>{if(saved)globalThis.document=saved;else delete globalThis.document;});
  const state=new RoughingComparison(),run=state.start(scope,'force',250);
  const nominal={...baseline,label:'Nominal geometry',eligible:false,comparisonState:'nominal-reference'};
  state.finish(run,{...forceReply,options:[nominal,forceOption]});
  const render=()=>roughingPanel({name:'Rough'},run,{forceSupported:true,regularSupported:false,canApply:!!state.applicable(scope)}).text();
  assert.match(render(),/saved geometry with that limit temporarily removed/);
  assert.match(render(),/Use this schedule/);
  assert.doesNotMatch(render(),/Faster cut|Lighter cut/);
  run.selected=nominal;
  assert.match(render(),/reference has no verified feed schedule/);
  assert.doesNotMatch(render(),/Use this schedule/);
});

test('force comparison identifies the sampled slot witness and the source of feed transition planning', t=>{
  const saved=globalThis.document;globalThis.document=mockDocument();
  t.after(()=>{if(saved)globalThis.document=saved;else delete globalThis.document;});
  const slotting={sampledDistanceMm:7,longestRunMm:5,cutterDiameterMm:6,longestPoint:[2,3,4]};
  const transitions={policy:'steady-in-cut',accelerationMmS2:125,accelerationSource:'machineProfile',
    steadyCutRuns:9,loadedFeedChanges:1,clearFeedChanges:4,controllerLimitedTransitions:2};
  const option={...forceOption,slotting,preview:{segments:[[0,0,0,1,1,1]]},forceLimit:{...forceOption.forceLimit,transitions}};
  const state=new RoughingComparison(),run=state.start(scope,'force',250);
  state.finish(run,{...forceReply,options:[baseline,option]});
  let point;
  const card=roughingPanel({name:'Pocket'},run,{witness:p=>{point=p;}});
  assert.match(card.text(),/Longest sampled full-width cut · 5 mm/);
  assert.match(card.text(),/First sampled point of the longest run · X 2/);
  assert.match(card.text(),/125 mm\/s² \(machine profile\)/);
  assert.match(card.text(),/Feed changes in the cut · 1/);
  card.find(n=>n.tag==='button'&&n.text()==='Show on path').handlers.click();
  assert.deepEqual(point,[2,3,4]);
});

test('fastest slotted-reference replacement may have a higher sampled chip area',t=>{
  const saved=globalThis.document;globalThis.document=mockDocument();
  t.after(()=>{if(saved)globalThis.document=saved;else delete globalThis.document;});
  const state=new RoughingComparison(),run=state.start(scope);
  const slotted={...baseline,eligible:false,slotting:{sustained:true}};
  const fast={...offset,score:score(.28,94)};
  state.finish(run,{...reply,options:[slotted,fast,adaptive]});
  const text=roughingPanel({name:'Pocket'},run,{}).text();
  assert.match(text,/current path showed sustained slotting/);
  assert.match(text,/33% higher than current/);
  assert.doesNotMatch(text,/at or below the current/);
});

test('force trace inspects native bin indices and keeps NC force, coordinates, feed and time together', (t) => {
  const saved = globalThis.document;
  globalThis.document = mockDocument();
  t.after(()=>{if (saved) globalThis.document=saved; else delete globalThis.document;});
  const n=96, positions=Array.from({length:n},(_,i)=>i===0?null:[i,2,3]);
  const posted={...forceOption.forceLimit.posted,trace:Array.from({length:n},(_,i)=>i*2.5),feedTrace:Array.from({length:n},(_,i)=>500-i),
    tracePoints:positions,seconds:96,peakN:(n-1)*2.5,peakPoint:positions[n-1]};
  const report={...forceOption.forceLimit,posted};
  assert.equal(peakReplay(report),posted);
  const higherNative={...report,peakN:248};
  assert.equal(peakReplay(higherNative),higherNative);
  const option={...forceOption,forceLimit:report};
  const state=new RoughingComparison(),run=state.start(scope,'force',250);
  state.finish(run,{...forceReply,options:[baseline,option]});
  const points=[];
  const card=roughingPanel({name:'Pocket'},run,{witness:p=>points.push(p)});
  const slider=card.find(n=>n.attributes.role==='slider');
  assert.equal(slider.attributes['aria-valuemax'],96);
  slider.handlers.pointerdown({currentTarget:slider,clientX:94.2,pointerType:'touch'});
  assert.deepEqual(points.at(-1),positions[90]);
  assert.match(slider.attributes['aria-valuetext'],/1:30–1:31 · 225 N · 410 mm\/min max/);
  const key=key=>slider.handlers.keydown({key,preventDefault(){},stopPropagation(){}});
  key('ArrowRight'); assert.deepEqual(points.at(-1),positions[91]);
  key('Home'); assert.equal(points.at(-1),null);
  assert.match(slider.attributes['aria-valuetext'],/No sampled position/);
  key('End'); assert.deepEqual(points.at(-1),positions[95]);
  slider.handlers.pointerleave({pointerType:'mouse'}); assert.equal(points.at(-1),undefined);
});

test('panel keeps current, failed and ineligible states usable without authorizing an edit', (t) => {
  const saved = globalThis.document;
  globalThis.document = mockDocument();
  t.after(()=>{if (saved) globalThis.document=saved; else delete globalThis.document;});
  const state = new RoughingComparison(), run = state.start(scope);
  const render = () => roughingPanel({name:'Rough stock'}, run, {canApply:Boolean(state.applicable(scope))}).text();
  assert.match(render(),/Generating and measuring/);
  state.finish(run,reply);
  assert.match(render(),/Peak chip area/);
  assert.match(render(),/Use this path/);
  assert.match(render(),/current feeds and spindle speed as operation overrides/);
  run.alternative = run.selected = adaptive;
  assert.match(render(),/Leaves stock on the floor/);
  assert.doesNotMatch(render(),/Use this path/);
  state.finish(run,{...reply,winner:'current',options:[baseline,adaptive]});
  assert.match(render(),/Keep the current path/);
  assert.match(render(),/Only this path passed/);
  assert.doesNotMatch(render(),/Use this path/);
  state.finish(run,{...reply,winner:null,options:[{...baseline,eligible:false},adaptive]});
  assert.match(render(),/No path passed/);
  run.phase='failed'; run.error='Comparison unavailable';
  assert.match(render(),/Try again/);
});

test('recommendation accounts for the time tiebreak and every eligible path', (t) => {
  const saved = globalThis.document;
  globalThis.document = mockDocument();
  t.after(()=>{if (saved) globalThis.document=saved; else delete globalThis.document;});
  const state = new RoughingComparison(), run = state.start(scope);
  const render = () => roughingPanel({name:'Rough stock'}, run, {}).text();
  const quickest = {...offset,score:{...score(0.1409,90),maxSampledMeanTangentialN:2.3}};
  const lightest = {...adaptive,eligible:true,reason:null,score:score(0.14,140)};
  state.finish(run,{...reply,options:[baseline,quickest,lightest]});
  assert.match(render(),/Fastest eligible path at or below the current/);
  state.setObjective('light');
  assert.match(render(),/within 1% of the lowest sampled peak \(0\.14 mm²\).*fastest of those paths/);
  assert.match(render(),/straight, equally spaced flutes/);
  assert.match(render(),/averaged over one cutter revolution/);
  state.finish(run,{...reply,options:[{...baseline,eligible:false},quickest,lightest]});
  state.setObjective('light');
  assert.doesNotMatch(render(),/Only this path passed/);
  assert.match(render(),/within 1%/);
  state.finish(run,{...reply,lightest:lightest.id,options:[{...baseline,eligible:false},offset,{...lightest,score:score(0.10,140)}]});
  state.setObjective('light');
  assert.match(render(),/lowest estimated peak/);
  assert.doesNotMatch(render(),/Only this path passed/);
});

test('switching goal previews and compares the chosen path using the existing measurements', (t) => {
  const saved = globalThis.document;
  globalThis.document = mockDocument();
  t.after(()=>{if (saved) globalThis.document=saved; else delete globalThis.document;});
  const state = new RoughingComparison(), run = state.start(scope);
  const lightest = {...adaptive,eligible:true,reason:null,score:score(0.08,32820),
    patch:{params:{strategy:'adaptive'}},preview:{segments:[[0,0,0,1,1,1]]},verification:{stockReviewRequired:true}};
  const render = () => roughingPanel({name:'Pocket'},run,{canApply:Boolean(state.applicable(scope))}).text();
  const options = [baseline,offset,lightest];
  state.finish(run,{...reply,lightest:lightest.id,options});
  assert.equal(run.goal,'fast');
  assert.equal(run.selected,offset);
  assert.equal(run.alternative,offset);
  assert.match(render(),/Fastest eligible path/);
  assert.doesNotMatch(render(),/Existing stock review/);
  state.setObjective('light');
  assert.equal(run.selected.preview,lightest.preview);
  assert.equal(run.alternative,lightest);
  assert.equal(state.applicable(scope).patch,lightest.patch);
  assert.match(render(),/lowest estimated peak/);
  assert.match(render(),/takes 9 h 7 min, compared with 1 min 40 s/);
  assert.match(render(),/Existing stock review still required before export/);
  state.setObjective('fast');
  assert.equal(state.applicable(scope).patch,offset.patch);
  state.finish(run,{...reply,winner:'current',lightest:lightest.id,options:[baseline,{...offset,score:score(0.14,120)},lightest]});
  assert.equal(run.selected,baseline);
  assert.equal(run.alternative,lightest);
  assert.equal(state.applicable(scope),null);
  state.finish(run,{...reply,winner:null,lightest:lightest.id,options:[{...baseline,eligible:false,score:score(0.04,100)},lightest]});
  assert.match(render(),/No eligible path stays at or below/);
  state.setObjective('light');
  assert.equal(state.applicable(scope).patch,lightest.patch);
  assert.match(render(),/peak 100% higher than current/);
});
