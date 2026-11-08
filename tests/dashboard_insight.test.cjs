const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
const usage={rpm:1,deflection:.165,feed:.163,power:.093,torque:.093};
test('constraint usage lists every limit, highest share first',()=>{
 const rows=W.constraintUsage({result:{ok:true,result:{constraint_utilization:usage}}});
 assert.deepEqual(rows.map(r=>r.name),['rpm','deflection','feed','power','torque']);assert.equal(rows[0].percent,100);
 assert.deepEqual(W.constraintUsage({result:{ok:true,mode:'baseline'}}),[]);
});
test('relative change ignores missing or zero current values',()=>{
 assert.equal(W.relativeChange(800,1000),.25);assert.equal(W.relativeChange(0,10),null);assert.equal(W.relativeChange(null,10),null);
});
test('strategy labels are readable and never repeat the operation name',()=>{
 assert.equal(W.strategyLabel('parallel'),'Parallel');assert.equal(W.strategyLabel('pocket2d'),'2D pocket');assert.equal(W.strategyLabel('steep_and_shallow'),'Steep and shallow');
});
test('warning summary keeps short notes for the card and counts long ones',()=>{
 const long='Bore uses a full-width load estimate and the smallest selected cylinder minus radial stock for conversion.';
 const notes=W.warningSummary(['missing helix angle; using 30 degrees',long]);
 assert.deepEqual(notes.brief,['Helix angle assumed.']);assert.equal(notes.more,1);assert.equal(notes.details.length,2);
});
test('the retired Intensity helpers are gone from the state contract',()=>{
 for(const name of ['intensityHint','intensitySync','ownIntensity','profileProcess'])assert.equal(W[name],undefined);
 assert.doesNotMatch(source,/data-field="aggressiveness"|save_intensity/);
 // Every state helper the dashboard calls exists, so a renamed contract fails here rather than in Fusion.
 const used=[...new Set([...source.matchAll(/\bW\.([A-Za-z]+)/g)].map(m=>m[1]))];
 assert.deepEqual(used.filter(name=>W[name]===undefined),[]);
 // The legacy capabilities.mode is no longer read by the dashboard at all.
 assert.doesNotMatch(source,/capabilities\??\.mode|cap\.mode/);
});
test('an indexable face mill missing its axial limit flags the limit, not the inherited stepdown',()=>{
 const c={operation:{id:'1',strategy:'face'},tool:{type:'face mill',geometry:{DC:50,LCF:12,LB:48}},capabilities:{mode:'model'},parameters:{}},s=W.initial(c,null);
 const bad=W.invalidFields(c,s);assert.equal(bad.face_max_axial_doc_mm,true);assert.equal(bad.max_doc_mm,undefined);
 s.overrides.max_doc_mm=true;s.max_doc_mm=NaN;assert.equal(W.invalidFields(c,s).max_doc_mm,true);
});
const fixture=require('./fixtures/cutting-profile-ui-results.json'),catalog=fixture.catalog;
function sandbox(){
 const s={W,catalog,units:'mm',esc:x=>String(x),scale:()=>1,feed:x=>(+x).toFixed(1),dim:x=>String(+(+x).toFixed(3))};vm.createContext(s);
 vm.runInContext(source.slice(source.indexOf('const sourceMetric='),source.indexOf('function boundTitle(')),s);
 return s;
}
// A real worker result (2D adaptive at Normal) with the card's numbers set for each check.
const ctx=()=>{
 const result=JSON.parse(JSON.stringify(fixture.cases.find(c=>c.name==='Adaptive load 50').result));
 Object.assign(result.preset,{spindle_speed_rpm:4250,cutting_feedrate_mm_min:1200});result.warnings=['missing helix angle; using 30 degrees'];result.result.constraint_utilization=usage;
 return {operation:{id:'1',strategy:'adaptive2d'},tool:{type:'flat end mill',geometry:{DC:6.35,NOF:3,LCF:18,LB:25}},capabilities:{mode:'model',profile_scope:{mode:'model'}},parameters:{tool_spindleSpeed:{value:4250},tool_feedCutting:{value:800},maximumStepdown:{mm:3},optimalLoad:{mm:1.27}},result_revision:'r',result};
};
test('pending recipes show the percent change and tint large ones',()=>{
 const s=sandbox();s.c=ctx();s.st={revision:'r'};
 const html=vm.runInContext('metrics(c,st)',s);
 // The worker's assumed helix has its own tool-value row, so the card doesn't repeat it as a note.
 assert.match(html,/<span class="delta big">\+50%<\/span>/);assert.doesNotMatch(html,/Helix angle assumed\./);
 delete s.c.result.tool_values;assert.match(vm.runInContext('metrics(c,st)',s),/Helix angle assumed\./);
 s.st.applied='r';const applied=vm.runInContext('metrics(c,st)',s);assert.doesNotMatch(applied,/class="delta/);
});
test('field text rounds to a readable precision',()=>{
 const s=sandbox();
 assert.equal(vm.runInContext("fieldText(333.3333333,'length')",s),'333.3');assert.equal(vm.runInContext("fieldText(0.04567,'length')",s),'0.0457');
 assert.equal(vm.runInContext("fieldText(4249.6,'rpm')",s),'4250');assert.equal(vm.runInContext("fieldText(null,'length')",s),'');
});
function attention(ctx,state){
 const s={W,drafts:new Map(),calculating:new Set(),queue:new Set(),dragging:false,workspace:{editing:false},get:()=>ctx,scale:()=>1,sourceMetric:W.sourceMetric,esc:x=>String(x),catalog,profileStatus:()=>'ready'};vm.createContext(s);
 vm.runInContext(source.slice(source.indexOf('function hasDraft('),source.indexOf('const modeLabels=')),s);
 s.c=ctx;s.st=state;return vm.runInContext('needsAttention(c,st)',s);
}
test('needs attention flags large changes and real warnings, not routine assumptions',()=>{
 const c=ctx();c.supported=true;const st=W.initial(c,null);c.result_revision=st.revision;
 assert.equal(attention(c,st),true);  // feed 800 -> 1200 is +50%
 c.result.preset.cutting_feedrate_mm_min=840;assert.equal(attention(c,st),false);  // +5% with only a helix assumption
 c.result.warnings.push('stickout is a proxy for the holder');assert.equal(attention(c,st),false);  // routine, shown as an assumed value
 c.result.warnings.push('Torque limit reached');assert.equal(attention(c,st),false);  // unclassified notes are informational
 c.result.warnings.push('The tool deflects about 0.095 mm, 3.8x its 0.025 mm limit (roughing allows up to 0.031 mm). Leave at least that much stock for finishing, and reduce stepdown or engagement if the tool chatters.');assert.equal(attention(c,st),true);
 assert.ok(W.warningSummary(c.result.warnings).brief.includes('Deflection 3.8× the tool’s limit.'));
 st.applied=st.revision;assert.equal(attention(c,st),false);
});
test('facing sources offer only complete limits saved for other materials',()=>{
 const ok={chipload_mm:{minimum:.08,maximum:.15},max_axial_doc_mm:2};
 const c={facing_metadata:{a36_hot_rolled:ok,aluminum:ok,brass:{chipload_mm:{minimum:.2,maximum:.1},max_axial_doc_mm:2},steel_1018:{chipload_mm:{minimum:.1},max_axial_doc_mm:2}}};
 assert.deepEqual(W.facingSources(c,{face_limits_material:'aluminum'}).map(x=>x.material),['a36_hot_rolled']);
 assert.deepEqual(W.facingSources({},{face_limits_material:'aluminum'}),[]);
});
test('the limit chip says "Limited by" only near saturation',()=>{
 const s=sandbox(),c=ctx();s.c=c;s.st={revision:'r'};
 assert.match(vm.runInContext('metrics(c,st)',s),/Limited by <b>/);
 c.result.result.constraint_utilization={rpm:.47,power:.2};assert.match(vm.runInContext('metrics(c,st)',s),/Highest load: <b>/);
});
test('small changes show old and new values without a percent; empty metrics are hidden',()=>{
 const s=sandbox();s.c=ctx();s.c.result.preset.cutting_feedrate_mm_min=840;s.c.result.preset.spindle_speed_rpm=4300;s.st={revision:'r'};
 const html=vm.runInContext('metrics(c,st)',s);assert.doesNotMatch(html,/class="delta/);assert.match(html,/class="from"/);assert.doesNotMatch(html,/more note/);
 s.c2={operation:{id:'2',strategy:'adaptive2d'},capabilities:{mode:'model'},parameters:{}};s.st2={revision:'x'};
 assert.match(vm.runInContext('metrics(c2,st2)',s),/^<div class="metrics" hidden>/);
});
test('informational and legacy ramp notes do not flag an operation',()=>{
 const c=ctx();c.supported=true;c.result.preset.cutting_feedrate_mm_min=840;const st=W.initial(c,null);c.result_revision=st.revision;
 c.result.warnings.push('Ramp feed preserved or omitted: unsupported_operation_entry.','Face-mill load estimate uses the existing generic cutter model; insert geometry is not modeled.','Ramp is a generic shallow-entry estimate from the reduced full-width slotting profile at cutting RPM, corrected for configured minimum helix diameter.');
 assert.equal(attention(c,st),false);
 assert.ok(!W.warningSummary(c.result.warnings).details.some(t=>/unsupported_operation_entry/.test(t)));
});
test('a recalculating card keeps showing its last result',()=>{
 const s=sandbox();s.c=ctx();s.st={revision:'newer'};
 assert.match(vm.runInContext('metrics(c,st)',s),/^<div class="metrics" hidden>/);
 const html=vm.runInContext('metrics(c,st,true)',s);assert.doesNotMatch(html,/hidden/);assert.match(html,/1200\.0/);
});
