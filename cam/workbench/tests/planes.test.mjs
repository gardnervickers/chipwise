// Height levels and planes come from the heights readout, in its own chart.
import assert from 'node:assert/strict';
import test from 'node:test';

import { chartToModel, heightLevels, levelAt, levelText, planeCorners } from '../ui/planes.js';

const block = {heights:[
  {key:'clearance', label:'Clearance', supported:true, references:[{value:'stockTop', label:'Stock top'}]},
  {key:'retract', label:'Retract', supported:true, references:[]},
  {key:'feed', label:'Feed', supported:true, references:[]},
  {key:'top', label:'Top', supported:false, references:[]},
  {key:'bottom', label:'Bottom', supported:true, references:[{value:'selection', label:'Selection'}]},
]};
// A flipped chart: x along model x, y along model -y, up along model -z, zero at model z -25.
const flipped = {originModel:[0, 0, -25], rotation:[[1, 0, 0], [0, -1, 0], [0, 0, -1]], min:[-50, -40], max:[50, 40]};

test('set heights show their resolved level, automatic ones what the plan used', () => {
  const readout = {clearance:{z:20}, used:{clearance:{z:22, how:'highest rapid'}, feed:{z:2.5, high:4, how:'rapids stop between these levels'}, bottom:{z:-18, how:'deepest cut'}}};
  const rows = heightLevels(block, {clearance:{from:'stockTop', offset:15}}, readout);
  assert.deepEqual(rows.map((r) => r.key), ['clearance', 'retract', 'feed', 'bottom']);
  assert.equal(rows[0].z, 20);
  assert.equal(rows[0].source, 'Set by you · 15 above stock top');
  assert.equal(rows[1].z, null);
  assert.equal(levelText(rows[1]), '—');
  assert.equal(levelText(rows[2]), '2.5 – 4');
  assert.equal(rows[3].source, 'Auto · deepest cut');
  assert.equal(rows[3].color, '#ff9d7a', 'bottom keeps its colour though top is skipped');
});

test('levels and planes follow the chart axis, so a flipped setup measures down model z', () => {
  assert.deepEqual(chartToModel(flipped, [10, 5, 20]), [10, -5, -45]);
  assert.equal(levelAt(flipped, [3, 3, -45]), 20);
  const corners = planeCorners(flipped, 10);
  assert.equal(corners.length, 4);
  for (const c of corners) assert.equal(levelAt(flipped, c), 10);
  assert.ok(corners[1][0] > 50, 'planes reach past the stock');
});

test('a bottom the cuts do not reach says where they stop', () => {
  const rows = heightLevels(block, {bottom:{from:'modelBottom', offset:-1}}, {bottom:{z:-24.5}, used:{bottom:{z:-22.95, how:'deepest cut'}}});
  assert.match(rows.at(-1).source, /cuts stop at -22\.95$/);
});
