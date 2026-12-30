import assert from 'node:assert/strict';
import test from 'node:test';
import { displayBound, stockAnswer, stockVerdict } from '../src/lib/stockCheck.ts';

test('a result must match the job, setup, state, cursor and check generation', () => {
  const scope = {job:'base', rev:7, state:'run-1', setup:'top', cursor:{source:'planned', index:20, progress:1}};
  const result = {verdict:'material', presence:'material', witness:{min:[1,2,3], max:[1,2,3], local:[1,2,3]}};
  const region = {kind:'region', min:[0,0,3], max:[2,4,3]};
  const reply = {...scope, query:region, generation:1, result};
  assert.equal(stockAnswer(scope, region, 1, reply), result);
  for (const change of [
    {job:'preview'}, {state:'same revision sibling'}, {setup:'side'}, {rev:8}, {generation:2},
    {cursor:{source:'planned', index:21, progress:0}},
    {cursor:{source:'decodedEnd', program:'post-a'}},
    {query:{...region, max:[2,4.00000001,3]}},
    {query:{...region, min:[0,0,3.00000001]}},
  ]) {
    assert.throws(() => stockAnswer(scope, region, 1, {...reply, ...change}), /another stock source/);
  }
  const post = {...scope, cursor:{source:'decodedEnd', program:'post-a'}};
  assert.throws(() => stockAnswer(post, region, 1, {...post, query:region, generation:1, result,
    cursor:{source:'decodedEnd', program:'post-b'}}), /another stock source/);
  for (const witness of [null, {min:[1,2,3],max:[1,2,3],local:[2.01,2,3]}, {min:[1,2,3],max:[0,2,3],local:[1,2,3]}]) {
    assert.throws(() => stockAnswer(scope, region, 1, {...reply, result:{...result,witness}}), /incomplete/);
  }
});

test('the inspector keeps the measured verdict even on a rounded or open-ended interval', () => {
  const request = {kind:'peak', face:1, allowance:0, limit:.01};
  assert.equal(stockVerdict(request, {verdict:'withinLimit', interval:{low:0,high:.01}}), 'Peak within limit');
  assert.equal(stockVerdict(request, {verdict:'aboveLimit', interval:{low:.01000001,high:.02}}), 'Peak above limit');
  assert.equal(stockVerdict(request, {verdict:'unknown', interval:{low:0,high:0}}), 'Peak unresolved');
  assert.equal(stockVerdict({kind:'normal'}, {verdict:'unattached', interval:null}), 'No attachment at the pick');
  assert.equal(stockVerdict({kind:'normal'}, {verdict:'openEnded', interval:{low:.2,high:.25}}), 'Open-ended attachment check');
  assert.ok(Number(displayBound(.123456789, 'lower')) <= .123456789);
  assert.ok(Number(displayBound(.123456789, 'upper')) >= .123456789);
});
