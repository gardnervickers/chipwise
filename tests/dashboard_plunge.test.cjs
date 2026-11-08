const test=require('node:test'),assert=require('node:assert/strict');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const catalog=require('./fixtures/cutting-profile-ui-results.json').catalog;
const c={operation:{id:'1',strategy:'contour2d'},supported:true,tool:{guid:'t',type:'flat end mill',geometry:{DC:6,LCF:18,LB:25}},parameters:{},capabilities:{mode:'model'}};

test('plunge defaults to Auto, persists an explicit feed, and resets without losing bounds',()=>{
 const s=W.initial(c,null);assert.equal(s.plunge_feed_mm_min,null);
 W.setInput(s,'plunge_feed_mm_min',200);W.setInput(s,'max_doc_mm',5);
 assert.equal(W.settings(c,s,{}).plunge_feed_mm_min,200);
 const reopened=W.initial(c,null);W.adoptSettings(reopened,W.savedSettings(s));
 assert.equal(reopened.plunge_feed_mm_min,200);assert.equal(reopened.max_doc_mm,5);
 W.setInput(reopened,'plunge_feed_mm_min',null,true);assert.equal(reopened.plunge_feed_mm_min,null);assert.equal(reopened.max_doc_mm,5);
 assert.equal(W.reset(c,s).plunge_feed_mm_min,null);
});

test('old palette states gain Auto plunge without discarding saved choices',()=>{
 const s=W.initial(c,null);W.setInput(s,'max_doc_mm',6);delete s.plunge_feed_mm_min;delete s.defaults.plunge_feed_mm_min;
 const revision=s.revision;W.initial(c,s);assert.equal(s.plunge_feed_mm_min,null);assert.equal(s.max_doc_mm,6);assert.notEqual(s.revision,revision);
 for(const value of [0,-1,NaN,Infinity]){s.plunge_feed_mm_min=value;assert.equal(W.invalidFields(c,s).plunge_feed_mm_min,true)}
});

test('only ordinary milling profiles take the plunge override',()=>{
 // Drilling, threading, bores, synchronized or CSS cycles and existing cutting data keep their own entry feed.
 for(const ctx of [{...c,operation:{strategy:'drill'}},{...c,operation:{strategy:'thread'},operation_context:{compensation_type:'computer'}},{...c,operation:{strategy:'bore'}},{...c,capabilities:{mode:'model',synchronized:true}},{...c,capabilities:{mode:'model',css:true}},{...c,capabilities:{mode:'model',profile_scope:{mode:'source_data',reason:'x'}}}]){
  const s=W.initial(ctx,null);s.plunge_feed_mm_min=200;assert.equal(W.settings(ctx,s,{},null,catalog).plunge_feed_mm_min,undefined,ctx.operation.strategy);assert.equal(W.supportsPlunge(ctx,s,catalog),false);
 }
 // The legacy capabilities.mode 'baseline' is no veto: a finishing parallel with a modeled profile takes it.
 const legacy={...c,operation:{id:'p',strategy:'parallel'},capabilities:{mode:'baseline',profile_scope:{mode:'model'},category:{isMillingStrategy:true,isFinishingStrategy:true}}};
 const s=W.initial(legacy,null);W.setInput(s,'plunge_feed_mm_min',200);assert.equal(W.supportsPlunge(legacy,s,catalog),true);assert.equal(W.settings(legacy,s,{},null,catalog).plunge_feed_mm_min,200);
 // Choosing existing cutting data drops it again.
 W.setInput(s,'cutting_profile','source_data');assert.equal(W.settings(legacy,s,{},null,catalog).plunge_feed_mm_min,undefined);
});

test('existing cutting data edits its own plunge feed as a starting value',()=>{
 const ctx={...c,operation:{id:'p',strategy:'parallel'},capabilities:{mode:'baseline',profile_scope:{mode:'source_data',reason:'x'},category:{isMillingStrategy:true,isFinishingStrategy:true},speed:{name:'tool_spindleSpeed',value:4000},feeds:[{name:'tool_feedCutting',unit_type:3,display_value:1000},{name:'tool_feedPlunge',unit_type:3,display_value:30}]}};
 const s=W.initial(ctx,null);assert.equal(W.settings(ctx,s,{},null,catalog).baseline.tool_feedPlunge,30);
 // It is validated like any other secondary feed: zero keeps it, a negative value is refused.
 s.baseline.tool_feedPlunge=0;assert.equal(W.invalidFields(ctx,s,catalog)['baseline:tool_feedPlunge'],undefined);
 s.baseline.tool_feedPlunge=-1;assert.equal(W.invalidFields(ctx,s,catalog)['baseline:tool_feedPlunge'],true);
});

test('finishing Auto policy migration invalidates old receipts while preserving overrides',()=>{
 const s=W.initial(c,null);W.setInput(s,'min_doc_mm',4);W.setInput(s,'max_doc_mm',5);W.setInput(s,'plunge_feed_mm_min',200);
 s.applied=s.revision;s.applied_fingerprint='old';delete s.plunge_default_policy;const old=s.revision;
 W.initial(c,s);assert.notEqual(s.revision,old);assert.equal(s.applied,null);assert.equal(s.min_doc_mm,4);assert.equal(s.max_doc_mm,5);assert.equal(s.plunge_feed_mm_min,200);
 const migrated=s.revision;W.initial(c,s);assert.equal(s.revision,migrated);
});
