const assert=require('assert');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const report=[{key:'stickout_mm',label:'Stickout',kind:'length',status:'missing',value:27},{key:'flutes',label:'Flute count',kind:'count',status:'tool',value:3},{key:'helix_angle_deg',label:'Helix angle',kind:'angle',status:'assumed',value:30}];
// A failed attempt's report drives the card until a current result replaces it.
const ctx={operation:{id:'1'},tool:{guid:'g'},tool_values:{},result:null,result_revision:null};
const state={revision:'r1',tool_report:report};
assert.ok(W.missingToolValues(ctx,state));
assert.deepEqual(W.toolValueRows(ctx,state).map(r=>r.key),['stickout_mm','helix_angle_deg']);
const done={...ctx,result:{ok:true,tool_values:[{...report[0],status:'entered',value:19},report[1],report[2]]},result_revision:'r1'};
assert.ok(!W.missingToolValues(done,state));
// Entered but unsaved values stay on the card; saved ones drop off.
assert.deepEqual(W.toolValueRows(done,state,{stickout_mm:19}).map(r=>r.key),['stickout_mm','helix_angle_deg']);
const saved={...done,tool_values:{stickout_mm:19}};
assert.deepEqual(W.toolValueRows(saved,state,{stickout_mm:19}).map(r=>r.key),['helix_angle_deg']);
assert.deepEqual(W.unsavedToolValues(saved,{stickout_mm:19,helix_angle_deg:35}),{helix_angle_deg:35});
assert.deepEqual(W.toolValues(saved,{helix_angle_deg:35}),{stickout_mm:19,helix_angle_deg:35});
// Parsing: inches become millimeters; bad values are rejected; empty clears.
assert.deepEqual(W.parseToolValue('length','1',25.4),{value:25.4});
assert.deepEqual(W.parseToolValue('length',' ',25.4),{clear:true});
assert.ok(W.parseToolValue('length','-2').error&&W.parseToolValue('count','2.5').error&&W.parseToolValue('angle','90').error&&W.parseToolValue('choice','steel').error);
assert.deepEqual(W.parseToolValue('choice','hss'),{value:'hss'});
// Chamfer contact geometry: a full included angle strictly between 0 and 180, and a tip diameter that may be 0 (pointed).
assert.deepEqual(W.parseToolValue('angle','90',1,'included_angle_deg'),{value:90});assert.deepEqual(W.parseToolValue('angle','120',1,'included_angle_deg'),{value:120});
for(const bad of ['0','180','-5','abc'])assert.ok(W.parseToolValue('angle',bad,1,'included_angle_deg').error,bad);
assert.deepEqual(W.parseToolValue('length','0',25.4,'tip_diameter_mm'),{value:0});assert.deepEqual(W.parseToolValue('length','.02',25.4,'tip_diameter_mm'),{value:.508});
assert.ok(W.parseToolValue('length','-0.1',1,'tip_diameter_mm').error);
// Zero stays invalid for every ordinary length, and helix stays within the worker's 89° limit.
for(const key of ['stickout_mm','flute_length_mm'])assert.ok(W.parseToolValue('length','0',1,key).error,key);
assert.ok(W.parseToolValue('angle','89.5',1,'helix_angle_deg').error);assert.deepEqual(W.parseToolValue('angle','35',1,'helix_angle_deg'),{value:35});
assert.ok(W.parseToolValue('count','65',1,'flutes').error);
// The real worker's MissingToolValues for a chamfer mill: the angle is needed and the tip shows beside it.
const fixture=require('./fixtures/cutting-profile-ui-results.json'),missing=fixture.cases.find(c=>c.name==='Missing chamfer angle').result;
const chamfer={operation:{id:'9'},tool:{guid:'c'},tool_values:{},result:null},failed={revision:'r9'};W.recordOutcome(failed,missing);
assert.ok(W.missingToolValues(chamfer,failed));
assert.deepEqual(W.toolValueRows(chamfer,failed).map(r=>[r.key,r.status]),[['stickout_mm','assumed'],['helix_angle_deg','assumed'],['included_angle_deg','missing'],['tip_diameter_mm','tool']]);
// Once declared and saved, the calculated result asks for neither.
const declared=fixture.cases.find(c=>c.name==='Declared chamfer geometry');
const done9={...chamfer,tool_values:{included_angle_deg:90,tip_diameter_mm:0},result:declared.result,result_revision:'r9'};
assert.ok(!W.missingToolValues(done9,failed));assert.deepEqual(W.toolValueRows(done9,failed).map(r=>r.key),['stickout_mm','helix_angle_deg']);
// An entered zero tip survives as an unsaved value (0 is not "empty").
assert.deepEqual(W.unsavedToolValues(chamfer,{tip_diameter_mm:0}),{tip_diameter_mm:0});
// A modeled chamfer whose cutting controls Fusion can write: the missing angle blocks only the modeled profile;
// Existing cutting data has no load model, so it applies without that tool data.
{
 const source=require('node:fs').readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8'),vm=require('node:vm'),catalog=fixture.catalog;
 const sandbox={W,catalog,hasDraft:()=>false,invalidFields:(c,s)=>W.invalidFields(c,s,catalog)};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('function canApply('),source.indexOf('function phase(')),sandbox);const canApply=(c,s)=>vm.runInContext('canApply',sandbox)(c,s);
 const k=fixture.cases.find(c=>c.name==='Missing chamfer angle'),existing=fixture.cases.find(c=>c.name==='Source data').result;
 const op={...k.context,capabilities:{...k.context.capabilities,profile_scope:{mode:'model'},speed:{name:'tool_spindleSpeed',value:3000},feeds:[{name:'tool_feedCutting',unit_type:3,display_value:300}],passes:[]},can_apply:true};
 const s=W.initial(op,null);W.setInput(s,'cutting_profile','chamfering');W.recordOutcome(s,k.result);
 assert.ok(W.missingToolValues(op,s,catalog));
 // Choosing Existing cutting data is a new settings revision; the modeled attempt's report doesn't block it.
 W.setInput(s,'cutting_profile','source_data');s.revision=W.revision();
 assert.ok(!W.missingToolValues(op,s,catalog));assert.deepEqual(W.invalidFields(op,s,catalog),{});assert.deepEqual(W.missingInputs(op,s,catalog),[]);
 const done={...op,result:existing,result_revision:s.revision};assert.equal(W.resultBlocker(done,s,catalog),null);assert.ok(canApply(done,s));
 // A recipe from another settings revision, or controls Fusion can't write, stay refused.
 assert.ok(!canApply({...done,result_revision:'older'},s));assert.ok(!canApply({...done,can_apply:false},s));
 const unwritable=W.initial(op,null);W.setInput(unwritable,'cutting_profile','source_data');unwritable.baseline.tool_feedCutting=null;assert.ok(!canApply({...done,result_revision:unwritable.revision},unwritable));
 // Back on the modeled profile, the missing angle blocks again: tool data a modeled cut needs isn't waived.
 W.setInput(s,'cutting_profile','chamfering');assert.ok(W.missingToolValues(op,s,catalog));
}
console.log('tool values ok');
