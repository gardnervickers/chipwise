import assert from 'node:assert/strict';
import test from 'node:test';
import { chipFields, drawerTools, fitting, fluteLength, jobToolChoices, matches, sharesMount } from '../contracts/drawer.js';

test('explicit draft shortcuts reuse active tool IDs and respect type and candidate filters', () => {
  const library = [
    {id:'two', type:'flat_end', diameter:6}, {id:'three', type:'flat_end', diameter:6},
    {id:'off', type:'flat_end'}, {id:'drill', type:'drill'}, {id:'other', type:'flat_end'},
  ];
  const setups = [{ops:[{toolId:'three'}, {toolId:'off', enabled:false}, {toolId:'drill'}]},
    {ops:[{toolId:'two'}, {toolId:'three'}, {toolId:'deleted'}, {}]}];
  const flat = ['flat_end'];
  assert.deepEqual(jobToolChoices(library, [], flat), []);
  assert.deepEqual(jobToolChoices(library, setups, flat, []), library.slice(0, 2));
  assert.deepEqual(jobToolChoices(library, setups, flat, ['three','drill','other']), [library[1]]);
  assert.deepEqual(jobToolChoices(library, setups, flat, ['drill']), []);
  assert.deepEqual(jobToolChoices(library, setups, ['drill']), [library[3]]);
});

test('comparing cutters never substitutes a drawing or stickout estimate for flute length', () => {
  assert.equal(fluteLength({stickout:28, flute_length:22}), 22);
  assert.equal(fluteLength({fluteLength:15.25}), 15.25);
  for (const value of [null, undefined, NaN, Infinity, 0, -4]) {
    assert.equal(fluteLength({diameter:8, stickout:32, flute_length:value}), null);
  }
});

test('a mount is shared only with another active toolpath using that tool', () => {
  const op = {id:'f', toolId:'T5'};
  const rough = {id:'r', toolId:'T5'};
  assert.equal(sharesMount([op, rough], op), true);
  assert.equal(sharesMount([op, {...rough, enabled:false}], op), false);
  assert.equal(sharesMount([op, {...rough, toolId:'T7'}], op), false);
  assert.equal(sharesMount([rough], {...op, enabled:false}), false);
  assert.equal(sharesMount([{id:'s'}], {id:'r'}), false);
});

const section = {title:'T{number} · {name}', summary:'{description}', groups:[{label:'Cutter', fields:[
  {key:'name', label:'Name'}, {key:'type', label:'Type', type:'choice', choices:{from:'records'}}, {key:'diameter', label:'Diameter'}]}]};
const tools = [
  {id:'a', number:1, name:'12 mm flat', type:'flat_end', diameter:12, stickout:40, description:'12 mm flat · 3 fl'},
  {id:'b', number:2, name:'6 mm bull nose', type:'bull_nose', diameter:6, stickout:22, description:'6 mm bull nose · R0.5'},
  {id:'c', number:6, name:'60 deg chamfer', type:'chamfer', diameter:10, stickout:60, flutes:6, description:'chamfer'},
  {id:'my-1', mine:true, name:'6 mm long reach', type:'bull_nose', diameter:6, stickout:45},
];

test('method limits survive a misleading name, search, current choice and stale geometry fits', () => {
  const mill = {id:'m', name:'4 mm twist drill', type:'end_mill'};
  const drill = {id:'d', name:'4 mm twist drill', type:'drill'};
  const other = {id:'s', name:'4 mm long', type:'drill', mine:true};
  const reamer = {id:'r', name:'4 mm', type:'reamer'};
  const library = [mill, drill, other, reamer];
  const {records, fits} = drawerTools(library, ['drill'], ['m', 'd', 'r']);
  assert.deepEqual(fits, ['d']);
  assert.deepEqual(fitting(records, fits, 'm'), [drill]);
  assert.deepEqual(fitting(records, fits, 's'), [drill, other]);
  assert.deepEqual(records.filter(t => matches(section, t, '4 mm')), [drill, other]);
  assert.deepEqual(drawerTools(library, ['drill'], ['m']), {records:[drill, other], fits:[]});
  assert.deepEqual(drawerTools(library, ['end_mill']).records, [mill]);
  assert.deepEqual(drawerTools(library, ['reamer']).records, [reamer]);
  assert.deepEqual(drawerTools(library, ['drill', 'end_mill']).records, [mill, drill, other]);
  assert.deepEqual(library, [mill, drill, other, reamer]);
});

test('a number finds that size, not a longer one or a slot or flute count', () => {
  const found = tools.filter((t) => matches(section, t, '6'));
  assert.deepEqual(found.map((t) => t.id), ['b', 'my-1']);
  assert.deepEqual(tools.filter((t) => matches(section, t, 'bull 6')).map((t) => t.id), ['b', 'my-1']);
  assert.deepEqual(tools.filter((t) => matches(section, t, 'T6')).map((t) => t.id), ['c']);
  assert.equal(tools.every((t) => matches(section, t, '')), true);
});

test('filter chips narrow by choice and by use in the job', () => {
  const chips = chipFields(section, tools);
  assert.deepEqual(chips.map((f) => f.key), ['type']);
  assert.deepEqual(chips[0].choices.map((c) => c.value), ['bull_nose', 'chamfer', 'flat_end']);
  const filters = {type:new Set(['bull_nose'])};
  assert.deepEqual(tools.filter((t) => matches(section, t, '', filters)).map((t) => t.id), ['b', 'my-1']);
  const used = new Set(['a']);
  assert.deepEqual(tools.filter((t) => matches(section, t, '', {'':new Set([''])}, used)).map((t) => t.id), ['a']);
});

test('compatibility filters preserve library order and keep the tool in use', () => {
  const tools = [{id:'a'}, {id:'b'}, {id:'c'}, {id:'d'}];
  assert.deepEqual(fitting(tools, ['c', 'a'], 'd').map((t) => t.id), ['a', 'c', 'd']);
  assert.deepEqual(fitting(tools, ['c', 'a'], 'a').map((t) => t.id), ['a', 'c']);
});
