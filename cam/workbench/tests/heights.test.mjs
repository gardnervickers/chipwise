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

test('only supported heights get a row, each with a real level and where it came from', () => {
  const html = control.render(field, {value:{clearance:{from:'stockTop', offset:15}}}, {editable:true, ctx});
  assert.match(html, /Clearance/);
  assert.match(html, />17</);
  assert.match(html, /Set by you · 15 above stock top/);
  assert.doesNotMatch(html, /<b>Feed<\/b>/);
  assert.match(html, /Drill tip through bottom/);
  const auto = control.render(field, {value:null}, {editable:true, ctx:{...ctx, readouts:{heights:{used:{bottom:{z:-18, how:'deepest cut'}}}}}});
  assert.match(auto, /Auto · deepest cut/);
  assert.match(auto, />-18</);
  assert.match(auto, /Auto · shown once planned/);
  const none = control.render(field, {value:null}, {editable:true, ctx:{kind:{schema:{}}}});
  assert.match(none, /automatic/);
});

test('a row picks its own height on the part, keeping its offset', () => {
  const parts = {...control.parts({value:null}, ctx), 'bottom.offset':'-0.5'};
  assert.deepEqual(control.pick(parts, {value:null}, ctx, [1, 2, -12], 'bottom').value, {bottom:{from:'selection', offset:-0.5, point:[1, 2, -12]}});
  const html = control.render(field, {value:null}, {editable:true, ctx:{...ctx, live:'heights', liveSlot:'bottom'}});
  assert.match(html, /class="hrow live"[^>]*data-height="bottom"/);
  assert.match(html, /class="btn pick on"/);
  assert.doesNotMatch(html, /Picking/);
});

test('a saved absolute height still reads, but is not offered', () => {
  const saved = {value:{bottom:{from:'origin', offset:-12}}};
  const html = control.render(field, saved, {editable:true, ctx});
  assert.match(html, /<option value="origin" selected>Fixed Z<\/option>/);
  const fresh = control.render(field, {value:null}, {editable:true, ctx});
  assert.doesNotMatch(fresh, /origin/);
});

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
  const parts = {...control.parts({value:null}, ctx), tip:true, breakThrough:'0.5'};
  assert.deepEqual(control.read(parts, {value:null}, ctx).value, {drillTipThroughBottom:true, breakThroughDepth:0.5});
});
