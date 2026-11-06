const test=require('node:test'),assert=require('node:assert/strict');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const ctx={operation:{id:'1',strategy:'adaptive2d'},supported:true,tool:{guid:'t',type:'flat end mill',geometry:{DC:6,NOF:3,LCF:18,LB:25}},parameters:{},capabilities:{mode:'model'}};
test('only overridden bounds and modes are saved, with length display modes',()=>{
 const s=W.initial(ctx,null);assert.equal(W.savedSettings(s),null);
 W.setInput(s,'max_doc_mm',4);W.setInput(s,'calculation_mode','roughing');W.setInput(s,'aggressiveness',80);(s.bound_modes||={}).max_doc_mm='length';
 assert.deepEqual(W.savedSettings(s),{max_doc_mm:4,calculation_mode:'roughing',bound_modes:{max_doc_mm:'length'}});
 W.setInput(s,'max_woc_mm',NaN);assert.equal(Object.hasOwn(W.savedSettings(s),'max_woc_mm'),false);
});
test('adopting saved settings sets them and returns others to defaults',()=>{
 const s=W.initial(ctx,null);W.setInput(s,'max_woc_mm',2);
 assert.equal(W.adoptSettings(s,{max_doc_mm:5,bound_modes:{max_doc_mm:'length'}}),true);
 assert.equal(s.max_doc_mm,5);assert.equal(s.overrides.max_doc_mm,true);assert.equal(s.max_woc_mm,6);assert.equal(s.overrides.max_woc_mm,false);assert.equal(s.bound_modes.max_doc_mm,'length');
 assert.equal(W.adoptSettings(s,{max_doc_mm:5,bound_modes:{max_doc_mm:'length'}}),false);
});
test('document changes win, otherwise the palette writes',()=>{
 assert.deepEqual(W.docSync({local:null,doc:{a:1},seen:undefined}),{adopt:{a:1},seen:{a:1},write:false});
 assert.deepEqual(W.docSync({local:{a:2},doc:null,seen:undefined}),{adopt:undefined,seen:null,write:true});
 assert.deepEqual(W.docSync({local:{a:2},doc:{a:3},seen:{a:1}}),{adopt:{a:3},seen:{a:3},write:false});
 assert.equal(W.docSync({local:{b:1,a:2},doc:{a:2,b:1},seen:{a:2,b:1}}).write,false);
 assert.equal(W.docSync({local:null,doc:{a:2},seen:{a:2}}).write,true);
});
