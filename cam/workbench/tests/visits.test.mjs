// A 3+2 roughing reads as its angles, not as one tool direction.
import assert from 'node:assert/strict';
import test from 'node:test';

import { visitLine } from '../src/lib/visits.ts';

const visits = [0, 90, 180, 270].map((a, i) => ({id:`v${i}`, orientation:{kind:'rotary', a}, rotaryIndex:{A:a}}));

test('automatic angles read as the visits the plan chose', () => {
  assert.equal(visitLine({params:{orientations:{value:'auto', source:'override'}}, readouts:{visits}}), 'Automatic: A0 A90 A180 A270');
  assert.equal(visitLine({params:{orientations:'auto'}, readouts:{}}), 'Automatic: chosen when planned');
});

test('picked angles read in cutting order, before and after planning', () => {
  assert.equal(visitLine({params:{orientations:[{kind:'rotary', a:0}, {kind:'rotary', a:180}]}}), 'A0 A180');
  assert.equal(visitLine({params:{}, readouts:{visits:visits.slice(0, 2)}}), 'A0 A90');
});

test('a toolpath with one direction has no angle line', () => {
  assert.equal(visitLine({params:{}, readouts:{rotaryIndex:{A:0}}}), null);
  assert.equal(visitLine({params:{}, readouts:{visits:visits.slice(0, 1)}}), null);
});
