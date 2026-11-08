// Cutting profiles against the real worker contract: the canonical catalogue and actual calculate_operation
// results (fixtures/cutting-profile-ui-results.json, produced by the native + Python pipeline).
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
const fixture=require('./fixtures/cutting-profile-ui-results.json'),catalog=fixture.catalog;
const demo=()=>JSON.parse(fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/demo-workspace.json'),'utf8'));
const esc=vm.runInNewContext(source.match(/esc=(s=>String\(s\?\?''\)\.replace\(.*?\[c\]\)\))/)[1]);
const copy=x=>JSON.parse(JSON.stringify(x)),real=name=>copy(fixture.cases.find(c=>c.name===name));
const feeds=[{name:'tool_feedCutting',unit_type:3,display_value:600},{name:'tool_feedPlunge',unit_type:3,display_value:200}];
function op(strategy='adaptive2d',type='flat end mill',extra={}){return {operation:{id:'1',name:'Cut',strategy},supported:true,tool:{guid:'t',type,geometry:{DC:6.35,LCF:18,LB:25,NOF:3}},parameters:{maximumStepdown:{mm:3},optimalLoad:{mm:1.27},tool_spindleSpeed:{value:4000},tool_feedCutting:{value:600}},capabilities:{mode:'model',profile_scope:{mode:'model'},category:{isMillingStrategy:true},speed:{name:'tool_spindleSpeed',value:4000},feeds},...extra}}
const hole=(cycle,type,extra={})=>op('drill',type,{operation_context:{cycle_type:cycle},capabilities:{mode:'model',profile_scope:{mode:'model'},category:{isDrillingStrategy:true},speed:{name:'tool_spindleSpeed',value:3000},feeds},...extra});
const ids=c=>W.profileChoices(c,catalog).rows.map(p=>p.id);
const state=(c,profile='auto',load=50)=>{const s=W.initial(c,null);W.setInput(s,'cutting_profile',profile,profile==='auto');W.setInput(s,'cut_load_percent',load);return s};
// The visible text of rendered HTML.
const text=html=>html.replace(/<[^>]*>/g,' ');

test('the profile catalogue gates calculation and is never replaced by legacy behavior',()=>{
 assert.equal(W.catalogStatus(catalog,true),'ready');assert.equal(W.profileCatalog(catalog).catalog_version,'cut-profiles-v1');
 assert.equal(W.catalogStatus({materials:[]},false),'loading');assert.equal(W.catalogStatus({materials:[]},true),'missing');
 assert.equal(W.catalogStatus({cutting_profiles:{schema_version:2,profiles:[]}},true),'unsupported');
 assert.equal(W.profileChoices(op(),{}),null);
 const s={W,catalog:{},catalogLoaded:false};vm.createContext(s);vm.runInContext('const profileStatus=()=>W.catalogStatus(catalog,catalogLoaded);'+source.slice(source.indexOf('function profileProblem('),source.indexOf('function setText(')),s);
 assert.equal(vm.runInContext('profileProblem()',s),'');s.catalogLoaded=true;assert.match(vm.runInContext('profileProblem()',s),/provides no cutting profiles; update the add-in/);
});

test('the demo carries the exact canonical catalogue',()=>{
 assert.deepEqual(demo().catalog.cutting_profiles,catalog.cutting_profiles);
 assert.ok(catalog.cutting_profiles.profiles.every(p=>typeof p.depth_preference_weight==='number'&&p.model&&Array.isArray(p.assumptions)));
});

test('the tool family is the worker’s: exact type, entered flutes or corner radius, and never an invented end mill',()=>{
 assert.equal(W.toolFamily(op()),'flat_endmill');
 assert.equal(W.toolFamily(op('adaptive2d','Flat  End Mill',{tool:{type:'Flat  End Mill',geometry:{NOF:3,RE:.5}}})),'bullnose_endmill');
 assert.equal(W.toolFamily(op('adaptive2d','flat end mill',{tool:{type:'flat end mill',geometry:{NOF:1}}})),'single_flute_endmill');
 // Entered tool values come before the Fusion geometry.
 assert.equal(W.toolFamily({...op(),tool_values:{flutes:1}}),'single_flute_endmill');assert.equal(W.toolFamily({...op(),tool:{type:'flat end mill',geometry:{NOF:1}},tool_values:{flutes:2}}),'flat_endmill');
 assert.equal(W.toolFamily(op(),{flutes:1}),'single_flute_endmill');
 for(const [type,family] of [['tap right hand','tap'],['tap left hand','tap'],['thread mill','thread_mill'],['reamer','reamer'],['ball end mill','ball_endmill'],['engrave/chamfer mill','chamfer_mill'],['spot drill','spot_drill'],['bullnose_endmill','bullnose_endmill'],['face mill','face_mill']])assert.equal(W.toolFamily(op('x',type)),family,type);
 // No load model, or no type at all: 'unsupported', never a flat end mill; a backend hint isn't used.
 for(const type of ['tapered mill','lollipop mill','center drill','',undefined])assert.equal(W.toolFamily({...op(),tool:{type,geometry:{DC:6.35,NOF:3}}}),'unsupported',String(type));
 assert.equal(W.toolFamily({...op('adaptive2d','lollipop mill'),capabilities:{tool_family:'flat_endmill'}}),'unsupported');
});

test('compatible profiles follow the native operation, its actual cycle and the tool family, always with existing data as the escape',()=>{
 const milling=['roughing','slotting','wall_finishing','floor_finishing','facing','surface_finishing'];
 assert.deepEqual(ids(op()),[...milling,'source_data']);assert.deepEqual(ids(op('contour2d')),[...milling,'source_data']);
 assert.deepEqual(ids(op('face','face mill')),['facing','source_data']);assert.deepEqual(ids(op('parallel','ball end mill')),['surface_finishing','source_data']);
 assert.deepEqual(ids(op('chamfer2d','chamfer mill')),['chamfering','source_data']);
 assert.deepEqual(ids(op('bore')),['boring','source_data']);
 assert.deepEqual(ids(op('thread','thread mill',{operation_context:{compensation_type:'computer'}})),['thread_milling','source_data']);
 assert.deepEqual(ids(hole('drilling','drill')),['drilling','source_data']);assert.deepEqual(ids(hole('deep-drilling','spot drill')),['drilling','source_data']);
 assert.deepEqual(ids(hole('reaming','reamer')),['reaming','source_data']);
 for(const cycle of ['tapping','right-tapping','left-tapping-with-chip-breaking'])assert.deepEqual(ids(hole(cycle,'tap right hand')),['tapping','source_data']);
 // A tap or reamer must match its actual cycle; a synchronized capability flag alone proves nothing.
 assert.deepEqual(ids(hole('drilling','tap right hand',{capabilities:{mode:'model',synchronized:true,profile_scope:{mode:'model'}}})),['source_data']);
 assert.deepEqual(ids(hole('tapping','reamer')),['source_data']);assert.deepEqual(ids(hole('reaming','drill')),['source_data']);
 assert.deepEqual(ids(hole('boring','drill')),['source_data']);assert.match(W.profileChoices(hole('boring','drill'),catalog).reason,/drilling cycle keeps its own process geometry/);
 // End-mill milling never offers hole-making, thread or chamfer profiles.
 assert.ok(!ids(op('contour2d')).some(id=>['drilling','tapping','reaming','boring','thread_milling','chamfering'].includes(id)));
});

test('the legacy capabilities.mode never vetoes a modeled profile; profile_scope does',()=>{
 // The real worker contexts all carry mode 'baseline' and still model their cuts.
 const adaptive=real('Adaptive load 50').context;assert.equal(adaptive.capabilities.mode,'baseline');
 assert.deepEqual(ids(adaptive).slice(0,1),['roughing']);assert.equal(W.selectedProfile(adaptive,state(adaptive),catalog).id,'roughing');
 assert.equal(W.usesSourceData(adaptive,state(adaptive),catalog),false);assert.equal(W.loadControl(adaptive,state(adaptive),catalog).enabled,true);
 assert.equal(W.settings(adaptive,state(adaptive),{},null,catalog).adaptive_radial_policy,'depth_first');
 // A native source-data scope leaves only existing data, says why, and Auto resolves to it.
 const reason='Circular milling needs validated contact-circle and helix controls; retain source data.';
 for(const c of [op('circular','flat end mill',{capabilities:{mode:'model',profile_scope:{mode:'source_data',reason}}}),op('circular','flat end mill',{operation_context:{profile_model_unavailable_reason:reason}})]){
  const choices=W.profileChoices(c,catalog);assert.deepEqual(choices.rows.map(p=>p.id),['source_data']);assert.equal(choices.reason,reason);assert.equal(choices.auto,'source_data');
  const s=state(c),control=W.loadControl(c,s,catalog);assert.equal(control.enabled,false);assert.match(control.reason,/^Existing cutting data only: Circular milling needs validated contact-circle/);
  assert.equal(W.sourceReason(c,s,catalog),reason);
 }
 // Other native vetoes the worker applies: a non-milling category, or feeds that can't take RPM and mm/min.
 assert.deepEqual(ids(op('turn','flat end mill',{capabilities:{mode:'model',category:{isMillingStrategy:false,isTurningStrategy:true}}})),['source_data']);
 const fpr=op('adaptive2d','flat end mill');fpr.capabilities.feeds=[{name:'tool_feedCutting',unit_type:1,display_value:.1}];
 assert.deepEqual(ids(fpr),['source_data']);assert.match(W.profileChoices(fpr,catalog).reason,/feed mode can’t take a calculated spindle speed and mm\/min feed/);
 const css=op();css.capabilities.speed={name:'tool_maximumSpindleSpeed',value:4000};assert.deepEqual(ids(css),['source_data']);
 const thread=op('thread','thread mill',{operation_context:{compensation_type:'wear'}});assert.deepEqual(ids(thread),['source_data']);assert.match(W.profileChoices(thread,catalog).reason,/computer compensation/);
 // An unknown tool type has only existing data, with the reason.
 const lolly=op('adaptive2d','lollipop mill');assert.deepEqual(ids(lolly),['source_data']);assert.equal(W.profileChoices(lolly,catalog).reason,'This tool type has no load model.');
});

test('Auto mirrors the native resolver, including only-empty-operation family defaults',()=>{
 const auto=c=>W.profileChoices(c,catalog);
 assert.equal(auto(op()).auto,'roughing');assert.equal(auto(op('contour2d')).auto,'wall_finishing');assert.equal(auto(op('parallel','ball end mill')).auto,'surface_finishing');
 assert.equal(auto(op('Adaptive2D ')).suggested,'roughing');
 // 'drill' rules are tried in order and must fit the tool: a tap on a tapping cycle suggests Tapping.
 assert.equal(auto(hole('tapping','tap right hand')).suggested,'tapping');assert.equal(auto(hole('reaming','reamer')).suggested,'reaming');
 // A suggestion that fits the tool but not the actual cycle keeps existing data, as the worker does.
 const tapOnDrillCycle=auto(hole('drilling','tap right hand'));assert.equal(tapOnDrillCycle.suggested,'tapping');assert.equal(tapOnDrillCycle.auto,'source_data');
 // An unknown operation never falls back to the family default or the first profile; manual milling choices remain.
 const swarf=auto(op('swarf'));assert.equal(swarf.suggested,'source_data');assert.equal(swarf.auto,'source_data');assert.ok(swarf.rows.some(p=>p.id==='roughing'));
 const s=state(op('swarf'));assert.equal(W.sourceReason(op('swarf'),s,catalog),'Chipwise has no suggestion for this operation type; choose a profile to model it.');
 W.setInput(s,'cutting_profile','wall_finishing');assert.equal(W.selectedProfile(op('swarf'),s,catalog).problem,null);assert.equal(W.usesSourceData(op('swarf'),s,catalog),false);
 // A chamfer mill on a 2D contour: Wall finishing doesn't fit the tool and no other rule names contour2d.
 assert.equal(auto(op('contour2d','chamfer mill')).suggested,'source_data');assert.equal(auto(op('chamfer2d','chamfer mill')).auto,'chamfering');
 // Only an unnamed operation takes the family default.
 assert.equal(auto(op('')).suggested,'roughing');assert.equal(auto(op('','ball end mill')).suggested,'surface_finishing');
});

test('every real worker case: the UI offers what was calculated and Auto names what the worker resolved',()=>{
 for(const c of fixture.cases){
  const choices=W.profileChoices(c.context,catalog),requested=c.request.cutting_profile;
  assert.ok(choices.rows.some(p=>p.id===(requested==='auto'?choices.auto:requested)),c.name);
  if(c.result.ok&&requested==='auto')assert.equal(choices.auto,c.result.profile_resolution.resolved,c.name);
  if(c.result.ok)assert.equal(W.toolFamily(c.context),c.result.profile_resolution.cutter_family,c.name);
 }
});

test('Auto shows the worker’s resolution from its full catalogue entry; incompatible and unknown choices are refused',()=>{
 const c=real('Adaptive load 50').context,s=state(c);
 assert.deepEqual([W.selectedProfile(c,s,catalog).id,W.selectedProfile(c,s,catalog).label],['roughing','Roughing']);
 c.result=real('Assumed wall finish').result;assert.equal(W.selectedProfile(c,s,catalog).label,'Wall finishing');
 // A flattened, non-canonical resolution is not trusted.
 c.result={ok:true,profile_resolution:{requested:'auto',resolved:'slotting',label:'Slotting (flattened)'}};assert.equal(W.selectedProfile(c,s,catalog).id,'roughing');
 W.setInput(s,'cutting_profile','drilling');assert.equal(W.selectedProfile(c,s,catalog).problem,'incompatible');assert.equal(W.invalidFields(c,s,catalog).cutting_profile,true);
 assert.equal(W.invalidFields(c,s).cutting_profile,undefined);assert.equal(W.invalidFields(c,s,{}).cutting_profile,undefined);
 W.setInput(s,'cutting_profile','nope');assert.equal(W.selectedProfile(c,s,catalog).problem,'unknown');assert.equal(W.loadControl(c,s,catalog).enabled,false);
 W.setInput(s,'cutting_profile','source_data');assert.deepEqual(W.invalidFields(c,s,catalog),{});assert.equal(W.usesSourceData(c,s,catalog),true);
});

function controls(c,s,status='ready'){
 const sandbox={W,catalog:status==='ready'?catalog:{},esc,units:'mm',get:()=>c,profileStatus:()=>status,c,s};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('const modeLabels='),source.indexOf('function detailControls(')),sandbox);
 return code=>vm.runInContext(code,sandbox);
}
test('the profile select offers existing data, and escapes and refuses unknown or incompatible saved values',()=>{
 const c=op(),s=W.initial(c,null);let html=controls(c,s)('profileControl(c,s)');
 assert.match(html,/<option value="auto" selected>Auto · Roughing<\/option>/);assert.match(html,/<option value="slotting" >Slotting<\/option>/);
 assert.match(html,/<option value="source_data" >Existing cutting data<\/option>/);assert.equal(html.match(/\bselected\b/g).length,1);
 for(const value of ['x"><script>alert(\'q\')</script>&','drilling']){
  W.adoptSettings(s,{cutting_profile:value});html=controls(c,s)('profileControl(c,s)');
  const label=value==='drilling'?'Not available for this operation: Drilling':'Unrecognized saved value: '+value;
  assert.ok(html.includes('<option value="'+esc(value)+'" selected disabled>'+esc(label)+'</option>'),html);
  assert.doesNotMatch(html,/<script>/);assert.equal(html.match(/\bselected\b/g).length,1);assert.equal(W.invalidFields(c,s,catalog).cutting_profile,true);
 }
 // A hole cycle offers its one profile plus the escape; a source-only operation shows existing data as text.
 const drill=hole('drilling','drill');html=controls(drill,W.initial(drill,null))('profileControl(c,s)');
 assert.match(html,/Auto · Drilling/);assert.match(html,/value="source_data" >Existing cutting data/);
 const circle=op('circular','flat end mill',{capabilities:{mode:'model',profile_scope:{mode:'source_data',reason:'x'}}});
 assert.match(controls(circle,W.initial(circle,null))('profileControl(c,s)'),/<span class="profile-fixed" data-profile-text="1"[^>]*>Existing cutting data<\/span>/);
 assert.match(controls(c,W.initial(c,null),'loading')('profileControl(c,s)'),/Loading…/);assert.match(controls(c,W.initial(c,null),'missing')('profileControl(c,s)'),/Unavailable/);
 const select={options:[{value:'auto'},{value:'roughing'}],inserted:[],insertAdjacentHTML(where,h){this.inserted.push(h);this.options.unshift({value:'drilling'})}};
 const run=controls(c,s);s.cutting_profile='drilling';run('showChoice')(select,'drilling',run('profileUnknownLabel(c,s)'));
 assert.deepEqual(select.inserted,['<option value="drilling" selected disabled>Not available for this operation: Drilling</option>']);
});

test('every real result is applicable for exactly the profile and load it was calculated for',()=>{
 for(const k of fixture.cases.filter(k=>k.result.ok)){
  const c={...copy(k.context),can_apply:true,result:copy(k.result)},s=state(c,k.request.cutting_profile,k.request.cut_load_percent);c.result_revision=s.revision;
  assert.equal(W.resultBlocker(c,s,catalog),null,k.name);assert.equal(W.ready(c,s,catalog),true,k.name);
 }
 const c={...real('Adaptive load 0').context,can_apply:true,result:real('Adaptive load 0').result},s=state(c,'auto',0);c.result_revision=s.revision;
 assert.equal(W.ready(c,s,catalog),true);
 // The slider moved after calculating: the real cut_load_percent no longer matches.
 W.setInput(s,'cut_load_percent',50);c.result_revision=s.revision;assert.match(W.resultBlocker(c,s,catalog),/another Cut load position/);
 W.setInput(s,'cut_load_percent',0);W.setInput(s,'cutting_profile','slotting');c.result_revision=s.revision;assert.match(W.resultBlocker(c,s,catalog),/another profile/);
 W.setInput(s,'cutting_profile','auto');c.result_revision=s.revision;assert.equal(W.resultBlocker(c,s,catalog),null);
 // Existing cutting data ignores the slider, so its result stays applicable at any position.
 const src={...real('Source data').context,can_apply:true,result:real('Source data').result},t=state(src,'source_data',90);src.result_revision=t.revision;assert.equal(W.resultBlocker(src,t,catalog),null);
 // Missing or invalid metadata is refused, never guessed.
 const blocked=(edit,pattern)=>{const r=real('Adaptive load 0').result;edit(r);c.result=r;assert.match(W.resultBlocker(c,s,catalog)||'',pattern)};
 blocked(r=>{r.profile_resolution={requested:'auto',resolved:'roughing',label:'Roughing'}},/no cutting profile/);
 blocked(r=>{r.profile_resolution.profile={...r.profile_resolution.profile,id:'slotting'}},/no cutting profile/);
 blocked(r=>{r.profile_resolution.catalog_version='cut-profiles-v0'},/another version of the cutting profiles/);
 blocked(r=>{delete r.load_diagnostics},/no Cut load report/);
 blocked(r=>{r.load_diagnostics.status='budget_infeasible'},/Cut load wasn’t applied/);
 blocked(r=>{r.load_diagnostics.status='not_modeled'},/Cut load wasn’t applied/);
 blocked(r=>{delete r.load_diagnostics.cut_load_percent},/another Cut load position/);
 blocked(r=>{r.load_diagnostics={...r.load_diagnostics,control_percent:0,cut_load_percent:undefined}},/another Cut load position/);
 blocked(r=>{delete r.plan},/no pass plan/);
 blocked(r=>{r.plan.variables.woc.role='radial_magic'},/unrecognized width role/);
 blocked(r=>{r.plan.notes.push({code:'bounds',severity:'error',text:'Min stepdown exceeds the profile range.'})},/^Min stepdown exceeds the profile range\.$/);
 // A stale revision is never ready, whatever the result says.
 c.result=real('Adaptive load 0').result;s.revision=W.revision();assert.equal(W.ready(c,s,catalog),false);
});

test('card values are what Fusion receives: written values, assumptions marked, process geometry never as WOC',()=>{
 const m=name=>W.metric({...real(name).context,result:real(name).result}).map(v=>v==null?v:+(+v).toFixed(4));
 assert.deepEqual(m('Adaptive load 50'),[4250,1383.4727,12.7,.9855]);
 assert.deepEqual(m('Assumed wall finish'),[4250,958.6582,18,.254]);
 assert.deepEqual(m('Drilling'),[3825,550.8689,null,null]);
 assert.deepEqual(m('Tapping'),[1536.1105,1536.1105,null,null]);assert.deepEqual(m('Reaming'),[2061.6931,310.491,null,null]);
 assert.deepEqual(m('Declared chamfer geometry'),[4250,547.7853,.3,.18]);
 assert.deepEqual(m('Source data').slice(0,2),[3000,300]);
 // The adaptive nominal (written) differs from the modeled peak: the card shows the nominal.
 const r=real('Adaptive load 50').result;r.plan.variables.woc.native_value_mm=.9;assert.equal(W.metric({operation:{strategy:'adaptive2d'},result:r})[3],.9);
 assert.equal(W.variablePlan({result:r}).woc.modeled,r.plan.variables.woc.modeled_value_mm);
 r.adaptive_engagement.radial_controls='preserve';assert.equal(W.variablePlan({result:r}).woc.kept,true);
 // Unknown roles show nothing.
 r.plan.variables.woc.role='weird';assert.equal(W.metric({result:r})[3],null);assert.equal(W.variablePlan({result:r}).woc.role,'unknown');
});

function metrics(c,s,units='mm'){
 const sandbox={W,units,esc,catalog,scale:()=>units==='mm'?1:25.4,feed:x=>(+x).toFixed(1),dim:x=>String(+(+x/(units==='mm'?1:25.4)).toFixed(units==='mm'?3:4)),c,s};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('const sourceMetric='),source.indexOf('function boundTitle(')),sandbox);return vm.runInContext('metrics(c,s)',sandbox);
}
const card=name=>{const k=real(name);return {...k.context,parameters:{},result_revision:'r',result:k.result}};
test('chips mark assumptions and process-fixed values; depth passes only from a proven programmed depth',()=>{
 const wall=metrics(card('Assumed wall finish'),{revision:'r'});
 assert.match(wall,/<span class="chip">Stepdown <b>18<\/b> mm<\/span>/);
 assert.match(wall,/<span class="chip role-assumed" title="Load assumption only; Apply doesn’t change this\.">WOC <b>0\.254<\/b> mm <span class="role-tag">· assumed<\/span><\/span>/);
 assert.match(metrics(card('Assumed wall finish'),{revision:'r'},'in'),/WOC <b>0\.01<\/b> in/);
 const chamfer=metrics(card('Declared chamfer geometry'),{revision:'r'});assert.equal(chamfer.match(/· assumed/g).length,2);
 // Tapping: pitch is fixed; reaming: feed per revolution is fixed. Neither shows a WOC or stepdown.
 const tap=metrics(card('Tapping'),{revision:'r'});assert.match(tap,/Pitch <b>1<\/b> mm <span class="role-tag">· fixed/);assert.doesNotMatch(tap,/WOC|Stepdown/);
 const ream=metrics(card('Reaming'),{revision:'r'});assert.match(ream,/Feed\/rev <b>0\.151<\/b> mm <span class="role-tag">· fixed/);assert.doesNotMatch(ream,/WOC|Stepdown|Pitch/);
 assert.doesNotMatch(metrics(card('Drilling'),{revision:'r'}),/WOC|Stepdown/);
 // A depth-pass count without its programmed-depth basis is not shown.
 const c=card('Assumed wall finish');c.result.plan.depth_levels_estimate=3;assert.doesNotMatch(metrics(c,{revision:'r'}),/depth passes/);
 c.result.plan.depth_levels_basis='programmed_top_bottom_and_maximum_stepdown';assert.match(metrics(c,{revision:'r'}),/≈3 depth passes/);
 // A slotting width set by the profile but written is labeled as such.
 const slot=card('Adaptive load 50');slot.result.plan.variables.woc.fixed_by_profile=true;assert.match(metrics(slot,{revision:'r'}),/title="Set by the profile, not searched; written to Fusion on Apply\.">WOC/);
 // Existing cutting data shows its own controls.
 const src=card('Source data');assert.match(metrics(src,{revision:'r'}),/<span class="number">3000<\/span>/);
});

function details(name,edit=x=>x,units='mm'){
 const k=real(name),c={...k.context,result_revision:'r',result:edit(k.result)};
 const sandbox={W,c,s:{revision:'r'},units,dim:x=>String(+(+x/(units==='mm'?1:25.4)).toFixed(units==='mm'?3:4)),feed:x=>String(+(+x).toFixed(1)),esc,modeLabels:{},catalog};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('function diagnostics('),source.indexOf('function setHtml(')),sandbox);return vm.runInContext('diagnostics(c,s)',sandbox);
}
test('Details explain the load report in plain words, never as raw identifiers or a budgeted peak',()=>{
 const force=details('Adaptive load 50');
 assert.match(force,/Cut load Normal · 50: average cutting-force budget 241 N, 75% of this profile’s full-load reference \(321 N\); selected cut 241 N average; modeled peak 339 N \(peak force isn’t budgeted\)\. Chipload and speed floors and tool and machine limits are kept\. Workholding capacity isn’t checked\./);
 assert.match(details('Adaptive load 0'),/Cut load Chill · 0: average cutting-force budget 112 N, 35% of this profile’s full-load reference/);
 const tap=details('Tapping');
 assert.match(tap,/Cut load Normal · 50 sets tapping speed: 1536 RPM \(Heavy: 1617 RPM\), 0\.144 kW spindle power\. Pitch stays fixed, so the synchronized feed follows RPM\. Tapping torque stays 0\.90 N·m: lower speed doesn’t lower it\./);
 assert.doesNotMatch(text(tap.match(/<p class="hint load-summary">.*?<\/p>/)[0]),/%|budget|feed stays|feed (?:remains|is) (?:the same|fixed)/);
 const ream=details('Reaming');
 assert.match(ream,/sets reaming speed: 2062 RPM \(Heavy: 2911 RPM\), 0\.016 kW of 0\.023 kW spindle power\. Feed per revolution stays 0\.151 mm, so the feed follows RPM\. Torque stays 0\.07 N·m/);
 assert.doesNotMatch(text(ream.match(/<p class="hint load-summary">.*?<\/p>/)[0]),/%|budget|Pitch/);
 assert.match(details('Source data'),/Cut load isn’t used: existing cutting data has no load model, so the slider doesn’t change these feeds\./);
 // Tap geometry: the tap drill is the standard assumption, not a measurement.
 assert.match(tap,/Fixed process geometry: pitch 1 mm · tap drill 5 mm \(assumed: diameter minus pitch\)\./);assert.match(ream,/pilot 5\.8 mm · 0\.1 mm stock per side/);
 // Nothing the worker reports reaches the user as a raw identifier (outside its own warning text).
 for(const k of fixture.cases.filter(k=>k.result.ok)){
  const html=details(k.name),shown=text(html.replace(/<details class="assumptions">.*<\/details>/,''));
  assert.doesNotMatch(shown,/[a-z]+_[a-z_]+|maximumStepdown|optimalLoad/,k.name);
  assert.doesNotMatch(shown,/peak (?:force )?budget|workholding (?:is )?(?:verified|checked)\b/i,k.name);
 }
});

test('Details name each variable role against Fusion’s own parameter names and the searched range',()=>{
 const wall=details('Assumed wall finish');
 assert.match(wall,/Profile: <b>Wall finishing<\/b> · Auto, suggested for this operation\. A light side cut/);
 assert.match(wall,/Assumes: Incoming radial stock is declared by this profile or its override, not measured\. Cleared axial entry/);
 assert.match(wall,/Stepdown 18 mm: written to Fusion’s Maximum stepdown on Apply\./);
 assert.match(wall,/WOC 0\.254 mm: assumed for the load calculation; Apply doesn’t change Fusion’s passes\./);
 assert.match(wall,/Searched stepdown 4\.5–18 mm · WOC 0\.254 mm\./);
 assert.match(details('Assumed wall finish',x=>x,'in'),/Searched stepdown 0\.1772–0\.7087 in/);
 assert.match(details('Drilling'),/Profile: <b>Drilling<\/b>\./);assert.doesNotMatch(details('Drilling'),/plan-woc|Searched/);
 // A worker fallback to existing data says why.
 const fallback=details('Source data',r=>{r.profile_resolution={...r.profile_resolution,requested:'auto',source:'native_context_unavailable',reason:'Bore radial or finishing passes need per-pass kinematics; retain source data.'};return r});
 assert.match(fallback,/· Auto, a modeled cut isn’t available here: Bore radial or finishing passes need per-pass kinematics/);
});

test('missing profile inputs are asked for by name, on the card, and block calculation and Apply',()=>{
 const drill=hole('drilling','drill'),s=state(drill);
 assert.deepEqual(W.missingInputs(drill,s,catalog),[{key:'hole_depth_mm',label:'Hole depth',unit:'mm',field:'hole_depth_mm'}]);
 // The operation's own depth, or an entered one, satisfies it; Fusion's per-hole heights aren't read.
 assert.deepEqual(W.missingInputs({...drill,operation_context:{cycle_type:'drilling',hole_depth_mm:12}},s,catalog),[]);
 W.setInput(s,'hole_depth_mm',18);assert.deepEqual(W.missingInputs(drill,s,catalog),[]);assert.equal(W.settings(drill,s,{},null,catalog).hole_depth_mm,18);
 // Reaming needs its pilot; tapping takes one optionally (D − pitch otherwise).
 const ream=hole('reaming','reamer'),r=state(ream);assert.deepEqual(W.missingInputs(ream,r,catalog).map(m=>m.key),['pilot_diameter_mm']);
 W.setInput(r,'pilot_diameter_mm',5.8);W.setInput(r,'hole_depth_mm',20);assert.deepEqual(W.missingInputs(ream,r,catalog),[]);
 assert.deepEqual([W.settings(ream,r,{},null,catalog).pilot_diameter_mm,W.settings(ream,r,{},null,catalog).hole_depth_mm],[5.8,20]);
 W.setInput(r,'pilot_diameter_mm',6.35);assert.equal(W.invalidFields(ream,r,catalog).pilot_diameter_mm,true);W.setInput(r,'pilot_diameter_mm',5.8);
 const tap=hole('tapping','tap right hand'),t=state(tap);assert.deepEqual(W.missingInputs(tap,t,catalog),[]);
 W.setInput(t,'pilot_diameter_mm',5);assert.equal(W.settings(tap,t,{},null,catalog).pilot_diameter_mm,5);
 // Reaming refuses a surface-speed range, so the palette never sends one.
 W.setInput(r,'surface_speed_min_m_min',20);W.setInput(r,'surface_speed_max_m_min',40);assert.equal(W.settings(ream,r,{},null,catalog).surface_speed_m_min,undefined);
 // Existing cutting data needs none of them.
 W.setInput(s,'hole_depth_mm',null,true);W.setInput(s,'cutting_profile','source_data');assert.deepEqual(W.missingInputs(drill,s,catalog),[]);
 // The worker's own MissingProfileInputs payload is kept for its revision; Fusion-owned thread inputs have no field.
 const thread=op('thread','thread mill',{operation_context:{compensation_type:'computer'}}),th=state(thread);
 W.recordOutcome(th,{ok:false,error:'Thread pitch is required for this cutting profile; enter operation_context.pitch_mm or select Existing cutting data.',missing_profile_inputs:[{key:'operation_context.pitch_mm',label:'Thread pitch',unit:'mm'}]});
 assert.deepEqual(W.missingInputs(thread,th,catalog),[{key:'operation_context.pitch_mm',label:'Thread pitch',unit:'mm',field:null}]);
 th.revision=W.revision();assert.deepEqual(W.missingInputs(thread,th,catalog),[]);
 const d=state(drill);W.recordOutcome(d,real('Missing hole depth').result);assert.deepEqual(W.missingInputs(drill,d,catalog).map(m=>m.key),['hole_depth_mm']);
});

function phases(c,s,status='ready'){
 const sandbox={W,drafts:new Map(),calculating:new Set(),queue:new Set(),dragging:false,workspace:{editing:false},catalog,units:'mm',esc,fieldText:v=>String(v),profileStatus:()=>status,get:()=>c};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('function hasDraft('),source.indexOf('function phaseHtml(')),sandbox);
 vm.runInContext(source.slice(source.indexOf('function profileInputsHtml('),source.indexOf('function migrationNotice(')),sandbox);
 sandbox.c=c;sandbox.s=s;const run=code=>vm.runInContext(code,sandbox);return {phase:run('phase(c,s).text'),apply:run('canApply(c,s)'),inputs:run('profileInputsHtml(c,s)'),message:run('missingText(c,s)')};
}
test('status pills and the card: profiles loading, result blocked, tool data or inputs needed',()=>{
 const c={...real('Adaptive load 50').context,can_apply:true,result:real('Adaptive load 50').result},s=state(c);c.result_revision=s.revision;
 assert.deepEqual([phases(c,s).phase,phases(c,s).apply],['Ready',true]);
 assert.equal(phases(c,s,'loading').phase,'Loading profiles');assert.equal(phases(c,s,'missing').phase,'Profiles unavailable');
 W.setInput(s,'cut_load_percent',30);c.result_revision=s.revision;assert.deepEqual([phases(c,s).phase,phases(c,s).apply],['Check result',false]);
 W.setInput(s,'cut_load_percent',50);c.result_revision=s.revision;c.result.tool_values=[{key:'stickout_mm',status:'missing'}];assert.deepEqual([phases(c,s).phase,phases(c,s).apply],['Tool data needed',false]);
 const drill=hole('drilling','drill'),d=state(drill),p=phases(drill,d);
 assert.equal(p.phase,'Input needed');assert.equal(p.apply,false);assert.equal(p.message,'Enter Hole depth to calculate Drilling, or choose Existing cutting data.');
 assert.match(p.inputs,/<label class="field need"><span class="field-label">Hole depth · mm <span class="tv-badge bad">needed<\/span><\/span><input aria-label="Hole depth for Cut" type="number" data-id="1" data-field="hole_depth_mm" data-kind="length" data-fixed-placeholder="true" placeholder="Required" aria-invalid="true"/);
 // An invalid entry stays on the card with its value, flagged, instead of disappearing into Adjust.
 W.setInput(d,'hole_depth_mm',0);const zero=phases(drill,d);assert.equal(zero.phase,'Check inputs');assert.match(zero.inputs,/data-field="hole_depth_mm"[^>]*aria-invalid="true" value="0"/);
 W.setInput(d,'hole_depth_mm',18);assert.equal(phases(drill,d).inputs,'');
 const thread=op('thread','thread mill',{operation_context:{compensation_type:'computer'}}),th=state(thread);W.recordOutcome(th,{ok:false,missing_profile_inputs:[{key:'operation_context.major_diameter_mm',label:'Thread major diameter',unit:'mm'}]});
 const tp=phases(thread,th);assert.match(tp.inputs,/<p class="need-note">Thread major diameter isn’t available from this operation, so this profile can’t be calculated\. Choose Existing cutting data\.<\/p>/);assert.doesNotMatch(tp.inputs,/<input/);
 const face=op('face','face mill'),f=W.initial(face,null);face.can_apply=true;face.result_revision=f.revision;face.result=real('Adaptive load 50').result;
 assert.deepEqual([phases(face,f).phase,phases(face,f).apply],['Tool data needed',false]);
 assert.equal(phases(op(),Object.assign(W.initial(op(),null),{cutting_profile:'drilling'})).phase,'Check inputs');
});

test('nothing is queued until the catalogue is ready, nor while a required input is missing',()=>{
 const c=op(),drill=hole('drilling','drill');drill.operation.id='2';
 const sandbox={W,catalog,profileStatus:()=>'loading',ops:()=>[c,drill],states:{'1':W.initial(c,null),'2':W.initial(drill,null)},workspace:{editing:false},hasDraft:()=>false,materialFor:()=>'aluminum',group:()=>({id:'g'}),attempts:{},calculating:new Set(),queue:new Set()};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('function queueAutomatic('),source.indexOf('\nfunction options(')),sandbox);
 vm.runInContext('queueAutomatic()',sandbox);assert.equal(sandbox.queue.size,0);
 sandbox.profileStatus=()=>'ready';vm.runInContext('queueAutomatic()',sandbox);assert.deepEqual([...sandbox.queue],['1']);
 W.setInput(sandbox.states['2'],'hole_depth_mm',18);vm.runInContext('queueAutomatic()',sandbox);assert.deepEqual([...sandbox.queue],['1','2']);
});

test('a lighter Cut load the floors can’t meet is explained, not relaxed',()=>{
 const s={revision:'r'};W.recordOutcome(s,{ok:false,error:'No thread-milling cut fits the requested force budget within 16 radial passes and the cutting-data floors: chipload_min',load_diagnostics:{status:'budget_infeasible'}});
 assert.equal(W.failureText(s),'No cut fits this lighter Cut load without going below the chipload and speed floors. Raise Cut load, or choose Existing cutting data.');
 W.recordOutcome(s,{ok:false,error:'x',load_diagnostics:{status:'reference_infeasible'}});assert.match(W.failureText(s),/full-load reference cut doesn’t fit/);
 s.revision='newer';assert.equal(W.failureText(s),'');
});

test('a fixed-width profile refuses a smaller saved Max WOC and says so beside it',()=>{
 const c=op(),s=W.initial(c,null);W.setInput(s,'cutting_profile','slotting');assert.equal(W.unusedBound(c,s,'max_woc_mm',catalog),'');
 W.setInput(s,'max_woc_mm',2);assert.equal(W.unusedBound(c,s,'max_woc_mm',catalog),'Slotting fixes WOC at 100% of diameter; this smaller Max WOC conflicts. Clear it to calculate.');
 assert.equal(W.invalidFields(c,s,catalog).max_woc_mm,true);
 W.setInput(s,'max_woc_mm',6.35);assert.equal(W.unusedBound(c,s,'max_woc_mm',catalog),'Slotting fixes WOC at 100% of diameter.');assert.equal(W.invalidFields(c,s,catalog).max_woc_mm,undefined);
 W.setInput(s,'max_woc_mm',2);W.setInput(s,'cutting_profile','auto');assert.equal(W.unusedBound(c,s,'max_woc_mm',catalog),'');assert.equal(W.invalidFields(c,s,catalog).max_woc_mm,undefined);
});

function detailHtml(c,s){
 const sandbox={W,catalog,units:'mm',dim:String,esc,get:()=>c,modeControl:()=>'',choice:()=>'',bound:(id,label)=>'['+label+']',numeric:(id,label,v,key,kind,extra='')=>'['+label+(extra?' '+extra:'')+']'};
 vm.createContext(sandbox);vm.runInContext(source.slice(source.indexOf('function detailControls('),source.indexOf('function card(')),sandbox);
 sandbox.c=c;sandbox.s=s;return vm.runInContext('detailControls(c,s)',sandbox);
}
test('Adjust shows the selected profile’s own fields, and Starting values for existing data on any operation',()=>{
 const c=op(),s=W.initial(c,null);assert.match(detailHtml(c,s),/\[Max stepdown\]\[Max WOC\]/);assert.doesNotMatch(detailHtml(c,s),/Starting values/);
 W.setInput(s,'cutting_profile','source_data');const src=detailHtml(c,s);
 // Every feed is a starting value, the plunge feed included; no separate Entry override.
 assert.match(src,/<h3>Starting values<\/h3>/);assert.match(src,/\[Starting RPM\]/);assert.equal(src.match(/· mm\/min min="0"\]/g).length,2);assert.doesNotMatch(src,/Max stepdown|Entry/);
 const ream=detailHtml(hole('reaming','reamer'),W.initial(hole('reaming','reamer'),null));
 assert.match(ream,/\[Hole depth · mm placeholder="Not set"\]\[Pilot hole · mm placeholder="Required"\]/);assert.match(ream,/\[Maximum RPM/);assert.doesNotMatch(ream,/Surface speed|Max feed\/rev/);
 const tap=detailHtml(hole('tapping','tap right hand'),W.initial(hole('tapping','tap right hand'),null));assert.match(tap,/\[Tap drill · mm placeholder="D − pitch"\]/);assert.match(tap,/Surface speed/);
 const drill=detailHtml(hole('drilling','drill'),W.initial(hole('drilling','drill'),null));assert.match(drill,/\[Hole depth · mm placeholder="Required"\]/);assert.match(drill,/Fusion’s per-hole heights aren’t read/);
 // Entry wording follows the selected profile's declared clearance assumption.
 const wall=op('contour2d'),w=W.initial(wall,null);assert.match(detailHtml(wall,w),/Wall finishing assumes the entry is already clear/);
 W.setInput(w,'cutting_profile','roughing');assert.match(detailHtml(wall,w),/Empty keeps the calculated plunge feed\. Entry load isn’t checked/);
});

test('the demo returns the worker’s shapes, honors profile and load, and writes the nominal optimal load on Apply',async()=>{
 const workspace=demo(),ops=workspace.setups.flatMap(g=>g.operations),get=id=>ops.find(c=>String(c.operation.id)===String(id));
 assert.equal(get('2').intensity,30);assert.equal(get('4').capabilities.mode,'baseline');
 const sandbox={W,catalog:workspace.catalog,demoWorkspace:workspace,get,toolName:()=>'T22'};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('const DEMO_NOTE='),source.indexOf('async function init(')),sandbox);
 const run=(id,settings)=>{sandbox.args=[get(id),settings];return vm.runInContext('demoCalculate(...args)',sandbox)};
 const settings={cutting_profile:'auto',cut_load_percent:50,max_doc_mm:null,max_woc_mm:null,min_doc_mm:null,adaptive_radial_policy:'depth_first',tool_values:{stickout_mm:25},baseline:{},pass_values:{}};
 const normal=run('2',settings);assert.equal(normal.profile_resolution.resolved,'roughing');assert.deepEqual(copy(normal.profile_resolution.profile),catalog.cutting_profiles.profiles.find(p=>p.id==='roughing'));
 assert.equal(normal.load_diagnostics.budget_fraction,.75);assert.equal(normal.load_diagnostics.metric,'modeled_average_tangential_cutting_force_n');assert.equal(normal.plan.cycle_time_predicted,false);
 assert.match(normal.warnings.at(-1),/illustrative/);
 const woc=normal.plan.variables.woc;assert.equal(woc.native_parameter,'optimalLoad');assert.ok(woc.native_value_mm<woc.modeled_value_mm);
 const chill=run('2',{...settings,cut_load_percent:0});assert.equal(chill.load_diagnostics.budget_fraction,.35);assert.ok(chill.preset.cutting_feedrate_mm_min<normal.preset.cutting_feedrate_mm_min);
 // Every demo result passes the same Apply checks as a real one.
 for(const [id,extra] of [['1',{facing_limits:{max_axial_doc_mm:1}}],['2',{}],['3',{}],['4',{}],['5',{}],['2',{cutting_profile:'source_data'}],['6',{}],['7',{hole_depth_mm:12}]]){
  const c=get(id),s=state(c,extra.cutting_profile||'auto'),r=run(id,{...settings,...extra});assert.equal(r.ok,true,id);
  assert.equal(W.resultBlocker({...c,result:r},s,workspace.catalog),null,id);
 }
 // Operation 4 keeps the legacy 'baseline' mode and still models a surface-finishing cut.
 assert.equal(run('4',settings).profile_resolution.resolved,'surface_finishing');
 assert.equal(run('6',settings).mode,'baseline');assert.match(run('6',settings).warnings.join(' '),/contact-circle/);
 const missing=run('7',settings);assert.deepEqual(copy(missing.missing_profile_inputs),real('Missing hole depth').result.missing_profile_inputs);
 assert.equal(run('7',{...settings,hole_depth_mm:12}).plan.variables.woc.role,'fixed');
 assert.match(run('2',{...settings,cutting_profile:'drilling'}).error,/Choose Source data/);
 // A demo bore follows the native helix contract: a 3D tool-center command over the contact-feed model, with no planar report.
 const bore=run('3',settings),helix=bore.helical_feed;assert.equal(bore.feed_reference,'tool_center_3d');assert.equal(bore.model_feed_reference,'contour_xy');assert.equal(bore.circular_feed,undefined);
 assert.equal(bore.preset.cutting_feedrate_mm_min,helix.tool_center_3d_feed_mm_min);assert.equal(bore.result.feed_mm_min,helix.contour_xy_feed_mm_min);assert.equal(helix.axial_pitch_mm_per_orbit,bore.plan.variables.doc.native_value_mm);
 assert.ok(helix.tool_center_3d_feed_mm_min>helix.tool_center_xy_feed_mm_min&&helix.tool_center_xy_feed_mm_min<helix.contour_xy_feed_mm_min);
 const ctx=get('2');ctx.result=normal;await vm.runInContext('demoBridge',sandbox)('apply_batch',{operations:[{id:'2'}]});
 assert.equal(ctx.parameters.optimalLoad.mm,woc.native_value_mm);assert.notEqual(ctx.parameters.optimalLoad.mm,normal.preset.woc_mm);assert.equal(ctx.parameters.maximumStepdown.mm,normal.plan.variables.doc.native_value_mm);
});
