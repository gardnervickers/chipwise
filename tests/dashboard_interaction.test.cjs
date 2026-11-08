const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
function runtime(){
 const fixture=require('./fixtures/cutting-profile-ui-results.json');
 const ctx={operation:{id:'1',name:'Adaptive',strategy:'adaptive2d'},supported:true,fingerprint:'original',tool:{guid:'t',type:'flat end mill',geometry:{DC:6,LCF:18,LB:25}},capabilities:{mode:'model',profile_scope:{mode:'model'}},parameters:{}};
 const state=W.initial(ctx,null);ctx.can_apply=true;ctx.result=fixture.cases.find(c=>c.name==='Adaptive load 50').result;ctx.result_revision=state.revision;
 const sandbox={W,drafts:new Map(),states:{'1':state},get:()=>ctx,scale:()=>1,workspace:{editing:false},calculating:new Set(),queue:new Set(),dragging:false,catalog:fixture.catalog,profileStatus:()=>'ready',render:()=>{},schedule:()=>{},change:ids=>{sandbox.changed=ids;state.revision=W.revision();state.applied=null}};
 vm.createContext(sandbox);vm.runInContext(source.slice(source.indexOf('function hasDraft('),source.indexOf('function phaseHtml(')),sandbox);
 vm.runInContext(source.slice(source.indexOf('function commitInput('),source.indexOf('\nfunction validate(')),sandbox);
 return {s:sandbox,c:ctx,state,run:code=>vm.runInContext(code,sandbox)};
}
test('typing is a draft: bounds and revision stay intact, Apply is blocked, and Enter/blur commit once',()=>{
 const t=runtime(),original=t.state.revision;t.s.drafts.set('1:max_doc_mm',{id:'1',field:'max_doc_mm',text:'50%',bound:true});
 assert.equal(t.run('canApply(get(),states["1"])'),false);assert.equal(t.run('phase(get(),states["1"]).text'),'Editing inputs');
 assert.equal(t.run('draftState(get(),states["1"]).max_doc_mm'),9);assert.equal(t.state.max_doc_mm,null);assert.equal(t.state.revision,original);
 t.s.el={dataset:{id:'1',field:'max_doc_mm',bound:'true'},value:'50%'};t.run('commitInput(el)');assert.equal(t.state.max_doc_mm,9);assert.notEqual(t.state.revision,original);assert.equal(t.s.drafts.size,0);
 const committed=t.state.revision;t.run('commitInput(el)');assert.equal(t.state.revision,committed);
});
test('draft validation exposes invalid text without destroying the last committed input',()=>{
 const t=runtime();t.s.drafts.set('1:max_doc_mm',{id:'1',field:'max_doc_mm',text:'1..',bound:true});
 assert.equal(t.run('invalidFields(get(),states["1"]).max_doc_mm'),true);assert.equal(t.state.max_doc_mm,null);assert.equal(t.run('canApply(get(),states["1"])'),false);
});
test('an old calculation revision cannot become Apply-ready after a newer edit',()=>{
 const t=runtime();assert.equal(t.run('canApply(get(),states["1"])'),true);t.state.revision=W.revision();assert.equal(t.run('canApply(get(),states["1"])'),false);
 t.c.result_revision=t.state.revision;assert.equal(t.run('canApply(get(),states["1"])'),true);
});
test('changing setup material stops propagation at an explicit downstream material',()=>{
 const operations=['a','b','c','d'].map(id=>({operation:{id,strategy:'adaptive2d'},tool:{geometry:{DC:6,LCF:18,LB:25}},capabilities:{mode:'model'},parameters:{}}));
 const workspace={setups:operations.map(c=>({id:c.operation.id,operations:[c]}))},setups={a:{material:'aluminum'},b:{material:''},c:{material:'brass'},d:{material:''}},preferences={material:'aluminum'};
 const listeners={},s={W,workspace,setups,preferences,states:Object.fromEntries(operations.map(c=>[c.operation.id,W.initial(c,null)])),allOps:()=>operations,group:id=>workspace.setups.find(g=>g.id===id),materialFor:id=>W.setupMaterial(workspace,setups,id,preferences.material),change:ids=>s.changed=ids,persist:()=>{},render:()=>{},$:()=>({addEventListener:(name,fn)=>listeners[name]=fn})};
 vm.createContext(s);vm.runInContext(source.slice(source.indexOf("$('operations').addEventListener('change'"),source.indexOf("$('operations').addEventListener('keydown'")),s);
 listeners.change({target:{dataset:{setupField:'material',setup:'a'},value:'a36_hot_rolled'}});
 assert.deepEqual(Array.from(s.changed),['a','b']);assert.equal(s.materialFor('c'),'brass');assert.equal(s.materialFor('d'),'brass');
});
