// The add-toolpath picker: the manifest's commands, each opening to its
// methods, with search, fit counts and experimental marks.
import assert from 'node:assert/strict';
import test from 'node:test';

import { Manifest } from '../contracts/manifest.js';
import { adderHtml, adderModel, fitWords, kindCardHtml, machineNeed, opIsExperimental, suggestionHtml, suggestionSkipped } from '../ui/adder.js';

const targets = (featureKinds) => ({featureKinds, faces:[], edges:[]});
const manifest = new Manifest({
  toolpathStages: [{id:'first', label:'Clear stock', note:'run first'}, {id:'second', label:'Holes', note:''}],
  commands: [
    {id:'c1', label:'Clear material', search:['rough', 'clear'], methods:[
      {id:'m1', label:'Clear', kind:'k1', search:['hsm'], available:true},
      {id:'m2', label:'Clear (new planner)', kind:'k2', search:['wave'], available:true},
      {id:'m0', label:'Not built', kind:null, search:['nothing'], available:false},
    ]},
    {id:'c2', label:'Machine holes', search:['hole', 'drill'], methods:[
      {id:'m3', label:'Helical bore', kind:'k3', search:['bore', 'helical'], available:true},
      {id:'m4', label:'Peck drill', kind:'k4', search:['peck', 'deep'], available:true},
    ]},
    {id:'c3', label:'Trace', search:['engrave'], methods:[{id:'m5', label:'Planar', kind:null, search:[], available:false}]},
    {id:'c4', label:'Wrap', search:['wrap'], methods:[{id:'m6', label:'Wrapped', kind:'k6', search:[], available:true}]},
  ],
  toolpathKinds: [
    {id:'k1', name:'Clear', command:'c1', method:'m1', schema:{targets:targets(['f1'])}, picker:{stage:'first', summary:'Pockets and bosses.', glyph:'trochoid', maturity:'stable', keywords:'rough hsm'}},
    {id:'k2', name:'Clear (new)', command:'c1', method:'m2', schema:{targets:targets(['f1'])}, picker:{stage:'first', name:'Clear (new planner)', summary:'Same jobs.', glyph:'trochoid', maturity:'experimental'}},
    {id:'k3', name:'Bore', command:'c2', method:'m3', schema:{targets:targets(['f2'])}, picker:{stage:'second', summary:'Holes bigger than the tool.', goodFor:'Large holes', glyph:'helix', maturity:'stable'}},
    {id:'k4', name:'Peck', command:'c2', method:'m4', schema:{targets:targets([])}, picker:{stage:'second', summary:'Deep holes.', glyph:'drill', maturity:'stable'}},
    {id:'k6', name:'Wrapped', command:'c4', method:'m6', schema:{targets:targets([]), app_supported:[{chart:'cylinder', axis:'fixed', machine:'xyza-table'}]}, picker:{stage:'second', summary:'On a cylinder.', glyph:'wrap', maturity:'stable'}},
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
const model = (args = {}) => adderModel({manifest, job, setup, features, ...args});
const listed = (args) => model(args).commands.map((c) => [c.command.id, c.shown.map((r) => r.kind.id)]);

test('the picker lists the commands, each adding the method that fits the most', () => {
  const {commands} = model();
  // A command with no method that has a planner is left out; one this
  // machine can't run stays, off, saying why.
  assert.deepEqual(commands.map((c) => c.command.id), ['c1', 'c2', 'c4']);
  assert.deepEqual(commands.map((c) => c.best.kind.id), ['k1', 'k3', 'k6']);
  assert.deepEqual(commands.map((c) => c.shown.length), [0, 0, 0]);
  assert.equal(commands[2].best.available, false);
  assert.match(adderHtml({manifest, job, setup, features}), /data-add-kind="k6" disabled title="Needs a 4-axis machine."/);
  // A method with no planner is never a row.
  assert.deepEqual(commands[0].rows.map((r) => r.kind.id), ['k1', 'k2']);
});

test('fit counts come from the features nothing cuts yet', () => {
  const {fits} = model();
  assert.equal(fitWords(manifest, fits.get('k1')), '2 pockets');
  assert.equal(fitWords(manifest, fits.get('k3')), '1 hole');
  const cut = {setups:[{id:'s1', ops:[{id:'o', kind:'k1', status:'generated', targets:{features:['p1']}}]}]};
  assert.equal(fitWords(manifest, adderModel({manifest, job:cut, setup:cut.setups[0], features}).fits.get('k1')), '1 pocket');
  // Only a toolpath in the program cuts what it targets: one that failed or
  // is switched off leaves its features open.
  for (const op of [{status:'refused'}, {status:'blocked'}, {status:'generated', enabled:false}]) {
    const failed = {setups:[{id:'s1', ops:[{id:'o', kind:'k1', targets:{features:['p1']}, ...op}]}]};
    assert.equal(fitWords(manifest, adderModel({manifest, job:failed, setup:failed.setups[0], features}).fits.get('k1')), '2 pockets', JSON.stringify(op));
  }
});

test('a search names a command, or opens the methods it names under their command', () => {
  assert.deepEqual(listed({filter:'rough'}), [['c1', []]]);
  assert.deepEqual(listed({filter:'peck'}), [['c2', ['k4']]]);
  assert.deepEqual(listed({filter:'peck drill'}), [['c2', ['k4']]]);
  assert.deepEqual(listed({filter:'bigger than'}), [['c2', ['k3']]]);
  assert.deepEqual(listed({filter:'nothing'}), []);
  assert.deepEqual(listed({view:'fits'}).map(([id]) => id), ['c1', 'c2']);
  assert.deepEqual(model({lab:false}).commands[0].rows.map((r) => r.kind.id), ['k1']);
  assert.equal(model({lab:false}).hiddenLab, 1);
});

test('an opened command, or the one a toolpath being changed belongs to, shows its methods', () => {
  assert.deepEqual(listed({open:new Set(['c2'])}), [['c1', []], ['c2', ['k3', 'k4']], ['c4', []]]);
  assert.deepEqual(listed({current:'k2'}), [['c1', ['k1', 'k2']], ['c2', []], ['c4', []]]);
  const html = adderHtml({manifest, job, setup, features, current:'k2'});
  assert.match(html, /kindrow method exp current" data-kind-card="k2"/);
  assert.doesNotMatch(html, /data-add-fits/);
});

test('experimental methods carry the mark in the list and on their card', () => {
  const html = adderHtml({manifest, job, setup, features, open:new Set(['c1'])});
  assert.match(html, /kindrow method exp" data-kind-card="k2"/);
  assert.equal((html.match(/class="labmark"/g) ?? []).length, 1);
  assert.match(html, /Clear \(new planner\)/);
  assert.match(html, /<b>Clear material<\/b><small>Clear · Clear \(new planner\)<\/small>/);
  assert.match(html, /data-add-kind="k1" data-add-fits="p1 p2"/);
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
  const { axisModes } = await import('../ui/adder.js');
  const flat = {schema:{app_supported:[{chart:'plane', axis:'fixed', machine:'xyz'}, {chart:'tilted', axis:'fixed', machine:'xyza-table'}]}};
  const wrap = {schema:{app_supported:[{chart:'cylinder', axis:'fixed', machine:'xyza-table'}, {chart:'cylinder', axis:'fixed', machine:'xyzac-table-table'}]}};
  assert.deepEqual(axisModes(flat).map((m) => m.tag), ['3', '3+2']);
  assert.deepEqual(axisModes(wrap).map((m) => m.tag), ['4']);
  assert.equal(machineNeed(flat, []), null);
  assert.equal(machineNeed(wrap, []), 'Needs a 4-axis machine.');
  assert.equal(machineNeed(wrap, ['A']), null);
  assert.equal(machineNeed(wrap, ['A', 'C']), null);
});

test('adding offers the setup a suggested set, switching a kind does not', () => {
  assert.match(adderHtml({manifest, job, setup, features, suggest:true}), /data-add-suggest/);
  assert.doesNotMatch(adderHtml({manifest, job, setup, features, current:'k2'}), /data-add-suggest/);
});

test('the suggested set lists each toolpath ticked and adds the ticked ones', () => {
  const rows = [{id: 'a', label: 'Face stock', why: '1 face'}, {id: 'b', label: 'Rough stock', why: ''}];
  const html = suggestionHtml({rows, off: new Set(['b'])});
  assert.match(html, /data-sug-id="a" checked/);
  assert.doesNotMatch(html, /data-sug-id="b" checked/);
  assert.match(html, /Add 1 toolpath</);
  assert.match(suggestionHtml({rows, off: new Set(['a', 'b'])}), /data-sug-add disabled/);
  assert.match(suggestionHtml({rows: null}), /Finding/);
});

test('the search narrows the suggested set, and only what it shows is added', () => {
  const rows = [{id: 'a', label: 'Face stock', why: ''}, {id: 'b', label: 'Spot drill 1 hole', why: ''}, {id: 'c', label: 'Mill modeled chamfers Z-1', why: ''}];
  const html = suggestionHtml({rows, off: new Set()}, 'hole');
  assert.match(html, /data-sug-id="b"/);
  assert.doesNotMatch(html, /data-sug-id="a"|data-sug-id="c"/);
  assert.match(html, /Add 1 toolpath</);
  assert.deepEqual(suggestionSkipped(rows, new Set(['c']), 'stock'), ['b', 'c']);
  assert.deepEqual(suggestionSkipped(rows, new Set(), ''), []);
  assert.match(suggestionHtml({rows, off: new Set()}, 'thread'), /No suggested toolpath matches/);
});

test("a tapping kind is off on a machine that doesn't tap rigidly, with one reason", () => {
  const tapping = {schema:{taps:true}};
  assert.equal(machineNeed(tapping, [], false), "This machine doesn't tap rigidly.");
  assert.equal(machineNeed(tapping, [], true), null);
  assert.equal(machineNeed({schema:{taps:false}}, [], false), null);
});
