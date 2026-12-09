import test from 'node:test';
import assert from 'node:assert/strict';
import { feedTable, inFeedTable, readFeed } from '../ui/feedtable.js';

const fields = [
  {key:'rpm', label:'Spindle', unit:'rpm', type:'number', table:'feeds', editable:true},
  {key:'feed', label:'Cutting', unit:'mm/min', type:'number', table:'feeds', editable:true},
  {key:'plunge', label:'Plunge / ramp', unit:'mm/min', type:'number', table:'feeds', editable:true},
  {key:'stepover', label:'Stepover', unit:'mm', type:'number'},
];

test('only the fields the server puts in the table are rows, in its order', () => {
  const rows = fields.filter(inFeedTable);
  const html = feedTable(rows, {}, {scope:'op1'});
  assert.deepEqual([...html.matchAll(/data-field="([^"]+)"/g)].map((m) => m[1]), ['rpm', 'feed', 'plunge']);
  assert.doesNotMatch(html, /Stepover/);
  assert.equal(feedTable([], {}), '');
});

test('a row is label, right-aligned number, unit outside the box, then auto or a reset', () => {
  const values = {
    rpm:{value:12000, source:'calc', unit:'rpm'},
    feed:{value:900, source:'override', calc:1450.25},
  };
  const html = feedTable(fields.filter(inFeedTable), values, {scope:'op1'});
  const rpm = html.split('<div class="frow')[1];
  assert.match(rpm, /<label[^>]*>Spindle<\/label>\s*<input[^>]*value="12000"/);
  assert.match(rpm, /<\/span><span class="fchip">auto<\/span>/);
  assert.match(rpm, /<span class="u">rpm<\/span>/);
  const feed = html.split('<div class="frow')[2];
  assert.match(feed, /^ set/);
  assert.match(feed, /placeholder="1450\.3"/);
  assert.match(feed, /<button class="fchip set" data-reset="feed"/);
  // No helper or unit text inside the box.
  assert.doesNotMatch(html, /<input[^>]*>[^<]*%/);
});

test('a bad value says why under its row', () => {
  const html = feedTable(fields.slice(1, 2), {feed:{value:-1, source:'override', valid:false, message:'Feed must be positive.'}});
  assert.match(html, /frow set invalid/);
  assert.match(html, /<div class="msg">Feed must be positive\.<\/div>/);
});

test('a typed share becomes mm/min: of cutting for ramp and plunge, else of its own automatic value', () => {
  const params = {feed:{value:4000, source:'override', calc:5000}, rpm:{value:10000, source:'calc'}, plunge:{value:700, source:'calc'}};
  const box = (value) => ({value, type:'text', dataset:{}});
  const ramp = {key:'ramp', type:'number', table:'feeds', shareOf:'feed'};
  assert.equal(readFeed(ramp, box('50%'), params), 2000);
  assert.equal(readFeed(ramp, box(' 12,5 % '), params), 500);
  assert.equal(readFeed({key:'feed', type:'number', table:'feeds'}, box('90%'), params), 4500);
  assert.equal(readFeed({key:'rpm', type:'number', table:'feeds'}, box('80%'), params), 8000);
  // Plain numbers and blanks read as before.
  assert.equal(readFeed(ramp, box('650'), params), 650);
  assert.deepEqual(readFeed(ramp, box(''), params), {source:'calc'});
  // Nothing to take a share of: left as typed, so the server says why.
  assert.equal(readFeed(ramp, box('50%'), {}), '50%');
});
