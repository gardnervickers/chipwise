import test from 'node:test';
import assert from 'node:assert/strict';
import { jobSummary } from '../contracts/jobsum.js';

test('once timed, changes are the ones the job clock charges for', () => {
  const job = {setups:[{id:'s1', ops:[{toolNumber:1, timeBreakdown:{toolChange:8}}, {toolNumber:4, timeBreakdown:{toolChange:8}}, {toolNumber:4, timeBreakdown:{toolChange:0}}]}]};
  assert.equal(jobSummary({manifest:{}, job}).changes, 2);
});

test('tool counts depend on assigned operations alone', () => {
  const ops = [{toolId:'a'}, {toolId:'a'}, {toolId:'b',enabled:false}, {toolId:'c'}];
  const job = {setups:[{id:'top', ops}]};
  assert.deepEqual(jobSummary({job, features:new Map([['top', [{id:'unused'}]]])}), {tools:2, changes:1});
});
