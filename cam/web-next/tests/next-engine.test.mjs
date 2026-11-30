import { strict as assert } from 'node:assert';
import test from 'node:test';
import { opPanel } from '../operations.js';
import { setupPanel } from '../setup.js';
import { makeOp, machines, materials, posts, tools } from './fixtures.mjs';

function jobState(nextKinds, nativeKind) {
  const op = makeOp(1,'adaptive');
  const state = {
    job:{
      jobId:'sample',rev:1,file:{size:[100,70,40]},
      settings:{material:materials[0].id,machine:{profileId:machines[0].id}},
      setups:[{ops:[op]}],
    },
    op:op.id, materials, machines, posts, tools, features:[],
    setupSections:new Set(), materialSearch:'', toolSearch:'',
    nextKinds,
    nextEngineSettings:{
      jobId:'sample',rev:1,
      settings:{engine:'next',operations:[{id:op.id,kind:nativeKind,engine:'camlib'}]},
    },
  };
  return state;
}

test('the operation engine controls require support for its native kind', () => {
  for (const kinds of [undefined,[],['adaptive'],['facing']]) {
    const markup = opPanel(jobState(kinds,'roughing'));
    assert.doesNotMatch(markup,/id="op-engine"|data-action="compare-engines"/);
  }

  const markup = opPanel(jobState(['roughing'],'roughing'));
  assert.match(markup,/id="op-engine"[^>]*data-bind="next-engine:op"/);
  assert.match(markup,/<option value=""\s*>Use job setting \(next\)/);
  assert.match(markup,/<option value="camlib" selected>/);
  assert.match(markup,/data-action="compare-engines"/);
});

test('the job engine control is hidden until the registry offers a kind', () => {
  assert.doesNotMatch(setupPanel(jobState([],'roughing')),/id="job-engine"/);
  const markup = setupPanel(jobState(['roughing'],'roughing'));
  assert.match(markup,/id="job-engine"[^>]*data-bind="next-engine:job"/);
  assert.match(markup,/<option value="next" selected>/);
});
