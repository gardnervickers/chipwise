// Actual qualified native extraction; CAM is counted but never generates paths here.
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile,mkdtemp,writeFile,rm} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
import {createPipelineRuntime} from '../demo/worker-runtime.js';
const artifact=process.env.SPECIFY_ARTIFACT;
assert(artifact,'Set SPECIFY_ARTIFACT to the qualified native artifact');
const identity={wasmSha256:'30968f0100adb9ea97043a0d9fd29e48bc2d15666c0abe3980c903e6334a3eb8',bindingsSha256:'1864bc4ae0fc7a95d48c17953e25877a851e9256dd07f1d28911e1e240319832'};
const [wasm,js]=await Promise.all([readFile(path.join(artifact,'specify_core_wasm_bg.wasm')),readFile(path.join(artifact,'specify_core_wasm.js'))]);
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
assert.equal(sha(wasm),identity.wasmSha256);assert.equal(sha(js),identity.bindingsSha256);
const scratch=await mkdtemp(path.join(tmpdir(),'chipwise-worker-unit-test-'));
await writeFile(path.join(scratch,'specify.mjs'),js);
const native=await import(pathToFileURL(path.join(scratch,'specify.mjs')));native.initSync({module:wasm});
const fixture=name=>readFile(new URL(`./fixtures/step-units/${name}`,import.meta.url));
const tools=await readFile(new URL('../demo/tools.json',import.meta.url),'utf8');
const setup=(changes={})=>{let calls=0;return {dispatch:createPipelineRuntime({ready:async()=>tools,IntentEngine:native.IntentEngine,
  process:()=>{calls++;return JSON.stringify({plan:{},programs:[],post_error:null});},extractionIdentity:identity,digest:async bytes=>sha(bytes),...changes}),get calls(){return calls;}};};
test('actual native mm/cm normalize once and source-bound replan reuses exact extraction',async()=>{
  const h=setup();
  for(const name of ['cube-mm.step','cube-cm.step']){
    const bytes=await fixture(name),result=await h.dispatch({id:1,name,bytes});assert(!result.error,result.error);assert.equal(result.data.source.sha256,sha(bytes));assert.equal(result.data.source.part,0);
    assert.deepEqual(result.data.mesh.bbox,[[0,0,0],[25.4,25.4,25.4]]);
    const replan=await h.dispatch({id:2,source:result.data.source,overrides:{}});assert(!replan.error,replan.error);
  }
  assert.equal(h.calls,4);
});
test('native missing/derived units refuse before CAM and failed load revokes previous source',async()=>{
  for(const name of ['cube-missing.step','cube-derived-cm.step']){
    const h=setup(),good=await h.dispatch({id:1,name:'cube-mm.step',bytes:await fixture('cube-mm.step')});assert(!good.error);
    const failure=await h.dispatch({id:2,name,bytes:await fixture(name)});assert.match(failure.error,/uniform-file-units-v1/);
    const stale=await h.dispatch({id:3,source:good.data.source});assert.match(stale.error,/No qualified STEP part/);assert.equal(h.calls,1);
  }
});
test('source omission/hash/part mismatch refuses replan without invoking CAM',async()=>{
  const h=setup(),good=await h.dispatch({id:1,name:'cube-mm.step',bytes:await fixture('cube-mm.step')});
  for(const source of [undefined,{...good.data.source,sha256:'0'.repeat(64)},{...good.data.source,part:999}])assert.match((await h.dispatch({id:2,source})).error,/Replan source differs/);
  assert.equal(h.calls,1);
});
test('unknown artifact pair refuses admission',async()=>{
  const h=setup({extractionIdentity:{...identity,wasmSha256:'0'.repeat(64)}});
  assert.match((await h.dispatch({id:1,name:'cube-mm.step',bytes:await fixture('cube-mm.step')})).error,/not qualified/);assert.equal(h.calls,0);
});
test('inconsistent native mesh/analysis binding refuses before CAM',async()=>{
  const broken={parts:(...args)=>native.IntentEngine.parts(...args),openPart:(...args)=>{
    const engine=native.IntentEngine.openPart(...args);return {free:()=>engine.free(),snapshot:()=>{
      const out=JSON.parse(engine.snapshot());out.mesh.binding.part=999;return JSON.stringify(out);
    }};
  }};
  const h=setup({IntentEngine:broken});assert.match((await h.dispatch({id:1,name:'cube-mm.step',bytes:await fixture('cube-mm.step')})).error,/different sources or selected parts/);assert.equal(h.calls,0);
});
test('mixed physical unit contexts refuse before CAM',async()=>{
  const mm=(await fixture('cube-mm.step')).toString(),cm=(await fixture('cube-cm.step')).toString();
  const data=text=>text.split('DATA;')[1].split('ENDSEC;')[0];
  const mixed=Buffer.from(mm.slice(0,mm.indexOf('DATA;')+5)+data(mm)+data(cm).replace(/#(\d+)/g,(_,id)=>`#${Number(id)+10000}`)+'ENDSEC;\nEND-ISO-10303-21;\n');
  const h=setup();assert.match((await h.dispatch({id:1,name:'mixed.step',bytes:mixed})).error,/uniform-file-units-v1/);assert.equal(h.calls,0);
});
test('a newer load revokes queued older requests before initialization resolves',async()=>{
  let release;const waiting=new Promise(resolve=>release=resolve);const h=setup({ready:async()=>{await waiting;return tools;}});
  const one=h.dispatch({id:1,name:'cube-mm.step',bytes:await fixture('cube-mm.step')});
  const two=h.dispatch({id:2,name:'cube-cm.step',bytes:await fixture('cube-cm.step')});release();
  assert.match((await one).error,/newer STEP load/);assert.equal((await two).data.source.sha256,sha(await fixture('cube-cm.step')));assert.equal(h.calls,1);
});
await rm(scratch,{recursive:true,force:true});

test('profile snapshot identity and supported library values reach the worker call immutably',async()=>{
  const {createProfileStore,createProfileSnapshot}=await import('../demo/profile-store.js');
  const store=createProfileStore({seedLibrary:JSON.parse(tools),storage:null});store.updateMachine(store.state.selection.machineId,{max_spindle_rpm:4250});
  const {snapshot}=await createProfileSnapshot(store.state),expectedIdentity=snapshot.id,seen=[];
  const h=setup({process:(_analysis,_mesh,library)=>{seen.push(JSON.parse(library));return JSON.stringify({plan:{},programs:[],post_error:null});}});
  const pending=h.dispatch({id:1,name:'cube-mm.step',bytes:await fixture('cube-mm.step'),profileSnapshot:snapshot});
  snapshot.library.machine.max_spindle_rpm=99999;
  const result=await pending;assert(!result.error,result.error);assert.equal(result.data.profileSnapshotId,expectedIdentity);assert.match(result.data.profileSnapshotId,/^[a-f0-9]{64}$/);
  assert.equal(seen[0].machine.max_spindle_rpm,4250);assert.equal(result.data.machine.max_spindle_rpm,4250);assert.deepEqual(result.data.profileBindings.library,{id:store.state.selection.libraryId,revision:1});
});
test('tampered profile snapshot refuses before native CAM without retaining an older load',async()=>{
  const {createProfileStore,createProfileSnapshot}=await import('../demo/profile-store.js');
  const store=createProfileStore({seedLibrary:JSON.parse(tools),storage:null}),{snapshot}=await createProfileSnapshot(store.state),h=setup();
  const good=await h.dispatch({id:1,name:'cube-mm.step',bytes:await fixture('cube-mm.step'),profileSnapshot:snapshot});assert(!good.error);
  const wrong=structuredClone(snapshot);wrong.library.machine.max_feed_mm_min=99999;
  const bad=await h.dispatch({id:2,name:'cube-mm.step',bytes:await fixture('cube-mm.step'),profileSnapshot:wrong});assert.match(bad.error,/immutable inputs/);
  assert.match((await h.dispatch({id:3,source:good.data.source,profileSnapshot:snapshot})).error,/No qualified STEP part/);assert.equal(h.calls,1);
});
