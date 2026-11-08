// Focused actual-built WASM proof. No browser, live catalog, or full suite.
import assert from 'node:assert/strict';
import {readFile,writeFile,mkdtemp,rm} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
const root=fileURLToPath(new URL('../',import.meta.url));
const artifact=path.resolve(process.argv[2]??path.join(root,'site'));
const receipt=process.argv[3];
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
const read=name=>readFile(path.join(root,name));
const files=['step2cam/step2cam.js','step2cam/step2cam_bg.wasm','specify/specify_core_wasm.js','specify/specify_core_wasm_bg.wasm','worker.js','worker-runtime.js','step-unit-policy.js'];
const identity=Object.fromEntries(await Promise.all(files.map(async name=>[name,sha(await readFile(path.join(artifact,name)))])));
const manifest=JSON.parse(await readFile(path.join(artifact,'artifact-manifest.json')));
for(const name of files)assert.equal(identity[name],manifest.files[name]);
assert.equal(identity['specify/specify_core_wasm.js'],'1864bc4ae0fc7a95d48c17953e25877a851e9256dd07f1d28911e1e240319832');
assert.equal(identity['specify/specify_core_wasm_bg.wasm'],'30968f0100adb9ea97043a0d9fd29e48bc2d15666c0abe3980c903e6334a3eb8');
const inputNames=['tests/fixtures/plate.analysis.json','tests/fixtures/plate.mesh.json','demo/tools.json'];
const raw=Object.fromEntries(await Promise.all(inputNames.map(async name=>[name,await read(name)])));
const [analysis,mesh,tools]=inputNames.map(name=>JSON.parse(raw[name]));
const scratch=await mkdtemp(path.join(tmpdir(),'chipwise-published-backend-proof-'));
try{
  await writeFile(path.join(scratch,'step2cam.mjs'),await readFile(path.join(artifact,'step2cam/step2cam.js')));
  const module=await import(pathToFileURL(path.join(scratch,'step2cam.mjs')));
  module.initSync({module:await readFile(path.join(artifact,'step2cam/step2cam_bg.wasm'))});
  const cases=[];
  function run(name,overrides,edit=library=>{}){
    const library=structuredClone(tools);library.overrides=overrides;edit(library);
    const out=JSON.parse(module.process(JSON.stringify(analysis),JSON.stringify(mesh),JSON.stringify(library)));
    cases.push({name,status:out.status,export:out.export,post_error:out.post_error,operationOutcomes:out.operationOutcomes,
      operationSettings:out.operationSettings,programs:out.programs.map(program=>({setup:program.setup,motions:program.motions,operations:program.operations,ncSha256:sha(program.nc)}))});
    return out;
  }
  const baseline=run('baseline-plate',{});
  assert.equal(baseline.status,'complete',baseline.post_error);assert.equal(baseline.export.eligible,true);assert.equal(baseline.operationOutcomes.length,5);
  const ids=baseline.operationOutcomes.map(op=>op.id);
  const posted=baseline.programs.flatMap(program=>program.operations.map(op=>op.id));assert.deepEqual(posted,ids);
  function blocked(out,expected=ids){assert.equal(out.status,'refused');assert.equal(out.export.eligible,false);assert.equal(out.programs.length,0);assert.equal(typeof out.post_error,'string');assert.deepEqual(out.operationOutcomes.map(op=>op.id),expected);}
  const invalid=run('invalid-requested-feed',{'top-2-roughing':{feed_mm_min:999999}});blocked(invalid);assert.deepEqual(invalid.plan,baseline.plan);assert.equal(invalid.operationSettings.find(op=>op.id==='top-2-roughing').feed_mm_min,999999);
  blocked(run('invalid-requested-tool',{'top-2-roughing':{tool:'drill6.6'}}));
  blocked(run('invalid-negative-feed',{'top-1-facing':{feed_mm_min:-5}}));
  blocked(run('missing-required-tools',{},library=>{library.tools=library.tools.filter(tool=>tool.type==='drill');}));
  const front=run('baseline-front-then-top',{},library=>{library.plan={rough_from:'front'};});
  assert.equal(front.status,'complete',front.post_error);assert.deepEqual(front.programs.map(program=>program.setup),['front','top']);
  const later=run('later-setup-refusal-discards-previous-success',{'top-1-holes':{feed_mm_min:999999}},library=>{library.plan={rough_from:'front'};});
  blocked(later,front.operationOutcomes.map(op=>op.id));assert.deepEqual(later.plan,front.plan);
  assert.equal(later.operationOutcomes.find(op=>op.id==='top-1-holes').status,'refused');
  const result={format:'chipwise-published-backend-focused-proof',artifact,artifacts:identity,
    inputs:Object.fromEntries(inputNames.map(name=>[name,sha(raw[name])])),cases};
  if(receipt)await writeFile(receipt,JSON.stringify(result,null,2)+'\n');
  console.log(JSON.stringify({passed:cases.length,artifacts:identity,baseline:cases[0].programs,receipt:receipt??null},null,2));
}finally{await rm(scratch,{recursive:true,force:true});}
