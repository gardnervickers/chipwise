const test=require('node:test'),assert=require('node:assert/strict');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const op=(rpm,feed,time)=>({operation:{id:'1',strategy:'adaptive2d'},capabilities:{mode:'model'},parameters:{tool_spindleSpeed:{value:rpm},tool_feedCutting:{value:feed}},machining_time:time});
test('cycle after Apply shows the regenerated time, or asks to regenerate',()=>{
 const s={revision:'r',applied:'r',cycle_before:250};
 assert.deepEqual(W.appliedCycle(op(4000,700,{total_s:200,feed_s:150,valid:true}),s),{before:250,now:200,stale:false});
 assert.deepEqual(W.appliedCycle(op(4000,700,{total_s:250,feed_s:200,valid:false}),s),{before:250,now:null,stale:true});
 assert.equal(W.appliedCycle(op(4000,700,null),{...s,applied:null}),null);
});
test('a hand edit after Apply is told apart from Cancel or undo',()=>{
 const s={applied_values:[4250,732],before_values:[5000,800]};
 assert.equal(W.fusionEdit(op(4250,732),s),null);
 assert.deepEqual(W.fusionEdit(op(4250,650),s),{feed:[732,650]});
 assert.equal(W.fusionEdit(op(5000,800),s),null);
 assert.equal(W.fusionEdit(op(4250,650),{}),null);
});
test('existing cutting data applied to a modeled operation is compared on its own controls',()=>{
 // After Source data, Fusion's speed and primary feed controls hold the applied values, not the modeled parameters.
 const c={...op(4000,700),capabilities:{mode:'model',speed:{name:'tool_spindleSpeed',value:3000},feeds:[{name:'tool_feedCutting',display_value:300}]}};
 const s={applied_values:[3000,300],before_values:[3000,280],applied_source_data:true};
 assert.equal(W.fusionEdit(c,s),null);
 c.capabilities.feeds[0].display_value=350;assert.deepEqual(W.fusionEdit(c,s),{feed:[300,350]});
 assert.deepEqual(W.sourceMetric(c,true),[3000,350,undefined,undefined]);assert.deepEqual(W.sourceMetric(c).slice(0,2),[4000,700]);
});
