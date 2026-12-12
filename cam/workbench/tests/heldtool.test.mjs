// The tool held at the first cut of the toolpath whose Tool tab is open
// follows the open toolpath as playback moves it; held at a later toolpath,
// it would stand still while the stock before it is cut.
import assert from 'node:assert/strict';
import test from 'node:test';

globalThis.document ??= {addEventListener() {}, querySelector() { return null; }, visibilityState:'hidden'};
globalThis.location ??= {origin:'http://127.0.0.1/'};
const { S, setViewport } = await import('../src/app/state.ts');
const { seek } = await import('../src/app/plan.ts');

test('playback moves the held tool to the toolpath it opens', () => {
  const previews = [];
  const planes = [];
  setViewport({setPlanes(value) { planes.push(value); }, setTurn() {},
    active:'top', motion:null, setPlayhead() {}, showPath() {}, previewTool(target) { previews.push(target); }});
  const spans = [{op:'face', setup:'top', t0:0, t1:10}, {op:'finish', setup:'top', t0:10, t1:20}];
  const tool = {key:'toolId', step:'tool', core:true, editable:true, widget:'tool'};
  Object.assign(S, {
    manifest:{kind:() => ({}), fields:() => [tool], operationRoute:[{id:'tool'}]},
    doc:{opSetup:new Map(spans.map(s => [s.op, s.setup])), ops:new Map([['face', {id:'face', kind:'facing', n:1, name:'Face stock'}], ['finish', {id:'finish', kind:'flat_finish', n:2, name:'Finish'}]])},
    job:{setups:[{id:'top', ops:[{id:'face'}, {id:'finish'}]}]},
    timeline:{total:20, limit:20, fence:null, spans, span:(op) => spans.find((s) => s.op === op),
      at:(t) => { const span = spans.find((s) => t < s.t1) ?? spans.at(-1); return {span, setup:span.setup, local:t}; }},
    panel:null, adding:null, sel:null, outlined:'top', selected:'finish', current:'finish', ostep:{op:'finish', open:'tool'},
  });
  seek(2);
  assert.deepEqual(planes.at(-1), []);
  assert.equal(S.selected, 'face');
  assert.deepEqual(previews.at(-1), {setup:'top', op:'face'});
});
