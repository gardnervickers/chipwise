import assert from 'node:assert/strict';
import test from 'node:test';
import { insertAfter } from '../placement.js';

const job = {setups:[
  {id:'top',ops:[{id:'face',kind:'facing'},{id:'rough',kind:'adaptive'},{id:'floor',kind:'flatFinish'},{id:'drill',kind:'drill'},{id:'edges',kind:'chamfer'}]},
  {id:'bottom',ops:[{id:'b-face',kind:'facing'}]},
]};

test('a new operation follows the selected operation in its setup', () => {
  assert.equal(insertAfter(job,'top','pocket','floor'),'floor');
  assert.equal(insertAfter(job,'top','chamfer','face'),'face');
});

test('without a selection in the setup, roughing follows the last roughing and the rest goes last', () => {
  assert.equal(insertAfter(job,'top','adaptive',null),'rough');
  assert.equal(insertAfter(job,'top','pocket','b-face'),'rough');
  assert.equal(insertAfter(job,'top','chamfer',null),undefined);
  assert.equal(insertAfter(job,'bottom','adaptive','missing'),'b-face');
  assert.equal(insertAfter({setups:[{id:'top',ops:[{id:'drill',kind:'drill'}]}]},'top','adaptive',null),undefined);
});
