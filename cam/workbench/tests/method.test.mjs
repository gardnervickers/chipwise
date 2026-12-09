// The method a toolpath uses, chosen among those of its command.
import assert from 'node:assert/strict';
import test from 'node:test';

import { Manifest } from '../contracts/manifest.js';
import { methodRow } from '../ui/inspector.js';

const manifest = new Manifest({
  commands: [
    {id:'c1', label:'Finish faces', methods:[
      {id:'m1', label:'Flat finish', kind:'k1', available:true},
      {id:'m2', label:'Waterline finish', kind:'k2', available:true},
      {id:'m3', label:'Rotary finish', kind:'k3', available:true},
      {id:'m4', label:'Not built', kind:null, available:false},
    ]},
    {id:'c2', label:'Mill slot', methods:[{id:'m5', label:'Slot', kind:'k5', available:true}]},
  ],
  toolpathKinds: [
    {id:'k1', name:'Flat', command:'c1', method:'m1'},
    {id:'k2', name:'Waterline', command:'c1', method:'m2'},
    {id:'k3', name:'Rotary', command:'c1', method:'m3', schema:{app_supported:[{chart:'cylinder', axis:'fixed', machine:'xyza-table'}]}},
    {id:'k5', name:'Slot', command:'c2', method:'m5'},
  ],
});

test('a command with several methods lists them all, switching off what this machine cannot plan', () => {
  const html = methodRow(manifest, {rotaryAxes:[]}, 'k2');
  assert.match(html, /<label for="method-pick">Finish faces<\/label>/);
  assert.deepEqual([...html.matchAll(/<option value="(\w+)"/g)].map((m) => m[1]), ['k1', 'k2', 'k3']);
  assert.match(html, /value="k2" selected/);
  assert.match(html, /value="k3"\s+disabled/);
  const rotary = methodRow(manifest, {rotaryAxes:['A']}, 'k1');
  assert.deepEqual([...rotary.matchAll(/<option value="(\w+)"/g)].map((m) => m[1]), ['k1', 'k2', 'k3']);
});

test('a command with one method shows no choice', () => {
  assert.equal(methodRow(manifest, {rotaryAxes:[]}, 'k5'), '');
  assert.equal(methodRow(manifest, {rotaryAxes:[]}, 'unknown'), '');
});
