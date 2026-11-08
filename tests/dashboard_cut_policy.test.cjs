const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
const fixture=require('./fixtures/cutting-profile-ui-results.json'),catalog=fixture.catalog,real=name=>JSON.parse(JSON.stringify(fixture.cases.find(c=>c.name===name).result));
function context(strategy='adaptive2d',mode='model',scope='model'){
 return {operation:{id:'1',name:'Cut',strategy},supported:true,tool:{guid:'t',type:'flat end mill',geometry:{DC:6.35,LCF:26,LB:28,NOF:3}},parameters:{maximumStepdown:{mm:6},optimalLoad:{mm:1}},capabilities:{mode,profile_scope:{mode:scope,...(scope==='source_data'?{reason:'Native context requires source data.'}:{})}}};
}
function evaluate(begin,end,sandbox,expression){
 vm.createContext(sandbox);vm.runInContext(source.slice(source.indexOf(begin),source.indexOf(end)),sandbox);return vm.runInContext(expression,sandbox);
}
// The dashboard's own HTML escaper, so escaping assertions exercise the shipped function.
const esc=vm.runInNewContext(source.match(/esc=(s=>String\(s\?\?''\)\.replace\(.*?\[c\]\)\))/)[1]);
test('modeled adaptive operations default to deeper cuts; other strategies do not submit a radial policy',()=>{
 // The legacy capabilities.mode 'baseline' no longer vetoes a modeled adaptive.
 for(const c of [context('adaptive'),context('adaptive2d'),context('adaptive2d','baseline')]){
  const s=W.initial(c,null),request=W.settings(c,s,{},null,catalog);
  assert.equal(s.adaptive_radial_policy,'depth_first');assert.equal(request.adaptive_radial_policy,'depth_first');assert.equal(W.savedSettings(s),null);
 }
 for(const c of [context('contour2d'),context('face')]){
  const s=W.initial(c,null);assert.equal(s.adaptive_radial_policy,null);assert.equal(W.settings(c,s,{},null,catalog).adaptive_radial_policy,undefined);
 }
 // Existing cutting data (by scope or by choice) has no radial policy to send.
 const scoped=context('adaptive2d','model','source_data');assert.equal(W.settings(scoped,W.initial(scoped,null),{},null,catalog).adaptive_radial_policy,undefined);
 const chosen=context(),own=W.initial(chosen,null);W.setInput(own,'cutting_profile','source_data');assert.equal(W.settings(chosen,own,{},null,catalog).adaptive_radial_policy,undefined);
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
  const c=context(strategy),s=W.initial(c,null),html=evaluate('const modeLabels=','function detailControls(',{W,c,s,catalog,get:()=>c,esc:String},'modeControl(c,s)');
  if(strategy.startsWith('adaptive')){assert.match(html,/Optimize with profile/);assert.match(html,/Keep current engagement/);assert.match(html,/adaptive_radial_policy/)}else assert.doesNotMatch(html,/adaptive_radial_policy/);
 }
 // Not on existing cutting data, which has no radial plan.
 const c=context(),s=W.initial(c,null);W.setInput(s,'cutting_profile','source_data');
 assert.equal(evaluate('const modeLabels=','function detailControls(',{W,c,s,catalog,get:()=>c,esc:String},'modeControl(c,s)'),'');
});
// Details for a real worker result (2D adaptive at Normal), with optional overrides of its fields.
function diagnostic(result={},contextOverride={}){
 const base=real('Adaptive load 50');
 const c={operation:{strategy:'adaptive2d'},operation_context:{ramp:{enabled:true,angle_deg:2}},tool:{type:'flat end mill',geometry:{DC:6.35}},capabilities:{profile_scope:{mode:'model'}},result_revision:'r',result:{...base,...result},...contextOverride};
 return evaluate('function diagnostics(','function setHtml(',{c,s:{revision:'r'},units:'mm',dim:x=>String(+(+x).toFixed(3)),feed:x=>String(+(+x).toFixed(1)),esc,modeLabels:{},catalog,W},'diagnostics(c,s)');
}
test('ramp diagnostics name configured axial ceilings and do not claim measured progress',()=>{
 const html=diagnostic({preset:{...real('Adaptive load 50').preset,ramp_feedrate_mm_min:335},ramp_feed:{status:'estimated',path_feed_mm_min:335,axial_feed_mm_min:13.6,axial_feed_is_upper_bound:true,nominal_ramp_angle_deg:2,slotting_reference_validated:true,entry_load_validated:false}});
 assert.match(html,/Ramp Z ceiling · mm\/min/);assert.match(html,/13.6/);assert.match(html,/configured at 2°/);assert.match(html,/configured-geometry estimate/);assert.doesNotMatch(html,/measured|safe angle/i);
 assert.match(html,/Ramp 335 mm\/min from a load-checked full-width slot reference/);assert.match(html,/Bottom-edge load and center cutting aren’t checked/);
 // An unvalidated slot reference says so.
 assert.match(diagnostic({ramp_feed:{status:'estimated',path_feed_mm_min:335,slotting_reference_validated:false}}),/from an unvalidated slot reference/);
 assert.doesNotMatch(diagnostic({ramp_feed:{status:'preserved',path_feed_mm_min:300,axial_feed_mm_min:13.6}}),/Ramp Z/);
 assert.match(diagnostic({ramp_feed:{status:'preserved',path_feed_mm_min:300}}),/Ramp 300 mm\/min kept from the operation\./);
 assert.doesNotMatch(diagnostic({ramp_feed:{status:'estimated',axial_feed_mm_min:13.6}},{operation_context:{ramp:{enabled:false}}}),/Ramp Z/);
 // The real worker's unavailable ramp is not presented as a calculated one.
 assert.match(diagnostic(),/Ramp feed isn’t calculated for this profile\./);assert.doesNotMatch(diagnostic(),/Ramp \d/);
});
test('entry details say whether plunge is the cutting feed by profile assumption, an override or the estimate',()=>{
 const wall=diagnostic(real('Assumed wall finish'),{operation:{strategy:'contour2d'},operation_context:{roughing_passes:false}});
 assert.match(wall,/Plunge 958\.7 mm\/min: the cutting feed, because this profile assumes the entry is already clear\. Entry load isn’t checked\./);
 assert.match(diagnostic(),/Plunge 200\.4 mm\/min: the calculated plunge feed\. Entry load isn’t checked\./);
 assert.match(diagnostic({plunge_policy:{source:'user_override',reason:'explicit_user_plunge',feed_mm_min:150,entry_load_validated:false}}),/Plunge 150 mm\/min: your override\./);
 // Hole processes keep their own entry feed; no plunge line.
 assert.doesNotMatch(diagnostic(real('Drilling'),{operation:{strategy:'drill'}}),/Plunge \d/);
});

test('cycle time is Fusion’s measurement; a calculation never projects one',()=>{
 // The worker says cycle_time_predicted is false: no feed-ratio guess, whatever the path does.
 const c={operation:{strategy:'adaptive2d'},machining_time:{total_s:180,feed_s:170,valid:true},parameters:{tool_feedCutting:{value:600},maximumStepdown:{mm:12.7},optimalLoad:{mm:.987}},result:real('Adaptive load 50')};
 assert.equal(c.result.plan.cycle_time_predicted,false);assert.deepEqual(W.cycleEstimate(c),{before:180,stale:false});
 assert.deepEqual(W.cycleEstimate({...c,machining_time:{total_s:180,feed_s:170,valid:false}}),{before:180,stale:true});
 assert.equal(W.cycleEstimate({}),null);
 // On the card: Fusion's time only, with no arrow to a projected one.
 const sandbox={W,units:'mm',esc,catalog,scale:()=>1,feed:x=>(+x).toFixed(1),dim:x=>String(+(+x).toFixed(3)),c:{...c,capabilities:{profile_scope:{mode:'model'}},tool:{type:'flat end mill',geometry:{DC:6.35}},result_revision:'r'},s:{revision:'r'}};
 const html=evaluate('const sourceMetric=','function boundTitle(',sandbox,'metrics(c,s)');
 assert.match(html,/Cycle <b>3:00<\/b>/);assert.doesNotMatch(html,/→ ≈|Cycle <b>3:00<\/b> →/);assert.match(html,/doesn’t predict cycle time/);
});
test('details describe the circular feed reference once, without converting it again',()=>{
 const circular={contour_diameter_mm:12.7127,tool_center_diameter_mm:6.3627,contour_feed_mm_min:1005,tool_center_feed_mm_min:503,contour_to_center_multiplier:.5005,applied_multiplier:.5005,input_reference:'contour',side:'internal',max_feed_mm_min:6000,within_feed_limit:true};
 const circle=diagnostic({feed_reference:'tool_center_xy',preset:{...real('Adaptive load 50').preset,cutting_feedrate_mm_min:503},circular_feed:circular},{operation:{strategy:'contour2d'}});
 assert.match(circle,/Internal circle Ø12\.713 mm: modeled 1005 mm\/min at the contact circle; Feed above is the tool-center 503 mm\/min written to Fusion\./);
 assert.equal(circle.match(/written to Fusion\./g).length,1);
 for(const bad of [{contour_feed_mm_min:1005,tool_center_feed_mm_min:undefined},{contour_feed_mm_min:NaN},{tool_center_feed_mm_min:Infinity}])assert.doesNotMatch(diagnostic({circular_feed:{...circular,...bad}}),/Internal circle|tool-center/);
 assert.doesNotMatch(diagnostic(),/Internal circle|tool-center/);
 const face=diagnostic({facing_selection:{selected_mm:1,total_depth_mm:2,estimated_time_s:75}}, {operation:{strategy:'face'}});
 assert.match(face,/2 estimated depth passes/);assert.match(face,/modeled traverse time 1:15/);assert.match(face,/generated path may differ/);
});
test('a helical bore or thread writes the full 3D tool-center speed; the model feed stays the contact feed',()=>{
 // The real native results: preset.cutting_feedrate_mm_min is the final 3D command, result.feed_mm_min the model's contour XY feed.
 const expected={'Bore 3D helix':/^Internal helix Ø6\.7 mm: modeled contact feed 637\.6 mm\/min around the circle; Feed above is the full 3D tool-center helix speed 49\.1 mm\/min written to Fusion, including the 1\.191 mm pitch per orbit \(2 s per orbit\)\.$/,
  'Thread 3D helix':/^Internal helix Ø10 mm: modeled contact feed 184\.7 mm\/min around the circle; Feed above is the full 3D tool-center helix speed 129\.4 mm\/min written to Fusion, including the 1 mm pitch per orbit \(10\.2 s per orbit\)\.$/};
 for(const [name,line] of Object.entries(expected)){
  const k=JSON.parse(JSON.stringify(fixture.cases.find(x=>x.name===name))),r=k.result,h=r.helical_feed;
  assert.equal(r.feed_reference,'tool_center_3d');assert.equal(r.model_feed_reference,'contour_xy');assert.equal(h.input_reference,'contour_xy');assert.equal(h.within_feed_limit,true);
  assert.equal(r.preset.cutting_feedrate_mm_min,h.tool_center_3d_feed_mm_min);assert.equal(r.result.feed_mm_min,h.contour_xy_feed_mm_min);
  const c={...k.context,result_revision:'r',result:r};
  // The card's Feed and its change are the native command as returned, never converted again and never the model feed.
  assert.equal(W.metric(c)[1],r.preset.cutting_feedrate_mm_min);
  const card=evaluate('const sourceMetric=','function boundTitle(',{W,units:'mm',esc,catalog,scale:()=>1,feed:x=>(+x).toFixed(1),dim:x=>String(+(+x).toFixed(3)),c,s:{revision:'r'}},'metrics(c,s)');
  assert.match(card,new RegExp('>'+r.preset.cutting_feedrate_mm_min.toFixed(1).replace('.','\\.')+'<'));assert.doesNotMatch(card,new RegExp(r.result.feed_mm_min.toFixed(1).replace('.','\\.')));
  const html=evaluate('function diagnostics(','function setHtml(',{c,s:{revision:'r'},units:'mm',dim:x=>String(+(+x).toFixed(3)),feed:x=>String(+(+x).toFixed(1)),esc,modeLabels:{},catalog,W},'diagnostics(c,s)');
  assert.match(html.match(/<p class="hint helical-feed">(.*?)<\/p>/)[1],line);
  // The planar circle wording never describes a helix, and no internal reference name is shown.
  assert.doesNotMatch(html,/circular-feed|Internal circle|tool_center|contour_xy|feed_reference|helical_feed|_mm_min/);
  // Even beside a stray planar report, the 3D command is described once.
  const both=diagnostic({...r,circular_feed:{contour_feed_mm_min:1,tool_center_feed_mm_min:1}},{...k.context});
  assert.equal(both.match(/Feed above is/g).length,1);assert.doesNotMatch(both,/Internal circle/);
 }
 // A helix report without the 3D reference is not described as one; a planar circle keeps its own line.
 const bore=real('Bore 3D helix');assert.doesNotMatch(diagnostic({...bore,feed_reference:'tool_center_xy'}),/helical-feed|3D tool-center/);
 assert.doesNotMatch(diagnostic({...bore,helical_feed:{...bore.helical_feed,tool_center_3d_feed_mm_min:NaN}}),/helical-feed/);
 const planar=diagnostic({feed_reference:'tool_center_xy',preset:{...real('Adaptive load 50').preset,cutting_feedrate_mm_min:503},circular_feed:{contour_diameter_mm:12.7127,contour_feed_mm_min:1005,tool_center_feed_mm_min:503}},{operation:{strategy:'contour2d'}});
 assert.match(planar,/Internal circle Ø12\.713 mm: modeled 1005 mm\/min at the contact circle; Feed above is the tool-center 503 mm\/min/);assert.doesNotMatch(planar,/helix speed/);
});
test('the adaptive WOC line names the written nominal and the modeled peak',()=>{
 const r=real('Adaptive load 50');r.plan.variables.woc.native_value_mm=.9;r.adaptive_engagement={...r.adaptive_engagement,nominal_woc_mm:.9};
 const html=diagnostic(r);
 assert.match(html,/WOC 0\.9 mm: written to Fusion’s Optimal load on Apply · 0\.986 mm modeled peak\./);
 assert.match(html,/Stepdown 12\.7 mm: written to Fusion’s Maximum stepdown on Apply\./);
 assert.doesNotMatch(html,/optimalLoad|maximumStepdown/);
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
 // Existing cutting data may only reduce its pass increments; checked only while it is the selected profile.
 const base=context('parallel','baseline');base.capabilities.passes=[{name:'stepover',display_value:2}];
 const b=W.initial(base,null);W.setInput(b,'pass_values:stepover',3);assert.equal(W.invalidFields(base,b,catalog)['pass_values:stepover'],undefined);
 W.setInput(b,'cutting_profile','source_data');assert.equal(W.invalidFields(base,b,catalog)['pass_values:stepover'],true);
});

function engagementHtml(c,s){return evaluate('const modeLabels=','function detailControls(',{W,c,s,catalog,get:()=>c,esc},'modeControl(c,s)')}
test('an unknown saved engagement stays visible as a disabled escaped option while validation refuses it',()=>{
 for(const policy of ['future_policy','x"><script>alert(\'q\')</script>&']){
  const c=context(),s=W.initial(c,null);W.adoptSettings(s,{adaptive_radial_policy:policy});
  const html=engagementHtml(c,s),shown=esc(policy);
  assert.ok(html.includes('<option value="'+shown+'" selected disabled>Unrecognized saved value: '+shown+'</option>'));
  // It is the only selected option: the deeper-cut default is not shown in its place.
  assert.equal(html.match(/\bselected\b/g).length,1);assert.match(html,/<option value="depth_first" >Optimize with profile/);
  assert.doesNotMatch(html,/<script>|"><script/);
  assert.equal(s.adaptive_radial_policy,policy);assert.equal(W.invalidFields(c,s).adaptive_radial_policy,true);assert.equal(W.savedSettings(s).adaptive_radial_policy,policy);
 }
 assert.equal(esc('x"><script>alert(\'q\')</script>&'),'x&quot;&gt;&lt;script&gt;alert(&#39;q&#39;)&lt;/script&gt;&amp;');
});
test('inherited deeper cuts and explicit Keep current engagement render without an unrecognized option',()=>{
 const c=context(),s=W.initial(c,null);
 let html=engagementHtml(c,s);assert.match(html,/<option value="depth_first" selected>Optimize with profile/);assert.doesNotMatch(html,/Unrecognized/);assert.deepEqual(W.invalidFields(c,s),{});
 W.setInput(s,'adaptive_radial_policy','preserve');html=engagementHtml(c,s);
 assert.match(html,/<option value="preserve" selected>Keep current engagement/);assert.doesNotMatch(html,/Unrecognized/);assert.deepEqual(W.invalidFields(c,s),{});assert.equal(W.savedSettings(s).adaptive_radial_policy,'preserve');
 const modes={...context(),capabilities:{mode:'model',feeds:[],passes:[],calculation_modes:{supported_modes:['default','roughing'],radial_chip_thinning_supported:false,radial_chip_thinning_choices:[null]}}};
 // Profile replaced the Cutting mode selector, even where the old modes are still reported.
 const both=engagementHtml(modes,W.initial(modes,null));assert.doesNotMatch(both,/calculation_mode|Cutting mode|From toolpath/);assert.doesNotMatch(both,/Unrecognized/);
});
test('a value adopted after the select was drawn gains the unrecognized option once',()=>{
 const select={options:[{value:'depth_first'},{value:'preserve'}],inserted:[],insertAdjacentHTML(where,html){this.inserted.push([where,html]);this.options.unshift({value:'future<&>'})}};
 const show=evaluate('const modeLabels=','function detailControls(',{W,esc},'showChoice');
 assert.equal(show(select,'preserve'),'preserve');assert.equal(select.inserted.length,0);
 assert.equal(show(select,'future<&>'),'future<&>');assert.deepEqual(select.inserted,[['afterbegin','<option value="future&lt;&amp;&gt;" selected disabled>Unrecognized saved value: future&lt;&amp;&gt;</option>']]);
 show(select,'future<&>');assert.equal(select.inserted.length,1);
});
