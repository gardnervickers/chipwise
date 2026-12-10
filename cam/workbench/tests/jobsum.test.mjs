import test from 'node:test';
import assert from 'node:assert/strict';
import { jobSummary } from '../contracts/jobsum.js';
import { Manifest } from '../contracts/manifest.js';

test('once timed, changes are the ones the job clock charges for', () => {
  const job = {setups:[{id:'s1', ops:[{toolNumber:1, timeBreakdown:{toolChange:8}}, {toolNumber:4, timeBreakdown:{toolChange:8}}, {toolNumber:4, timeBreakdown:{toolChange:0}}]}]};
  assert.equal(jobSummary({manifest:{}, job}).changes, 2);
});

