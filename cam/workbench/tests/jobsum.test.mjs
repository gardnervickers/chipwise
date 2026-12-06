import test from 'node:test';
import assert from 'node:assert/strict';
import { h } from '../format.js';
import { jobControlsHtml, jobSummary, summaryHtml } from '../ui/jobsum.js';
import { Manifest } from '../contracts/manifest.js';

test('tools and changes count the toolpaths that run, in order, across setups', () => {
  const job = {setups:[
    {id:'s1', ops:[{toolNumber:1}, {toolNumber:1}, {toolNumber:4}, {toolNumber:2, enabled:false}]},
    {id:'s2', ops:[{toolNumber:4}, {toolNumber:1}, {}]},
  ]};
  const sum = jobSummary({manifest:{}, job});
  assert.equal(sum.tools, 2);
  assert.equal(sum.changes, 2);
  assert.equal(sum.unmachined, 0);
  assert.equal(summaryHtml(sum, h), '<span>2 tools · 2 changes</span>');
});

test('once timed, changes are the ones the job clock charges for', () => {
  const job = {setups:[{id:'s1', ops:[{toolNumber:1, timeBreakdown:{toolChange:8}}, {toolNumber:4, timeBreakdown:{toolChange:8}}, {toolNumber:4, timeBreakdown:{toolChange:0}}]}]};
  assert.equal(jobSummary({manifest:{}, job}).changes, 2);
});

test('features no toolpath cuts read as one amber count that opens the setup', () => {
  const html = summaryHtml({tools:1, changes:0, unmachined:3, open:[{setup:'s2', n:3}]}, h);
  assert.match(html, /1 tool · 0 changes/);
  assert.match(html, /<button class="left" data-unmachined="s2">3 not machined yet<\/button>/);
  assert.equal(summaryHtml({tools:0, changes:0, unmachined:0, open:[]}, h), '');
});

test('the job line shows the job entity choices with the current one pressed', () => {
  const manifest = new Manifest({entityKinds:{job:{label:'Job', fields:[
    {key:'k', label:'Feeds', read:'prefs.k', default:'b', editable:true, choices:[{value:'a', label:'A'}, {value:'b', label:'B'}]},
  ]}}});
  const fresh = jobControlsHtml(manifest, {prefs:{}}, h);
  assert.match(fresh, /aria-label="Feeds"><span>Feeds<\/span>/);
  assert.match(fresh, /class="on" aria-pressed="true" data-job-field="k" data-value="b">B</);
  const set = jobControlsHtml(manifest, {prefs:{k:'a'}}, h);
  assert.match(set, /class="on" aria-pressed="true" data-job-field="k" data-value="a">A</);
  assert.match(summaryHtml({tools:1, changes:0, unmachined:0, open:[]}, h, set), /1 tool · 0 changes<\/span><span class="seg"/);
  assert.equal(jobControlsHtml(new Manifest({}), {}, h), '');
});
