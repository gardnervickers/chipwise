const test=require('node:test'),assert=require('node:assert/strict');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const ctx={operation:{id:'1',strategy:'contour2d'},supported:true,tool:{guid:'t',type:'flat end mill',geometry:{DC:6,LCF:18,LB:25}},parameters:{},capabilities:{mode:'model'}};

test('minimum is optional, accepts units and percent, and rejects crossed bounds',()=>{
 const s=W.initial(ctx,null);assert.equal(s.min_doc_mm,null);assert.deepEqual(W.invalidFields(ctx,s),{});
 assert.equal(W.boundPlaceholder(ctx,s,'min_doc_mm'),'Profile default');
 W.setBoundText(ctx,s,'min_doc_mm','50%');assert.equal(s.min_doc_mm,9);
 assert.equal(W.settings(ctx,s,{material:'aluminum'}).min_doc_mm,9);
 W.setBoundText(ctx,s,'min_doc_mm','.5 in',25.4);assert.equal(s.min_doc_mm,12.7);
 W.setBoundText(ctx,s,'max_doc_mm','10 mm');
 assert.equal(W.invalidFields(ctx,s).min_doc_mm,true);assert.equal(W.invalidFields(ctx,s).max_doc_mm,true);
 W.setBoundText(ctx,s,'min_doc_mm','');assert.equal(s.min_doc_mm,null);assert.deepEqual(W.invalidFields(ctx,s),{});
 for(const text of ['0','-1','oops']){W.setBoundText(ctx,s,'min_doc_mm',text);assert.equal(W.invalidFields(ctx,s).min_doc_mm,true)}
});

test('minimum persists in the document and reset clears it without changing another operation',()=>{
 const s=W.initial(ctx,null),other=W.initial({...ctx,operation:{id:'2',strategy:'contour2d'}},null);
 W.setBoundText(ctx,s,'min_doc_mm','5 mm');
 const saved=W.savedSettings(s);assert.deepEqual(saved,{min_doc_mm:5,bound_modes:{min_doc_mm:'length'}});
 const reopened=W.initial(ctx,null);W.adoptSettings(reopened,saved);assert.equal(reopened.min_doc_mm,5);
 assert.equal(reopened.bound_modes.min_doc_mm,'length');assert.equal(W.reset(ctx,reopened).min_doc_mm,null);
 assert.equal(other.min_doc_mm,null);
});

test('old palette state migrates without losing bounds and adopts the new saved minimum',()=>{
 const s=W.initial(ctx,null);W.setInput(s,'max_doc_mm',12);
 delete s.min_doc_mm;delete s.defaults.min_doc_mm;const before=s.revision;
 assert.equal(W.initial(ctx,s),s);assert.equal(s.max_doc_mm,12);assert.equal(s.min_doc_mm,null);assert.notEqual(s.revision,before);
 W.adoptSettings(s,{min_doc_mm:10,max_doc_mm:12});assert.equal(s.min_doc_mm,10);assert.equal(W.savedSettings(s).min_doc_mm,10);
});

test('drilling, threading and source-data modes do not send a minimum',()=>{
 for(const c of [{...ctx,operation:{strategy:'drill'}},{...ctx,operation:{strategy:'thread'}},{...ctx,capabilities:{mode:'model',profile_scope:{mode:'source_data',reason:'Retain source data.'}}}]){
  const s=W.initial(c,null);W.setInput(s,'min_doc_mm',5);assert.equal(W.settings(c,s,{}).min_doc_mm,undefined);
 }
 // The legacy capabilities.mode is not a source-data veto: a modeled contour still sends it.
 const legacy={...ctx,capabilities:{mode:'baseline',profile_scope:{mode:'model'}}},s=W.initial(legacy,null);W.setInput(s,'min_doc_mm',5);assert.equal(W.settings(legacy,s,{}).min_doc_mm,5);
});
