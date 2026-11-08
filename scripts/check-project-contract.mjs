#!/usr/bin/env node
// Bounded integration evidence: the current JS authoring contract and native
// Rust consumer project the same versioned documents. No UI or machining proof.
import { readFile,writeFile,mkdir } from 'node:fs/promises';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import * as project from '../packages/project/index.js';
import { assertFrozenProjectFixture } from './project-contract-qualification.mjs';

const root=fileURLToPath(new URL('../',import.meta.url));
const sha=(bytes)=>createHash('sha256').update(bytes).digest('hex');
const read=(name)=>readFile(path.join(root,name));
const clone=(value)=>structuredClone(value);
const canonical=(value)=>project.canonicalJson(value);
const sourceFiles=['Cargo.toml','Cargo.lock','crates/chipwise-project/Cargo.toml','crates/chipwise-project/src/lib.rs','crates/chipwise-project/examples/contract_json.rs','packages/project/index.js','packages/project/example-project.json','tests/fixtures/browser-cam/vise-plate.json'];
async function hashes(){return Object.fromEntries(await Promise.all(sourceFiles.map(async(name)=>[name,sha(await read(name))])));}
const before=await hashes();
const sample=JSON.parse(await read('packages/project/example-project.json'));
const scene=JSON.parse(await read('tests/fixtures/browser-cam/vise-plate.json'));
const store=new project.ProjectStore(sample);
store.transact('Author manual hole and nominal vise geometry',(draft)=>{
  draft.setups[0].fixtures=clone(scene.setup.fixtures);
  const setup=draft.setups[0].id;
  const geometry=project.createGeometryReference(draft.source,{selection:'manual',definition:{kind:'hole',units:'mm',space:'setup',setupId:setup,center:[35,25],diameter:5,top_z:-1,bottom_z:-8,bottom:'flat',exit_clear_mm:null}});
  draft.features.push(project.createFeature({id:'feature-authored-hole',origin:'manual',geometry,values:{kind:{user:'hole'},diameter:{user:5}}}));
  draft.operations.push(project.createOperation({id:'operation-authored-hole',origin:'manual',setupId:setup,featureIds:['feature-authored-hole'],values:{kind:{user:'holes'},feed_mm_min:{auto:100,tool:200,user:null},spindle_rpm:{auto:1000,tool:2000,user:1500}}}));
});
const editedBeforeReopen=store.document;
store.reopen(store.save());
if(store.revision!==editedBeforeReopen.revision+1)throw new Error('JS store reopen did not advance the request-invalidating revision');
const edited=clone(store.document);
const regenerated=clone(edited);
project.resetOverride(regenerated.operations[1],'feed_mm_min');
const feature=regenerated.features[0];
project.reconcileDetection(regenerated,{features:[{id:'renumbered-extractor-hole',sourceKey:feature.sourceKey,geometry:clone(feature.geometry),automatic:{kind:'hole',diameter:6.6}}],operations:[{id:'renumbered-extractor-operation',sourceKey:regenerated.operations[0].sourceKey,setupId:'transient-wrong-setup',featureIds:['wrong-feature'],automatic:{kind:'holes',diameter:6.6,feed_mm_min:333}}]});
const stale=clone(edited);stale.source.contentHash='sha256:replacement-source';
const legacy=clone(sample);legacy.schemaVersion=0;legacy.source.hash=legacy.source.contentHash;delete legacy.source.contentHash;delete legacy.setups[0].fixtures;
const unknownSource=clone(sample);unknownSource.source.unrecognizedBinding='untrusted';
const unknownResolution=clone(sample);unknownResolution.features[0].geometry.resolution.unrecognizedBinding='untrusted';
const stamp=(document)=>({requestId:'project-contract-proof',projectId:document.id,projectRevision:document.revision,sourceHash:document.source.contentHash,projectFingerprint:project.projectFingerprint(document)});
const cases=[
  {id:'canonical-existing-high-jaw-sample',document:sample,options:{},documentAccepted:true,planAccepted:true},
  {id:'edited-reopened-manual-hole-vise-null-precedence',document:edited,options:{},documentAccepted:true,planAccepted:true},
  {id:'reset-and-detector-regeneration-preserves-manual-intent',document:regenerated,options:{},documentAccepted:true,planAccepted:true},
  {id:'stale-source-binding-saves-but-blocks-generation',document:stale,options:{},documentAccepted:true,planAccepted:false},
  {id:'v0-migration-and-absent-fixtures',document:legacy,options:{},documentAccepted:true,planAccepted:true},
  {id:'unknown-source-identity-field-rejected',document:unknownSource,options:{},documentAccepted:false,planAccepted:false},
  {id:'unknown-resolution-field-rejected',document:unknownResolution,options:{},documentAccepted:false,planAccepted:false},
  {id:'unknown-feature-binding-rejected',document:sample,options:{featureBindings:{'foreign-feature':['holes:999']},inputStamp:stamp(sample)},documentAccepted:true,planAccepted:false},
  {id:'malformed-feature-binding-rejected',document:sample,options:{featureBindings:{[sample.features[0].id]:'holes:999'},inputStamp:stamp(sample)},documentAccepted:true,planAccepted:false},
  {id:'unknown-derived-operation-rejected',document:sample,options:{operationInputs:{'foreign-operation':{positions:[]}},inputStamp:stamp(sample)},documentAccepted:true,planAccepted:false},
];
const fixturePath='tests/fixtures/browser-cam/project-contract/cases.json';
const frozen={schemaVersion:1,sourceSha256:before,cases};
let lockQualification=null,qualificationBytes=null;
const qualificationPath='tests/fixtures/browser-cam/project-contract/consumer-lock-qualification.json';
if(process.argv.includes('--write-fixtures')){
  await mkdir(path.dirname(path.join(root,fixturePath)),{recursive:true});
  await writeFile(path.join(root,fixturePath),JSON.stringify(frozen,null,2)+'\n');
}else{
  const fixtureBytes=await read(fixturePath),existing=JSON.parse(fixtureBytes);
  if(canonical(existing)!==canonical(frozen))qualificationBytes=await read(qualificationPath);
  lockQualification=assertFrozenProjectFixture(fixtureBytes,frozen,qualificationBytes?JSON.parse(qualificationBytes):null,canonical);
}
function jsProjection(input){
  try{
    const document=project.openProject(input.document);
    let plan;try{plan={accepted:true,value:project.resolvedPlan(document,input.options)};}catch(error){plan={accepted:false,error:error.message};}
    return {accepted:true,normalizedDocument:document,roundTripDocument:project.openProject(project.serializeProject(document)),fingerprint:project.projectFingerprint(document),issues:project.generationIssues(document),plan,operations:document.operations.map((operation)=>({id:operation.id,values:project.resolvedValues(operation),origins:project.fieldOrigins(operation)}))};
  }catch(error){return {accepted:false,error:error.message};}
}
const native=spawnSync('cargo',['run','--quiet','--locked','--manifest-path',path.join(root,'Cargo.toml'),'-p','chipwise-project','--example','contract_json'],{cwd:root,encoding:'utf8',maxBuffer:32*1024*1024,env:{...process.env,CARGO_TARGET_DIR:path.join(tmpdir(),'chipwise-project-contract-native')},input:cases.map((value)=>JSON.stringify(value)).join('\n')+'\n'});
if(native.status!==0)throw new Error(`Native project runner failed: ${native.error?.message??native.stderr}`);
const rust=native.stdout.trim().split('\n').map(JSON.parse);
if(rust.length!==cases.length)throw new Error('Native output count differs from bounded inputs');
const failures=[],results=[];
for(const [index,input]of cases.entries()){
  const js=jsProjection(input),rs=rust[index];
  const defects=[];
  for(const [language,result]of [['JS',js],['Rust',rs]]){
    if(result.accepted!==input.documentAccepted)defects.push(`${language}: document accepted=${result.accepted}, expected ${input.documentAccepted}`);
    if(result.accepted&&result.plan.accepted!==input.planAccepted)defects.push(`${language}: plan accepted=${result.plan.accepted}, expected ${input.planAccepted}`);
  }
  if(js.accepted!==rs.accepted)defects.push('Cross-language document acceptance mismatch');
  if(js.accepted&&rs.accepted){
    for(const field of ['normalizedDocument','roundTripDocument','fingerprint','issues','operations'])if(canonical(js[field])!==canonical(rs[field]))defects.push(`Cross-language ${field} mismatch`);
    if(js.plan.accepted!==rs.plan.accepted)defects.push('Cross-language resolvedPlan acceptance mismatch');
    if(js.plan.accepted&&rs.plan.accepted&&canonical(js.plan.value)!==canonical(rs.plan.value))defects.push('Cross-language resolvedPlan JSON mismatch');
  }
  const result={id:input.id,passed:defects.length===0,jsAccepted:js.accepted,rustAccepted:rs.accepted,jsPlanAccepted:js.plan?.accepted??false,rustPlanAccepted:rs.plan?.accepted??false,defects,jsError:js.error??js.plan?.error??null,rustError:rs.error??rs.plan?.error??null};
  results.push(result);failures.push(...defects.map((defect)=>`${input.id}: ${defect}`));
}
const after=await hashes();if(canonical(before)!==canonical(after))failures.push('Project source changed during bounded cross-language run');
if(qualificationBytes&&!qualificationBytes.equals(await read(qualificationPath)))failures.push('Project lock qualification receipt changed during bounded run');
console.log(JSON.stringify({passed:failures.length===0,cases:cases.length,sourceSha256:before,fixtureSha256:sha(await read(fixturePath)),lockQualification:lockQualification?{...lockQualification,receiptSha256:sha(qualificationBytes)}:null,results,failures,intentionalLayerDifferences:['JS ProjectStore owns transactions, undo, generation nonces and reopen revision advancement; Rust consumes the resulting saved intent.','JSON key order and number spelling are normalized; values, null presence, arrays, fingerprints and plans compare exactly.','Language-specific error wording is retained as evidence but is not an acceptance difference.','Readiness validates target/fixture representability; the high-jaw fixture remains an unsafe regression, not collision clearance.','A reviewed exact consumer lock can be qualified separately; frozen fixture source hashes retain their original oracle authorship.']},null,2));
if(failures.length)process.exitCode=1;
