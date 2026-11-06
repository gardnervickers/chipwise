const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
function runtime(){
 let resolve,reject;const pending=new Promise((a,b)=>{resolve=a;reject=b});
 const state={revision:'old',error:''},messages=[],snapshots=[];
 const sandbox={sourceMetric:()=>[null,null],W:require('../fusion_addins/MymillCuttingData/workspace_state.js'),workspace:{document_id:'a',editing:false},states:{'1':state},preferences:{regenerate:false},busy:false,canApply:()=>true,get:()=>({}),hasDraft:()=>false,footer:()=>{},bridge:async()=>pending,read:async()=>{sandbox.reads=(sandbox.reads||0)+1},snapshot:d=>{snapshots.push(d);sandbox.workspace=d},render:()=>{},persist:()=>{},status:t=>messages.push(t)};
 vm.createContext(sandbox);vm.runInContext(source.slice(source.indexOf('async function apply('),source.indexOf('\nfunction receive(')),sandbox);
 const response={results:[{id:'1',applied:true}],workspace:{document_id:'a',setups:[{operations:[{operation:{id:'1'},fingerprint:'after'}]}]}};
 return {s:sandbox,state,messages,snapshots,response,resolve,reject,apply:()=>vm.runInContext('apply(["1"])',sandbox)};
}
test('Apply receipt labels exactly the submitted revision',async()=>{const t=runtime(),done=t.apply();t.resolve(t.response);await done;assert.equal(t.state.applied,'old');assert.equal(t.state.applied_fingerprint,'after');assert.equal(t.s.busy,false)});
test('editing during Apply cannot mark the newer recipe as Applied',async()=>{const t=runtime(),done=t.apply();t.state.revision='new';t.resolve(t.response);await done;assert.equal(t.state.applied,undefined);assert.match(t.messages[0],/Newer edits still need Apply/);assert.equal(t.snapshots.length,1)});
test('a numeric draft during Apply also prevents an Applied label',async()=>{const t=runtime(),done=t.apply();t.s.hasDraft=()=>true;t.resolve(t.response);await done;assert.equal(t.state.applied,undefined)});
test('changing documents ignores old Apply success and refreshes the active document',async()=>{const t=runtime(),done=t.apply();t.s.workspace={document_id:'b'};t.s.states={'1':{revision:'new'}};t.resolve(t.response);await done;assert.equal(t.snapshots.length,0);assert.equal(t.s.states['1'].applied,undefined);assert.equal(t.s.workspace.document_id,'b');assert.equal(t.s.reads,1)});
test('changing documents ignores an old Apply failure too',async()=>{const t=runtime(),done=t.apply();t.s.workspace={document_id:'b'};t.reject(Error('Old operation failed'));await done;assert.equal(t.s.reads,1);assert.equal(t.messages.length,0);assert.equal(t.s.workspace.document_id,'b')});
