// The operation heights control reads what the kind's heights block offers.
import assert from 'node:assert/strict';
import test from 'node:test';

import { compound, compoundParts } from '../contracts/compound.js';
import { heightLevels, heightSlots, movedBottom } from '../contracts/planes.js';

const block = {heights:[
  {key:'clearance', label:'Clearance', supported:true, references:[{value:'retract', label:'Retract height'}, {value:'stockTop', label:'Stock top'}]},
  {key:'feed', label:'Feed', supported:false, references:[]},
  {key:'bottom', label:'Bottom', supported:true, references:[{value:'selection', label:'Selection'}, {value:'chamferWidth', label:'To chamfer width'}]},
], retraction:true, throughBottom:'drillPoint'};
const ctx = {kind:{schema:{heights:block}}, readouts:{heights:{clearance:{z:17}}}};
const field = {key:'heights'};
const control = compound.heights;

test('a box snap sets a row from the named level there, keeping its offset', () => {
  const parts = {...control.parts({value:null}, ctx), 'clearance.offset':'5'};
  assert.deepEqual(control.pickFrom(parts, {value:null}, ctx, 'stockTop', 'clearance').value, {clearance:{from:'stockTop', offset:5}});
  const saved = {value:{clearance:{from:'stockTop', offset:5}}};
  assert.deepEqual(control.pickFrom(control.parts(saved, ctx), saved, ctx, 'stockTop', 'clearance'), {same:true});
});

test('a height is a reference plus an offset; clearing its reference removes the pin', () => {
  const parts = {...control.parts({value:null}, ctx), 'clearance.from':'stockTop', 'clearance.offset':'15', retraction:'full'};
  assert.deepEqual(control.read(parts, {value:null}, ctx), {value:{clearance:{from:'stockTop', offset:15}, retraction:'full'}});
  const saved = {value:{clearance:{from:'stockTop', offset:15}}};
  assert.deepEqual(control.read(control.parts({value:null}, ctx), saved, ctx), {reset:true});
  assert.deepEqual(control.read(control.parts(saved, ctx), saved, ctx), {same:true});
});

test('chamfer references need a size, selection needs a picked point', () => {
  const base = control.parts({value:null}, ctx);
  assert.ok(control.read({...base, 'bottom.from':'chamferWidth'}, {value:null}, ctx).error);
  assert.deepEqual(control.read({...base, 'bottom.from':'chamferWidth', 'bottom.value':'0.5'}, {value:null}, ctx).value, {bottom:{from:'chamferWidth', value:0.5}});
  const parts = {...base, 'bottom.from':'selection', 'bottom.offset':'-0.5'};
  assert.match(control.read(parts, {value:null}, ctx).error, /Pick the point/);
  assert.deepEqual(control.pick(parts, {value:null}, ctx, [12, 5, -8]).value, {bottom:{from:'selection', offset:-0.5, point:[12, 5, -8]}});
});

test('drill tip through bottom carries a break-through depth', () => {
  const parts = {...control.parts({value:null}, ctx), tip:'through', breakThrough:'0.5'};
  assert.deepEqual(control.read(parts, {value:null}, ctx).value, {drillTipThroughBottom:true, breakThroughDepth:0.5});
});

test('a flat end and a pointed drill keep automatic, stop, explicit zero and inherited exits distinct', () => {
  for (const throughBottom of ['flatEnd', 'drillPoint']) {
    const schema = {heights:{...block, throughBottom}};
    const context = {kind:{schema}};
    for (const [tip, breakThrough, value] of [
      ['stop', '0.7', {drillTipThroughBottom:false}],
      ['through', '', {drillTipThroughBottom:true}],
      ['through', '0', {drillTipThroughBottom:true, breakThroughDepth:0}],
      ['through', '0.25', {drillTipThroughBottom:true, breakThroughDepth:0.25}],
    ]) {
      const result = control.read({tip, breakThrough}, {value:null}, context);
      assert.deepEqual(result.value, value);
      const saved = {value};
      const loaded = control.parts(saved, context);
      assert.equal(loaded.tip, tip);
      assert.deepEqual(control.read(loaded, saved, context), {same:true});
      assert.deepEqual(control.read({tip:''}, saved, context), {reset:true});
      assert.deepEqual(control.read({'clearance.from':'stockTop'}, saved, context).value, {...value, clearance:{from:'stockTop'}});
    }
  }
});

test('unsupported cycles and invalid exit choices do not persist a hidden depth', () => {
  const through = {tip:'through', breakThrough:'0.2'};
  const unsupported = {kind:{schema:{heights:{...block, throughBottom:null}}}};
  assert.match(control.read(through, {value:null}, unsupported).error, /does not support/);
  assert.match(control.read({...through, 'bottom.from':'chamferWidth', 'bottom.value':'1'}, {value:null}, ctx).error, /chamfer/);
  for (const depth of ['-1', '1e867', 'bad']) {
    assert.ok(control.read({...through, breakThrough:depth}, {value:null}, ctx).error);
  }
});

test('a profile-specific bottom follows its reference through edits, reset and dragging', () => {
  const schema = {heights:[{key:'bottom', supported:true, defaultFrom:'contour', defaultOffset:0,
    references:[{value:'stockCenter', label:'Stock center'}, {value:'contour', label:'Selected contour(s)'}]}]};
  const now = {bottom:{z:-6, defaultFrom:'stockCenter'}};
  const context = {kind:{schema:{heights:schema}},readouts:{heights:now}};
  const blank = {value:null};
  const parts = control.parts(blank, context);
  assert.equal(parts['bottom.from'], 'stockCenter');
  assert.equal(heightLevels(schema, null, now)[0].source, 'Default · stock center');
  assert.deepEqual(movedBottom(null, 2, -6, -6.25, control.slots(context)[0]),
    {bottom:{from:'stockCenter',offset:-0.25}});
  const edited = control.read({'bottom.from':'contour'}, blank, context);
  assert.deepEqual(edited.value, {bottom:{from:'contour'}});
  assert.deepEqual(control.read({'bottom.from':'stockCenter'}, edited, context), {value:{bottom:{from:'stockCenter'}}});
  assert.deepEqual(control.read({'bottom.from':''}, edited, context), {reset:true});
  assert.equal(control.parts(blank, {kind:context.kind})['bottom.from'], 'contour');
});

test('contour defaults follow geometry without pinning the previous cut during unrelated edits', () => {
  const context = {kind:{schema:{heights:{heights:[
    {key:'top', supported:true, references:[{value:'stockTop', label:'Stock top'}]},
    {key:'feed', supported:true, defaultFrom:'contour', defaultOffset:5},
    {key:'bottom', supported:true, defaultFrom:'contour', defaultOffset:0},
  ]}}}, readouts:{heights:{bottom:{z:-8}, feed:{z:-3}}}};
  const state = {value:{retraction:'minimum'}};
  const parts = control.parts(state, context);
  assert.equal(parts['top.from'], '');
  assert.equal(parts['bottom.from'], 'contour');
  assert.equal(parts['feed.offset'], 5);
  assert.deepEqual(control.read(parts, state, context), {same:true});
  const moved = control.read({'bottom.offset':'0.15'}, state, context);
  assert.deepEqual(moved.value, {retraction:'minimum', bottom:{from:'contour',offset:0.15}});
  assert.deepEqual(control.read({'bottom.offset':0}, moved, context), {value:{...state.value, bottom:{from:'contour'}}});
  assert.deepEqual(control.read({'bottom.from':''}, moved, context), state);
  const pinned = {value:{feed:{from:'contour'}, bottom:{from:'origin',offset:-11}}};
  assert.deepEqual(control.read({'top.from':'stockTop', 'top.offset':'2'}, pinned, context).value,
    {...pinned.value, top:{from:'stockTop',offset:2}});
  const stock = control.read({'top.from':'stockTop'}, pinned, context);
  assert.deepEqual(stock.value, {...pinned.value, top:{from:'stockTop'}});
  assert.deepEqual(control.read({'top.from':''}, stock, context).value, pinned.value);
  const schema = context.kind.schema.heights;
  const wall = {top:{z:-6, how:'selected wall top'}, used:{top:{z:-9, how:'highest cut'}}};
  const auto = heightLevels(schema, {}, wall)[0];
  assert.deepEqual([auto.z, auto.source], [-6, 'Default · selected wall top']);
  const explicit = heightLevels(schema, stock.value, {top:{z:0}})[0];
  assert.deepEqual([explicit.z, explicit.source], [0, 'Set by you · stock top']);
  assert.deepEqual(control.read({'feed.from':'disabled'}, state, context).value,
    {retraction:'minimum',feed:{from:'disabled'}});
});

test('switching a pinned absolute coordinate to a pick never reuses it as an incremental distance', () => {
  const state = {value:{bottom:{from:'origin',offset:-18}}};
  const parts = control.parts(state, ctx);
  const point = [1,2,-11];
  assert.deepEqual(control.pick(parts, state, ctx, point, 'bottom').value, {bottom:{from:'selection', point}});
  assert.deepEqual(control.pickFrom(parts, state, ctx, 'modelBottom', 'bottom').value, {bottom:{from:'modelBottom'}});
});

test('resolved strategy defaults replace the schema rule and offset as one datum', () => {
  const schema = {heights:[{key:'bottom', label:'Bottom height', supported:true, defaultFrom:'contour', defaultOffset:5}]};
  const [resolved] = heightSlots(schema, {bottom:{defaultFrom:'modelBottom', defaultOffset:-0.5}});
  assert.equal(resolved.defaultFrom, 'modelBottom');
  assert.equal(resolved.defaultOffset, -0.5);
  const [none] = heightSlots(schema, {bottom:{defaultLabel:'Selected floors'}});
  assert.equal(none.defaultLabel, 'Selected floors');
  assert.equal(none.defaultFrom, undefined);
  assert.equal(none.defaultOffset, undefined);
  const [from] = heightSlots({heights:[none]}, {bottom:{defaultFrom:'modelBottom'}});
  assert.equal(from.defaultLabel, undefined);
  assert.equal(from.defaultOffset, 0);
});

test('a draft selection rebases untouched heights while deliberate matching pins survive', () => {
  const schema = {heights:{heights:[
    {key:'clearance', label:'Clearance height', supported:true, defaultFrom:'stockTop', defaultOffset:5},
    {key:'feed', label:'Feed height', supported:true, defaultFrom:'contour', defaultOffset:5},
    {key:'bottom', label:'Bottom height', supported:true, defaultFrom:'contour', defaultOffset:0},
  ]}};
  const context = {kind:{schema}, readouts:{heights:{feed:{defaultFrom:'modelBottom', defaultOffset:2}}}};
  const saved = {value:{clearance:{from:'stockTop', offset:5}}};
  const changes = {'bottom.from':'selection'};
  const incomplete = control.read(changes, saved, context);
  assert.match(incomplete.error, /Pick the point/);
  const moved = {...context, readouts:{heights:{feed:{defaultFrom:'modelTop', defaultOffset:3}}}};
  const parts = compoundParts(control, saved, moved, {changes});
  assert.equal(parts['feed.from'], 'modelTop');
  assert.equal(parts['feed.offset'], 3);
  assert.deepEqual(control.pick(parts, saved, moved, [12, 5, -8], 'bottom').value,
    {...saved.value, bottom:{from:'selection', point:[12, 5, -8]}});
});

test('a complete Heights edit replaces legacy aliases together with the surviving pins', () => {
  const surviving = {clearance:{from:'stockTop', offset:5}};
  assert.deepEqual(control.editBody('heights', surviving), {
    reset:['heights'], params:{heights:surviving},
  });
  assert.deepEqual(control.editBody('heights', null), {reset:['heights']});
});
