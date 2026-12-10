import test from 'node:test';
import assert from 'node:assert/strict';
import { jobSummary } from '../contracts/jobsum.js';
import { Manifest } from '../contracts/manifest.js';

test('once timed, changes are the ones the job clock charges for', () => {
  const job = {setups:[{id:'s1', ops:[{toolNumber:1, timeBreakdown:{toolChange:8}}, {toolNumber:4, timeBreakdown:{toolChange:8}}, {toolNumber:4, timeBreakdown:{toolChange:0}}]}]};
  assert.equal(jobSummary({manifest:{}, job}).changes, 2);
});


test('a checked job counts what the server found stock left on, not what toolpaths name', () => {
  const manifest = {feature:() => ({}), kinds:new Map(), kind:() => null};
  // A counterbore names the hole, so no feature is open by name, but the
  // through hole under it was never drilled.
  const job = {setups:[{id:'s1', ops:[{id:'cb', kind:'counterbore', status:'generated', targets:{features:['holes:1']}}]}],
    readiness:{state:'incomplete', stockLeft:{count:1, faces:['face-7']}}};
  const features = new Map([['s1', [{id:'holes:1', kind:'hole', faces:['face-7', 'face-8']}]]]);
  const sum = jobSummary({manifest, job, features});
  assert.equal(sum.unmachined, 1);
  assert.equal(sum.checked, true);
  // The same job once every face is clean.
  job.readiness = {state:'ready', stockLeft:{count:0, faces:[]}};
  assert.equal(jobSummary({manifest, job, features}).unmachined, 0);
});

test('a job not checked yet counts nothing as machined that it cannot know', () => {
  const job = {setups:[{id:'s1', ops:[]}], readiness:{state:'checking', stockLeft:null}};
  const sum = jobSummary({manifest:{feature:() => ({generic:true})}, job, features:new Map([['s1', [{id:'f', kind:'face'}]]])});
  assert.equal(sum.checked, false);
  assert.equal(sum.unmachined, 0);
});
