// The operation heights control reads what the kind's heights block offers.
import assert from 'node:assert/strict';
import test from 'node:test';

import { compound } from '../contracts/compound.js';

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

test('a height is a reference plus an offset; Automatic everywhere resets', () => {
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
