import test from 'node:test';
import assert from 'node:assert/strict';
import {configFields, settingInput} from '../src/lib/configFields.ts';
import {compound, requiredParts} from '../contracts/compound.js';

const missing = fields => [...fields.values()].filter(field => field.missing).map(field => field.id);

test('only active, blank requirements need attention, independently of validity', () => {
  const fields = configFields([
    {id:'zero', label:'Allowance', value:0, required:true},
    {id:'off', label:'Enabled', value:false, required:true},
    {id:'name', label:'Name', value:'  ', required:true},
    {id:'comment', label:'Comment', value:''},
    {id:'point', label:'Point', value:[], required:true},
    {id:'face', label:'Face', value:0, present:false, required:true},
    {id:'implicit', label:'Stock', present:true, required:true},
    {id:'bad', label:'Width', value:-10, required:true},
    {id:'inactive', label:'Width', required:true, active:false},
  ]);
  assert.deepEqual(missing(fields), ['name', 'point', 'face']);
  assert.ok(!fields.has('inactive'));
});

test('inspector values accept explicit false, calculated zero and inherited defaults', () => {
  const field = {label:'Value', required:true};
  assert.deepEqual(missing(configFields([
    settingInput('boolean', field, {value:false}),
    settingInput('calculated', field, {calc:0}),
    settingInput('default', {...field, default:0}, {}),
    settingInput('empty', field, {}),
  ])), ['empty']);
});

function needs(control, parts, value, ctx) {
  return missing(configFields(requiredParts(control, parts, {value}, ctx)
    .map(({part, label, value}) => ({id:part, label, value, required:true}))));
}

test('boundary and envelope defaults differ, changing mode retires the inactive bounds', () => {
  const partial = {minX:0, maxX:6, minY:-4, offset:0};
  assert.deepEqual(needs(compound.containment, {}), []);
  assert.deepEqual(needs(compound.containment, partial), ['maxY']);
  assert.equal(compound.containment.read(partial, {}).part, 'maxY');
  assert.equal(compound.containment.read({...partial, minX:'oops'}, {}).part, 'minX');
  assert.deepEqual(needs(compound.boundary, {...partial, mode:'rectangle'}), ['maxY']);
  assert.deepEqual(needs(compound.boundary, {...partial, mode:'silhouette'}), []);
  assert.deepEqual(needs(compound.boundary, {mode:'none'}), []);
});

test('slot defaults, picked heights and typed chamfer sizes are separate requirements', () => {
  const ctx = {kind:{schema:{heights:{heights:[
    {key:'bottom', label:'Bottom', supported:true},
    {key:'top', label:'Top', supported:false},
  ]}}}};
  const height = (from, value = {}, size) => needs(compound.heights,
    {'bottom.from':from, 'bottom.value':size, 'top.from':'selection'}, value, ctx);
  assert.deepEqual(height('selection'), ['bottom.point']);
  assert.deepEqual(height('selection', {bottom:{point:[0,0,0]}}), []);
  assert.deepEqual(height('chamferWidth'), ['bottom.value']);
  assert.deepEqual(height('chamferWidth', {}, 0), []); // supplied but invalid
  assert.deepEqual(height('origin'), []);
});

test('manual tab positions need a first pick and complete pairs, including zero', () => {
  const positions = rows => needs(compound.tabPositions, {rows});
  assert.deepEqual(positions([]), ['add']);
  assert.deepEqual(positions([[0,0], ['',2]]), ['1.0']);
  assert.deepEqual(positions([[0,0], [-1,2]]), []);
});
