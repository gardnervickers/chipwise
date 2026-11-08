const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
const fixture=require('./fixtures/cutting-profile-ui-results.json'),realCase=name=>fixture.cases.find(c=>c.name===name);
const start=source.indexOf('\nfunction receive('),end=source.indexOf('\n',start+1);
function runtime(state){
 const sandbox={W,states:{'1':state},busy:true,calculating:new Set(['1']),queue:new Set(),persist:()=>{},render:()=>{},status:()=>{},schedule:()=>{}};
 vm.createContext(sandbox);vm.runInContext(source.slice(start,end),sandbox);return sandbox;
}
// A recalculation that starts from a snapshot (a tool saved elsewhere) must not leave the old failure on the card.
test('a successful result clears the previous calculation error',()=>{
 const state={revision:'r1',error:'T22 has no tool material. Enter it on the card to calculate.',tool_report:[{key:'tool_material',status:'missing'}],failure:{revision:'r1',missing:[{key:'hole_depth_mm'}]}};
 const s=runtime(state);s.receive('batch_result',{ok:true,results:[{id:'1',revision:'r1',payload:{ok:true}}]});
 assert.equal(state.error,'');assert.equal(state.tool_report,null);assert.equal(state.failure,null);
});
test('a failed result still records its error and report',()=>{
 const state={revision:'r1',error:''};
 const s=runtime(state);s.receive('batch_result',{ok:true,results:[{id:'1',revision:'r1',payload:{ok:false,error:'T22 has no stickout.',tool_values:[{key:'stickout_mm'}]}}]});
 assert.equal(state.error,'T22 has no stickout.');assert.deepEqual(state.tool_report,[{key:'stickout_mm'}]);
});
test('the worker’s missing profile inputs are kept for that revision only',()=>{
 const state={revision:'r1',error:''},payload=realCase('Missing hole depth').result;
 runtime(state).receive('batch_result',{ok:true,results:[{id:'1',revision:'r1',payload}]});
 assert.deepEqual(state.failure,{revision:'r1',missing:[{key:'hole_depth_mm',label:'Hole depth',unit:'mm'}],load_status:null});
 // A reply for an older revision changes nothing.
 const newer={revision:'r2',error:''};runtime(newer).receive('batch_result',{ok:true,results:[{id:'1',revision:'r1',payload}]});assert.equal(newer.failure,undefined);
});
