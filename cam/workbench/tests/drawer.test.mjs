import assert from 'node:assert/strict';
import test from 'node:test';
import { chipFields, fitting, matches, rackHtml, rankTools } from '../ui/drawer.js';

const section = {title:'T{number} · {name}', summary:'{description}', groups:[{label:'Cutter', fields:[
  {key:'name', label:'Name'}, {key:'type', label:'Type', type:'choice', choices:{from:'records'}}, {key:'diameter', label:'Diameter'}]}]};
const tools = [
  {id:'a', number:1, name:'12 mm flat', type:'flat_end', diameter:12, stickout:40, description:'12 mm flat · 3 fl'},
  {id:'b', number:2, name:'6 mm bull nose', type:'bull_nose', diameter:6, stickout:22, description:'6 mm bull nose · R0.5'},
  {id:'c', number:6, name:'60 deg chamfer', type:'chamfer', diameter:10, stickout:60, flutes:6, description:'chamfer'},
  {id:'my-1', mine:true, name:'6 mm long reach', type:'bull_nose', diameter:6, stickout:45},
];

test('tools the job uses come first, the shop last, otherwise in library order', () => {
  assert.deepEqual(rankTools(tools, new Set(['c'])).map((t) => t.id), ['c', 'a', 'b', 'my-1']);
  assert.deepEqual(rankTools([tools[3], ...tools.slice(0, 3)], new Set()).map((t) => t.id), ['a', 'b', 'c', 'my-1']);
});

test("the toolpath's own tool types lead, ahead of tools the job already uses", () => {
  // Bull noses, then flat ends, then the rest; the in-job chamfer comes last.
  assert.deepEqual(rankTools(tools, new Set(['c', 'a']), ['bull_nose', 'flat_end']).map((t) => t.id), ['b', 'my-1', 'a', 'c']);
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

test('the rack draws every tool at one scale', () => {
  const html = rackHtml(tools.slice(0, 2), 'b');
  const widths = [...html.matchAll(/style="width:(\d+)px"/g)].map((m) => Number(m[1]));
  assert.equal(widths.length, 2);
  assert.ok(/aria-pressed="true"[^>]*aria-label="6 mm bull nose"/.test(html));
  // Same holder, so the slot widths match; the cutters differ inside them.
  const cutters = [...html.matchAll(/class="d-tool" d="M(-[\d.]+) /g)].map((m) => -Number(m[1]));
  assert.ok(cutters[0] > cutters[cutters.length - 1], `12 mm cutter wider than 6 mm: ${cutters}`);
  assert.equal(rackHtml([], null), '');
});

test('the tools that fit come in the plan order, with the tool in use kept last', () => {
  const tools = [{id:'a'}, {id:'b'}, {id:'c'}, {id:'d'}];
  assert.deepEqual(fitting(tools, ['c', 'a'], 'd').map((t) => t.id), ['c', 'a', 'd']);
  assert.deepEqual(fitting(tools, ['c', 'a'], 'a').map((t) => t.id), ['c', 'a']);
});
