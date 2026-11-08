const test=require('node:test'),assert=require('node:assert/strict');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const c={operation:{id:'1',strategy:'contour2d'},supported:true,tool:{guid:'t',geometry:{DC:6,LCF:18,LB:25}},parameters:{},capabilities:{mode:'model'}};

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

test('drilling, threading and source-data modes do not send the milling plunge override',()=>{
 for(const ctx of [{...c,operation:{strategy:'drill'}},{...c,operation:{strategy:'thread'}},{...c,capabilities:{mode:'baseline'}}]){
  const s=W.initial(ctx,null);s.plunge_feed_mm_min=200;assert.equal(W.settings(ctx,s,{}).plunge_feed_mm_min,undefined);
 }
});

test('native finishing classification exposes a persisted baseline plunge exception',()=>{
 const ctx={...c,operation:{strategy:'parallel'},capabilities:{mode:'baseline',category:{isMillingStrategy:true,isFinishingStrategy:true},feeds:[{name:'tool_feedPlunge',unit_type:3,display_value:30},{name:'tool_feedCutting',unit_type:3,display_value:1000}]}};
 const s=W.initial(ctx,null);assert.equal(W.supportsPlunge(ctx),true);
 W.setInput(s,'plunge_feed_mm_min',200);assert.equal(W.settings(ctx,s,{}).plunge_feed_mm_min,200);
 s.plunge_feed_mm_min=-1;assert.equal(W.invalidFields(ctx,s).plunge_feed_mm_min,true);
 for(const altered of [{...ctx,operation_context:{roughing_passes:true}},{...ctx,capabilities:{...ctx.capabilities,synchronized:true}},{...ctx,capabilities:{...ctx.capabilities,category:{isMillingStrategy:true}}},{...ctx,capabilities:{...ctx.capabilities,feeds:[{name:'tool_feedPlunge',unit_type:1}]}}])assert.equal(W.supportsPlunge(altered),false);
});

test('finishing Auto policy migration invalidates old receipts while preserving overrides',()=>{
 const s=W.initial(c,null);W.setInput(s,'min_doc_mm',4);W.setInput(s,'max_doc_mm',5);W.setInput(s,'plunge_feed_mm_min',200);
 s.applied=s.revision;s.applied_fingerprint='old';delete s.plunge_default_policy;const old=s.revision;
 W.initial(c,s);assert.notEqual(s.revision,old);assert.equal(s.applied,null);assert.equal(s.min_doc_mm,4);assert.equal(s.max_doc_mm,5);assert.equal(s.plunge_feed_mm_min,200);
 const migrated=s.revision;W.initial(c,s);assert.equal(s.revision,migrated);
});

test('the new baseline Entry control replaces hidden saved starting-plunge inputs',()=>{
 const ctx={...c,operation:{strategy:'parallel'},capabilities:{mode:'baseline',category:{isMillingStrategy:true,isFinishingStrategy:true},feeds:[{name:'tool_feedPlunge',unit_type:3,display_value:30},{name:'tool_feedCutting',unit_type:3,display_value:1000}]}};
 const s=W.initial(ctx,null);s.baseline.tool_feedPlunge=-1;W.setInput(s,'plunge_feed_mm_min',200);
 assert.equal(W.invalidFields(ctx,s)['baseline:tool_feedPlunge'],undefined);
 const settings=W.settings(ctx,s,{});assert.equal(settings.baseline.tool_feedPlunge,30);assert.equal(settings.plunge_feed_mm_min,200);
});


test('known-entry baseline finishers preserve the original starting feed after Apply',()=>{
 const ctx={...c,operation:{strategy:'parallel'},operation_context:{ramp:{enabled:true,type:'helix'}},capabilities:{mode:'baseline',category:{isMillingStrategy:true,isFinishingStrategy:true},feeds:[{name:'tool_feedPlunge',unit_type:3,display_value:30},{name:'tool_feedCutting',unit_type:3,display_value:1000}]}};
 const s=W.initial(ctx,null);assert.equal(W.settings(ctx,s,{}).baseline.tool_feedPlunge,30);
 const after={...ctx,capabilities:{...ctx.capabilities,feeds:[{...ctx.capabilities.feeds[0],display_value:22.5},ctx.capabilities.feeds[1]]}};
 W.initial(after,s);assert.equal(W.settings(after,s,{}).baseline.tool_feedPlunge,30);
});
