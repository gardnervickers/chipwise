import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';
import { fillAddDialog, opPanel } from '../operations.js';
import { setupPanel } from '../setup.js';
import { makeOp, machines, materials, tools } from './fixtures.mjs';

// Use the same vendored entry as the browser's import map.
const three = new URL('../vendor/three.module.min.js',import.meta.url).href;
const hooks = registerHooks({
  resolve(specifier, context, nextResolve) {
    return nextResolve(specifier === 'three' ? three : specifier,context);
  },
});
globalThis.document = {querySelector:() => null};
globalThis.location = new URL('http://127.0.0.1/');
const { canDownload, dock, postPanel, readiness, simPanel, tree } = await import('../views.js').finally(() => {
  hooks.deregister();
  delete globalThis.document;
  delete globalThis.location;
});

test('jobs with no strategies retain authoring and setup sheets without waiting for toolpaths', () => {
  const op = {...makeOp(1,'adaptive'),status:'unavailable',reason:'no strategy available yet for roughing'};
  const programMessage = 'no toolpaths yet: no strategies are available';
  const state = {
    job:{jobId:'sample',rev:1,programEmpty:true,programMessage,file:{name:'sample.step',size:[100,70,40]},
      settings:{material:materials[0].id,machine:{profileId:machines[0].id},post:'linuxcnc',prefs:{pocketRoughing:'adaptive'}},
      setups:[{id:'setup-1',name:'Setup 1',ops:[op]}]},
    op:op.id, materials, machines, tools, features:[], step:'paths', selected:{},
    posts:[{id:'linuxcnc',name:'LinuxCNC',optionsSchema:{properties:{g28:{type:'boolean'}}}}],
    setupSections:new Set(), materialSearch:'', toolSearch:'',
    postFiles:[], postOptions:{options:{},programNumber:'O1001'},
  };

  assert.equal(readiness(state)[0],'idle');
  assert.ok(tree(state).includes(programMessage));
  assert.match(tree(state),/\+ Add operation/);
  assert.match(fillAddDialog(state,'setup-1'),/data-action="new-op"\s+data-value="contour"[^>]*>Contour/);
  const operation = opPanel(state);
  assert.match(operation,/class="op-status off">No strategy/);
  assert.ok(operation.includes(op.reason));
  assert.match(operation,/Feeds &amp; speeds/);
  assert.doesNotMatch(operation,/param-strategy|param-finishStrategy|op-engine/);
  const setup = setupPanel(state);
  assert.match(setup,/Fixtures &amp; keep-out|Fixtures & keep-out/);
  assert.doesNotMatch(setup,/prefs.pocketRoughing|job-engine/);

  state.step = 'sim';
  const simulate = simPanel(state);
  assert.ok(simulate.includes(programMessage));
  assert.match(simulate,/data-action="verify"[^>]*disabled/);
  assert.equal(dock(state),'');

  state.step = 'post';
  const post = postPanel(state);
  assert.ok(post.includes(programMessage));
  assert.match(post,/id="download"[^>]*disabled/);
  assert.match(post,/setup-sheet\.html/);
  assert.doesNotMatch(post,/Waiting for verification|Generating G-code|post-opt-comments/);
  assert.equal(canDownload(state), false);
});

test('the Post panel compares cutter assignments with the exact setup sheet', () => {
  const state = {
    job:{jobId:'bracket',rev:2,file:{name:'bracket.step'},settings:{post:'linuxcnc'},
      setups:[{ops:[{toolNumber:99}]}]},
    posts:[], verified:true,
    postOptions:{options:{},programNumber:'O1001'},
    postResult:{rev:2,postKey:'checked',programTools:[{number:36,description:'Long reach chamfer mill'}],
      export:{eligible:true}},
    postFiles:[{name:'bracket.ngc',textLines:['T36','M6','G43 H36']}],
    postSheet:{tools:[{tool:'T36'}]},
  };
  const matched = postPanel(state);
  assert.match(matched,/data-program-tool-count>1</);
  assert.match(matched,/T36 · Long reach chamfer mill/);
  assert.match(matched,/setup-sheet\.html\?post=checked/);
  assert.doesNotMatch(matched,/T99|tool lists differ/);

  state.postSheet = {tools:[{tool:'T4'}]};
  const mismatch = postPanel(state);
  assert.match(mismatch,/tool lists differ/);
  assert.match(mismatch,/T36 only in the program/);
  assert.match(mismatch,/T4 only on the sheet/);
});

test('a refused tree row shows the short cause in place of the cutter', () => {
  const op = {...makeOp(1,'parallel'),status:'refused',reason:'Detailed planner message',
    refusal:{title:'Stock in the way at entry'}};
  const state = {job:{setups:[{ops:[op]}]},op:op.id,step:'paths',tools};
  assert.match(tree(state),/<span class="meta attention"[^>]*>Stock in the way at entry<\/span>/);
  assert.doesNotMatch(tree(state),/Detailed planner message/);
  op.enabled = false;
  assert.doesNotMatch(tree(state),/Stock in the way at entry/);
});
