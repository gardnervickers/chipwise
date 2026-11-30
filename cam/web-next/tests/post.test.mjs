import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

// Use the same vendored entry as the browser's import map.
const three = new URL('../vendor/three.module.min.js',import.meta.url).href;
const hooks = registerHooks({
  resolve(specifier, context, nextResolve) {
    return nextResolve(specifier === 'three' ? three : specifier,context);
  },
});
globalThis.document = {querySelector:() => null};
globalThis.location = new URL('http://127.0.0.1/');
const { postPanel } = await import('../views.js').finally(() => {
  hooks.deregister();
  delete globalThis.document;
  delete globalThis.location;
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
