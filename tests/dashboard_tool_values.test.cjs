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
console.log('tool values ok');
