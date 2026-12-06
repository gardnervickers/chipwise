import test from 'node:test';
import assert from 'node:assert/strict';
import { feedTable, inFeedTable } from '../ui/feedtable.js';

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

test('a row is label, right-aligned number, unit outside the box, then Auto or Set', () => {
  const values = {
    rpm:{value:12000, source:'calc', unit:'rpm'},
    feed:{value:900, source:'override', calc:1450.25},
  };
  const html = feedTable(fields.filter(inFeedTable), values, {scope:'op1'});
  const rpm = html.split('<div class="frow')[1];
  assert.match(rpm, /<label[^>]*>Spindle<\/label>\s*<input[^>]*value="12000"/);
  assert.match(rpm, /<\/span><span class="fchip">Auto<\/span>/);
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
