import { strict as assert } from 'node:assert';
import test from 'node:test';
import { opPanel, panelPatch, selectionRows, startPanel } from '../operations.js';
import { geometryControls, geometryDraft, geometryPatch, geometryRows, geometrySummary, geometryPickMode, updateZone } from '../geometry-panels.js';
import { axisRequest, refreshAxis } from '../axis-panel.js';
import { setupPanel } from '../setup.js';
import { makeOp, machines, materials, operationKinds, posts, restrictedOperationKinds, tools } from './fixtures.mjs';

function jobState(op, prefs = {}) {
  return {
    job:{ file:{size:[100,70,40]}, settings:{material:materials[0].id,machine:{profileId:machines[0].id},prefs},
      setups:[{ops:[op]}] },
    op:op.id, materials, machines, operationKinds, posts, tools, features:[],
    setupSections:new Set(), materialSearch:'', toolSearch:'',
  };
}

test('the inspector surfaces the planner’s regional fit and reach refusal', () => {
  const op = makeOp(1,'wallFinish');
  op.regions = [{id:'wall-1',name:'Pocket corners',status:'refused',
    reason:'R3 corners need Ø6 or smaller with ≥25 mm reach and holder clearance.'}];

  const visible = opPanel(jobState(op)).split('More parameters')[0];
  assert.match(visible,/Pocket corners · R3 corners need Ø6 or smaller with ≥25 mm reach and holder clearance\./);
});

test('an operation without a strategy is marked unavailable before it can be enabled', () => {
  const kind = 'testUnknownOperation';
  const op = {...makeOp(1,kind),enabled:false,status:'disabled'};
  const state = {...jobState(op),operationKinds:[
    {id:kind,available:false,reason:'No strategy available yet.'}]};
  const panel = opPanel(state);
  assert.match(panel,/op-status off">Unavailable/);
  assert.match(panel,/No strategy available yet\. This operation cannot be enabled\./);
  assert.doesNotMatch(panel,/Cutting parameters|Feeds &amp; speeds|data-bind/);
});

test('wall finishing shows the planned levels and stock limit', () => {
  const op = makeOp(1,'wallFinish');
  op.readouts.wallFinish = {bands:[{depthsMm:[-2,-4,-5.95],passes:7}],
    floorClearanceMm:0.05,radialStockLimitMm:0.3};
  const html = opPanel(jobState(op));
  assert.match(html,/Wall levels.*-5\.95 mm · 7 passes/);
  assert.match(html,/Floor clearance.*0\.05 mm/);
  assert.match(html,/Finishing radial stock limit.*0\.3 mm/);
});

test('one-way parallel floor finishing offers an optional boundary cleanup pass', () => {
  const op = makeOp(1,'flatFinish',{}, {pattern:'parallel',linking:'oneWay'});
  const state = jobState(op);
  state.operationKinds = restrictedOperationKinds(op.kind,['pattern','linking','boundaryCleanup']);
  const input = /id="param-boundaryCleanup"[^>]+data-bind="param:op-1:boundaryCleanup"[^>]*/;
  assert.doesNotMatch(opPanel(state).match(input)[0],/ checked/);
  op.params.boundaryCleanup = {value:true,source:'override'};
  assert.match(opPanel(state).match(input)[0],/ checked/);
  op.params.linking.value = 'zigzag';
  assert.doesNotMatch(opPanel(state),input);
  op.params.linking.value = 'oneWay';
  op.params.pattern.value = 'offset';
  assert.doesNotMatch(opPanel(state),input);
});

test('refusals show the supplied cause with the original planner message folded', () => {
  const cases = [
    ['entry_blocked','Stock in the way at entry','floorZ'],
    ['stock_too_large','Stock too large','stock'],
    ['empty_region','No cutting area','targets'],
    ['wear_lead','Wear needs a straight lead-in','leadInType'],
    ['unreachable','Tool axis out of reach','orientation'],
    ['unspecified','No toolpath generated','targets'],
    ['no_strategy','No roughing strategy yet',null],
  ];
  for (const [code,title,field] of cases) {
    const op = makeOp(1,'parallel');
    op.status = code === 'no_strategy' ? 'unavailable' : 'refused';
    op.reason = 'Original planner message with <coordinates> and diagnostic context.';
    op.refusal = {code,title,detail:'Planner detail.',actions:field ? [{field,label:'Change setting…'}] : []};
    const panel = opPanel(jobState(op));
    assert.ok(panel.includes(`<strong>${title}</strong><p>Planner detail.</p>`));
    assert.match(panel,/<details id="refusal-op-1"><summary>Planner message<\/summary><p>Original planner message with &lt;coordinates&gt;/);
    assert.equal(panel.includes('data-action="refusal-field"'),Boolean(field));
    assert.doesNotMatch(panel,/data-action="refusal-(patch|location)"|Review tools/);
  }
});

test('a refusal offers a location or one-click edit only when supplied', () => {
  const op = makeOp(1,'contour',{}, {leadInType:'arc'});
  op.status = 'refused';
  op.refusal = {code:'wear_lead',title:'Wear needs a straight lead-in',actions:[
    {label:'Use line, 2 mm',patch:{params:{leadInType:'line',leadInSize:2}}},
    {label:'Change compensation…',field:'compensation'},
  ]};
  const panel = opPanel(jobState(op));
  assert.match(panel,/class="btn primary" data-action="refusal-patch"\s+data-value="0"[^>]*>Use line, 2 mm/);
  assert.match(panel,/data-action="refusal-field"\s+data-value="compensation"[^>]*>Change compensation…/);
  assert.match(panel,/Lead in Arc → Line 2.00 mm/);
  op.refusal = {code:'entry_blocked',title:'Stock in the way at entry',at:{frame:'setup',xyz:[2,3,-4]}};
  assert.match(opPanel(jobState(op)),/data-action="refusal-location"[^>]*>Show entry/);
  assert.match(opPanel(jobState(op)),/Setup X2.00 Y3.00 Z-4.00/);
  op.refusal.at.frame = 'model';
  assert.doesNotMatch(opPanel(jobState(op)),/data-action="refusal-location"/);
});

test('a saved unsupported rectangle can only be cleared, in the Boundary panel', () => {
  for (const kind of ['contour','outside_profile','profile','scallop','facing','adaptive','chamfer','parallel']) {
    const op = makeOp(1,kind,{}, {containment:{minX:0,maxX:10,minY:0,maxY:10}});
    const state = jobState(op);
    const markup = opPanel(state);
    assert.match(markup,/data-value="boundary"/);
    assert.doesNotMatch(markup,/Edit geometry…|Edit region…|Limit to region…|data-action="clear-containment"/);
    state.panel = startPanel(state,op,selectionRows(state,op).find(({key}) => key === 'boundary'));
    if (!['scallop','parallel'].includes(kind)) {
      assert.match(opPanel(state),/Saved rectangle \(unsupported\)/);
      assert.match(opPanel(state),/Remove saved rectangle/);
      assert.doesNotMatch(opPanel(state),/panel-field:minX/);
      state.panel.draft.minX = -10;
      assert.equal(panelPatch(state,op,state.panel),null);
    }
    state.panel.draft.mode = 'whole';
    assert.deepEqual(panelPatch(state,op,state.panel),{reset:['containment']});
    state.panel = null;
    delete op.params.containment;
    assert.equal(opPanel(state).includes('data-value="boundary"'),['scallop','parallel'].includes(kind));
  }
});

test('depth-limit actions reach the staged field before a floor override exists', () => {
  for (const kind of ['contour','facing','parallel','waterline','restRough','rest','pencil']) {
    const op = makeOp(1,kind);
    const state = jobState(op);
    state.operationKinds = restrictedOperationKinds(kind,['floorZ']);
    if (kind === 'facing') {
      assert.match(opPanel(state),/id="param-floorZ"[^>]+data-bind="param:op-1:floorZ"/);
      continue;
    }
    assert.doesNotMatch(opPanel(state),/id="param-floorZ"/);
    const row = selectionRows(state,op).find(({key}) => key === (kind === 'contour' ? 'depth' : 'limits'));
    state.panel = startPanel(state,op,row);
    assert.match(opPanel(state),/id="param-floorZ"[^>]+data-bind="panel-field:floorZ"/);
  }
});

test('rest strategies can author a centre rectangle in the shared Boundary panel', () => {
  const rectangle = {minX:-5,maxX:14,minY:-3,maxY:9};
  for (const kind of ['restRough','rest','pencil']) {
    const op = makeOp(1,kind);
    const state = jobState(op);
    state.operationKinds = restrictedOperationKinds(kind,['containment','avoid','height']);
    const row = selectionRows(state,op).find(({key}) => key === 'boundary');
    assert.equal(row.editable,true);
    const panel = startPanel(state,op,row,[[-5,-3,-10],[14,9,0]]);
    assert.equal(panelPatch(state,op,panel),null);
    panel.draft.mode = 'rectangle';
    state.panel = panel;
    assert.match(opPanel(state),/data-bind="panel-field:minX"/);
    assert.doesNotMatch(opPanel(state),/Offset \(\+ outward\)|Follow line/);
    assert.deepEqual(panelPatch(state,op,panel),{params:{containment:rectangle}});
    assert.equal(panelPatch(state,op,{...panel,draft:{...panel.draft,cutter:'on'}}),null);
    op.params.containment = {source:'override',value:rectangle};
    const saved = startPanel(state,op,row);
    assert.equal(panelPatch(state,op,saved),null);
    saved.draft.mode = 'whole';
    assert.deepEqual(panelPatch(state,op,saved),{reset:['containment']});
  }
});

test('invalid saved selections stay visible and can be cleared without decoding them', () => {
  for (const [kind,key,value,rowKey] of [
    ['parallel','boundary',{source:{kind:'edgeLoop',edges:7}},'boundary'],
    ['parallel','avoid',{zones:42},'limits'],['parallel','height',{bottom:5,top:0},'limits'],
    ['parallel','slopeMin',-20,'limits'],['facing','avoid',[null],'limits'],
  ]) {
    const op = makeOp(1,kind);
    op.params[key] = {source:'override',valid:false,value,message:'Saved selection is invalid.'};
    const state = jobState(op);
    assert.match(opPanel(state),new RegExp('Invalid saved '+key));
    const row = selectionRows(state,op).find(({key}) => key === rowKey);
    state.panel = startPanel(state,op,row);
    assert.match(opPanel(state),/Remove saved settings/);
    assert.equal(panelPatch(state,op,state.panel),null);
    state.panel.draft.mode = 'clear';
    assert.deepEqual(panelPatch(state,op,state.panel),{reset:[key]});
    assert.deepEqual(op.params[key].value,value);
  }
});

test('either geometry panel repairs conflicting saved settings together on a disabled operation', () => {
  const op = makeOp(1,'parallel');
  op.enabled = false;
  for (const key of ['boundary','avoid']) op.params[key] = {source:'override',valid:false,value:false,message:'Invalid'};
  const state = jobState(op);
  for (const key of ['boundary','limits']) {
    const panel = startPanel(state,op,selectionRows(state,op).find((row) => row.key === key));
    assert.deepEqual(panel.draft.invalid,['boundary','avoid']);
    assert.deepEqual(panelPatch(state,op,{...panel,draft:{...panel.draft,mode:'clear'}}),{reset:['boundary','avoid']});
  }
});

test('the machine power explanation appears next to the spindle power reading', () => {
  const op = makeOp(1,'adaptive');
  const powerNote = 'This cut is limited by machine power. The planner reserves at least 15% of rated spindle power.';
  op.regions = [{id:'rough-1',name:'Pocket floor',status:'generated',calculationNotes:[powerNote]}];
  op.params.feed.explanations = [{text:powerNote}];

  const markup = opPanel(jobState(op));
  const visible = markup.split('More parameters')[0];
  assert.match(visible,/Spindle power[\s\S]+limited by machine power/);
  assert.equal(markup.split(powerNote).length,2);
});

test('the inspector shows the arc feed ranges when supplied by the plan', () => {
  const op = makeOp(1,'bore');
  const panel = opPanel(jobState(op));
  assert.match(panel,/Arc tool centre<\/dt><dd>200–250 mm\/min/);
  assert.match(panel,/Outer edge equivalent<\/dt><dd>300–375 mm\/min/);
});

test('facing depth and allowance are editable alongside other numeric parameters', () => {
  const op = makeOp(1,'facing',{}, {passAngle:0,leaveFloors:0.2});
  op.params.passAngle.calc = 45;
  op.params.stepdown.value = 3.14159;
  const state = jobState(op);
  state.operationKinds = restrictedOperationKinds(op.kind,['stepdown','passAngle','totalDepth','leaveFloors']);
  const html = opPanel(state);
  assert.match(html,/id="param-stepdown"[^>]*placeholder="3.14" value=""/);
  assert.match(html,/id="param-passAngle"[^>]*placeholder="45" value="0"/);
  assert.match(html,/aria-label="Reset Pass angle to calculated"/);
  assert.match(html,/id="param-totalDepth"[^>]*data-bind="param:op-1:totalDepth"[^>]*placeholder="2" value=""/);
  assert.match(html,/id="param-leaveFloors"[^>]*data-bind="param:op-1:leaveFloors"[^>]*value="0.2"/);
});

test('flat finish inputs use the server ranges and show the checked stock limit', () => {
  const op = makeOp(1,'flatFinish');
  op.params.stepdown = {value:.6,source:'override',min:0,max:.6,valid:false,
    message:'Incoming stock stands 0.80 mm above the floor. The finishing depth limit is 0.70 mm.'};
  op.params.stepover = {value:5,source:'override',min:0,max:11.88};
  const html = opPanel(jobState(op));
  assert.match(html,/id="param-stepdown"[^>]*min="0" max="0.6"/);
  assert.match(html,/id="param-stepover"[^>]*min="0" max="11.88"/);
  assert.match(html,/id="param-stepover"[^>]*data-positive/);
  assert.match(html,/finishing depth limit is 0.70 mm/);
  op.params.stepover = {value:7.146,source:'override',min:0,max:7.146};
  assert.match(opPanel(jobState(op)),/id="param-stepover"[^>]*value="7.146"[^>]*max="7.146"/);
});

test('the contour inspector shows the feeds and stepdowns of the generated passes', () => {
  const op = makeOp(1,'contour');
  op.readouts.contourPasses = {
    slotting:{stepdownMm:2.1,feedMmMin:1200},
    roughing:{stepdownMm:6,feedMmMin:2400},
    finishing:{stepdownMm:29,feedMmMin:5000},
  };
  op.readouts.operationNotes = ['Consider adaptive roughing for this stock.'];

  const visible = opPanel(jobState(op)).split('More parameters')[0];
  assert.match(visible,/<dt>Slotting<\/dt><dd>2.1 mm at 1200 mm\/min<\/dd>/);
  assert.match(visible,/<dt>Roughing<\/dt><dd>6 mm at 2400 mm\/min<\/dd>/);
  assert.match(visible,/<dt>Finishing<\/dt><dd>29 mm at 5000 mm\/min<\/dd>/);
  assert.match(visible,/Consider adaptive roughing for this stock\./);
});

test('Job setup exposes the planner’s operation ordering preference', () => {
  const op = makeOp(1,'adaptive');
  const automatic = setupPanel(jobState(op));
  const preserve = setupPanel(jobState(op,{keepOperationOrder:true}));

  assert.match(automatic,/data-bind="settings:prefs.keepOperationOrder"\s*>/);
  assert.match(automatic,/The planner groups compatible passes by cutter\./);
  assert.match(preserve,/data-bind="settings:prefs.keepOperationOrder" checked/);
  assert.match(preserve,/Machining preferences[\s\S]+User order/);
});

test('Job setup lets the operator disable automatic flips', () => {
  const op = makeOp(1,'contour');
  assert.match(setupPanel(jobState(op)),/data-bind="settings:prefs.autoFlip" checked/);
  assert.match(setupPanel(jobState(op,{autoFlip:false})),/data-bind="settings:prefs.autoFlip"\s*>/);
});

test('a rotary draft preserves the other machine angle and can restore setup Z', () => {
  const op = makeOp(1,'contour');
  const state = jobState(op);
  const axisRow = () => geometryRows(state,op,'contour').find(({key}) => key === 'axis');
  assert.deepEqual(axisRow(),{key:'axis',label:'Tool axis',value:'Setup Z',changed:false,editable:false});
  state.machines = [{...state.machines[0],rotaryAxes:['A','C']}];
  op.orientation = {kind:'rotary',a:270,c:12.5};
  op.readouts.rotaryIndex = {A:-90,C:12.5};
  assert.equal(axisRow().editable,true);
  const draft = geometryDraft(state,op,'axis');
  const controls = geometryControls(state,op,'axis',draft);
  assert.match(controls,/data-bind="panel-field:A"[^>]*value="270"/);
  assert.deepEqual(axisRequest(state,op,{...draft,angles:{...draft.angles,A:'45'}}),{orientation:{kind:'rotary',a:45,c:12.5}});
  assert.deepEqual(axisRequest(state,op,{...draft,mode:'setup'}),{orientation:null});

  op.orientation = {kind:'tool_axis',axis:[0,0.6,0.8]};
  const vector = geometryDraft(state,op,'axis');
  assert.match(geometrySummary(state,op,'axis',vector),/Tool axis \[0, 0.6, 0.8\]/);
  assert.deepEqual(axisRequest(state,op,vector),{orientation:op.orientation});
  assert.deepEqual(axisRequest(state,op,{...vector,mode:'rotary',angles:{...vector.angles,C:'10'}}),{orientation:{kind:'rotary',a:-90,c:10}});
  assert.deepEqual(op.orientation,{kind:'tool_axis',axis:[0,0.6,0.8]});
});

test('the strategy catalog, not the workbench, decides which operations can be tilted', () => {
  for (const kind of ['drilling','facing','waterline']) {
    const op = makeOp(1,kind), state = jobState(op);
    state.machines = [{...state.machines[0],rotaryAxes:['A','C']}];
    assert.equal(geometryRows(state,op,kind).find(({key}) => key === 'axis')?.editable,true,kind);
  }
  // These keep the setup's tool axis.
  for (const kind of ['swarf','adaptive']) {
    const op = makeOp(1,kind), state = jobState(op);
    state.machines = [{...state.machines[0],rotaryAxes:['A','C']}];
    assert.equal(geometryRows(state,op,kind).find(({key}) => key === 'axis'),undefined,kind);
  }
});

test('an edge pick sets the tool axis along the edge and starts afresh on a mode change', () => {
  const op = makeOp(1,'facing'), s = jobState(op);
  s.machines = [{...s.machines[0],rotaryAxes:['A','C']}];
  const panel = s.panel = startPanel(s,op,selectionRows(s,op).find(({key}) => key === 'axis'));
  assert.match(geometryControls(s,op,'axis',panel.draft),/data-value="edge"/);
  Object.assign(panel.draft,{mode:'edge',pick:'edge-9',flip:true});
  assert.equal(geometryPickMode(panel),'Edges');
  assert.deepEqual(axisRequest(s,op,panel.draft),{edge:'edge-9',flip:true});
  assert.equal(axisRequest(s,op,{...panel.draft,pick:null}),null);
});

test('face picking previews one direction, suppresses old drafts and revisions and applies only a reachable preview', async () => {
  const op = makeOp(1,'contour');
  const s = jobState(op);
  s.job.rev = 7;
  s.machines = [{...s.machines[0],rotaryAxes:['B']}];
  const panel = s.panel = startPanel(s,op,selectionRows(s,op).find(({key}) => key === 'axis'));
  Object.assign(panel.draft,{mode:'face',pick:'face-3'});
  assert.equal(geometryPickMode(panel),'Faces');
  const calls = [];
  const request = (body) => new Promise((resolve) => calls.push({body,resolve}));
  let shown = 0;
  const refresh = () => refreshAxis(s,panel,op,request,() => true,() => shown++);
  const refused = {rev:7,inTravel:false,angles:{B:15},axis:[1,0,0],nearestAxis:[0,0,1],errorDeg:90};
  const reachable = {rev:7,inTravel:true,angles:{B:-90},axis:[-1,0,0],errorDeg:0,orientation:{kind:'tool_axis',axis:[-1,0,0]}};
  const first = refresh();
  panel.draft.flip = true;
  const flipped = refresh();
  assert.deepEqual(calls.map(({body}) => body),[{face:'face-3',flip:false},{face:'face-3',flip:true}]);
  calls[0].resolve(reachable);
  await first;
  assert.equal(shown,0);
  assert.equal(panelPatch(s,op,panel),null);
  calls[1].resolve(refused);
  await flipped;
  assert.match(opPanel(s),/Nearest machine axis.*90° away/);
  assert.match(opPanel(s),/Nearest rotary B/);
  assert.match(opPanel(s),/data-action="apply-panel"[^>]*disabled/);
  assert.equal(panelPatch(s,op,panel),null);
  panel.draft.pick = 'face-4';
  const next = refresh();
  assert.doesNotMatch(opPanel(s),/Nearest machine axis/);
  calls[2].resolve(reachable);
  await next;
  assert.deepEqual(panelPatch(s,op,panel),{orientation:reachable.orientation});
  assert.equal(op.orientation,undefined);
  panel.draft.angles.B = '10';
  panel.draft.mode = 'rotary';
  assert.equal(panelPatch(s,op,panel),null);
  const afterEdit = refresh();
  assert.deepEqual(calls[3].body,{orientation:{kind:'rotary',b:10}});
  s.job.rev++;
  calls[3].resolve(reachable);
  await afterEdit;
  assert.equal(shown,2);
  assert.equal(panelPatch(s,op,panel),null);
});

test('the boundary stages all rectangle bounds and clears an existing rectangle in one patch', () => {
  const op = makeOp(1,'parallel');
  const state = jobState(op);
  const rectangle = {minX:-5,maxX:14,minY:-3,maxY:9};
  const draft = geometryDraft(state,op,'boundary',[[-5,-3,-10],[14,9,0]]);
  assert.equal(geometryPatch(state,op,'boundary',draft),null);
  draft.mode = 'rectangle';
  assert.deepEqual(geometryPatch(state,op,'boundary',draft),{params:{boundary:{source:{kind:'rectangle',...rectangle},mode:'center',offset:0}}});
  assert.equal(geometryPatch(state,op,'boundary',{...draft,minX:'14'}),null);
  assert.equal(geometryPatch(state,op,'boundary',{...draft,maxY:''}),null);
  op.params.containment = {value:rectangle,source:'override'};
  assert.equal(geometryPatch(state,op,'boundary',draft),null);
  assert.deepEqual(geometryPatch(state,op,'boundary',{...draft,mode:'whole'}),{reset:['containment']});
});

test('limits preserve unedited precision and can reset one override while editing another', () => {
  const op = makeOp(1,'waterline',{}, {slopeMin:61,slopeMax:84});
  op.params.slopeMin.calc = 45;
  op.params.floorZ = {value:-6.12345,source:'calc'};
  const state = jobState(op);
  const draft = geometryDraft(state,op,'limits');
  draft.slopeMin = '$calc';
  draft.slopeMax = '82';
  assert.equal(geometrySummary(state,op,'limits',draft),'Z to -6.12 mm · 45°–82° slope');
  assert.deepEqual(geometryPatch(state,op,'limits',draft),{reset:['slopeMin'],params:{slopeMax:82}});
  assert.equal(geometryPatch(state,op,'limits',{...draft,slopeMax:'44'}),null);
  assert.deepEqual(geometryPatch(state,op,'limits',{...draft,slopeMax:''}),{reset:['slopeMin','slopeMax']});
  assert.match(geometryControls(state,op,'limits',draft),/id="param-floorZ"[^>]*placeholder="-6.12" value=""/);
  assert.match(geometryControls(state,op,'limits',draft),/id="param-slopeMin"[^>]*placeholder="45" value=""/);
  assert.deepEqual(geometryPatch(state,op,'limits',{...draft,floorZ:'-6.12345'}),{params:{slopeMax:82,floorZ:-6.12345},reset:['slopeMin']});
  const scallop = makeOp(2,'scallop');
  state.operationKinds = restrictedOperationKinds('scallop',['floorZ']);
  assert.deepEqual(geometryRows(state,scallop,'scallop').map(({key}) => key),['limits','axis']);
  assert.doesNotMatch(geometryControls(state,scallop,'limits',geometryDraft(state,scallop,'limits')),/slopeMin|slopeMax/);
});

test('indexed rectangles use operation coordinates and never default to nominal setup bounds', () => {
  const op = makeOp(1,'waterline');
  op.orientation = {kind:'rotary',a:90};
  const state = jobState(op);
  const bounds = [[0,0,-4],[120,60,0]];
  const draft = {...geometryDraft(state,op,'boundary',bounds),mode:'rectangle'};
  assert.equal(draft.maxX,undefined);
  assert.equal(geometryPatch(state,op,'boundary',draft),null);
  assert.match(geometryControls(state,op,'boundary',draft),/operation XY/);
  const rectangle = {minX:-60,maxX:0,minY:-4,maxY:0};
  op.params.containment = {source:'override',value:rectangle};
  assert.deepEqual(geometryDraft(state,op,'boundary',bounds),{mode:'rectangle',...rectangle,edges:[],offset:0,cutter:'center'});
});

test('unsupported saved slopes and orientations can be removed without authoring unsupported values', () => {
  const op = makeOp(1,'finish3d',{}, {floorZ:-5,slopeMin:60,slopeMax:40});
  op.orientation = {kind:'rotary',a:90};
  const state = jobState(op);
  state.operationKinds = [{id:'finish3d',editableParams:['floorZ']}];
  state.machines = [{...state.machines[0],rotaryAxes:['A','C']}];
  const draft = geometryDraft(state,op,'limits');
  const summary = geometrySummary(state,op,'limits',draft);
  assert.match(summary,/Saved minimum slope 60° \(unsupported\)/);
  assert.doesNotMatch(summary,/60°–40°/);
  const controls = geometryControls(state,op,'limits',draft);
  assert.match(controls,/id="param-slopeMin"[^>]* disabled/);
  assert.match(controls,/data-value="slopeMin:\$calc"/);
  assert.equal(geometryPatch(state,op,'limits',{...draft,slopeMin:15}),null);
  assert.deepEqual(geometryPatch(state,op,'limits',{...draft,slopeMin:'$calc',floorZ:-6}),{params:{floorZ:-6},reset:['slopeMin']});
  const axis = geometryDraft(state,op,'axis');
  assert.doesNotMatch(geometryControls(state,op,'axis',axis),/id="index-A"/);
  assert.equal(axisRequest(state,op,{...axis,angles:{A:45}}),null);
  assert.deepEqual(axisRequest(state,op,{...axis,mode:'setup'}),{orientation:null});
});

test('all three finishing strategies stage one boundary, with signed outward offsets', () => {
  for (const kind of ['parallel','scallop','waterline']) {
    const op = makeOp(1,kind), state = jobState(op);
    op.planFaces = ['face-1','face-2'];
    state.machines = [{...state.machines[0],rotaryAxes:['A','C']}];
    const rows = selectionRows(state,op);
    assert.deepEqual(rows.map(({key}) => key),['faces','boundary','limits','axis']);
    assert.equal(rows[0].value,'2 faces');
    assert.equal(rows[3].editable,true);
    const draft = geometryDraft(state,op,'boundary',[[0,0,0],[10,8,4]]);
    for (const source of [
      {kind:'edgeLoop',edges:['edge-7','edge-2']},{kind:'silhouette'},
      {kind:'rectangle',minX:0,maxX:10,minY:0,maxY:8},
    ]) {
      Object.assign(draft,{mode:source.kind,edges:source.edges || []});
      const html = geometryControls(state,op,'boundary',draft);
      assert.match(html,/Offset \(\+ outward\)/);
      assert.match(html,/Entries and links may start outside/);
      for (const cutter of ['inside','center','on','outside']) {
        for (const offset of [-2,2]) {
          Object.assign(draft,{cutter,offset:String(offset)});
          assert.deepEqual(geometryPatch(state,op,'boundary',draft),{params:{boundary:{source,mode:cutter,offset}}});
        }
      }
    }
    assert.equal(geometryPickMode({key:'boundary',draft:{mode:'edgeLoop'}}),'Edges');
  }
});

test('Limits keeps job fixtures read-only and stages operation zones and height in one edit', () => {
  const op = makeOp(1,'scallop'), state = jobState(op);
  state.features = [{kind:'face',id:'face-7',name:'Step wall'}];
  state.job.setups[0].workholding = {value:'vise'};
  state.job.setups[0].fixtures = {items:[
    {name:'Fixture A',appliesTo:'all'},{name:'Fixture B',appliesTo:['other-op']},
  ]};
  const draft = geometryDraft(state,op,'limits');
  updateZone(draft,'add-zone');
  assert.equal(geometryPickMode({key:'limits',draft}),'Faces');
  assert.equal(geometryPatch(state,op,'limits',draft),null);
  updateZone(draft,'zone-face','face-7');
  draft.avoid[0].name = 'Avoid wall';
  draft.avoid[0].clearance = '2';
  Object.assign(draft,{top:'0',bottom:'-3.4567',slopeMax:'40'});
  const html = geometryControls(state,op,'limits',draft);
  assert.match(html,/Vise<\/span><small>Job fixture/);
  assert.match(html,/Fixture A<\/span><small>Job fixture/);
  assert.doesNotMatch(html,/Fixture B/);
  state.job.setups[0].fixtures.vise = {gripDepth:0};
  assert.doesNotMatch(geometryControls(state,op,'limits',draft),/Vise/);
  assert.match(html,/Slope from horizontal/);
  assert.match(html,/preview from the mesh/);
  const expected = {height:{top:0,bottom:-3.4567},slopeMax:40,avoid:[{name:'Avoid wall',clearance:2,faces:['face-7']}]};
  assert.deepEqual(geometryPatch(state,op,'limits',draft),{params:expected});
  assert.equal(geometryPatch(state,op,'limits',{...draft,top:-4}),null);
  for (const [key,value] of Object.entries(expected)) op.params[key] = {value,source:'override'};
  const restored = geometryDraft(state,op,'limits');
  assert.equal(geometryPatch(state,op,'limits',restored),null);
  updateZone(restored,'remove-zone',0);
  restored.top = '';
  assert.deepEqual(geometryPatch(state,op,'limits',restored),{reset:['avoid'],params:{height:{bottom:-3.4567}}});
  assert.equal(op.params.avoid.value.length,1);
});
