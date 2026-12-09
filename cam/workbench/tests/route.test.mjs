// The Setup stage: steps from the manifest, fields routed to the entity that
// owns them, and zero as the one gate on a setup's toolpaths.
import assert from 'node:assert/strict';
import test from 'node:test';

import { Manifest } from '../contracts/manifest.js';
import { buildDocument } from '../contracts/document.js';
import { axisBody, describeAxis, describeZero, firstUnzeroed, routeOf, setupChips, gateStep, routeHtml, stepCard, stepSummary, zeroBody, zeroOf } from '../ui/route.js';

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

test('the suggestion is said in the words of the zero fields, on the setup\'s own offset', () => {
  assert.equal(describeZero(manifest, suggested('G55'), 'G55'), 'Top of stock, min and min of the stock, on G55');
  assert.deepEqual(zeroBody({...job.setups[1], wcs:'G56'}).wcs, 'G56');
});

test('a zero set at a model point, such as a rotary centreline, is suggested as it is', () => {
  const kept = {origin:{custom:[0, 0, 0], ref:'stock'}, wcs:'G54'};
  assert.equal(describeZero(manifest, kept, 'G54'), 'The zero this job already uses, at model X0 Y0 Z0, on G54');
  assert.deepEqual(zeroBody({wcs:'G54', zero:{set:false, suggested:kept}}).origin, kept.origin);
});

test('each step reads as one line', () => {
  const [part, stock, zero] = manifest.setupRoute;
  assert.equal(stepSummary(manifest, doc, job, 'top', part), 'mold.step');
  assert.equal(stepSummary(manifest, doc, job, 'top', stock), '2 mm');
  assert.equal(stepSummary(manifest, doc, job, 'top', zero), 'Top of stock · G54');
  assert.equal(stepSummary(manifest, doc, job, 'bottom', zero), 'Not set yet');
});

test('the route lists the steps, marks what needs doing and says what unlocks', () => {
  const html = routeHtml({manifest, doc, job, setupId:'bottom', open:'stock'});
  assert.match(html, /Setup 2 · Bottom/);
  assert.match(html, /class="step open" data-step="stock"/);
  assert.match(html, /class="step needs" data-step="zero"/);
  assert.match(html, /data-route-setup="top"/);
  assert.match(html, /data-stage="toolpaths">Toolpaths</);
});

test('a step card routes each field to the entity that owns it', () => {
  const card = stepCard({manifest, doc, job, setupId:'bottom', step:'zero'});
  assert.equal(card.title, 'Zero');
  assert.equal(card.count, 'step 3 of 3');
  assert.deepEqual(card.fields.map(({key, entity}) => [key, entity.type]), [['setup:bottom|originZ', 'setup'], ['setup:bottom|wcs', 'setup']]);
  assert.equal(card.fields[0].field.write.path, 'origin.z');
  assert.match(card.html, /Use the suggested zero/);
  assert.match(card.html, /Set this zero · Toolpaths →/);
  const stock = stepCard({manifest, doc, job, setupId:'bottom', step:'stock'});
  assert.deepEqual(stock.fields.map(({entity}) => entity.type), ['stock']);
  assert.match(stock.html, /data-step-go="zero"/);
  assert.match(stepCard({manifest, doc, job, setupId:'top', step:'part'}).html, /mold\.step · 31 features found/);
});

test('a value typed but not yet planned shows as typed', () => {
  const shown = (pending) => stepCard({manifest, doc, job, setupId:'bottom', step:'zero', pending}).html.match(/value="(G5\d)" selected/)?.[1];
  const planned = shown(new Map());
  const typed = planned === 'G55' ? 'G54' : 'G55';
  assert.equal(shown(new Map([['setup:bottom|wcs', {value:typed, done:false}]])), typed);
});

test('a rotary axis step shows only for a setup that carries an axis, picked from the part', () => {
  const rotary = new Manifest({...manifest.data,
    setupRoute:[...manifest.setupRoute.slice(0, 2), {id:'rotary', label:'Rotary axis', needs:'rotaryAxis'}, manifest.setupRoute[2]],
    entityKinds:{...manifest.data.entityKinds, setup:{...manifest.data.entityKinds.setup, fields:[...manifest.data.entityKinds.setup.fields,
      {key:'rotaryAxis', label:'Rotary axis', type:'axis', widget:'axis', read:'rotaryAxis', write:{route:'command', action:'setupSettings', path:'rotaryAxis'},
        editable:true, step:'rotary', needs:'rotaryAxis'}]}}});
  const axis = {point:[0, 0, 10], direction:[1, 0, 0], source:'suggested', suggestedFrom:'bar'};
  const turned = {...job, setups:[{...job.setups[0], rotaryAxis:axis}, job.setups[1]]};
  const d = buildDocument(rotary, turned);
  assert.deepEqual(routeOf(rotary, turned.setups[0]).map((s) => s.id), ['part', 'stock', 'rotary', 'zero']);
  assert.deepEqual(routeOf(rotary, turned.setups[1]).map((s) => s.id), ['part', 'stock', 'zero']);
  assert.match(routeHtml({manifest:rotary, doc:d, job:turned, setupId:'top', open:null}), /Rotary axis<\/b><small>The bar stock&#39;s axis, along X/);
  assert.doesNotMatch(routeHtml({manifest:rotary, doc:d, job:turned, setupId:'bottom', open:null}), /Rotary axis/);
  const card = stepCard({manifest:rotary, doc:d, job:turned, setupId:'top', step:'rotary', picking:true});
  assert.equal(card.count, 'step 3 of 4');
  assert.match(card.html, /data-axis-pick="top" aria-pressed="true"/);
  assert.doesNotMatch(card.html, /data-axis-reset/);
  assert.equal(describeAxis({direction:[0, 0.6, 0.8], source:'set', face:'face-12'}), 'From a round face, at an angle');
  // A suggestion that is not the bar's own waits to be set, and says so.
  const waiting = {...turned, setups:[{...turned.setups[0], rotaryAxis:{...axis, suggestedFrom:'cylinder', face:'face-4', zeroOnAxis:false}}, turned.setups[1]]};
  const wd = buildDocument(rotary, waiting);
  assert.match(routeHtml({manifest:rotary, doc:wd, job:waiting, setupId:'top', open:null}), /class="step needs" data-step="rotary"/);
  const wcard = stepCard({manifest:rotary, doc:wd, job:waiting, setupId:'top', step:'rotary'});
  assert.match(wcard.html, /not used until you set it[\s\S]*data-axis-use="top"/);
  assert.deepEqual(axisBody(waiting.setups[0].rotaryAxis), {face:'face-4'});
  assert.deepEqual(axisBody({point:[0, 0, 1], direction:[1, 0, 0]}), {point:[0, 0, 1], direction:[1, 0, 0]});
  // On a bar the zero sits on the axis: the Zero step says so.
  const onAxis = {...turned, setups:[{...turned.setups[0], zero:{set:false, suggested:suggested('G54')},
    rotaryAxis:{...axis, zeroOnAxis:true, zeroNote:'The work zero sits on this axis.'}}, turned.setups[1]]};
  assert.match(stepCard({manifest:rotary, doc:buildDocument(rotary, onAxis), job:onAxis, setupId:'top', step:'zero'}).html, /The work zero sits on this axis/);
});

test('each setup shows its steps as chips over its toolpaths, an unset zero as an error', () => {
  const unset = setupChips({manifest, doc, job, setupId:'bottom'});
  assert.match(unset, /class="schip err" data-route-step="bottom" data-step-id="zero"[^>]*>Zero not set</);
  assert.match(unset, /data-step-id="stock" title="Stock: 2 mm">Stock</);
  assert.doesNotMatch(setupChips({manifest, doc, job, setupId:'top'}), /err/);
});
