const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
const fixture=require('./fixtures/cutting-profile-ui-results.json'),catalog=fixture.catalog,real=name=>JSON.parse(JSON.stringify(fixture.cases.find(c=>c.name===name)));
// The dashboard's own HTML escaper, so escaping assertions exercise the shipped function.
const esc=vm.runInNewContext(source.match(/esc=(s=>String\(s\?\?''\)\.replace\(.*?\[c\]\)\))/)[1]);
function op(strategy='adaptive2d',extra={}){return {operation:{id:'1',name:'Cut',strategy},supported:true,tool:{guid:'t',type:'flat end mill',geometry:{DC:6.35,LCF:18,LB:25,NOF:3}},parameters:{maximumStepdown:{mm:3},optimalLoad:{mm:1.27}},capabilities:{mode:'model',profile_scope:{mode:'model'}},...extra}}
function controls(c,s,profileStatus='ready'){
 const sandbox={W,catalog,esc,units:'mm',get:()=>c,invalidFields:(c,s)=>W.invalidFields(c,s,catalog),profileStatus:()=>profileStatus,c,s};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('const modeLabels='),source.indexOf('function detailControls(')),sandbox);
 return code=>vm.runInContext(code,sandbox);
}

test('Cut load reads as a position on the profile scale, never as a percentage of force',()=>{
 assert.equal(W.loadLabel(0,catalog),'Chill · 0');assert.equal(W.loadLabel(50,catalog),'Normal · 50');assert.equal(W.loadLabel(100,catalog),'Heavy · 100');
 assert.equal(W.loadLabel(30,catalog),'Lighter · 30');assert.equal(W.loadLabel(70,catalog),'Heavier · 70');
 // Without a catalogue the built-in anchors give the same words.
 assert.equal(W.loadLabel(50,{}),'Normal · 50');
 for(const bad of [-1,101,NaN,'50',null,undefined])assert.equal(W.loadLabel(bad,catalog),null);
 const c=op(),s=W.initial(c,null),run=controls(c,s),row=run('profileLoadRow(c,s)');
 assert.match(row,/<output data-load="1">Normal · 50<\/output>/);assert.doesNotMatch(row.match(/<output[^>]*>[^<]*<\/output>/)[0],/%/);
 assert.match(row,/min="0" max="100" step="1" value="50"/);assert.match(row,/>Chill<.*>Heavy</);
 assert.match(run('loadTitle(c,s)'),/A position, not a percentage of force\. Doesn’t measure workholding/);
 assert.match(run('loadTitle(c,s)'),/modeled average cutting-force budget/);assert.match(run('loadTitle(c,s)'),/peak force isn’t budgeted/);
 // A saved value the slider can't show stays visible as text and blocks calculation.
 s.cut_load_percent=150;assert.match(run('loadReadout(c,s)'),/Unrecognized saved value: 150/);assert.equal(W.invalidFields(c,s,catalog).cut_load_percent,true);
});

test('the slider is disabled where no load model applies and explains process-specific limits',()=>{
 // Existing cutting data, by native scope or by choice, has no load model; the legacy mode alone decides nothing.
 const legacy=op('parallel',{capabilities:{mode:'baseline',profile_scope:{mode:'model'}}});assert.equal(W.loadControl(legacy,W.initial(legacy,null),catalog).enabled,true);
 const base=op('parallel',{capabilities:{mode:'baseline',profile_scope:{mode:'source_data',reason:'Needs per-pass kinematics.'}}}),b=W.initial(base,null);
 const none=W.loadControl(base,b,catalog);assert.equal(none.enabled,false);assert.match(none.reason,/^Existing cutting data only: Needs per-pass kinematics\. Existing cutting data has no load model/);
 assert.match(controls(base,b)('profileLoadRow(c,s)'),/type="range"[^>]* disabled/);
 const chosen=op(),own=W.initial(chosen,null);W.setInput(own,'cutting_profile','source_data');
 const escape=W.loadControl(chosen,own,catalog);assert.equal(escape.enabled,false);assert.equal(escape.reason,'Existing cutting data has no load model, so Cut load doesn’t change it.');
 // Before the catalogue loads nothing is assumed about the operation.
 assert.equal(W.loadControl(op(),W.initial(op(),null),{}).enabled,false);
 // Tapping and reaming: only speed moves; what stays fixed is said for each, never that the synchronized feed stays.
 const tapCase=real('Tapping').context,t=W.initial(tapCase,null),tapping=W.loadControl(tapCase,t,catalog);
 assert.equal(tapping.enabled,true);assert.match(tapping.note,/sets spindle speed within the tap’s speed range\. Pitch stays fixed, so the synchronized feed follows RPM; tapping torque doesn’t drop with speed\./);
 assert.doesNotMatch(tapping.note,/feed (?:stays|remains)/);assert.match(controls(tapCase,t)('loadTitle(c,s)'),/^Tapping: .*A position, not a percentage\./);
 const reamCase=real('Reaming').context,reaming=W.loadControl(reamCase,W.initial(reamCase,null),catalog);
 assert.match(reaming.note,/Feed per revolution stays fixed, so the feed follows RPM; torque doesn’t drop with speed\./);
 assert.equal(W.loadControl(real('Drilling').context,W.initial(real('Drilling').context,null),catalog).note,'');
 // A fresh real result applied the load: no caveat. One that didn't apply it says so; it is not presented as a lighter cut.
 const k=real('Adaptive load 50'),c=k.context,s=W.initial(c,null);c.result_revision=s.revision;c.result=k.result;
 assert.equal(W.loadControl(c,s,catalog).note,'');
 c.result.load_diagnostics.status='budget_infeasible';assert.equal(W.loadControl(c,s,catalog).note,'Cut load wasn’t applied to this result.');
 s.revision='newer';assert.equal(W.loadControl(c,s,catalog).note,'');
});

function diagnostics(name,edit=r=>r){
 const k=real(name),c={...k.context,result_revision:'r',result:edit(k.result)};
 const sandbox={W,c,s:{revision:'r'},units:'mm',dim:x=>String(+(+x).toFixed(3)),feed:String,esc,modeLabels:{},catalog};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('function diagnostics('),source.indexOf('function setHtml(')),sandbox);return vm.runInContext('diagnostics(c,s)',sandbox);
}
test('Details keep the modeled budget fraction separate from the slider position',()=>{
 // The real worker at Chill: the slider position is 0, the budget fraction 35%; they are never the same number.
 const html=diagnostics('Adaptive load 0');
 assert.match(html,/Cut load Chill · 0: average cutting-force budget 112 N, 35% of this profile’s full-load reference \(321 N\); selected cut 112 N average; modeled peak 188 N \(peak force isn’t budgeted\)\./);
 assert.match(html,/Workholding capacity isn’t checked\./);
 assert.match(html,/Profile: <b>Roughing<\/b> · Auto, suggested for this operation\./);
 assert.match(html,/Assumes: Radial engagement comes from this selected profile, not inferred remaining stock\./);
 // Catalogue text is escaped like any other worker text.
 const hostile=diagnostics('Adaptive load 0',r=>{r.profile_resolution.profile.assumptions=['Radial engagement comes from this <profile>.'];return r});
 assert.match(hostile,/Assumes: Radial engagement comes from this &lt;profile&gt;\./);
 // Floors are only claimed when the worker says both were kept.
 assert.doesNotMatch(diagnostics('Adaptive load 0',r=>{r.load_diagnostics.hard_limits_preserved=false;return r}),/floors and tool and machine limits are kept/);
 // An unknown future metric is described generically, never by its identifier.
 const future=diagnostics('Adaptive load 0',r=>{r.load_diagnostics.metric='future_metric_xyz';return r});
 assert.match(future,/Cut load Chill · 0: a modeled load budget was applied\./);assert.doesNotMatch(future,/future_metric_xyz/);
 // Process-specific: speeds and torque, never a force budget or the budget fraction.
 const tap=diagnostics('Tapping'),summary=tap.match(/<p class="hint load-summary">.*?<\/p>/)[0];
 assert.match(summary,/sets tapping speed/);assert.match(summary,/Speed-data floors and machine limits are kept\./);assert.doesNotMatch(summary,/\d N(?![·\w])|budget|%|[Cc]hipload/);
});

test('local Cutting mode and Intensity migrate once, keeping explicit meaning and position',()=>{
 const c=op();
 const legacy=()=>{const s=W.initial(c,null);delete s.cutting_profile;delete s.cut_load_percent;delete s.defaults.cutting_profile;delete s.defaults.cut_load_percent;delete s.profile_policy;
  s.calculation_mode='default';s.defaults.calculation_mode='default';s.aggressiveness=50;s.defaults.aggressiveness=50;W.setInput(s,'max_doc_mm',4);s.applied=s.revision;s.applied_fingerprint='f';return s};
 const s=legacy();s.calculation_mode='hsm';s.overrides.calculation_mode=true;s.aggressiveness=30;s.overrides.aggressiveness=true;const before=s.revision;
 W.initial(c,s);assert.equal(s.cutting_profile,'roughing');assert.equal(s.cut_load_percent,30);assert.equal(s.overrides.cutting_profile,true);assert.equal(s.overrides.cut_load_percent,true);
 assert.equal(s.max_doc_mm,4);assert.notEqual(s.revision,before);assert.equal(s.applied,null);
 for(const key of ['calculation_mode','aggressiveness'])assert.equal(Object.hasOwn(s,key)||Object.hasOwn(s.defaults,key),false);
 assert.deepEqual(s.profile_migration,{from:{calculation_mode:'hsm',intensity:30},notice:true});
 const once=s.revision;W.initial(c,s);assert.equal(s.revision,once);
 assert.deepEqual(W.savedSettings(s),{max_doc_mm:4,cutting_profile:'roughing',cut_load_percent:30});
 // Inherited choices take Auto / Normal without a notice.
 const inherited=legacy();W.initial(c,inherited);assert.equal(inherited.cutting_profile,'auto');assert.equal(inherited.cut_load_percent,50);assert.equal(inherited.profile_migration,undefined);
 const finishing=legacy();finishing.calculation_mode='finishing';finishing.overrides.calculation_mode=true;W.initial(op('contour2d'),finishing);assert.equal(finishing.cutting_profile,'wall_finishing');
 // An unknown saved mode stays visible as the saved value and is refused.
 const unknown=legacy();unknown.calculation_mode='future<mode>';unknown.overrides.calculation_mode=true;W.initial(c,unknown);
 assert.equal(unknown.cutting_profile,'future<mode>');assert.equal(W.invalidFields(c,unknown,catalog).cutting_profile,true);assert.equal(W.selectedProfile(c,unknown,catalog).problem,'unknown');
 assert.deepEqual(['default',undefined,null,'roughing','finishing','hsm','x'].map(W.legacyProfile),['auto','auto','auto','roughing','wall_finishing','roughing','x']);
});

test('a document Cutting mode saved by an older palette maps into the profile',()=>{
 const c=op(),s=W.initial(c,null);
 assert.equal(W.adoptSettings(s,{calculation_mode:'roughing',max_doc_mm:5}),true);assert.equal(s.cutting_profile,'roughing');assert.equal(s.max_doc_mm,5);assert.equal(s.profile_migration.from.calculation_mode,'roughing');
 assert.equal(W.savedSettings(s).calculation_mode,undefined);assert.equal(W.savedSettings(s).cutting_profile,'roughing');
 // A saved profile wins over a stale mode; an inherited mode is Auto.
 const t=W.initial(c,null);W.adoptSettings(t,{calculation_mode:'hsm',cutting_profile:'slotting'});assert.equal(t.cutting_profile,'slotting');assert.equal(t.profile_migration,undefined);
 const u=W.initial(c,null);W.adoptSettings(u,{calculation_mode:'default'});assert.equal(u.cutting_profile,'auto');
});

test('the old Intensity attribute is read once, only without document Cut load, and never overwrites new settings',()=>{
 const c=op(),s=W.initial(c,null);
 assert.equal(W.adoptLegacyLoad(s,30,null),true);assert.equal(s.cut_load_percent,30);assert.equal(s.overrides.cut_load_percent,true);assert.equal(s.profile_migration.from.intensity,30);
 assert.equal(W.adoptLegacyLoad(s,80,null),false);assert.equal(s.cut_load_percent,30);
 // Once migrated, the document always carries a Cut load, even after Reset to Normal, so the attribute is not read again elsewhere.
 const reset=W.reset(c,s);assert.equal(reset.cut_load_percent,50);assert.equal(reset.load_migrated,true);assert.deepEqual(W.savedSettings(reset),{cut_load_percent:50});
 assert.equal(W.adoptLegacyLoad(reset,30,null),false);
 const other=W.initial(c,null);assert.equal(W.adoptLegacyLoad(other,30,{cut_load_percent:70}),false);assert.equal(other.cut_load_percent,50);assert.equal(other.profile_migration,undefined);
 const blank=W.initial(c,null);assert.equal(W.adoptLegacyLoad(blank,null,null),false);assert.equal(blank.load_migrated,true);assert.equal(W.savedSettings(blank),null);
 // An out-of-range legacy value keeps its position, stays visible and blocks.
 const odd=W.initial(c,null);W.adoptLegacyLoad(odd,140,null);assert.equal(odd.cut_load_percent,140);assert.equal(W.invalidFields(c,odd).cut_load_percent,true);
});

test('the palette only reads the legacy attribute and saves Cut load with job settings',()=>{
 const ops=['a','b'].map(id=>({...op(),operation:{id,name:id,strategy:'adaptive2d'}}));ops[0].intensity=30;ops[1].intensity=null;ops[1].saved_settings={cut_load_percent:65};
 const s={W,jobBusy:false,hasDraft:()=>false,allOps:()=>ops,states:Object.fromEntries(ops.map(c=>[c.operation.id,W.initial(c,null)]))};vm.createContext(s);
 vm.runInContext(source.slice(source.indexOf('function migrateIntensity('),source.indexOf('// Bounds, modes and setup materials')),s);
 assert.deepEqual(Array.from(vm.runInContext('migrateIntensity()',s)),['a']);assert.equal(s.states.a.cut_load_percent,30);
 assert.deepEqual(Array.from(vm.runInContext('migrateIntensity()',s)),[]);
 s.jobBusy=true;s.states.b.load_migrated=false;assert.deepEqual(Array.from(vm.runInContext('migrateIntensity()',s)),[]);
 assert.doesNotMatch(source,/save_intensity|syncIntensity|writeIntensity/);
 // Dragging changes the setting directly; job settings carry it to the document.
 assert.match(source,/if\(el\.type==='range'\)\{if\(W\.setInput\(s,el\.dataset\.field,Number\(el\.value\)\)\)change\(\[id\]\);return\}/);
});

test('the migration notice says what carried over without claiming equivalence or safety',()=>{
 const c=op(),s=W.initial(c,null);s.profile_migration={from:{calculation_mode:'finishing',intensity:30},notice:true};
 const text=controls(c,s)('migrationNotice(s)');
 assert.match(text,/Cutting mode Finishing → Profile Wall finishing; Intensity 30 → Cut load position 30\./);assert.match(text,/different scale, so results differ; review before Apply/);
 assert.doesNotMatch(text,/safe|equivalent|same load|%/i);
 s.profile_migration.notice=false;assert.equal(controls(c,s)('migrationNotice(s)'),'');
 assert.match(source,/data-action="dismiss-migration"/);
});
