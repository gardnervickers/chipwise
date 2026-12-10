// The Setup stage: steps from the manifest, fields routed to the entity that
// owns them, and zero as the one gate on a setup's toolpaths.
import assert from 'node:assert/strict';
import test from 'node:test';

import { Manifest } from '../contracts/manifest.js';
import { buildDocument } from '../contracts/document.js';
import { axisBody, describeAxis, firstUnzeroed, routeOf, gateStep, zeroBody, zeroOf } from '../contracts/route.js';

const manifest = new Manifest({
  toolpathKinds:[], featureKinds:[],
  setupRoute:[
    {id:'part', label:'Part', shows:'file'},
    {id:'stock', label:'Stock'},
    {id:'zero', label:'Zero', gate:true},
  ],
  entityKinds:{
    stock:{label:'Stock', fields:[{key:'sides', label:'Sides', type:'number', unit:'mm', read:'stock.sides', write:{route:'settings', path:'stock.sides'}, editable:true, step:'stock'}]},
    machine:{label:'Machine', fields:[]},
    fixture:{label:'Workholding', fields:[]},
    setup:{label:'Setup', fields:[
      {key:'originZ', label:'Z zero', type:'choice', read:'origin.z', write:{route:'command', action:'setupSettings', path:'origin.z'}, editable:true, step:'zero',
        choices:[{value:'stockTop', label:'Top of stock'}, {value:'bottom', label:'Bottom'}]},
      {key:'wcs', label:'Work offset', type:'choice', read:'wcs', write:{route:'command', action:'setupSettings', path:'wcs'}, editable:true, step:'zero',
        choices:[{value:'G54', label:'G54'}, {value:'G55', label:'G55'}]},
    ]},
  },
});

const suggested = (wcs) => ({origin:{x:'min', y:'min', z:'stockTop', ref:'stock'}, wcs});
const job = {file:{name:'mold.step', featureCount:31}, settings:{stock:{sides:2}}, setups:[
  {id:'top', name:'Top', wcs:'G54', origin:{z:'stockTop'}, ops:[], zero:{set:true, suggested:suggested('G54')}},
  {id:'bottom', name:'Bottom', wcs:'G55', origin:{z:'stockTop'}, ops:[], zero:{set:false, suggested:suggested('G55')}},
]};
const doc = buildDocument(manifest, job);

test('zero is the gate, and the first setup without one is where the job starts', () => {
  assert.equal(gateStep(manifest), 'zero');
  assert.equal(zeroOf(job.setups[0]).set, true);
  assert.equal(firstUnzeroed(job).id, 'bottom');
  assert.equal(firstUnzeroed({setups:[job.setups[0]]}), null);
});

test('accepting the suggestion sets the zero in one command body', () => {
  assert.deepEqual(zeroBody(job.setups[1]), {origin:{x:'min', y:'min', z:'stockTop', ref:'stock'}, wcs:'G55'});
});

