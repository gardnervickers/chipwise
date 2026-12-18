// Toolpath settings as stacked steps: grouped by the server's step tags, one
// line each when folded, problems open their step.
import assert from 'node:assert/strict';
import test from 'node:test';

import { changedFrom, groupSteps, nextNeeding, problemStep, roughingOrderLine, stepLine } from '../contracts/opsteps.js';
import { Manifest } from '../contracts/manifest.js';
import { fieldGroups } from '../contracts/fields.js';

globalThis.document ??= {addEventListener() {}, querySelector() { return null; }, visibilityState:'hidden'};

test('roughing reports the committed order for mixed, fallback and unopposed groups', () => {
  const deep = {depthFirst:2, levelFirst:0};
  assert.equal(roughingOrderLine('levelFirst', deep), '');
  assert.equal(roughingOrderLine('compare', null), '');
  assert.equal(roughingOrderLine('compare', {depthFirst:1}), '');
  assert.equal(roughingOrderLine('compare', deep), 'Used depth first');
  assert.equal(roughingOrderLine('compare', {depthFirst:0, levelFirst:2}), 'Used level first');
  assert.equal(roughingOrderLine('depthFirst', {depthFirst:0, levelFirst:0}), 'Level first · no depth-first candidates');
  assert.equal(roughingOrderLine('compare', {...deep, levelFirst:1}), 'Mixed · depth first in 2 of 3 groups');
});
globalThis.location ??= {origin:'http://127.0.0.1/'};
const {opGroups, toolpathFieldWarnings} = await import('../src/app/inspect.ts');
const {S} = await import('../src/app/state.ts');

const route = [
  {id:'tool', label:'Tool'}, {id:'geometry', label:'Geometry', targets:true},
  {id:'heights', label:'Heights'}, {id:'passes', label:'Passes'}, {id:'linking', label:'Linking'},
];
const fields = [
  {key:'toolId', label:'Tool', widget:'tool', step:'tool', core:true},
  {key:'rpm', label:'Spindle', unit:'rpm', type:'number', step:'tool', core:false},
  {key:'stepdown', label:'Stepdown', unit:'mm', type:'number', step:'passes', core:true},
  {key:'stepover', label:'Stepover', unit:'mm', type:'number', step:'passes', core:true},
  {key:'cutDirection', label:'Direction', type:'choice', step:'passes', core:false, choices:[{value:'climb', label:'Climb'}, {value:'conventional', label:'Conventional'}]},
  {key:'rampAngle', label:'Ramp angle', unit:'°', type:'number', step:'linking', core:false},
];

test('fields group by step, core first; geometry shows even with no fields of its own', () => {
  const groups = groupSteps(route, fields);
  assert.deepEqual(groups.map(({step}) => step.id), ['tool', 'geometry', 'passes', 'linking']);
  const passes = groups.find(({step}) => step.id === 'passes');
  assert.deepEqual(passes.core.map((f) => f.key), ['stepdown', 'stepover']);
  assert.deepEqual(passes.more.map((f) => f.key), ['cutDirection']);
  // A step with no core field shows its few fields.
  assert.deepEqual(groups.at(-1).core.map((f) => f.key), ['rampAngle']);
});

test('a folded step reads as one line, changed values included', () => {
  const groups = groupSteps(route, fields);
  const values = {stepdown:{value:2, source:'calc'}, stepover:{value:4.5, source:'calc'}, cutDirection:{value:'conventional', source:'override'}};
  assert.equal(stepLine(groups[2], values), 'Stepdown 2 mm · Stepover 4.5 mm · Conventional');
  assert.equal(stepLine(groups[0], {}, {tool:'T7 · 12 mm flat', isTool:(f) => f.widget === 'tool'}), 'T7 · 12 mm flat');
  assert.equal(stepLine(groups[1], {}, {cuts:'3 features'}), '3 features');
  assert.equal(stepLine(groups[1], {}), 'As planned');
});

test('a pass angle appears in the fields and summary only for rows', () => {
  S.manifest = new Manifest({operationRoute:route, toolpathKinds:[{id:'floor-finish', schema:{fields:[
    {key:'pattern', label:'Pattern', step:'passes', core:true, editable:true},
    {key:'passAngle', label:'Pass angle', unit:'°', step:'passes', editable:true, visibleWhen:{key:'pattern', in:['parallel', 'zigzag']}},
  ]}}]});
  for (const pattern of ['parallel', 'zigzag', 'offset', 'offset-outside-in']) {
    const params = {pattern, passAngle:{value:90, source:'override'}};
    const {groups, values} = opGroups({kind:'floor-finish', params});
    const passes = groups.find(({step}) => step.id === 'passes');
    const rows = pattern === 'parallel' || pattern === 'zigzag';
    assert.deepEqual(passes.more.map(({key}) => key), rows ? ['passAngle'] : []);
    assert.equal(stepLine(passes, values), rows ? `${pattern} · Pass angle 90°` : pattern);
  }
});

test('inherited choices drive the inspector, its summary and dependent rows without authoring a value', () => {
  const pattern = {key:'pattern', step:'passes', editable:true, core:true, type:'choice', default:'parallel',
    choices:[{value:'offset', label:'Offset'}, {value:'parallel', label:'One-way'}]};
  const entry = {key:'floorEntry', step:'linking', editable:true, type:'choice', default:'auto',
    choices:[{value:'ramp', label:'Ramp'}, {value:'auto', label:'Automatic'}]};
  S.manifest = new Manifest({operationRoute:route, toolpathKinds:[{id:'floor-finish', schema:{fields:[
    pattern, entry, {key:'passAngle', step:'passes', editable:true, type:'number', default:90,
      visibleWhen:{key:'pattern', equals:'parallel'}},
  ]}}]});
  const params = Object.freeze({});
  const {groups, values} = opGroups({kind:'floor-finish', params});
  assert.equal(values.floorEntry.value, 'auto');
  assert.equal(changedFrom(values)(entry), false);
  assert.equal(stepLine(groups.find(g => g.step.id === 'linking'), values), 'Automatic');
  const passes = groups.find(g => g.step.id === 'passes');
  assert.deepEqual(passes.more.map(f => f.key), ['passAngle']);
  assert.equal(stepLine(passes, values), 'One-way');
  assert.equal('passAngle' in values, false);
  assert.deepEqual(params, {});
  for (const selected of [{value:'auto', source:'override'}, {value:'ramp', source:'override'},
                          {value:'ramp', source:'calc'}, {value:null, valid:false, source:'override'}]) {
    const current = opGroups({kind:'floor-finish', params:{floorEntry:selected, pattern:'offset'}});
    assert.equal(current.values.floorEntry, selected);
    assert.equal(changedFrom(current.values)(entry), selected.source === 'override');
    assert.equal(current.groups.find(g => g.step.id === 'passes').more.length, 0);
  }
});

test('a choice without an applicable default remains unset even if only one option exists', () => {
  const row = {step:'geometry', editable:true, type:'choice'};
  S.manifest = new Manifest({operationRoute:route, toolpathKinds:[{id:'contour', schema:{fields:[
    {...row, key:'side', choices:[{value:'outside', label:'Outside'}]},
    {...row, key:'placement', default:'unavailable', choices:[{value:'spacing', label:'By distance'}]},
    {...row, key:'shape', default:'rectangle', choices:[{value:'rectangle', label:'Rectangular'}]},
  ]}}]});
  const {values} = opGroups({kind:'contour'});
  assert.equal(values.side, undefined);
  assert.equal(values.placement, undefined);
  assert.equal(values.shape.value, 'rectangle');
});

test('cutter side describes inheritance without pinning a side or borrowing the previous wall', () => {
  const side = {key:'side', inherits:'contourSide', step:'geometry', editable:true, type:'choice', default:null};
  const targets = {geometry:{roles:[{id:'primary', inputs:['chain', 'faces', 'faceContours'], contourSide:true}]}};
  S.manifest = new Manifest({operationRoute:route, toolpathKinds:[{id:'contour', schema:{fields:[side], targets}}]});
  const op = {id:'rim', kind:'contour', status:'planning', params:{},
    targets:{faceContours:{faces:[3], loops:'all'}}};
  const label = row => opGroups(row).groups[0].core[0].unsetLabel;
  const wall = {...op, status:'generated', inspectorContext:{contourMode:'wall'}};
  S.planned.set(op.id, wall);
  try {
    for (const row of [op, wall, {...wall, targets:{faces:[8]}}]) {
      assert.equal(label(row), 'Auto per wall');
      assert.equal(opGroups(row).values.side, undefined);
    }
    const open = {...wall, inspectorContext:{contourMode:'profile'}};
    assert.equal(label(open), 'Choose side');
    const guide = {...op, targets:{chains:[{closed:false, edges:['edge-1']}]}};
    assert.equal(label(guide), 'From geometry if available');
    const linked = {...op, targets:{chainSource:'other'}, resolvedTargets:{chains:[{side:'on'}, {side:'inside'}]}};
    assert.equal(label(linked), 'Per chain');
    for (const value of ['inside', 'outside', 'on']) {
      const pinned = {source:'override', value};
      assert.deepEqual(opGroups({...op, params:{side:pinned}}).values.side, pinned);
    }
    assert.deepEqual(op.params, {});
  } finally {
    S.planned.delete(op.id);
  }
});

test('the contour inspector keeps context during planning and follows resolved retargeting', () => {
  const modeField = (key, mode) => ({key, step:'passes', editable:true, type:'number',
    visibleWhen:{authoredOr:{key:'contourMode', equals:mode}}});
  S.manifest = new Manifest({operationRoute:route, toolpathKinds:[{id:'contour', schema:{fields:[
    modeField('startingStock', 'wall'), modeField('roughingStepover', 'profile'),
  ]}}]});
  const wall = {id:'contour-1', kind:'contour', status:'generated', params:{},
    inspectorContext:{contourMode:'wall'}};
  const visible = (op) => opGroups(op).groups.flatMap(({core, more}) =>
    [...core, ...more].map(({key}) => key));
  assert.deepEqual(visible(wall), ['startingStock']);
  S.planned.set(wall.id, wall);
  try {
    const planning = {...wall, status:'planning', inspectorContext:undefined};
    assert.deepEqual(visible(planning), ['startingStock']);
    const profile = {...wall, status:'refused', inspectorContext:{contourMode:'profile'},
      params:{startingStock:{source:'override', value:0.15}}};
    assert.deepEqual(visible(profile), ['startingStock', 'roughingStepover']);
    assert.deepEqual(visible({...profile, params:{}}), ['roughingStepover']);
  } finally {
    S.planned.delete(wall.id);
  }
});

test('a first in-flight toolpath shows authored settings without inventing provisional defaults', () => {
  const pattern = {key:'pattern', step:'passes', editable:true, core:true, type:'choice', default:'parallel',
    choices:[{value:'parallel', label:'One-way'}, {value:'zigzag', label:'Alternating'}]};
  const cleanup = {key:'boundaryCleanup', step:'passes', editable:true, type:'bool', visibleWhen:{key:'pattern', equals:'parallel'}};
  const allowance = {key:'leaveFloors', step:'passes', editable:true, type:'number'};
  S.manifest = new Manifest({operationRoute:route, toolpathKinds:[{id:'floor-finish', schema:{fields:[
    fields[0], pattern, cleanup, allowance,
  ]}}]});
  const draft = {id:'first', kind:'floor-finish', status:'planning', toolId:'em6',
    params:{leaveFloors:{value:0.125, source:'override'}}};
  const {groups, values} = opGroups(draft);
  assert.equal(values.toolId.value, 'em6');
  assert.equal(values.pattern.awaitingInitialValue, true);
  assert.equal(values.pattern.value, undefined);
  assert.equal(values.leaveFloors.value, 0.125);
  assert.deepEqual(groups.find(g => g.step.id === 'passes').more.map(f => f.key), ['boundaryCleanup', 'leaveFloors']);
  assert.equal(values.boundaryCleanup.awaitingInitialValue, true);
  assert.equal(draft.params.pattern, undefined);
  const picked = opGroups({...draft, params:{pattern:{value:'zigzag', source:'override'}}});
  assert.deepEqual(picked.groups.find(g => g.step.id === 'passes').more.map(f => f.key), ['leaveFloors']);
  const normalized = opGroups({...draft, params:{pattern:{value:'zigzag', source:'auto'}, leaveFloors:{value:0, source:'auto'}}});
  assert.equal(normalized.values.pattern.value, 'zigzag');
  assert.equal(normalized.values.leaveFloors.value, 0);
  assert.equal(normalized.values.leaveFloors.awaitingInitialValue, undefined);
  for (const status of ['refused', 'blocked', 'disabled', 'generated']) {
    const {values} = opGroups({...draft, status, params:{}});
    assert.equal(values.pattern.value, 'parallel');
    assert.equal(values.leaveFloors, undefined);
  }
  try {
    S.planned.set(draft.id, {...draft, status:'disabled'});
    assert.equal(opGroups(draft).values.pattern.awaitingInitialValue, true);
    S.planned.set(draft.id, {...draft, status:'generated'});
    assert.equal(opGroups(draft).values.pattern.value, 'parallel');
  } finally {
    S.planned.delete(draft.id);
  }
});

test('a calculated warning remains associated with its visible toolpath field', () => {
  const warning = 'Stock is above the flank limit.';
  const setting = fields.find(f => f.key === 'stepover');
  const value = {value:0.9, warning};
  assert.deepEqual(toolpathFieldWarnings(fields, {stepover:value}), [{field:setting, text:warning}]);
  assert.deepEqual(toolpathFieldWarnings(fields.filter(f => f !== setting), {stepover:value}), []);
  assert.deepEqual(toolpathFieldWarnings(fields, {stepover:{...value, valid:false}}), []);
});

test('a problem belongs to the step that can fix it', () => {
  const groups = groupSteps(route, fields);
  const refused = {refusal:{actions:[{label:'Use 1 mm', patch:{params:{stepdown:1}}}]}};
  assert.equal(problemStep(groups, refused), 'passes');
  assert.equal(problemStep(groups, {}, {needsTargets:true}), 'geometry');
  assert.equal(problemStep(groups, {refusal:{actions:[{patch:{toolId:'t3'}}]}}), 'tool');
  assert.equal(problemStep(groups, {}), null);
});

test('a finishing act advances to the next step that still needs something', () => {
  const groups = groupSteps(route, fields);
  assert.equal(nextNeeding(groups, 'tool', (id) => id === 'passes'), 'passes');
  assert.equal(nextNeeding(groups, 'passes', (id) => id === 'passes'), null);
});

test('first plan keeps authored geometry controls live while derived fields wait', () => {
  const geometry = [
    ...['boundary', 'avoid'].map(key => ({key, type:'compound', family:'finish-limits', widget:key})),
    {key:'reserveHoles', type:'bool', default:false},
    {key:'holdingTabs', type:'bool', default:true},
    {key:'stockToLeave', type:'number'},
  ].map(f => ({...f, step:'geometry', editable:true, core:true}));
  S.manifest = new Manifest({operationRoute:route, toolpathKinds:[{id:'clear', schema:{fields:geometry}}]});
  const op = {id:'first', kind:'clear', status:'planning', params:{}};
  const {values} = opGroups(op);
  for (const f of geometry.slice(0, -1)) assert.ok(!values[f.key]?.awaitingInitialValue);
  assert.equal(values.reserveHoles.value, false);
  assert.equal(values.holdingTabs.value, true);
  assert.equal(values.stockToLeave.awaitingInitialValue, true);
  const pinned = {value:false, source:'override'};
  assert.deepEqual(opGroups({...op, params:{holdingTabs:pinned}}).values.holdingTabs, pinned);
  assert.deepEqual(op.params, {});
});


test('holding tabs group keeps the plane and active placement controls on a first contour edit', () => {
  const enabled = {key:'holdingTabs', truthy:true};
  const placement = (key, rule) => ({key, type:'number', visibleWhen:{all:[enabled, {key:'tabPlacement', ...rule}]}});
  const choices = (key, value, options) => ({key, type:'choice', default:value,
    choices:options.map(value => ({value})), visibleWhen:enabled});
  const fields = [
    {key:'holdingTabs', type:'bool', default:false,
      visibleWhen:{authoredOr:{key:'contourMode', equals:'profile'}}},
    choices('tabPlane', 'bottom', ['bottom', 'center']),
    choices('tabPlacement', 'auto', ['auto', 'spacing', 'positions']),
    placement('tabCount', {equals:'auto'}),
    placement('tabSpacing', {equals:'spacing'}),
    {...placement('tabPositions', {in:['positions', 'pick', 'typed']}), type:'compound'},
    {key:'tabHeight', label:'Height', type:'number', unit:'mm', default:1, visibleWhen:enabled,
      help:{title:'Tab height', figure:'bridgeHeight'},
      presentationWhen:{when:{key:'tabPlane', equals:'center'}, label:'Total thickness',
        help:{figure:'centeredBridgeThickness', text:'A 2 mm tab extends 1 mm to each side of that plane.'}}},
  ].map(field => ({...field, family:'tabs', step:'geometry', editable:true, core:true}));
  const targets = {geometry:{roles:[{id:'primary', inputs:['chain'], contourSide:true}]}};
  S.manifest = new Manifest({operationRoute:route, toolpathKinds:[{id:'contour', schema:{fields, targets}}]});
  for (const closed of [false, true]) {
    const op = {id:'tabbed', kind:'contour', status:'planning',
      targets:{chains:[{closed, edges:['edge-1']}]}};
    const group = params => {
      const {groups, values} = opGroups({...op, params});
      const geometry = groups.find(g => g.step.id === 'geometry');
      return {rows:fieldGroups(geometry.core), values};
    };
    assert.deepEqual(group({}).rows.map(({field, children}) => [field.key, children.length]), [['holdingTabs', 0]]);
    for (const [mode, key] of [['auto', 'tabCount'], ['spacing', 'tabSpacing'], ['positions', 'tabPositions']]) {
      const {rows, values} = group({holdingTabs:true, tabPlacement:mode});
      assert.deepEqual(rows[0].children.map(f => f.key), ['tabPlane', 'tabPlacement', key, 'tabHeight']);
      assert.deepEqual(values.tabPlane, {value:'bottom', source:'default'});
      assert.ok(!values[key]?.awaitingInitialValue);
    }
    const height = {value:2, source:'override'};
    for (const value of ['bottom', 'center', 'bottom']) {
      const plane = {value, source:'override'};
      const {rows, values} = group({holdingTabs:true, tabPlane:plane, tabHeight:height, tabPlacement:'positions'});
      const control = rows[0].children.find(f => f.key === 'tabHeight');
      assert.deepEqual(values.tabPlane, plane);
      assert.deepEqual(values.tabHeight, height);
      assert.equal(control.unit, 'mm');
      if (value === 'center') {
        assert.equal(control.label, 'Total thickness');
        assert.equal(control.help.figure, 'centeredBridgeThickness');
        assert.match(control.help.text, /2 mm tab extends 1 mm to each side/);
      } else {
        assert.equal(control.label, 'Height');
        assert.equal(control.help.figure, 'bridgeHeight');
      }
    }
  }
});
