const test=require('node:test'),assert=require('node:assert/strict');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
// An operation the adapter scoped to its existing cutting data (its legacy mode is 'baseline' too, but that alone decides nothing).
const fixture=require('./fixtures/cutting-profile-ui-results.json');
const ctx={operation:{id:'1',strategy:'parallel'},supported:true,tool:{guid:'t',type:'flat end mill',geometry:{DC:6,NOF:3,LCF:18,LB:25}},parameters:{},capabilities:{mode:'baseline',profile_scope:{mode:'source_data',reason:'Retain source data.'},feeds:[{name:'tool_feedCutting',display_value:500}],passes:[{name:'stepover',display_value:2}],speed:{name:'tool_spindleSpeed',value:3000}}};
test('operation settings and starting bounds persist after Apply',()=>{const a=W.initial(ctx,null);W.setInput(a,'cut_load_percent',25);a.baseline.tool_feedCutting=450;const b=W.initial({...ctx,fingerprint:'changed'},a);assert.equal(b,a);assert.equal(b.cut_load_percent,25);assert.equal(b.baseline.tool_feedCutting,450);const other=W.initial({...ctx,operation:{id:'2'}},null);assert.equal(other.cut_load_percent,50)});
test('tool change resets stale bounds',()=>{const a=W.initial(ctx,null);const b=W.initial({...ctx,tool:{...ctx.tool,guid:'new'}},a);assert.notEqual(a.revision,b.revision)});
test('Apply requires exact calculated settings revision',()=>{
 // The real worker's Source data result; it ignores the slider, so a different Cut load doesn't block it.
 const s=W.initial(ctx,null);W.setInput(s,'cutting_profile','source_data');W.setInput(s,'cut_load_percent',20);
 const c={...ctx,can_apply:true,result:fixture.cases.find(x=>x.name==='Source data').result,result_revision:s.revision};assert.equal(W.ready(c,s,fixture.catalog),true);
 s.revision=W.revision();assert.equal(W.ready(c,s,fixture.catalog),false);
});
test('setup settings override shared defaults without mutating either',()=>{const s=W.initial(ctx,null),g={material:'aluminum',profile:'mymill',machine_overrides:{max_rpm:2000}},setup={material:'brass'};const r=W.settings(ctx,s,g,setup);assert.equal(r.material,'brass');assert.equal(r.machine_profile,'mymill');r.baseline.tool_feedCutting=9;assert.equal(s.baseline.tool_feedCutting,500)});

test('preset and geometry changes reset starting bounds',()=>{const a=W.initial(ctx,null);for(const c of [{...ctx,preset_id:'new'},{...ctx,tool:{...ctx.tool,geometry:{...ctx.tool.geometry,LCF:12}}}])assert.notEqual(W.initial(c,a).revision,a.revision)});
test('every operation inherits the profile width range, whatever its existing stepover',()=>{const s=W.initial({...ctx,operation:{id:'2',strategy:'face'},parameters:{optimalLoad:{mm:1},stepover:{mm:25}}},null);assert.equal(s.max_woc_mm,null);assert.equal(s.defaults.max_woc_mm,null)});

test('tool JSON key order does not reset settings',()=>{const a=W.initial(ctx,null);const reordered={...ctx,tool:{...ctx.tool,geometry:Object.fromEntries(Object.entries(ctx.tool.geometry).reverse())}};assert.equal(W.initial(reordered,a),a)});

test('open editor scopes the list and actions to its operation',()=>{const a={...ctx,editing:true},b={...ctx,operation:{id:'2'},editing:false},w={editing:true,setups:[{id:'setup',operations:[a,b]},{id:'other',operations:[b]}]},states={'1':{selected:false},'2':{selected:true}};assert.deepEqual(W.visible(w).setups.map(s=>s.operations.map(c=>c.operation.id)),[['1']]);assert.deepEqual(W.selected(w,states).map(c=>c.operation.id),['1']);assert.equal(states['2'].selected,true);assert.equal(W.visible({...w,editing:false}).setups.length,2)});

test('setup material inherits the preceding setup and respects an explicit override',()=>{const w={setups:[{id:'a'},{id:'b'},{id:'c'},{id:'d'}]},configs={a:{material:'brass'},c:{material:'aluminum'}};assert.equal(W.setupMaterial(w,configs,'b','steel'),'brass');assert.equal(W.setupMaterial(w,configs,'d','steel'),'aluminum');delete configs.a.material;assert.equal(W.setupMaterial(w,configs,'b','steel'),'steel');assert.equal(W.setupMaterial(w,{},'a',''),'')});
test('required fields reject empty values while optional secondary feeds can be zero',()=>{const c={...ctx,capabilities:{...ctx.capabilities,feeds:[...ctx.capabilities.feeds,{name:'tool_feedRamp',display_value:0}]}},s=W.initial(c,null);assert.deepEqual(W.invalidFields(c,s),{});s.baseline.tool_feedCutting=null;s.pass_values.stepover=NaN;assert.deepEqual(W.invalidFields(c,s),{'baseline:tool_feedCutting':true,'pass_values:stepover':true});const model={...ctx,operation:{strategy:'adaptive2d'},capabilities:{mode:'model'}},v=W.initial(model,null);v.max_doc_mm=0;assert.equal(W.invalidFields(model,v).max_doc_mm,true)});

test('applied drilling metrics read plunge feed and ignore the unused cutting feed',()=>{const drill={operation:{strategy:'drill'},parameters:{tool_spindleSpeed:{value:3000},tool_feedCutting:{value:1000},tool_feedPlunge:{value:112.5}},capabilities:{mode:'model'}};assert.deepEqual(W.sourceMetric(drill),[3000,112.5,null,null]);assert.equal(W.sourceMetric({...drill,parameters:{...drill.parameters,tool_feedPlunge:{value:0}}})[1],0);assert.equal(W.sourceMetric({...drill,operation:{strategy:'adaptive2d'}})[1],1000)});

test('calculation reuse is independent of editor state and Apply output changes',()=>{const s=W.initial(ctx,null),c={...ctx,fingerprint:'before',result:{ok:true},result_revision:s.revision,can_apply:false};assert.equal(W.needsCalculation({...c,editing:true},s),false);assert.equal(W.needsCalculation({...c,editing:false},s),false);s.revision=W.revision();assert.equal(W.needsCalculation(c,s),true);s.applied=s.revision;s.applied_fingerprint='after';assert.equal(W.needsCalculation({...c,result:null,fingerprint:'after'},s),false);assert.equal(W.needsCalculation({...c,result:null,fingerprint:'external edit'},s),true)});
test('automatic attempt keys change only with operation inputs or settings revisions',()=>{const s=W.initial(ctx,null),c={...ctx,fingerprint:'inputs'};assert.equal(W.attemptKey(c,s),W.attemptKey({...c,editing:true},s));assert.notEqual(W.attemptKey(c,s),W.attemptKey({...c,fingerprint:'changed'},s));assert.notEqual(W.attemptKey(c,s),W.attemptKey(c,{...s,revision:W.revision()}))});


test('drill automatic speed defaults are automatic and optional overrides are validated',()=>{
 const c={...ctx,operation:{id:'drill',strategy:'drill'},capabilities:{mode:'model'},parameters:{tool_spindleSpeed:{value:100},tool_feedPlunge:{value:10}}};
 const s=W.initial(c,null);assert.equal(s.surface_speed_min_m_min,null);assert.equal(s.rpm_cap,null);
 assert.deepEqual(W.invalidFields(c,s),{});
 assert.equal(W.settings(c,s,{material:'aluminum'},null).surface_speed_m_min,undefined);
 s.surface_speed_min_m_min=30;assert.equal(W.invalidFields(c,s).surface_speed_max_m_min,true);
 s.surface_speed_min_m_min=30;s.surface_speed_max_m_min=60;
 assert.deepEqual(W.invalidFields(c,s),{});
 const settings=W.settings(c,s,{material:'aluminum',profile:'mymill'},null);
 assert.deepEqual(settings.surface_speed_m_min,{minimum:30,maximum:60});assert.equal(settings.drill_rpm,undefined);
 s.surface_speed_min_m_min=70;assert.equal(W.invalidFields(c,s).surface_speed_max_m_min,true);
 s.rpm_cap=0;assert.equal(W.invalidFields(c,s).rpm_cap,true);
});


test('stepdown inherits the profile range on every operation; existing data uses its own pass values instead',()=>{
 const c={...ctx,operation:{strategy:'adaptive2d'},capabilities:{mode:'model'},parameters:{maximumStepdown:{mm:3}}};
 for(const op of [c,ctx,{...ctx,operation:{strategy:'bore'},parameters:{threadPitch:{mm:1}}}])assert.equal(W.initial(op,null).max_doc_mm,null);
 const saved=W.initial(c,null);W.setInput(saved,'max_doc_mm',5);assert.equal(W.initial(c,saved).max_doc_mm,5);
 // Old states with an inherited 80% default move to the profile range; legacy scalars without provenance stay explicit.
 const old=W.initial(c,null);old.max_doc_mm=old.defaults.max_doc_mm=14.4;old.bound_default_policy='flute80-diameter100';delete old.profile_policy;assert.equal(W.initial(c,old).max_doc_mm,null);
 const legacy={...W.initial(c,null),max_doc_mm:3,doc_default_policy:undefined,bound_default_policy:undefined};assert.equal(W.initial(c,legacy).max_doc_mm,3);assert.equal(legacy.overrides.max_doc_mm,true);
 // A formerly baseline-only operation's inherited 80%/100% bounds also move to the profile range, now that it can be modeled.
 const former=W.initial(ctx,null);former.max_doc_mm=former.defaults.max_doc_mm=14.4;former.max_woc_mm=former.defaults.max_woc_mm=6;former.bound_default_policy='flute80-diameter100';
 W.initial(ctx,former);assert.equal(former.max_doc_mm,null);assert.equal(former.max_woc_mm,null);assert.equal(W.savedSettings(former),null);
});


test('modeled WOC inherits the profile range and gray defaults can be overridden and restored',()=>{
 const c={...ctx,operation:{strategy:'adaptive2d'},capabilities:{mode:'model'},parameters:{optimalLoad:{mm:1}}};
 const s=W.initial(c,null);assert.equal(s.max_woc_mm,null);assert.equal(s.defaults.max_woc_mm,null);
 assert.equal(s.overrides.max_woc_mm,undefined);assert.equal(W.invalidFields(c,s).max_woc_mm,undefined);
 W.setInput(s,'max_woc_mm',2);assert.equal(s.max_woc_mm,2);assert.equal(s.overrides.max_woc_mm,true);
 W.setInput(s,'max_woc_mm',NaN,true);assert.equal(s.max_woc_mm,null);assert.equal(s.overrides.max_woc_mm,false);
 const baseline=W.initial(ctx,null);W.setInput(baseline,'baseline:tool_feedCutting',450);W.setInput(baseline,'baseline:tool_feedCutting',NaN,true);assert.equal(baseline.baseline.tool_feedCutting,500);
 W.setInput(s,'rpm_cap',2000);W.setInput(s,'rpm_cap',null,true);assert.equal(s.rpm_cap,null);
});
test('bounds convert percent and explicit inches without changing the calculation on unit switch',()=>{
 const c={...ctx,operation:{id:'1',strategy:'adaptive2d'},capabilities:{mode:'model'}},s=W.initial(c,null);
 assert.equal(W.boundInputText(c,s,'max_doc_mm'),'');assert.equal(W.boundPlaceholder(c,s,'max_doc_mm'),'Profile default');
 W.setBoundInput(c,s,'max_doc_mm',50);assert.equal(s.max_doc_mm,9);assert.equal(W.boundDisplay(c,s,'max_doc_mm'),50);
 s.bound_modes={max_doc_mm:'length'};const revision=s.revision;
 assert.equal(W.boundDisplay(c,s,'max_doc_mm',25.4),9/25.4);assert.equal(s.revision,revision);
 W.setBoundInput(c,s,'max_doc_mm',.5,false,25.4);assert.equal(s.max_doc_mm,12.7);
 W.setBoundInput(c,s,'max_doc_mm',NaN,true,25.4);assert.equal(s.max_doc_mm,null);assert.equal(s.overrides.max_doc_mm,false);
 W.setBoundInput(c,s,'max_woc_mm',101);assert.equal(W.invalidFields(c,s).max_woc_mm,true);
});
test('inch tools and source-data pass ceilings provide dimensional percentage bases',()=>{
 const inch={...ctx,tool:{...ctx.tool,unit:'inches',geometry:{DC:.25,LCF:.75,LB:1}},operation:{strategy:'face'},capabilities:{mode:'model'}},s=W.initial(inch,null);
 W.setBoundInput(inch,s,'max_woc_mm',50);assert.equal(s.max_woc_mm,3.175);
 const b=W.initial(ctx,null);W.setBoundInput(ctx,b,'pass_values:stepover',25);assert.equal(b.pass_values.stepover,.5);
 b.bound_modes={'pass_values:stepover':'length'};W.setBoundInput(ctx,b,'pass_values:stepover',3);assert.equal(W.invalidFields(ctx,b)['pass_values:stepover'],true);
 const bore={...ctx,operation:{strategy:'bore'},capabilities:{mode:'model'},parameters:{threadPitch:{mm:1}}},p=W.initial(bore,null);
 W.setBoundInput(bore,p,'max_doc_mm',50);assert.equal(p.max_doc_mm,.5);
});
test('reset restores original defaults after Apply and affects only selected or edited operations',()=>{
 const other={...ctx,operation:{id:'2',strategy:'parallel'}},states={'1':W.initial(ctx,null),'2':W.initial(other,null)},workspace={setups:[{operations:[ctx,other]}]};
 W.setInput(states['1'],'baseline:tool_feedCutting',200);states['1'].open=true;states['1'].applied=states['1'].revision;states['2'].selected=false;
 const untouched=states['2'],oldRevision=states['1'].revision;ctx.capabilities.feeds[0].display_value=200;
 W.setInput(states['1'],'cut_load_percent',20);W.setInput(states['1'],'cutting_profile','source_data');
 assert.deepEqual(W.resetSelected(workspace,states),['1']);assert.equal(states['1'].baseline.tool_feedCutting,500);assert.equal(states['1'].cut_load_percent,50);assert.equal(states['1'].cutting_profile,'auto');assert.equal(states['1'].open,true);assert.equal(states['1'].selected,true);assert.equal(states['1'].applied,undefined);assert.notEqual(states['1'].revision,oldRevision);assert.equal(states['2'],untouched);assert.equal(states['1'].overrides['baseline:tool_feedCutting'],false);
 const edited={...other,editing:true};workspace.editing=true;workspace.setups[0].operations=[ctx,edited];states['2'].baseline.tool_feedCutting=100;
 const first=states['1'];assert.deepEqual(W.resetSelected(workspace,states),['2']);assert.equal(states['1'],first);assert.equal(states['2'].selected,false);
 ctx.capabilities.feeds[0].display_value=500;
});
test('calculation warning summary deduplicates caveats while retaining full details and unknown warnings',()=>{
 const notes=W.warningSummary(['stickout uses body length as a legacy proxy; verify actual below-holder reach','Facing speed uses generic material/tool-material milling data; insert grade and geometry are not modeled.','Face-mill load estimate uses the existing generic cutter model; insert geometry is not modeled.','RPM is calculated from applicable cutting-speed bounds and machine limits','Unexpected tool limitation']);
 assert.equal(notes.summary,'Verify tool stickout. Generic face-mill estimate. Unexpected tool limitation');assert.equal(notes.details.length,5);
});

test('one bound field parses percentages or absolute values and preserves invalid text',()=>{
 const c={...ctx,operation:{strategy:'adaptive2d'},capabilities:{mode:'model'}},s=W.initial(c,null);
 assert.equal(W.boundText(c,s,'max_doc_mm'),'');
 W.setBoundText(c,s,'max_doc_mm',' 50 % ');assert.equal(s.max_doc_mm,9);assert.equal(W.boundText(c,s,'max_doc_mm'),'50%');
 W.setBoundText(c,s,'max_doc_mm','5');assert.equal(s.max_doc_mm,5);assert.equal(W.boundText(c,s,'max_doc_mm'),'5');
 W.setBoundText(c,s,'max_doc_mm','.5',25.4);assert.equal(s.max_doc_mm,12.7);
 for(const raw of ['5oops','1/2','%','-2','1e3','50%%']){W.setBoundText(c,s,'max_doc_mm',raw);assert.equal(W.invalidFields(c,s).max_doc_mm,true);assert.equal(W.boundText(c,s,'max_doc_mm'),raw)}
 W.setBoundText(c,s,'max_doc_mm','');assert.equal(s.max_doc_mm,null);assert.equal(W.boundText(c,s,'max_doc_mm'),'');assert.equal(s.overrides.max_doc_mm,false);assert.deepEqual(W.invalidFields(c,s),{});
 W.setBoundText(c,s,'max_woc_mm','101%');assert.equal(W.invalidFields(c,s).max_woc_mm,true);
});

test('indexable facing needs explicit limits and does not infer them from a previous feed',()=>{
 const c={...ctx,operation:{id:'face',strategy:'face'},tool:{...ctx.tool,type:'face mill'},capabilities:{mode:'model'},parameters:{tool_spindleSpeed:{value:4000},tool_feedCutting:{value:160}}},s=W.initial(c,null);
 assert.equal(s.max_doc_mm,null);assert.equal(s.face_chipload_min_mm,null);assert.equal(W.invalidFields(c,s).face_max_axial_doc_mm,true);
 W.setInput(s,'face_max_axial_doc_mm',2);W.setInput(s,'face_chipload_min_mm',.04);W.setInput(s,'face_chipload_max_mm',.08);
 assert.equal(s.max_doc_mm,2);assert.deepEqual(W.invalidFields(c,s),{});
 W.setBoundText(c,s,'max_doc_mm','50%');assert.equal(s.max_doc_mm,1);
 const request=W.settings(c,s,{material:'aluminum',profile:'mymill'});
 assert.deepEqual(request.facing_limits.chipload_mm,{minimum:.04,maximum:.08});assert.equal(request.facing_limits.basis,'user_assumption');
 const unchanged=W.initial({...c,parameters:{tool_feedCutting:{value:90}},fingerprint:'applied'},s);assert.equal(unchanged,s);assert.equal(s.face_chipload_min_mm,.04);
 const reset=W.reset(c,s);assert.equal(reset.face_chipload_min_mm,.04);assert.equal(reset.face_max_axial_doc_mm,2);assert.equal(reset.max_doc_mm,2);
 W.setInput(s,'face_chipload_min_mm',.09);assert.equal(W.invalidFields(c,s).face_chipload_min_mm,true);
});

test('facing limits are bound to the resolved material and survive reset without being reused for another material',()=>{
 const c={...ctx,operation:{id:'face',strategy:'face'},tool:{...ctx.tool,type:'face mill'},capabilities:{mode:'model'}},s=W.initial(c,null);
 W.ensureFacingMaterial(c,s,'aluminum');W.setInput(s,'face_max_axial_doc_mm',2);W.setInput(s,'face_chipload_min_mm',.04);W.setInput(s,'face_chipload_max_mm',.08);
 assert.equal(W.ensureFacingMaterial(c,s,'aluminum'),false);
 const reset=W.reset(c,s);assert.equal(reset.face_limits_material,'aluminum');assert.equal(W.ensureFacingMaterial(c,reset,'aluminum'),false);
 const configs={first:{material:'aluminum'},second:{}},workspace={setups:[{id:'first',operations:[]},{id:'second',operations:[c]}]};
 configs.first.material='a36_hot_rolled';const inherited=W.setupMaterial(workspace,configs,'second','aluminum');
 assert.equal(W.ensureFacingMaterial(c,s,inherited),true);assert.equal(s.max_doc_mm,null);assert.equal(s.face_chipload_min_mm,null);assert.equal(W.invalidFields(c,s).face_chipload_min_mm,true);
 const loaded={...reset};delete loaded.face_limits_material;assert.equal(W.ensureFacingMaterial(c,loaded,'aluminum'),true);assert.equal(loaded.face_max_axial_doc_mm,null);
});


const facingCtx=()=>({...ctx,tool:{...ctx.tool,type:'face mill'},operation:{id:'face',strategy:'face'},capabilities:{mode:'model'},facing_metadata:{aluminum:{chipload_mm:{minimum:.04,maximum:.08},max_axial_doc_mm:2,source:'Insert data',basis:'manufacturer'},steel:{chipload_mm:{minimum:.02,maximum:.04},max_axial_doc_mm:1,source:'Steel data',basis:'user_assumption'}}});
test('saved facing tool limits follow material while an explicit Max stepdown is kept',()=>{
 const c=facingCtx(),s=W.initial(c,null);W.ensureFacingMaterial(c,s,'aluminum');
 assert.equal(s.face_chipload_min_mm,.04);assert.equal(s.max_doc_mm,2);assert.equal(s.overrides.face_chipload_min_mm,undefined);assert.deepEqual(W.invalidFields(c,s),{});
 assert.equal(W.settings(c,s,{material:'aluminum'},null).facing_limits.basis,'manufacturer');
 const inherited=W.initial({...c,operation:{id:'inherited',strategy:'face'}},null);W.ensureFacingMaterial(c,inherited,'aluminum');
 W.setInput(s,'max_doc_mm',.5);s.applied=s.revision;let before=s.revision;
 assert.equal(W.ensureFacingMaterial(c,s,'steel'),true);assert.notEqual(s.revision,before);assert.equal(s.applied,null);
 assert.equal(s.max_doc_mm,.5);assert.equal(s.overrides.max_doc_mm,true);assert.equal(s.defaults.max_doc_mm,1);assert.equal(W.savedSettings(s).max_doc_mm,.5);assert.equal(W.settings(c,s,{material:'steel'},null).max_doc_mm,.5);
 // The other facing limits still come from the new material's saved data.
 assert.equal(s.face_chipload_min_mm,.02);assert.equal(s.face_chipload_max_mm,.04);assert.equal(s.face_max_axial_doc_mm,1);assert.equal(W.settings(c,s,{material:'steel'},null).facing_limits.source,'Steel data');assert.deepEqual(W.invalidFields(c,s),{});
 before=s.revision;assert.equal(W.ensureFacingMaterial(c,s,'brass'),true);assert.notEqual(s.revision,before);
 assert.equal(s.max_doc_mm,.5);assert.equal(s.overrides.max_doc_mm,true);assert.equal(s.defaults.max_doc_mm,null);assert.equal(W.savedSettings(s).max_doc_mm,.5);
 assert.equal(s.face_chipload_min_mm,null);assert.equal(W.validFacingLimits(s),false);const blocked=W.invalidFields(c,s);assert.equal(blocked.face_max_axial_doc_mm,true);assert.equal(blocked.max_doc_mm,undefined);
 // Clearing the override inherits the current material's default, not a remembered one.
 W.setBoundText(c,s,'max_doc_mm','');assert.equal(s.max_doc_mm,null);assert.equal(s.overrides.max_doc_mm,false);assert.equal(W.savedSettings(s),null);
 W.ensureFacingMaterial(c,s,'steel');assert.equal(s.max_doc_mm,1);assert.equal(s.overrides.max_doc_mm,false);
 // An operation that inherited its stepdown is unaffected by another operation's override and follows its material.
 assert.equal(inherited.max_doc_mm,2);assert.equal(inherited.overrides.max_doc_mm,undefined);
 W.ensureFacingMaterial(c,inherited,'steel');assert.equal(inherited.max_doc_mm,1);assert.equal(W.savedSettings(inherited),null);
 const other=W.initial({...c,operation:{id:'other',strategy:'face'}},null);W.ensureFacingMaterial(c,other,'aluminum');assert.equal(other.max_doc_mm,2);assert.equal(other.overrides.max_doc_mm,undefined);
});
test('a Max stepdown adopted from the document survives material changes and reset inherits the current material',()=>{
 const c=facingCtx(),s=W.initial(c,null);W.ensureFacingMaterial(c,s,'aluminum');W.adoptSettings(s,{max_doc_mm:.75});
 W.ensureFacingMaterial(c,s,'steel');assert.equal(s.max_doc_mm,.75);assert.equal(s.overrides.max_doc_mm,true);assert.deepEqual(W.savedSettings(s),{max_doc_mm:.75});
 W.ensureFacingMaterial(c,s,'brass');assert.equal(s.max_doc_mm,.75);assert.deepEqual(W.savedSettings(s),{max_doc_mm:.75});
 W.ensureFacingMaterial(c,s,'steel');const reset=W.reset(c,s);assert.equal(reset.max_doc_mm,1);assert.equal(reset.defaults.max_doc_mm,1);assert.equal(reset.overrides.max_doc_mm,false);assert.equal(W.savedSettings(reset),null);
 const peer=W.initial({...c,operation:{id:'peer',strategy:'face'}},null);W.ensureFacingMaterial(c,peer,'brass');assert.equal(peer.max_doc_mm,null);assert.equal(peer.overrides.max_doc_mm,undefined);
});
test('refresh preserves incomplete pending edits and saved changes refresh tool defaults',()=>{
 const c={...ctx,tool:{...ctx.tool,type:'face mill'},operation:{id:'face',strategy:'face'},capabilities:{mode:'model'},facing_metadata:{}};
 const s=W.initial(c,null);W.ensureFacingMaterial(c,s,'aluminum');W.setInput(s,'face_chipload_min_mm',.04);s.facing_dirty=true;
 W.ensureFacingMaterial(c,s,'aluminum');assert.equal(s.face_chipload_min_mm,.04);
 s.facing_dirty=false;c.facing_metadata.aluminum={chipload_mm:{minimum:.05,maximum:.1},max_axial_doc_mm:3};W.ensureFacingMaterial(c,s,'aluminum');assert.equal(s.face_chipload_min_mm,.05);assert.equal(s.max_doc_mm,3);
 W.setInput(s,'max_doc_mm',1);c.facing_metadata.aluminum.max_axial_doc_mm=4;W.ensureFacingMaterial(c,s,'aluminum');assert.equal(s.max_doc_mm,1);assert.equal(s.defaults.max_doc_mm,4);
});

test('drill hole depth is optional, validated when set, and sent only for drilling',()=>{
 const c={...ctx,operation:{id:'drill',strategy:'drill'},capabilities:{mode:'model'},parameters:{tool_spindleSpeed:{value:100},tool_feedPlunge:{value:10}}};
 const s=W.initial(c,null);assert.equal(s.hole_depth_mm,null);assert.deepEqual(W.invalidFields(c,s),{});
 assert.equal(W.settings(c,s,{material:'aluminum'},null).hole_depth_mm,undefined);
 s.hole_depth_mm=0;assert.equal(W.invalidFields(c,s).hole_depth_mm,true);
 s.hole_depth_mm=30;assert.deepEqual(W.invalidFields(c,s),{});
 assert.equal(W.settings(c,s,{material:'aluminum'},null).hole_depth_mm,30);
 const mill={...ctx,operation:{id:'m',strategy:'adaptive2d'},capabilities:{mode:'model'}};
 assert.equal(W.settings(mill,{...W.initial(mill,null),hole_depth_mm:30},{material:'aluminum'},null).hole_depth_mm,undefined);
});

test('a drill without a feed per revolution leaves it to the engine drill feed table',()=>{
 const c={...ctx,operation:{id:'drill',strategy:'drill'},capabilities:{mode:'model'},parameters:{tool_spindleSpeed:{value:1000},tool_feedPlunge:{value:0}}};
 const s=W.initial(c,null);assert.equal(s.drill_feed_per_rev_mm,null);assert.equal(s.defaults.drill_feed_per_rev_mm,null);
 assert.deepEqual(W.invalidFields(c,s),{});
 assert.equal(W.settings(c,s,{material:'aluminum'},null).drill_feed_per_rev_mm,null);
 W.setInput(s,'drill_feed_per_rev_mm',0);assert.equal(W.invalidFields(c,s).drill_feed_per_rev_mm,true);
 W.setInput(s,'drill_feed_per_rev_mm',null,true);assert.deepEqual(W.invalidFields(c,s),{});
});

// A drill whose current Fusion feeds are 100 mm/min at 1000 RPM (0.1 mm/rev), optionally with its own feed per revolution.
const drillOp=(plunge=100,extra={})=>({...ctx,operation:{id:'drill',strategy:'drill'},capabilities:{mode:'model'},parameters:{tool_spindleSpeed:{value:1000},tool_feedPlunge:{value:plunge},...extra}});
const sent=(c,s,material='aluminum')=>W.settings(c,s,{material},null).drill_feed_per_rev_mm;
test('Max feed/rev is a hard ceiling only when declared; Fusion’s current feed never seeds it',()=>{
 // Fresh: the native feeds are only existing data, never the reference.
 for(const c of [drillOp(),drillOp(100,{tool_feedPerRevolution:{mm:.12}})]){const s=W.initial(c,null);assert.equal(s.drill_feed_per_rev_mm,null);assert.equal(s.defaults.drill_feed_per_rev_mm,null);assert.equal(sent(c,s),null);assert.equal(W.savedSettings(s),null)}
 // Apply writes a lower feed; neither reinitializing nor reloading the document ratchets a ceiling in.
 const s=W.initial(drillOp(),null),after={...drillOp(40,{tool_feedPerRevolution:{mm:.04}}),fingerprint:'applied'};
 assert.equal(W.initial(after,s),s);assert.equal(sent(after,s),null);
 const reloaded=W.initial(after,null);W.adoptSettings(reloaded,W.savedSettings(s));assert.equal(sent(after,reloaded),null);
 // Material and profile changes don't create one either.
 W.setInput(s,'cutting_profile','drilling');assert.equal(sent(after,s,'steel'),null);
 // A declared ceiling is sent exactly and survives Apply, reload, material and profile changes.
 W.setInput(s,'drill_feed_per_rev_mm',.08);assert.deepEqual(W.savedSettings(s),{cutting_profile:'drilling',drill_feed_per_rev_mm:.08});
 const again=W.initial(after,null);W.adoptSettings(again,W.savedSettings(s));
 for(const t of [s,again]){
  assert.equal(W.initial({...after,fingerprint:'again'},t).drill_feed_per_rev_mm,.08);assert.equal(sent(after,t,'steel'),.08);
  W.setInput(t,'cutting_profile','auto');assert.equal(sent(after,t),.08);
 }
 // Emptying the field returns to the profile's data.
 W.setInput(again,'drill_feed_per_rev_mm',null,true);assert.equal(sent(after,again),null);assert.equal(Object.hasOwn(W.savedSettings(again),'drill_feed_per_rev_mm'),false);
});
test('an inherited legacy Max feed/rev becomes the profile default; a declared one or its invalid text stays',()=>{
 const c=drillOp();
 // Older palettes seeded the default from the native feed (0.1 mm/rev here).
 const legacy=(value=.1)=>{const s=W.initial(c,null);s.drill_feed_per_rev_mm=value;s.defaults.drill_feed_per_rev_mm=.1;s.overrides.drill_feed_per_rev_mm=false;s.applied=s.revision;s.applied_fingerprint='f';return s};
 const inherited=legacy(),before=inherited.revision;W.initial(c,inherited);
 assert.equal(inherited.drill_feed_per_rev_mm,null);assert.equal(inherited.defaults.drill_feed_per_rev_mm,null);assert.notEqual(inherited.revision,before);assert.equal(inherited.applied,null);assert.equal(sent(c,inherited),null);
 const once=inherited.revision;W.initial(c,inherited);assert.equal(inherited.revision,once);
 // A declared ceiling, even one equal to the old seed, stays exactly; the recipe isn't invalidated.
 const declared=legacy();W.setInput(declared,'drill_feed_per_rev_mm',.1);const kept=declared.revision;W.initial(c,declared);
 assert.equal(declared.drill_feed_per_rev_mm,.1);assert.equal(declared.overrides.drill_feed_per_rev_mm,true);assert.equal(declared.revision,kept);assert.equal(sent(c,declared),.1);
 assert.deepEqual(W.savedSettings(declared),{drill_feed_per_rev_mm:.1});
 // Invalid entries stay visible and keep blocking.
 const zero=legacy();W.setInput(zero,'drill_feed_per_rev_mm',0);W.initial(c,zero);assert.equal(zero.drill_feed_per_rev_mm,0);assert.equal(W.invalidFields(c,zero).drill_feed_per_rev_mm,true);
 const text=legacy();(text.bound_invalid_text={}).drill_feed_per_rev_mm='abc';W.initial(c,text);assert.equal(text.drill_feed_per_rev_mm,.1);assert.equal(text.bound_invalid_text.drill_feed_per_rev_mm,'abc');
 // Without saved defaults, the old seed was inherited; any other value was the user's.
 const bare=value=>{const s=legacy(value);delete s.defaults;delete s.overrides;return s};
 const seeded=bare(.1);W.initial(c,seeded);assert.equal(seeded.drill_feed_per_rev_mm,null);assert.ok(!seeded.overrides.drill_feed_per_rev_mm);assert.equal(sent(c,seeded),null);
 const own=bare(.05);W.initial(c,own);assert.equal(own.drill_feed_per_rev_mm,.05);assert.equal(own.overrides.drill_feed_per_rev_mm,true);assert.equal(sent(c,own),.05);
 // Reset returns to the profile's data.
 assert.equal(W.reset(c,declared).drill_feed_per_rev_mm,null);
});

test('a twist drill takes an optional pilot hole smaller than itself, sent only for drilling',()=>{
 const c={...ctx,tool:{...ctx.tool,type:'drill',geometry:{DC:8,NOF:2,LCF:40,LB:60}},operation:{id:'drill',strategy:'drill'},capabilities:{mode:'model'},parameters:{tool_spindleSpeed:{value:1000},tool_feedPlunge:{value:100}}};
 const s=W.initial(c,null);assert.equal(s.pilot_diameter_mm,null);assert.deepEqual(W.invalidFields(c,s),{});
 assert.equal(W.settings(c,s,{material:'a36_hot_rolled'},null).pilot_diameter_mm,undefined);
 W.setInput(s,'pilot_diameter_mm',8);assert.equal(W.invalidFields(c,s).pilot_diameter_mm,true);
 W.setInput(s,'pilot_diameter_mm',4);assert.deepEqual(W.invalidFields(c,s),{});
 assert.equal(W.settings(c,s,{material:'a36_hot_rolled'},null).pilot_diameter_mm,4);
 W.setInput(s,'pilot_diameter_mm',8);
 const inches={...c,tool:{...c.tool,unit:'inches',geometry:{DC:.5,NOF:2,LCF:2,LB:3}}};
 assert.deepEqual(W.invalidFields(inches,s),{});
 const spot={...c,tool:{...c.tool,type:'spot drill'}};
 assert.equal(W.isTwistDrill(spot),false);assert.deepEqual(W.invalidFields(spot,s),{});
 assert.equal(W.settings(spot,s,{material:'a36_hot_rolled'},null).pilot_diameter_mm,undefined);
 assert.equal(W.isTwistDrill({tool:{type:' Drill '}}),true);
 W.setInput(s,'pilot_diameter_mm',null,true);assert.equal(s.pilot_diameter_mm,null);
});

test('adaptive settings carry the operation stepdown and optimal load',()=>{
 const c={...ctx,operation:{id:'a',strategy:'adaptive2d'},capabilities:{mode:'model'},parameters:{maximumStepdown:{mm:11.44},optimalLoad:{mm:1.29},tool_spindleSpeed:{value:4000}}};
 const s=W.initial(c,null);
 assert.deepEqual(W.settings(c,s,{material:'aluminum'},null).operation_engagement,{doc_mm:11.44,woc_mm:1.29});
 const face={...c,operation:{id:'f',strategy:'face'}};
 assert.equal(W.settings(face,W.initial(face,null),{material:'aluminum'},null).operation_engagement,undefined);
});

test('limit summary names the constraint closest to its limit',()=>{
 const c={operation:{strategy:'adaptive'},result:{ok:true,result:{constraint_utilization:{rpm:1,power:.62,torque:.4},recommendation_diagnostics:{fixed_variables:['doc_mm','woc_mm']}}}};
 assert.deepEqual(W.limitSummary(c),{name:'rpm',label:'Spindle RPM',percent:100});
 assert.equal(W.fixedEngagement(c),true);
 assert.equal(W.fixedEngagement({...c,operation:{strategy:'contour2d'}}),false);
 assert.equal(W.limitSummary({result:{ok:false}}),null);
});

test('cycle estimate is Fusion’s measured time; no feed-ratio projection',()=>{
 const c={machining_time:{total_s:2000,feed_s:1500,rapid_s:500,valid:true},parameters:{tool_feedCutting:{value:600}},result:{ok:true,preset:{cutting_feedrate_mm_min:1200},plan:{cycle_time_predicted:false}}};
 assert.deepEqual(W.cycleEstimate(c),{before:2000,stale:false});
 assert.equal(W.cycleEstimate({}),null);
 assert.equal(W.duration(2114),'35:14');assert.equal(W.duration(3725),'1:02:05');
});

test('selection summary counts applied separately from ready',()=>{
 const mk=id=>({operation:{id},supported:true});
 const w={editing:false,setups:[{id:'s',operations:[mk('a'),mk('b'),mk('c')]}]};
 const states={a:{selected:true,applied:'r1',revision:'r1'},b:{selected:true,revision:'r2'},c:{selected:true,revision:'r3'}};
 const summary=W.selectionSummary(w,states,(c)=>c.operation.id==='b');
 assert.equal(summary.text,'3 selected · 1 applied · 1 ready · 1 pending');
 assert.equal(W.changed(1000,1005),false);assert.equal(W.changed(1000,1100),true);assert.equal(W.changed(null,5),false);
});

test('tapping skips drill feed validation and threads skip stepdown caps',()=>{
 const tap={...ctx,operation:{id:'t',strategy:'drill'},operation_context:{cycle_type:'tapping'},capabilities:{mode:'model'},parameters:{tool_spindleSpeed:{value:500},tool_feedPlunge:{value:0}}};
 const s=W.initial(tap,null);assert.equal(W.isTapping(tap),true);assert.deepEqual(W.invalidFields(tap,s),{});
 const thread={...ctx,operation:{id:'th',strategy:'thread'},capabilities:{mode:'model'},parameters:{threadPitch:{mm:1.5}}};
 const t=W.initial(thread,null);t.max_doc_mm=0;t.max_woc_mm=0;assert.deepEqual(W.invalidFields(thread,t),{});
});

test('invalid explicit Max stepdown text survives material changes and stays blocked until cleared',()=>{
 const c=facingCtx(),s=W.initial(c,null);W.ensureFacingMaterial(c,s,'aluminum');W.setBoundText(c,s,'max_doc_mm','1.5oops');
 for(const material of ['steel','brass','steel']){
  const before=s.revision;W.ensureFacingMaterial(c,s,material);assert.notEqual(s.revision,before);
  assert.equal(s.bound_invalid_text.max_doc_mm,'1.5oops');assert.equal(W.boundInputText(c,s,'max_doc_mm'),'1.5oops');assert.equal(s.overrides.max_doc_mm,true);
  assert.equal(W.invalidFields(c,s).max_doc_mm,true);
 }
 W.setBoundText(c,s,'max_doc_mm','');assert.equal(s.max_doc_mm,1);assert.equal(s.overrides.max_doc_mm,false);
 assert.equal(Object.hasOwn(s.bound_invalid_text,'max_doc_mm'),false);assert.equal(W.boundInputText(c,s,'max_doc_mm'),'');assert.deepEqual(W.invalidFields(c,s),{});
 W.ensureFacingMaterial(c,s,'aluminum');assert.equal(s.max_doc_mm,2);
});
