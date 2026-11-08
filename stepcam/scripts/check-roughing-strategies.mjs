// Actual qualified published plate STEP -> unchanged worker/profile boundary ->
// newly built native strategy engine. No UI, live machine or full suite.
import assert from 'node:assert/strict';
import {readFile,writeFile,mkdir,mkdtemp,rm} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
const [nativeArgument,publishedArgument,proofArgument]=process.argv.slice(2);
assert(nativeArgument&&publishedArgument&&proofArgument,'Usage: check-roughing-strategies.mjs NATIVE_ARTIFACT_DIR PUBLISHED_R4_DIR PROOF_DIR');
const nativeDir=path.resolve(nativeArgument),published=path.resolve(publishedArgument),proof=path.resolve(proofArgument);
await mkdir(proof,{recursive:true});
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
const read=filename=>readFile(filename);
const files={
  nativeJS:path.join(nativeDir,'step2cam.js'),nativeWasm:path.join(nativeDir,'step2cam_bg.wasm'),
  referenceJS:path.join(published,'site/step2cam/step2cam.js'),referenceWasm:path.join(published,'site/step2cam/step2cam_bg.wasm'),
  specifyJS:path.join(published,'site/specify/specify_core_wasm.js'),specifyWasm:path.join(published,'site/specify/specify_core_wasm_bg.wasm'),
  tools:path.join(published,'source/stepcam/demo/tools.json'),step:path.join(published,'source/stepcam/samples/plate.step'),
  worker:path.join(published,'source/stepcam/demo/worker-runtime.js'),profiles:path.join(published,'source/stepcam/demo/profile-store.js'),
};
const bytes=Object.fromEntries(await Promise.all(Object.entries(files).map(async([key,name])=>[key,await read(name)])));
const identities=Object.fromEntries(Object.entries(bytes).map(([key,value])=>[key,{path:files[key],sha256:sha(value)}]));
assert.equal(identities.specifyWasm.sha256,'30968f0100adb9ea97043a0d9fd29e48bc2d15666c0abe3980c903e6334a3eb8');
assert.equal(identities.specifyJS.sha256,'1864bc4ae0fc7a95d48c17953e25877a851e9256dd07f1d28911e1e240319832');
assert.equal(identities.step.sha256,'0336b397faae8d94757b1fb0c4a1eca152428559298c6da66c9134851667781e');
const scratch=await mkdtemp(path.join(tmpdir(),'chipwise-native-strategy-proof-'));
try{
  for(const key of ['native','reference','specify'])await writeFile(path.join(scratch,`${key}.mjs`),bytes[`${key}JS`]);
  const native=await import(pathToFileURL(path.join(scratch,'native.mjs'))),reference=await import(pathToFileURL(path.join(scratch,'reference.mjs'))),specify=await import(pathToFileURL(path.join(scratch,'specify.mjs')));
  native.initSync({module:bytes.nativeWasm});reference.initSync({module:bytes.referenceWasm});specify.initSync({module:bytes.specifyWasm});
  const {createPipelineRuntime}=await import(pathToFileURL(files.worker));
  const {createProfileStore,createProfileSnapshot}=await import(pathToFileURL(files.profiles));
  const seedLibrary=JSON.parse(bytes.tools),store=createProfileStore({seedLibrary,storage:null});
  const resolved=await createProfileSnapshot(store.state);assert.equal(resolved.status,'ready');const snapshot=resolved.snapshot;
  let nextId=0,source,firstCall;
  const dispatch=createPipelineRuntime({ready:async()=>bytes.tools.toString(),IntentEngine:specify.IntentEngine,
    process:(...args)=>{firstCall??=args;return native.process(...args);},
    extractionIdentity:{wasmSha256:identities.specifyWasm.sha256,bindingsSha256:identities.specifyJS.sha256},digest:async value=>sha(value)});
  const cases=[];
  function roughRow(data){return data.operationSettings.find(row=>row.id==='top-2-roughing');}
  function program(data){return data.programs.find(program=>program.setup==='top');}
  function postedRow(data){return program(data).settings.find(row=>row.id==='top-2-roughing');}
  function roughGeometry(data){
    const p=program(data),range=p.operations.find(op=>op.id==='top-2-roughing');
    const lines=p.nc.split('\n').filter(line=>/^G[0123]\s/.test(line));
    assert.equal(lines.length,p.motions,'This bounded proof requires one posted motion block per native motion for this actual case');
    const body=lines.slice(range.start,range.end).map(line=>line.replace(/\sF[-+\d.]+/g,''));
    return {sourceRange:range,ncMotionLines:body.length,coordinateSha256:sha(body.join('\n')),body};
  }
  async function run(name,overrides={},load=false){
    const before=JSON.stringify(overrides),result=await dispatch({id:++nextId,profileSnapshot:snapshot,overrides,...(load?{name:'plate.step',bytes:bytes.step}:{source})});
    assert(!result.error,`${name}: ${result.error}`);assert.equal(JSON.stringify(overrides),before);const data=result.data;source=data.source;
    assert.equal(data.profileSnapshotId,snapshot.id);assert.deepEqual(data.profileBindings,snapshot.bindings);assert.equal(source.sha256,identities.step.sha256);
    const capability=data.strategyCapabilities?.operations?.roughing;
    assert.equal(data.strategyCapabilities.version,1);assert.equal(capability.key,'strategy');assert.equal(capability.default,'automatic');assert.equal(capability.automaticEffective,'raster');assert.deepEqual(capability.choices.map(choice=>choice.value),['automatic','raster','offset']);
    const record={name,overrides:structuredClone(overrides),status:data.status,post_error:data.post_error,export:data.export,operationOutcomes:data.operationOutcomes,
      editable:roughRow(data),profileSnapshotId:data.profileSnapshotId,programs:data.programs.map(p=>({setup:p.setup,motions:p.motions,operations:p.operations,settings:p.settings,ncSha256:sha(p.nc)}))};
    if(data.export.eligible)record.roughGeometry=roughGeometry(data);
    cases.push(record);return data;
  }
  function complete(data){assert.equal(data.status,'complete',data.post_error);assert.equal(data.export.eligible,true);assert(data.programs.length);}
  function blocked(data){assert.equal(data.status,'refused');assert.equal(data.export.eligible,false);assert.equal(data.programs.length,0);assert.equal(typeof data.post_error,'string');assert.equal(data.operationOutcomes.length,5);}
  const baseline=await run('automatic-default',{},true);complete(baseline);
  const old=JSON.parse(reference.process(...firstCall));assert.deepEqual(baseline.programs.map(p=>p.nc),old.programs.map(p=>p.nc),'Automatic must preserve the published R4 NC byte for byte on exact same extraction/library inputs');
  assert.equal(postedRow(baseline).strategy,'automatic');assert.equal(postedRow(baseline).effective_strategy,'raster');
  for(const strategy of ['automatic','raster']){
    const data=await run(`explicit-${strategy}`,{'top-2-roughing':{strategy}});complete(data);assert.deepEqual(data.programs.map(p=>p.nc),baseline.programs.map(p=>p.nc));assert.equal(postedRow(data).strategy,strategy);assert.equal(postedRow(data).effective_strategy,'raster');
  }
  const offset=await run('genuine-offset-clearing',{'top-2-roughing':{strategy:'offset'}});complete(offset);
  assert.equal(postedRow(offset).strategy,'offset');assert.equal(postedRow(offset).effective_strategy,'offset');assert.notEqual(roughGeometry(offset).coordinateSha256,roughGeometry(baseline).coordinateSha256);
  assert.deepEqual(offset.operationOutcomes.map(row=>row.id),baseline.operationOutcomes.map(row=>row.id));assert.deepEqual(offset.plan,baseline.plan);
  await writeFile(path.join(proof,'automatic.nc'),program(baseline).nc);await writeFile(path.join(proof,'offset.nc'),program(offset).nc);
  await writeFile(path.join(proof,'automatic-roughing-motion.nc'),roughGeometry(baseline).body.join('\n')+'\n');await writeFile(path.join(proof,'offset-roughing-motion.nc'),roughGeometry(offset).body.join('\n')+'\n');
  const numbers={stepover_mm:2.5,stepdown_mm:2.5,feed_mm_min:777,spindle_rpm:5555};
  const persisted=JSON.parse(JSON.stringify({format:'chipwise-job',version:1,operations:{'top-2-roughing':{changes:{...numbers,strategy:'offset'}}}}));
  const combo=await run('offset-numeric-job-record-roundtrip',{'top-2-roughing':persisted.operations['top-2-roughing'].changes});complete(combo);for(const[key,value]of Object.entries(numbers))assert.equal(postedRow(combo)[key],value);assert.equal(postedRow(combo).effective_strategy,'offset');
  const reset=structuredClone(persisted.operations['top-2-roughing'].changes);delete reset.strategy;
  const resetData=await run('automatic-reset-preserves-other-overrides',{'top-2-roughing':reset});complete(resetData);assert.equal(postedRow(resetData).strategy,'automatic');assert.equal(postedRow(resetData).effective_strategy,'raster');for(const[key,value]of Object.entries(numbers))assert.equal(postedRow(resetData)[key],value);
  const resetReference=JSON.parse(reference.process(firstCall[0],firstCall[1],JSON.stringify({...snapshot.library,setup_profiles:snapshot.setupProfiles,overrides:{'top-2-roughing':numbers}})));
  assert.deepEqual(resetData.programs.map(p=>p.nc),resetReference.programs.map(p=>p.nc),'Deleting only strategy must retain the prior numeric-only R4 behavior');
  for(const value of ['adaptive','unknown',null,7,{kind:'offset'}]){
    const data=await run(`reject-${JSON.stringify(value)}`,{'top-2-roughing':{strategy:value}});blocked(data);assert.deepEqual(roughRow(data).strategy,value);assert.equal(roughRow(data).effective_strategy,null);assert.match(data.post_error,/unsupported roughing strategy/);
  }
  blocked(await run('reject-incompatible-facing-strategy',{'top-1-facing':{strategy:'raster'}}));
  const incompatible=await run('reject-offset-with-invalid-native-stepover',{'top-2-roughing':{strategy:'offset',stepover_mm:1000}});blocked(incompatible);assert.equal(roughRow(incompatible).strategy,'offset');assert.equal(roughRow(incompatible).effective_strategy,'offset');
  const receipt={format:'chipwise-roughing-strategy-proof',version:1,proofScriptSha256:sha(await readFile(new URL(import.meta.url))),identities,profileSnapshotId:snapshot.id,source,capabilities:baseline.strategyCapabilities,
    automaticPublishedR4Identical:true,automaticGeometry:roughGeometry(baseline),offsetGeometry:roughGeometry(offset),cases};
  await writeFile(path.join(proof,'receipt.json'),JSON.stringify(receipt,null,2)+'\n');
  const seal={};for(const name of ['receipt.json','automatic.nc','offset.nc','automatic-roughing-motion.nc','offset-roughing-motion.nc'])seal[name]=sha(await readFile(path.join(proof,name)));
  await writeFile(path.join(proof,'seal.json'),JSON.stringify(seal,null,2)+'\n');
  const summary=({body,...metadata})=>metadata;
  console.log(JSON.stringify({passed:cases.length,nativeWasm:identities.nativeWasm.sha256,automaticPublishedR4Identical:true,automaticGeometry:summary(cases[0].roughGeometry),offsetGeometry:summary(cases[3].roughGeometry),proof},null,2));
}finally{await rm(scratch,{recursive:true,force:true});}
