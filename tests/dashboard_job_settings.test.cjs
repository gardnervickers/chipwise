const test=require('node:test'),assert=require('node:assert/strict');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const ctx={operation:{id:'1',strategy:'adaptive2d'},supported:true,tool:{guid:'t',type:'flat end mill',geometry:{DC:6,NOF:3,LCF:18,LB:25}},parameters:{},capabilities:{mode:'model'}};
test('only overridden bounds, profile and load are saved, with length display modes',()=>{
 const s=W.initial(ctx,null);assert.equal(W.savedSettings(s),null);
 W.setInput(s,'max_doc_mm',4);W.setInput(s,'cutting_profile','slotting');W.setInput(s,'cut_load_percent',30);(s.bound_modes||={}).max_doc_mm='length';
 assert.deepEqual(W.savedSettings(s),{max_doc_mm:4,cutting_profile:'slotting',cut_load_percent:30,bound_modes:{max_doc_mm:'length'}});
 W.setInput(s,'max_woc_mm',NaN);assert.equal(Object.hasOwn(W.savedSettings(s),'max_woc_mm'),false);
 // Retired settings are never written, even if an old state still carries them.
 s.defaults.aggressiveness=50;s.aggressiveness=80;s.overrides.aggressiveness=true;s.defaults.calculation_mode='default';s.calculation_mode='hsm';s.overrides.calculation_mode=true;
 const saved=W.savedSettings(s);assert.equal(Object.hasOwn(saved,'aggressiveness'),false);assert.equal(Object.hasOwn(saved,'calculation_mode'),false);
});
test('adopting saved settings sets them and returns others to defaults',()=>{
 const s=W.initial(ctx,null);W.setInput(s,'max_woc_mm',2);W.setInput(s,'cut_load_percent',20);
 assert.equal(W.adoptSettings(s,{max_doc_mm:5,cutting_profile:'slotting',bound_modes:{max_doc_mm:'length'}}),true);
 assert.equal(s.max_doc_mm,5);assert.equal(s.overrides.max_doc_mm,true);assert.equal(s.max_woc_mm,null);assert.equal(s.overrides.max_woc_mm,false);assert.equal(s.bound_modes.max_doc_mm,'length');
 assert.equal(s.cutting_profile,'slotting');assert.equal(s.cut_load_percent,50);assert.equal(s.overrides.cut_load_percent,false);
 assert.equal(W.adoptSettings(s,{max_doc_mm:5,cutting_profile:'slotting',bound_modes:{max_doc_mm:'length'}}),false);
});
test('document changes win, otherwise the palette writes',()=>{
 assert.deepEqual(W.docSync({local:null,doc:{a:1},seen:undefined}),{adopt:{a:1},seen:{a:1},write:false});
 assert.deepEqual(W.docSync({local:{a:2},doc:null,seen:undefined}),{adopt:undefined,seen:null,write:true});
 assert.deepEqual(W.docSync({local:{a:2},doc:{a:3},seen:{a:1}}),{adopt:{a:3},seen:{a:3},write:false});
 assert.equal(W.docSync({local:{b:1,a:2},doc:{a:2,b:1},seen:{a:2,b:1}}).write,false);
 assert.equal(W.docSync({local:null,doc:{a:2},seen:{a:2}}).write,true);
});
