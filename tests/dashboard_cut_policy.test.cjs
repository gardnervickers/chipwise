const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
function context(strategy='adaptive2d',mode='model'){
 return {operation:{id:'1',name:'Cut',strategy},supported:true,tool:{guid:'t',type:'flat end mill',geometry:{DC:6.35,LCF:26,LB:28,NOF:3}},parameters:{maximumStepdown:{mm:6},optimalLoad:{mm:1}},capabilities:{mode,feeds:[],passes:[]}};
}
function evaluate(begin,end,sandbox,expression){
 vm.createContext(sandbox);vm.runInContext(source.slice(source.indexOf(begin),source.indexOf(end)),sandbox);return vm.runInContext(expression,sandbox);
}
// The dashboard's own HTML escaper, so escaping assertions exercise the shipped function.
const esc=vm.runInNewContext(source.match(/esc=(s=>String\(s\?\?''\)\.replace\(.*?\[c\]\)\))/)[1]);
test('modeled adaptive operations default to deeper cuts; other strategies do not submit a radial policy',()=>{
 for(const strategy of ['adaptive','adaptive2d']){
  const c=context(strategy),s=W.initial(c,null),request=W.settings(c,s,{});
  assert.equal(s.adaptive_radial_policy,'depth_first');assert.equal(request.adaptive_radial_policy,'depth_first');assert.equal(W.savedSettings(s),null);
 }
 for(const c of [context('contour2d'),context('face'),context('adaptive2d','baseline')]){
  const s=W.initial(c,null);assert.equal(s.adaptive_radial_policy,null);assert.equal(W.settings(c,s,{}).adaptive_radial_policy,undefined);
 }
});
test('engagement choice is operation-local and survives document round trips',()=>{
 const c=context(),s=W.initial(c,null),other=W.initial({...c,operation:{...c.operation,id:'2'}},null);
 W.setInput(s,'adaptive_radial_policy','preserve');W.setInput(s,'max_doc_mm',8);W.setInput(s,'max_woc_mm',1.5);
 assert.equal(W.settings(c,s,{}).adaptive_radial_policy,'preserve');assert.equal(other.adaptive_radial_policy,'depth_first');
 const saved=W.savedSettings(s);assert.equal(saved.adaptive_radial_policy,'preserve');
 const reopened=W.initial(c,null);W.adoptSettings(reopened,saved);assert.equal(reopened.adaptive_radial_policy,'preserve');assert.equal(reopened.max_doc_mm,8);assert.equal(reopened.max_woc_mm,1.5);
 const reset=W.reset(c,reopened);assert.equal(reset.adaptive_radial_policy,'depth_first');assert.equal(W.savedSettings(reset),null);
});
test('new policy invalidates old calculation and Apply receipt once while retaining explicit bounds',()=>{
 const c=context(),s=W.initial(c,null);W.setInput(s,'max_doc_mm',7);W.setInput(s,'max_woc_mm',.8);
 delete s.adaptive_radial_policy;delete s.defaults.adaptive_radial_policy;s.calculation_default_policy='deep-contour-aluminum-ramp-v1';s.applied=s.revision;s.applied_fingerprint='old';const before=s.revision;
 W.initial(c,s);assert.equal(s.adaptive_radial_policy,'depth_first');assert.notEqual(s.revision,before);assert.equal(s.applied,null);assert.equal(s.max_doc_mm,7);assert.equal(s.max_woc_mm,.8);assert.equal(s.overrides.max_doc_mm,true);
 const now=s.revision;W.initial(c,s);assert.equal(s.revision,now);
});
test('legacy explicit and unknown engagement choices are retained rather than silently replaced',()=>{
 for(const policy of ['preserve','future_policy']){
  const c=context(),s=W.initial(c,null);delete s.defaults.adaptive_radial_policy;s.adaptive_radial_policy=policy;delete s.overrides.adaptive_radial_policy;
  W.initial(c,s);assert.equal(s.adaptive_radial_policy,policy);assert.equal(s.overrides.adaptive_radial_policy,true);assert.equal(W.savedSettings(s).adaptive_radial_policy,policy);
  assert.equal(!!W.invalidFields(c,s).adaptive_radial_policy,policy==='future_policy');
 }
 const c=context(),s=W.initial(c,null);W.adoptSettings(s,{adaptive_radial_policy:'unknown'});assert.equal(s.adaptive_radial_policy,'unknown');assert.equal(W.invalidFields(c,s).adaptive_radial_policy,true);
});
test('engagement select distinguishes explicit preservation from the inherited deeper-cut default',()=>{
 const c=context(),s=W.initial(c,null),sandbox={W,get:()=>c,scale:()=>1,s,input:{id:'1',field:'adaptive_radial_policy',text:'preserve',kind:'choice'}};
 evaluate('function writeInput(','function draftState(',sandbox,'writeInput(s,input)');assert.equal(s.adaptive_radial_policy,'preserve');assert.equal(s.overrides.adaptive_radial_policy,true);
 sandbox.input.text='depth_first';vm.runInContext('writeInput(s,input)',sandbox);assert.equal(s.adaptive_radial_policy,'depth_first');assert.equal(s.overrides.adaptive_radial_policy,false);
});
test('engagement options are visible only for modeled adaptive paths',()=>{
 for(const strategy of ['adaptive','adaptive2d','contour2d','face']){
  const c=context(strategy),s=W.initial(c,null),html=evaluate('const modeLabels=','function detailControls(',{W,c,s,get:()=>c,esc:String},'modeControl(c,s)');
  if(strategy.startsWith('adaptive')){assert.match(html,/Prefer deeper cuts/);assert.match(html,/Keep current engagement/);assert.match(html,/adaptive_radial_policy/)}else assert.doesNotMatch(html,/adaptive_radial_policy/);
 }
});
function diagnostic(result,contextOverride={}){
 const c={operation:{strategy:'adaptive2d'},operation_context:{ramp:{enabled:true,angle_deg:2}},result_revision:'r',result:{ok:true,result:{chipload_mm:.04},preset:{ramp_feedrate_mm_min:335,plunge_feedrate_mm_min:120},...result},...contextOverride};
 return evaluate('function diagnostics(','function setHtml(',{c,s:{revision:'r'},units:'mm',dim:String,feed:String,esc,modeLabels:{},W:{warningSummary:()=>({details:[]}),constraintUsage:()=>[],duration:W.duration}},'diagnostics(c,s)');
}
test('ramp diagnostics name configured axial ceilings and do not claim measured progress',()=>{
 const html=diagnostic({ramp_feed:{status:'estimated',axial_feed_mm_min:13.6,axial_feed_is_upper_bound:true,nominal_ramp_angle_deg:2}});
 assert.match(html,/Ramp Z ceiling · mm\/min/);assert.match(html,/13.6/);assert.match(html,/configured at 2°/);assert.match(html,/configured-geometry estimate/);assert.doesNotMatch(html,/measured|safe angle/i);
 assert.doesNotMatch(diagnostic({ramp_feed:{status:'preserved',axial_feed_mm_min:13.6}}),/Ramp Z/);
 assert.doesNotMatch(diagnostic({ramp_feed:{status:'estimated',axial_feed_mm_min:13.6}},{operation_context:{ramp:{enabled:false}}}),/Ramp Z/);
});

test('geometry changes suppress feed-only cycle guesses while retaining native time',()=>{
 const c={operation:{strategy:'face'},machining_time:{total_s:180,feed_s:170,valid:true},parameters:{tool_feedCutting:{value:2800},maximumStepdown:{mm:.19},stepover:{mm:46}},result:{ok:true,preset:{cutting_feedrate_mm_min:1000,doc_mm:1,woc_mm:20}}};
 assert.deepEqual(W.cycleEstimate(c),{before:180,after:null,stale:false});
 c.result.preset.doc_mm=.19;c.result.preset.woc_mm=46;assert.equal(W.cycleEstimate(c).after,486);
 c.result.preset.woc_mm=45.99;assert.equal(W.cycleEstimate(c).after,null);
 const bore={...c,operation:{strategy:'bore'},parameters:{tool_feedCutting:{value:2800},threadPitch:{mm:2}}};bore.result={ok:true,preset:{cutting_feedrate_mm_min:1000,doc_mm:1}};assert.equal(W.cycleEstimate(bore).after,null);
});
test('adaptive cycle guesses compare planned nominal controls rather than modeled peak width',()=>{
 const c={operation:{strategy:'adaptive2d'},machining_time:{total_s:180,feed_s:170,valid:true},parameters:{tool_feedCutting:{value:600},maximumStepdown:{mm:6},optimalLoad:{mm:1}},operation_context:{maximum_load_mm:1.1},result:{ok:true,preset:{cutting_feedrate_mm_min:1200,doc_mm:6,woc_mm:1.1},adaptive_engagement:{radial_controls:'preserve',nominal_woc_mm:1,modeled_peak_woc_mm:1.1}}};
 assert.equal(W.cycleEstimate(c).after,95);
 c.result.adaptive_engagement={radial_controls:'optimize',nominal_woc_mm:1,modeled_peak_woc_mm:1.1,load_deviation_mm:.1};assert.equal(W.cycleEstimate(c).after,95);
 c.result.adaptive_engagement.nominal_woc_mm=.5;assert.equal(W.cycleEstimate(c).after,null);
 c.result.adaptive_engagement.nominal_woc_mm=1;c.result.adaptive_engagement.load_deviation_mm=.05;assert.equal(W.cycleEstimate(c).after,null);
 delete c.operation_context.maximum_load_mm;assert.equal(W.cycleEstimate(c).after,null);
});
test('finishing allowance is an assumption and does not pretend to change native radial passes',()=>{
 const c={operation:{strategy:'contour2d'},operation_context:{roughing_passes:false},machining_time:{total_s:180,feed_s:170,valid:true},parameters:{tool_feedCutting:{value:600},maximumStepdown:{mm:20},maximumStepover:{mm:6}},result:{ok:true,preset:{cutting_feedrate_mm_min:1200,doc_mm:20,woc_mm:.25}}};
 assert.equal(W.cycleEstimate(c).after,95);
 c.operation_context.roughing_passes=true;assert.equal(W.cycleEstimate(c).after,null);
});
test('details distinguish estimated facing travel and circular feed references',()=>{
 const face=diagnostic({facing_selection:{selected_mm:1,total_depth_mm:2,estimated_time_s:75}}, {operation:{strategy:'face'}});
 assert.match(face,/2 estimated depth passes/);assert.match(face,/modeled traverse time 1:15/);assert.match(face,/generated path may differ/);
 const fallback=diagnostic({facing_selection:{selected_mm:1,total_depth_mm:2,estimated_time_s:null}}, {operation:{strategy:'face'}});assert.match(fallback,/traverse-time estimate unavailable/);
 const circle=diagnostic({circular_feed:{status:'converted',controlling_contour_diameter_mm:12.7127,contour_feed_mm_min:1005,tool_center_feed_mm_min:503}}, {operation:{strategy:'contour2d'}});
 assert.match(circle,/Internal circle Ø12.7127 mm/);assert.match(circle,/1005 mm\/min peripheral reference → 503 mm\/min tool center, applied as Feed\./);
 // Only the tool-center value is named as the applied Feed; the peripheral value stays a reference.
 assert.equal(circle.match(/applied/g).length,1);assert.doesNotMatch(circle,/reference, applied|conversion not shown/);
 const unresolved=diagnostic({circular_feed:{status:'unresolved'}});
 assert.match(unresolved,/Internal-circle feed conversion not shown \(status: unresolved\)\./);assert.doesNotMatch(unresolved,/Internal circle Ø|tool center|applied as Feed|peripheral reference/);
 assert.match(diagnostic({circular_feed:{}}),/conversion not shown \(status: missing\)/);
 const hostile=diagnostic({circular_feed:{status:'<b onmouseover="x">\'&'}});
 assert.match(hostile,/\(status: &lt;b onmouseover=&quot;x&quot;&gt;&#39;&amp;\)/);assert.doesNotMatch(hostile,/<b /);
 // A converted payload without finite feeds is never rendered as a conversion.
 for(const bad of [{contour_feed_mm_min:1005},{contour_feed_mm_min:NaN,tool_center_feed_mm_min:503},{contour_feed_mm_min:1005,tool_center_feed_mm_min:Infinity}]){
  const html=diagnostic({circular_feed:{status:'converted',controlling_contour_diameter_mm:12.7,...bad}});
  assert.doesNotMatch(html,/tool center|applied as Feed|Internal circle Ø/);assert.match(html,/conversion not shown \(status: converted\)/);
 }
 assert.doesNotMatch(diagnostic({}),/Internal-circle|Internal circle/);
 const adaptive=diagnostic({adaptive_engagement:{radial_controls:'optimize',nominal_woc_mm:1,modeled_peak_woc_mm:1.1}});assert.match(adaptive,/1 mm nominal engagement · 1.1 mm peak/);assert.match(adaptive,/Engagement may be reduced/);
});

test('variable-width adaptive plans without preservation metadata cannot use a feed-only projection',()=>{
 const c={operation:{strategy:'adaptive2d'},machining_time:{total_s:180,feed_s:170,valid:true},parameters:{tool_feedCutting:{value:600},maximumStepdown:{mm:6},optimalLoad:{mm:1}},result:{ok:true,preset:{cutting_feedrate_mm_min:1200,doc_mm:6,woc_mm:.5}}};
 assert.equal(W.cycleEstimate(c).after,null);c.result.preset.woc_mm=1;assert.equal(W.cycleEstimate(c).after,95);
});

test('oversized maximum stepdown remains a ceiling while minimum, radial and pass limits stay hard',()=>{
 const c=context('contour2d'),s=W.initial(c,null);W.setInput(s,'max_doc_mm',100);
 assert.equal(W.invalidFields(c,s).max_doc_mm,undefined);assert.equal(W.settings(c,s,{}).max_doc_mm,100);
 W.setInput(s,'min_doc_mm',27);assert.equal(W.invalidFields(c,s).min_doc_mm,true);
 W.setInput(s,'min_doc_mm',101);const conflict=W.invalidFields(c,s);assert.equal(conflict.min_doc_mm,true);assert.equal(conflict.max_doc_mm,true);
 W.setInput(s,'min_doc_mm',null,true);W.setInput(s,'max_woc_mm',7);assert.equal(W.invalidFields(c,s).max_woc_mm,true);
 for(const maximum of [0,-1,NaN,Infinity]){W.setInput(s,'max_doc_mm',maximum);assert.equal(W.invalidFields(c,s).max_doc_mm,true)}
 const face=context('face');face.tool.type='face mill';face.tool.geometry.DC=50;
 const f=W.initial(face,null);W.setInput(f,'face_chipload_min_mm',.1);W.setInput(f,'face_chipload_max_mm',.125);W.setInput(f,'face_max_axial_doc_mm',2);W.setInput(f,'max_doc_mm',100);
 assert.equal(W.invalidFields(face,f).max_doc_mm,undefined);W.setInput(f,'min_doc_mm',3);assert.equal(W.invalidFields(face,f).min_doc_mm,true);
 const base=context('parallel','baseline');base.capabilities.passes=[{name:'stepover',display_value:2}];
 const b=W.initial(base,null);W.setInput(b,'pass_values:stepover',3);assert.equal(W.invalidFields(base,b)['pass_values:stepover'],true);
});

function engagementHtml(c,s){return evaluate('const modeLabels=','function detailControls(',{W,c,s,get:()=>c,esc},'modeControl(c,s)')}
test('an unknown saved engagement stays visible as a disabled escaped option while validation refuses it',()=>{
 for(const policy of ['future_policy','x"><script>alert(\'q\')</script>&']){
  const c=context(),s=W.initial(c,null);W.adoptSettings(s,{adaptive_radial_policy:policy});
  const html=engagementHtml(c,s),shown=esc(policy);
  assert.ok(html.includes('<option value="'+shown+'" selected disabled>Unrecognized saved value: '+shown+'</option>'));
  // It is the only selected option: the deeper-cut default is not shown in its place.
  assert.equal(html.match(/\bselected\b/g).length,1);assert.match(html,/<option value="depth_first" >Prefer deeper cuts/);
  assert.doesNotMatch(html,/<script>|"><script/);
  assert.equal(s.adaptive_radial_policy,policy);assert.equal(W.invalidFields(c,s).adaptive_radial_policy,true);assert.equal(W.savedSettings(s).adaptive_radial_policy,policy);
 }
 assert.equal(esc('x"><script>alert(\'q\')</script>&'),'x&quot;&gt;&lt;script&gt;alert(&#39;q&#39;)&lt;/script&gt;&amp;');
});
test('inherited deeper cuts and explicit Keep current engagement render without an unrecognized option',()=>{
 const c=context(),s=W.initial(c,null);
 let html=engagementHtml(c,s);assert.match(html,/<option value="depth_first" selected>Prefer deeper cuts/);assert.doesNotMatch(html,/Unrecognized/);assert.deepEqual(W.invalidFields(c,s),{});
 W.setInput(s,'adaptive_radial_policy','preserve');html=engagementHtml(c,s);
 assert.match(html,/<option value="preserve" selected>Keep current engagement/);assert.doesNotMatch(html,/Unrecognized/);assert.deepEqual(W.invalidFields(c,s),{});assert.equal(W.savedSettings(s).adaptive_radial_policy,'preserve');
 const modes={...context(),capabilities:{mode:'model',feeds:[],passes:[],calculation_modes:{supported_modes:['default','roughing'],radial_chip_thinning_supported:false,radial_chip_thinning_choices:[null]}}};
 const both=engagementHtml(modes,W.initial(modes,null));assert.match(both,/<option value="default" selected>From toolpath/);assert.doesNotMatch(both,/Unrecognized/);
});
test('a value adopted after the select was drawn gains the unrecognized option once',()=>{
 const select={options:[{value:'depth_first'},{value:'preserve'}],inserted:[],insertAdjacentHTML(where,html){this.inserted.push([where,html]);this.options.unshift({value:'future<&>'})}};
 const show=evaluate('const modeLabels=','function detailControls(',{W,esc},'showChoice');
 assert.equal(show(select,'preserve'),'preserve');assert.equal(select.inserted.length,0);
 assert.equal(show(select,'future<&>'),'future<&>');assert.deepEqual(select.inserted,[['afterbegin','<option value="future&lt;&amp;&gt;" selected disabled>Unrecognized saved value: future&lt;&amp;&gt;</option>']]);
 show(select,'future<&>');assert.equal(select.inserted.length,1);
});
