import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {createProfileStore,createProfileSnapshot,validateProfileSnapshot,retainToolReferences,ProfileError} from '../demo/profile-store.js';
const seedLibrary=JSON.parse(await readFile(new URL('../demo/tools.json',import.meta.url)));
function storage(){const data=new Map();return {getItem:key=>data.get(key)??null,setItem:(key,value)=>data.set(key,value),data};}
const open=(s=null)=>createProfileStore({seedLibrary,storage:s});
const ready=async(store,selection)=>{const result=await createProfileSnapshot(store.state,selection);assert.equal(result.status,'ready',JSON.stringify(result));return result.snapshot;};
test('profiles persist identities/revisions and notify before the storage mutation',()=>{
  const disk=storage(),store=open(disk),events=[];const start=disk.getItem('chipwise.profiles.v1');
  const unsubscribe=store.subscribe(event=>events.push({phase:event.phase,revision:event.revision,stored:disk.getItem('chipwise.profiles.v1')}));
  const machine=store.copyMachine(store.state.selection.machineId,{name:'User LinuxCNC profile'});
  assert.equal(events[0].phase,'before');assert.equal(events[0].stored,start);assert.equal(events[1].phase,'after');assert.notEqual(events[1].stored,start);
  const restored=open(disk);assert.deepEqual(restored.state,store.state);assert.equal(restored.state.machines.find(row=>row.id===machine.id).name,'User LinuxCNC profile');
  const detached=store.state;detached.machines[0].max_spindle_rpm=1;assert.notEqual(store.state.machines[0].max_spindle_rpm,1);unsubscribe();
});
test('copying tools preserves declared H policy while IDs and T mappings stay unambiguous',()=>{
  const store=open(),lib=store.state.selection.libraryId;
  const follows=store.copyTool(lib,'em12');assert.notEqual(follows.id,'em12');assert.notEqual(follows.number,1);assert(!Object.hasOwn(follows,'length_register'));
  store.updateTool(lib,'em8',{length_register:55});const assigned=store.copyTool(lib,'em8');assert.equal(assigned.length_register,55);
  const before=store.exportJSON();assert.throws(()=>store.updateTool(lib,assigned.id,{number:1}),error=>error instanceof ProfileError&&error.issues[0].path.endsWith('number'));assert.equal(store.exportJSON(),before);
  assert.throws(()=>store.updateTool(lib,'em12',{id:'renamed'}),ProfileError);
});
test('deleting selected profiles or posted automatic tools preserves unresolved references',async()=>{
  const store=open(),selection={...store.state.selection,toolRefs:[{operationId:'top-1-facing',setupId:'top',libraryId:store.state.selection.libraryId,toolId:'em12'}]};
  store.removeTool(selection.libraryId,'em12');const unresolved=await createProfileSnapshot(store.state,selection);assert.equal(unresolved.status,'unresolved');assert(unresolved.issues.some(issue=>issue.code==='PROFILE_TOOL_UNRESOLVED'));
  assert.equal(selection.toolRefs[0].toolId,'em12');store.removeMachine(selection.machineId);assert.equal(store.state.selection.machineId,selection.machineId);assert.equal((await createProfileSnapshot(store.state)).status,'unresolved');
  store.removeLibrary(selection.libraryId);assert.equal(store.state.selection.libraryId,selection.libraryId);assert.equal((await createProfileSnapshot(store.state)).status,'unresolved');
});
test('snapshot identity changes with actual profile edits but not posted-reference bookkeeping',async()=>{
  const store=open(),initial=await ready(store);const selection=retainToolReferences(store.state.selection,{export:{eligible:true},programs:[{setup:'top',settings:[{id:'top-1-facing',tool:'em12'}]}]});
  const retained=await ready(store,selection);assert.equal(initial.id,retained.id);await validateProfileSnapshot(retained);
  store.updateMachine(store.state.selection.machineId,{max_spindle_rpm:4250});const edited=await ready(store,selection);assert.notEqual(edited.id,initial.id);assert.equal(edited.library.machine.max_spindle_rpm,4250);
  const changed=structuredClone(edited);changed.library.machine.max_spindle_rpm=20000;await assert.rejects(validateProfileSnapshot(changed),error=>error.code==='PROFILE_SNAPSHOT_MISMATCH');
});
test('per-setup selections capture distinct libraries/machines/work offsets without live configuration',async()=>{
  const store=open(),lib=store.copyLibrary(store.state.selection.libraryId,{name:'Second fixture tools'}),machine=store.copyMachine(store.state.selection.machineId,{name:'User Tormach LinuxCNC'});
  store.updateMachine(machine.id,{max_spindle_rpm:4250,travel_mm:[500,300,400],job:{clearance_mm:15}});
  const selection={...store.state.selection,setups:{top:{libraryId:lib.id,machineId:machine.id,work_offset:2}}};
  const snapshot=await ready(store,selection);await validateProfileSnapshot(snapshot);assert.equal(snapshot.setupProfiles.top.machine.max_spindle_rpm,4250);assert.equal(snapshot.setupProfiles.top.work_offset,2);assert.equal(snapshot.setupProfiles.top.clearance_mm,15);assert.notEqual(snapshot.setupProfiles.top.tools[0].id,snapshot.library.tools[0].id);
  store.removeLibrary(lib.id);assert.equal((await createProfileSnapshot(store.state,selection)).status,'unresolved');assert.equal(selection.setups.top.libraryId,lib.id);
});
test('bad imports/unsupported fields are atomic and storage failures surface without silent reset',()=>{
  const disk=storage(),store=open(disk),before=store.exportJSON();const invalid=JSON.parse(before);invalid.machines[0].torque_nm=20;
  assert.throws(()=>store.importJSON(JSON.stringify(invalid)),ProfileError);assert.equal(store.exportJSON(),before);assert.equal(disk.getItem('chipwise.profiles.v1'),JSON.stringify(JSON.parse(before)));
  assert.throws(()=>store.importJSON(before,{mode:'merge'}),ProfileError);assert.equal(store.exportJSON(),before);
  assert.throws(()=>store.updateMachine(store.state.selection.machineId,{max_feed_mm_min:0}),ProfileError);
  disk.setItem('chipwise.profiles.v1','{bad json');assert.throws(()=>open(disk),error=>error.code==='PROFILE_STORAGE_INVALID');assert.equal(disk.getItem('chipwise.profiles.v1'),'{bad json');
  const blocked=open();assert.throws(()=>createProfileStore({seedLibrary,storage:{getItem:()=>null,setItem:()=>{throw new Error('quota');}}}),error=>error.code==='PROFILE_STORAGE_FAILED');assert(blocked.state.revision===1);
});
test('new library/tool/machine records work from templates and remain editable through one authority',async()=>{
  const store=open(),library=store.createLibrary({name:'My local tools'});
  const tool=store.createTool(library.id,store.toolTemplate('end_mill'));assert.match(tool.id,/^tool-/);assert.equal(tool.revision,1);
  const template=store.machineTemplate();template.name='My user-configured LinuxCNC machine';template.max_spindle_rpm=4250;
  const machine=store.createMachine(template);store.select({libraryId:library.id,machineId:machine.id});
  store.updateLibrary(library.id,{name:'Edited local tools',defaults:{drill_tolerance_mm:0.04}});
  const snapshot=await ready(store);await validateProfileSnapshot(snapshot);assert.equal(snapshot.library.tools[0].id,tool.id);assert.equal(snapshot.library.machine.max_spindle_rpm,4250);assert.equal(snapshot.library.drill_tolerance_mm,0.04);
  const restored=open();restored.importJSON(store.exportJSON());assert.equal(restored.state.selection.libraryId,library.id);
});
test('failed persistence leaves profile state unchanged after synchronous output revocation notification',()=>{
  const disk=storage(),store=open(disk),before=store.exportJSON(),phases=[];store.subscribe(event=>phases.push(event.phase));disk.setItem=()=>{throw new Error('quota');};
  assert.throws(()=>store.updateMachine(store.state.selection.machineId,{max_spindle_rpm:4250}),error=>error.code==='PROFILE_STORAGE_FAILED');assert.equal(store.exportJSON(),before);assert.deepEqual(phases,['before']);
});
