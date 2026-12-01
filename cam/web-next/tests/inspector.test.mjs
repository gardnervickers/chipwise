import { strict as assert } from 'node:assert';
import test from 'node:test';
import { opPanel, panelPatch, selectionRows, startPanel } from '../operations.js';
import { geometryControls, geometryDraft, geometryPatch, geometryRows, geometrySummary } from '../geometry-panels.js';
import { setupPanel } from '../setup.js';
import { makeOp, machines, materials, posts, tools } from './fixtures.mjs';

function jobState(op, prefs = {}) {
  return {
    job:{ file:{size:[100,70,40]}, settings:{material:materials[0].id,machine:{profileId:machines[0].id},prefs},
      setups:[{ops:[op]}] },
    op:op.id, materials, machines, posts, tools, features:[],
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
  for (const kind of ['contour','outside_profile','profile','scallop','facing','rough3d','chamfer','parallel']) {
    const op = makeOp(1,kind,{}, {containment:{minX:0,maxX:10,minY:0,maxY:10}});
    const state = jobState(op);
    const markup = opPanel(state);
    assert.match(markup,/data-value="boundary"/);
    assert.doesNotMatch(markup,/Edit geometry…|Edit region…|Limit to region…|data-action="clear-containment"/);
    state.panel = startPanel(state,op,selectionRows(state,op).find(({key}) => key === 'boundary'));
    if (kind !== 'parallel') {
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
    assert.equal(opPanel(state).includes('data-value="boundary"'),kind === 'parallel');
  }
});

test('depth-limit actions reach the staged field before a floor override exists', () => {
  for (const kind of ['contour','facing','parallel','waterline','restRough','rest','pencil']) {
    const op = makeOp(1,kind);
    const state = jobState(op);
    state.operationKinds = [{id:kind,editableParams:['floorZ']}];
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

test('rest strategies can author a boundary in the geometry panel', () => {
  const rectangle = {minX:-5,maxX:14,minY:-3,maxY:9};
  for (const kind of ['restRough','rest','pencil']) {
    const op = makeOp(1,kind);
    const state = jobState(op);
    state.operationKinds = [{id:kind,editableParams:['containment']}];
    const row = selectionRows(state,op).find(({key}) => key === 'boundary');
    assert.equal(row.editable,true);
    const panel = startPanel(state,op,row,[[-5,-3,-10],[14,9,0]]);
    assert.equal(panelPatch(state,op,panel),null);
    panel.draft.mode = 'rectangle';
    state.panel = panel;
    assert.match(opPanel(state),/data-bind="panel-field:minX"/);
    assert.deepEqual(panelPatch(state,op,panel),{params:{containment:rectangle}});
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
  assert.match(controls,/Current plan: A-90°, C12.5°/);
  assert.equal(geometryPatch(state,op,'axis',draft),null);
  assert.deepEqual(geometryPatch(state,op,'axis',{...draft,A:'45'}),{orientation:{kind:'rotary',a:45,c:12.5}});
  assert.deepEqual(geometryPatch(state,op,'axis',{...draft,mode:'setup'}),{orientation:null});

  op.orientation = {kind:'tool_axis',axis:[0,0.6,0.8]};
  const vector = geometryDraft(state,op,'axis');
  assert.match(geometrySummary(state,op,'axis',vector),/Tool axis \[0, 0.6, 0.8\]/);
  assert.equal(geometryPatch(state,op,'axis',vector),null);
  assert.deepEqual(geometryPatch(state,op,'axis',{...vector,mode:'rotary',C:'10'}),{orientation:{kind:'rotary',a:-90,c:10}});
  assert.deepEqual(op.orientation,{kind:'tool_axis',axis:[0,0.6,0.8]});
});

test('the boundary stages all rectangle bounds and clears an existing rectangle in one patch', () => {
  const op = makeOp(1,'parallel');
  const state = jobState(op);
  const rectangle = {minX:-5,maxX:14,minY:-3,maxY:9};
  const draft = geometryDraft(state,op,'boundary',[[-5,-3,-10],[14,9,0]]);
  assert.equal(geometryPatch(state,op,'boundary',draft),null);
  draft.mode = 'rectangle';
  assert.deepEqual(geometryPatch(state,op,'boundary',draft),{params:{containment:rectangle}});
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
  assert.equal(geometryPatch(state,op,'limits',{...draft,slopeMax:''}),null);
  const scallop = makeOp(2,'scallop');
  state.operationKinds = [{id:'scallop',editableParams:['floorZ']}];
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
  assert.deepEqual(geometryDraft(state,op,'boundary',bounds),{mode:'rectangle',...rectangle});
});

test('unsupported saved slopes and orientations can be removed without authoring unsupported values', () => {
  const op = makeOp(1,'scallop',{}, {floorZ:-5,slopeMin:60,slopeMax:40});
  op.orientation = {kind:'rotary',a:90};
  const state = jobState(op);
  state.operationKinds = [{id:'scallop',editableParams:['floorZ']}];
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
  assert.equal(geometryPatch(state,op,'axis',{...axis,A:45}),null);
  assert.deepEqual(geometryPatch(state,op,'axis',{...axis,mode:'setup'}),{orientation:null});
});
