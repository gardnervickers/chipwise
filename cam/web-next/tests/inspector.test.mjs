import { strict as assert } from 'node:assert';
import test from 'node:test';
import { indexAtAngle, opPanel } from '../operations.js';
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

test('a contour with a saved region offers to clear it', () => {
  for (const kind of ['contour','outside_profile','profile','parallel']) {
    const op = makeOp(1,kind,{}, {containment:{minX:0,maxX:10,minY:0,maxY:10}});
    assert.equal(opPanel(jobState(op)).includes('data-action="containment"'),kind === 'parallel');
    assert.match(opPanel(jobState(op)),/data-action="clear-containment"[^>]*>Clear region/);
    delete op.params.containment;
    assert.doesNotMatch(opPanel(jobState(op)),/data-action="clear-containment"/);
  }
});

test('depth-limit actions reach an editable field before a floor override exists', () => {
  for (const kind of ['contour','facing','parallel','waterline']) {
    const op = makeOp(1,kind);
    op.status = 'refused';
    op.refusal = {title:'No cutting passes',actions:[{label:'Change depth limit…',field:'floorZ'}]};
    const state = jobState(op);
    state.operationKinds = [{id:kind,editableParams:['floorZ']}];
    assert.match(opPanel(state),/id="param-floorZ"[^>]+data-bind="param:op-1:floorZ"/);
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

test('indexed operations show the machine joints and preserve the other angle on edit', () => {
  const op = makeOp(1,'contour');
  op.orientation = {kind:'rotary',a:270,c:12.5};
  op.readouts.rotaryIndex = {A:-90,C:12.5};
  const state = jobState(op);
  assert.doesNotMatch(opPanel(state),/Rotary index/);
  state.machines = [{...state.machines[0],rotaryAxes:['A','C']}];
  const rotary = opPanel(state);
  assert.match(rotary,/data-bind="index-angle:[^"]+:A"[^>]*value="270"/);
  assert.match(rotary,/data-bind="index-angle:[^"]+:C"[^>]*value="12.5"/);
  assert.match(rotary,/Planned A-90°, C12.5°/);
  assert.match(rotary,/data-action="clear-index"/);
  assert.deepEqual(indexAtAngle(op,'A',45),{kind:'rotary',a:45,c:12.5});

  op.orientation = {kind:'tool_axis',axis:[0,0.6,0.8]};
  const vector = opPanel(state);
  assert.match(vector,/Tool axis \[0, 0.6, 0.8\]/);
  assert.match(vector,/data-bind="index-angle:[^"]+:A"[^>]*value="-90"/);
  assert.deepEqual(indexAtAngle(op,'C',10),{kind:'rotary',a:-90,c:10});
});
