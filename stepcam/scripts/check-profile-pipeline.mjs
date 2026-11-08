// Actual qualified STEP -> profile-bound worker -> actual native WASM -> NC.
// Frozen browser-local examples only: no live machine/catalog or full suite.
import assert from 'node:assert/strict';
import {readFile,writeFile,mkdir,mkdtemp,rm} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {createProfileStore,createProfileSnapshot,retainToolReferences} from '../demo/profile-store.js';
import {createPipelineRuntime} from '../demo/worker-runtime.js';
const root=fileURLToPath(new URL('../',import.meta.url));
const site=path.resolve(process.argv[2]??path.join(root,'site'));
const proof=path.resolve(process.argv[3]??path.join(tmpdir(),'chipwise-profile-proof'));
await mkdir(proof,{recursive:true});
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
const assetNames=['step2cam/step2cam.js','step2cam/step2cam_bg.wasm','specify/specify_core_wasm.js','specify/specify_core_wasm_bg.wasm','worker-runtime.js','profile-store.js'];
const assets=Object.fromEntries(await Promise.all(assetNames.map(async name=>[name,await readFile(path.join(site,name))])));
const manifest=JSON.parse(await readFile(path.join(site,'artifact-manifest.json')));
const artifacts=Object.fromEntries(assetNames.map(name=>[name,sha(assets[name])]));for(const name of assetNames)assert.equal(artifacts[name],manifest.files[name]);
for(const name of ['worker-runtime.js','profile-store.js'])assert.equal(artifacts[name],sha(await readFile(path.join(root,'demo',name))),'Source and packaged profile/worker modules differ');
const identity={wasmSha256:artifacts['specify/specify_core_wasm_bg.wasm'],bindingsSha256:artifacts['specify/specify_core_wasm.js']};
assert.equal(identity.wasmSha256,'30968f0100adb9ea97043a0d9fd29e48bc2d15666c0abe3980c903e6334a3eb8');assert.equal(identity.bindingsSha256,'1864bc4ae0fc7a95d48c17953e25877a851e9256dd07f1d28911e1e240319832');
const scratch=await mkdtemp(path.join(tmpdir(),'chipwise-profile-wasm-'));
try{
  await writeFile(path.join(scratch,'cam.mjs'),assets['step2cam/step2cam.js']);await writeFile(path.join(scratch,'specify.mjs'),assets['specify/specify_core_wasm.js']);
  const cam=await import(pathToFileURL(path.join(scratch,'cam.mjs'))),specify=await import(pathToFileURL(path.join(scratch,'specify.mjs')));
  cam.initSync({module:assets['step2cam/step2cam_bg.wasm']});specify.initSync({module:assets['specify/specify_core_wasm_bg.wasm']});
  const toolsText=await readFile(path.join(root,'demo/tools.json'),'utf8'),seedLibrary=JSON.parse(toolsText),step=await readFile(path.join(root,'samples/plate.step'));
  const store=createProfileStore({seedLibrary,storage:null});let selection=store.state.selection,source,id=0,camCalls=0;
  const dispatch=createPipelineRuntime({ready:async()=>toolsText,IntentEngine:specify.IntentEngine,process:(...args)=>{camCalls++;return cam.process(...args);},extractionIdentity:identity,digest:async bytes=>sha(bytes)});
  const cases=[];
  async function run(name,{overrides={},plan={},load=false}={}){
    const resolved=await createProfileSnapshot(store.state,selection);assert.equal(resolved.status,'ready',JSON.stringify(resolved));
    const snapshot=resolved.snapshot,message={id:++id,profileSnapshot:snapshot,overrides,plan,...(load?{name:'plate.step',bytes:step}:{source})};
    const result=await dispatch(message);assert(!result.error,`${name}: ${result.error}`);const data=result.data;source=data.source;
    assert.equal(data.source.sha256,sha(step));assert.equal(data.profileSnapshotId,snapshot.id);assert.deepEqual(data.profileBindings,snapshot.bindings);
    cases.push({name,snapshotId:snapshot.id,source:data.source,status:data.status,export:data.export,post_error:data.post_error,operationOutcomes:data.operationOutcomes,
      programs:data.programs.map(program=>({setup:program.setup,motions:program.motions,settings:program.settings,machine:program.machine,ncSha256:sha(program.nc)}))});
    return {data,snapshot,message};
  }
  function complete({data}){assert.equal(data.status,'complete',data.post_error);assert.equal(data.export.eligible,true);assert(data.programs.length);}
  function blocked({data},reason){assert.equal(data.status,'refused');assert.equal(data.export.eligible,false);assert.equal(data.programs.length,0);assert.match(data.post_error,reason);}
  const baseline=await run('actual-qualified-plate-baseline',{load:true});complete(baseline);selection=retainToolReferences(selection,baseline.data);
  const retained=await createProfileSnapshot(store.state,selection);assert.equal(retained.snapshot.id,baseline.snapshot.id,'Reference bookkeeping must not create a regeneration loop');
  const libraryId=selection.libraryId,machineId=selection.machineId;
  store.updateMachine(machineId,{max_spindle_rpm:4250});blocked(await run('4250-rpm-refuses-unchanged-6000-rpm-cut'),/above the machine/);
  for(const tool of store.state.libraries.find(row=>row.id===libraryId).tools){const patch={spindle_rpm:4000,feed_mm_min:Math.min(tool.feed_mm_min,350)};if(tool.plunge_mm_min!==undefined)patch.plunge_mm_min=Math.min(tool.plunge_mm_min,350);store.updateTool(libraryId,tool.id,patch);}
  store.updateMachine(machineId,{max_feed_mm_min:350});const configured=await run('explicit-4000-rpm-tools-within-4250-profile');complete(configured);
  for(const program of configured.data.programs){for(const match of program.nc.matchAll(/\bS([\d.]+)/g))assert(Number(match[1])<=4250);for(const match of program.nc.matchAll(/\bF([\d.]+)/g))assert(Number(match[1])<=350);}
  blocked(await run('actual-rpm-override-above-profile-cap',{overrides:{'top-1-facing':{spindle_rpm:4251}}}),/above the machine/);
  blocked(await run('actual-feed-override-above-profile-cap',{overrides:{'top-1-facing':{feed_mm_min:351}}}),/above the machine/);
  store.updateMachine(machineId,{flood:false});blocked(await run('unsupported-flood-coolant-refuses'),/coolant mode/);store.updateMachine(machineId,{flood:true});
  store.updateMachine(machineId,{travel_mm:[1,1,1]});blocked(await run('declared-conservative-tip-span-refuses'),/toolpath span/);store.updateMachine(machineId,{travel_mm:[1000,1000,1000]});complete(await run('large-declared-tip-span-permits-nominal-path'));
  store.updateTool(libraryId,'em12',{length_register:100});blocked(await run('actual-H-register-limit-refuses'),/length register/);store.updateTool(libraryId,'em12',{length_register:null});
  const beforeGeometry=await run('before-tool-diameter-change');complete(beforeGeometry);store.updateTool(libraryId,'em12',{diameter:10});const changedGeometry=await run('ten-mm-cutter-changes-actual-native-motion');complete(changedGeometry);
  const geometryLines=data=>data.programs.map(program=>program.nc.split('\n').filter(line=>/^G[0123]\s/.test(line)).map(line=>line.replace(/\sF[\d.]+/g,'')).join('\n')).join('\n');
  assert.notEqual(geometryLines(beforeGeometry.data),geometryLines(changedGeometry.data),'A geometry edit must affect actual CAM coordinates, not only metadata');store.updateTool(libraryId,'em12',{diameter:12});
  // Genuine two-setup case with deliberate T reuse across distinct libraries/programs.
  const second=store.copyLibrary(libraryId,{name:'Top drilling library'}),secondMachine=store.copyMachine(machineId,{name:'User Tormach LinuxCNC (4250 rpm)'});
  const firstMill=second.tools.find(tool=>tool.type==='end_mill'&&tool.number===1),topDrill=second.tools.find(tool=>tool.type==='drill'&&tool.diameter===4.2);
  store.updateTool(second.id,firstMill.id,{number:30});store.updateTool(second.id,topDrill.id,{number:1});
  store.updateMachine(machineId,{max_spindle_rpm:6000,rapid_mm_min:5000});store.updateMachine(secondMachine.id,{max_spindle_rpm:4250,rapid_mm_min:1000});
  selection={libraryId,machineId,setups:{top:{libraryId:second.id,machineId:secondMachine.id,work_offset:2}},toolRefs:[]};
  const two=await run('two-setups-different-libraries-reuse-T1',{plan:{rough_from:'front'}});complete(two);
  const front=two.data.programs.find(program=>program.setup==='front'),top=two.data.programs.find(program=>program.setup==='top');assert(front&&top);
  const byId=new Map(two.data.tools.map(tool=>[tool.id,tool]));
  const mapping=program=>Object.fromEntries(program.settings.map(row=>byId.get(row.tool)).map(tool=>[tool.number,{id:tool.id,type:tool.type,diameter:tool.diameter}]));
  const frontMap=mapping(front),topMap=mapping(top);assert.equal(frontMap[1].id,'em12');assert.equal(frontMap[1].diameter,12);assert.equal(topMap[1].id,topDrill.id);assert.equal(topMap[1].diameter,4.2);assert.equal(topMap[1].type,'drill');
  assert.equal(front.machine.max_spindle_rpm,6000);assert.equal(top.machine.max_spindle_rpm,4250);assert(top.nc.split('\n').includes('G55'));assert(front.nc.split('\n').includes('G54'));
  const inputFixture={state:store.state,selection,snapshot:two.snapshot,plan:{rough_from:'front'},source:two.data.source,sourceSha256:sha(step),programToolMappings:{front:frontMap,top:topMap}};
  await writeFile(path.join(proof,'two-setup-profile-input.json'),JSON.stringify(inputFixture,null,2)+'\n');
  await writeFile(path.join(proof,'two-setup-profile-result.json'),JSON.stringify({source:two.data.source,profileSnapshotId:two.data.profileSnapshotId,profileBindings:two.data.profileBindings,programs:two.data.programs,operationOutcomes:two.data.operationOutcomes,export:two.data.export},null,2)+'\n');
  const frozen=store.exportJSON(),restored=createProfileStore({seedLibrary,storage:null});restored.importJSON(frozen);
  const restoredSnapshot=await createProfileSnapshot(restored.state,selection);assert.equal(restoredSnapshot.status,'ready');
  const replay=await dispatch({id:++id,source,profileSnapshot:restoredSnapshot.snapshot,plan:{rough_from:'front'}});assert(!replay.error,replay.error);assert.deepEqual(replay.data.programs.map(program=>program.nc),two.data.programs.map(program=>program.nc));
  selection=retainToolReferences(selection,two.data);store.removeTool(second.id,topDrill.id);const callsBefore=camCalls,missing=await createProfileSnapshot(store.state,selection);assert.equal(missing.status,'unresolved');assert.equal(camCalls,callsBefore);assert(missing.issues.some(issue=>issue.code==='PROFILE_TOOL_UNRESOLVED'));
  cases.push({name:'deleting-posted-T1-tool-remains-unresolved-no-fallback',status:missing.status,issues:missing.issues,camInvoked:false});
  const receipt={format:'chipwise-tool-machine-native-profile-proof',version:1,artifacts,inputs:{'samples/plate.step':sha(step),'demo/tools.json':sha(toolsText)},cases,camCalls,twoSetupFixture:'two-setup-profile-input.json',twoSetupResult:'two-setup-profile-result.json',programToolMappings:{front:frontMap,top:topMap}};
  await writeFile(path.join(proof,'receipt.json'),JSON.stringify(receipt,null,2)+'\n');
  console.log(JSON.stringify({passed:cases.length,camCalls,source:source.sha256,artifacts,programToolMappings:receipt.programToolMappings,proof},null,2));
}finally{await rm(scratch,{recursive:true,force:true});}
