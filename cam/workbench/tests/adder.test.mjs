// The add-toolpath picker: grouped by the manifest's stages, filtered by
// what toolpaths are for, with fit counts and experimental marks.
import assert from 'node:assert/strict';
import test from 'node:test';

import { Manifest } from '../contracts/manifest.js';
import { adderHtml, adderModel, fitWords, kindCardHtml, opIsExperimental } from '../ui/adder.js';

const targets = (featureKinds) => ({featureKinds, faces:[], edges:[]});
const manifest = new Manifest({
  toolpathStages: [{id:'first', label:'Clear stock', note:'run first'}, {id:'second', label:'Holes', note:''}],
  toolpathKinds: [
    {id:'k1', name:'Clear', schema:{targets:targets(['f1'])}, picker:{stage:'first', summary:'Pockets and bosses.', glyph:'trochoid', maturity:'stable', keywords:'rough hsm'}},
    {id:'k2', name:'Clear (new)', schema:{targets:targets(['f1'])}, picker:{stage:'first', name:'Clear (new planner)', summary:'Same jobs.', glyph:'trochoid', maturity:'experimental'}},
    {id:'k3', name:'Bore', schema:{targets:targets(['f2'])}, picker:{stage:'second', summary:'Holes bigger than the tool.', goodFor:'Large holes', glyph:'helix', maturity:'stable'}},
    {id:'k4', name:'Odd one', schema:{targets:targets([])}},
  ],
  featureKinds: [
    {id:'f1', label:'Pocket', plural:'pockets', dimensions:'{depth} deep', address:'features', generic:false},
    {id:'f2', label:'Hole', plural:'holes', dimensions:'Ø{dia}', address:'features', generic:false},
  ],
});
const job = {setups:[{id:'s1', ops:[]}]};
const setup = job.setups[0];
const features = [
  {id:'p1', kind:'f1', faces:['a'], depth:5}, {id:'p2', kind:'f1', faces:['b'], depth:5},
  {id:'h1', kind:'f2', faces:['c'], dia:6},
];

test('kinds group by stage in manifest order, unknown stages last', () => {
  const {groups} = adderModel({manifest, job, setup, features});
  assert.deepEqual(groups.map((g) => [g.stage.label, g.rows.map((r) => r.kind.id)]),
    [['Clear stock', ['k1', 'k2']], ['Holes', ['k3']], ['Other', ['k4']]]);
});

test('fit counts come from the features nothing cuts yet', () => {
  const {fits} = adderModel({manifest, job, setup, features});
  assert.equal(fitWords(manifest, fits.get('k1')), '2 pockets');
  assert.equal(fitWords(manifest, fits.get('k3')), '1 hole');
  const cut = {setups:[{id:'s1', ops:[{id:'o', kind:'k1', targets:{features:['p1']}}]}]};
  assert.equal(fitWords(manifest, adderModel({manifest, job:cut, setup:cut.setups[0], features}).fits.get('k1')), '1 pocket');
});

test('the filter matches what a toolpath is for, and views narrow the list', () => {
  const ids = (args) => adderModel({manifest, job, setup, features, ...args}).groups.flatMap((g) => g.rows.map((r) => r.kind.id));
  assert.deepEqual(ids({filter:'hsm'}), ['k1']);
  assert.deepEqual(ids({filter:'bigger than'}), ['k3']);
  assert.deepEqual(ids({view:'fits'}), ['k1', 'k2', 'k3']);
  assert.deepEqual(ids({lab:false}), ['k1', 'k3', 'k4']);
  assert.equal(adderModel({manifest, job, setup, features, lab:false}).hiddenLab, 1);
});

test('experimental toolpaths carry the mark in the list and on their card', () => {
  const html = adderHtml({manifest, job, setup, features});
  assert.match(html, /kindrow exp" data-kind-card="k2"/);
  assert.equal((html.match(/class="labmark"/g) ?? []).length, 1);
  assert.match(html, /Clear \(new planner\)/);
  assert.match(html, /data-add-fits="p1 p2"/);
  assert.match(kindCardHtml(manifest, manifest.kind('k2')), /may change between builds/);
  assert.doesNotMatch(kindCardHtml(manifest, manifest.kind('k3'), [features[2]]), /may change between builds/);
});

test('a fit chip leads with the feature kind fewest toolpaths cut', () => {
  const rank = new Map([['f1', 2], ['f2', 9]]);
  const fit = [features[2], {id:'h2', kind:'f2'}, {id:'h3', kind:'f2'}, features[0]];
  assert.equal(fitWords(manifest, fit, rank), '1 pocket +3');
  assert.equal(fitWords(manifest, fit), '3 holes +1');
});

test('a toolpath an experimental preset added is experimental in the job', () => {
  const m = new Manifest({toolpathKinds:[
    {id:'base', name:'Rough'},
    {id:'preset', name:'Rough (new)', create:{kind:'base', params:{strategy:'new'}}, picker:{maturity:'experimental'}},
  ]});
  assert.equal(opIsExperimental(m, {kind:'base', params:{strategy:{value:'new', source:'override'}}}), true);
  assert.equal(opIsExperimental(m, {kind:'base', params:{strategy:'new'}}), true);
  assert.equal(opIsExperimental(m, {kind:'base', params:{strategy:{value:'old'}}}), false);
  assert.equal(opIsExperimental(m, {kind:'preset'}), true);
});

test('the experimental setting chosen inside another kind counts too', () => {
  const m = new Manifest({toolpathKinds:[
    {id:'other', name:'Pocket'},
    {id:'preset', name:'Rough (new)', create:{kind:'base', params:{strategy:'new'}}, picker:{maturity:'experimental'}},
  ]});
  assert.equal(opIsExperimental(m, {kind:'other', params:{strategy:{value:'new'}}}), true);
  assert.equal(opIsExperimental(m, {kind:'other', params:{}}), false);
});

test('axis tags come from the cells the app plans, and the machine gates them', async () => {
  const { axisModes, machineNeed } = await import('../ui/adder.js');
  const flat = {schema:{app_supported:[{chart:'plane', axis:'fixed', machine:'xyz'}, {chart:'tilted', axis:'fixed', machine:'xyza-table'}]}};
  const wrap = {schema:{app_supported:[{chart:'cylinder', axis:'fixed', machine:'xyza-table'}, {chart:'cylinder', axis:'fixed', machine:'xyzac-table-table'}]}};
  assert.deepEqual(axisModes(flat).map((m) => m.tag), ['3', '3+2']);
  assert.deepEqual(axisModes(wrap).map((m) => m.tag), ['4']);
  assert.equal(machineNeed(flat, []), null);
  assert.equal(machineNeed(wrap, []), 'Needs a 4-axis machine.');
  assert.equal(machineNeed(wrap, ['A']), null);
  assert.equal(machineNeed(wrap, ['A', 'C']), null);
});
