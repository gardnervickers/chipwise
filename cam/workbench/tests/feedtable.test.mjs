import test from 'node:test';
import assert from 'node:assert/strict';
import { readFeed } from '../src/lib/values.ts';

const fields = [
  {key:'rpm', label:'Spindle', unit:'rpm', type:'number', table:'feeds', editable:true},
  {key:'feed', label:'Cutting', unit:'mm/min', type:'number', table:'feeds', editable:true},
  {key:'plunge', label:'Plunge / ramp', unit:'mm/min', type:'number', table:'feeds', editable:true},
  {key:'stepover', label:'Stepover', unit:'mm', type:'number'},
];

test('a typed share becomes mm/min: of cutting for ramp and plunge, else of its own automatic value', () => {
  const params = {feed:{value:4000, source:'override', calc:5000}, rpm:{value:10000, source:'calc'}, plunge:{value:700, source:'calc'}};
  const box = (value) => value;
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
