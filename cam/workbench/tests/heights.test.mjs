// The operation heights control reads what the kind's heights block offers.
import assert from 'node:assert/strict';
import test from 'node:test';

import { compound } from '../ui/compound.js';

const block = {heights:[
  {key:'clearance', label:'Clearance', supported:true, references:[{value:'retract', label:'Retract height'}, {value:'stockTop', label:'Stock top'}]},
  {key:'feed', label:'Feed', supported:false, references:[]},
  {key:'bottom', label:'Bottom', supported:true, references:[{value:'selection', label:'Selection'}, {value:'chamferWidth', label:'To chamfer width'}]},
], retraction:true, drillTipThroughBottom:true};
const ctx = {kind:{schema:{heights:block}}, readouts:{heights:{clearance:{z:17}}}};
const field = {key:'heights'};
const control = compound.heights;

test('only supported heights get a row, with the resolved level beside it', () => {
  const html = control.render(field, {value:null}, {editable:true, ctx});
  assert.match(html, /Clearance/);
  assert.match(html, /now Z 17/);
  assert.doesNotMatch(html, /<b>Feed<\/b>/);
  assert.match(html, /Drill tip through bottom/);
  const none = control.render(field, {value:null}, {editable:true, ctx:{kind:{schema:{}}}});
  assert.match(none, /automatic/);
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
  const parts = {...control.parts({value:null}, ctx), tip:true, breakThrough:'0.5'};
  assert.deepEqual(control.read(parts, {value:null}, ctx).value, {drillTipThroughBottom:true, breakThroughDepth:0.5});
});
