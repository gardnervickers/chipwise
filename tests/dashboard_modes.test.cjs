const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
function ctx(strategy='adaptive2d'){
 const modes=strategy==='adaptive2d'?['default','roughing','hsm']:strategy==='contour2d'?['default','roughing','finishing']:['default'];
 return {operation:{id:'1',name:strategy,strategy},supported:true,tool:{guid:'t',type:'flat end mill',geometry:{DC:6,LCF:18,LB:25}},capabilities:{mode:'model',calculation_modes:{supported_modes:modes,radial_chip_thinning_supported:modes.length>1,radial_chip_thinning_choices:modes.length>1?[null,false,true]:[null]}},parameters:{threadPitch:{mm:.25}}};
}
test('profile, load and chip-thinning choices retain user bounds and remain operation-local',()=>{
 const c=ctx(),s=W.initial(c,null),other=W.initial({...c,operation:{...c.operation,id:'2'}},null);
 W.setBoundText(c,s,'max_doc_mm','5');W.setBoundText(c,s,'max_woc_mm','20%');
 W.setInput(s,'cutting_profile','slotting');W.setInput(s,'cut_load_percent',25);W.setInput(s,'radial_chip_thinning',true);
 const r=W.settings(c,s,{material:'aluminum',profile:'mymill'});
 assert.equal(r.cutting_profile,'slotting');assert.equal(r.cut_load_percent,25);assert.equal(r.radial_chip_thinning,true);assert.equal(r.max_doc_mm,5);assert.equal(r.max_woc_mm,1.2);
 // The retired settings are not sent, so the backend never takes its legacy Intensity path.
 assert.equal(Object.hasOwn(r,'calculation_mode'),false);assert.equal(Object.hasOwn(r,'aggressiveness'),false);
 assert.equal(other.cutting_profile,'auto');assert.equal(other.cut_load_percent,50);assert.equal(other.radial_chip_thinning,null);
 const reset=W.reset(c,s);assert.equal(reset.cutting_profile,'auto');assert.equal(reset.cut_load_percent,50);assert.equal(reset.radial_chip_thinning,null);assert.equal(reset.max_doc_mm,null);
});
test('both new settings are sent for every operation, including existing-data ones',()=>{
 for(const c of [ctx(),ctx('bore'),{...ctx('parallel'),capabilities:{mode:'baseline',feeds:[],passes:[]}},{...ctx('circular'),capabilities:{mode:'baseline',profile_scope:{mode:'source_data',reason:'x'},feeds:[],passes:[]}}]){
  const r=W.settings(c,W.initial(c,null),{});assert.equal(r.cutting_profile,'auto');assert.equal(r.cut_load_percent,50);
 }
});
test('new controls migrate saved bounds without resetting overrides',()=>{
 const c=ctx(),s=W.initial(c,null);W.setBoundText(c,s,'max_doc_mm','4');
 delete s.radial_chip_thinning;delete s.defaults.radial_chip_thinning;
 const revision=s.revision,migrated=W.initial(c,s);
 assert.equal(migrated,s);assert.equal(s.max_doc_mm,4);assert.equal(s.overrides.max_doc_mm,true);
 assert.equal(s.radial_chip_thinning,null);assert.notEqual(s.revision,revision);
});
test('unsupported persisted chip policies and load positions block calculation',()=>{
 const c=ctx('contour2d'),s=W.initial(c,null);s.radial_chip_thinning='true';assert.equal(W.invalidFields(c,s).radial_chip_thinning,true);
 const bore=ctx('bore'),b=W.initial(bore,null);b.radial_chip_thinning=true;assert.equal(W.invalidFields(bore,b).radial_chip_thinning,true);
 for(const value of [-1,101,NaN,'50',null]){const l=W.initial(c,null);l.cut_load_percent=value;assert.equal(W.invalidFields(c,l).cut_load_percent,true)}
 for(const value of [0,37,100]){const l=W.initial(c,null);l.cut_load_percent=value;assert.equal(W.invalidFields(c,l).cut_load_percent,undefined)}
});
test('the Cutting mode selector is gone; the adaptive engagement choice remains',()=>{
 const sandbox={W,catalog:require('./fixtures/cutting-profile-ui-results.json').catalog,get:()=>c,esc:x=>String(x)};let c=ctx();vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('const modeLabels='),source.indexOf('function detailControls(')),sandbox);
 for(const strategy of ['adaptive2d','contour2d','bore']){
  c=ctx(strategy);sandbox.c=c;sandbox.s=W.initial(c,null);const html=vm.runInContext('modeControl(c,s)',sandbox);
  assert.doesNotMatch(html,/calculation_mode|Cutting mode|HSM/);assert.equal(/adaptive_radial_policy/.test(html),strategy==='adaptive2d');
 }
});
test('select values stay typed and defaults clear overrides without numeric drafts',()=>{
 const c=ctx(),s=W.initial(c,null),sandbox={W,get:()=>c,scale:()=>1};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('function writeInput('),source.indexOf('function draftState(')),sandbox);
 sandbox.s=s;sandbox.input={id:'1',field:'cutting_profile',text:'slotting',kind:'choice'};
 vm.runInContext('writeInput(s,input)',sandbox);assert.equal(s.cutting_profile,'slotting');assert.equal(s.overrides.cutting_profile,true);
 sandbox.input.text='auto';vm.runInContext('writeInput(s,input)',sandbox);assert.equal(s.cutting_profile,'auto');assert.equal(s.overrides.cutting_profile,false);
 sandbox.input={id:'1',field:'radial_chip_thinning',text:'off',kind:'choice'};
 vm.runInContext('writeInput(s,input)',sandbox);assert.equal(s.radial_chip_thinning,false);
 sandbox.input.text='auto';vm.runInContext('writeInput(s,input)',sandbox);assert.equal(s.radial_chip_thinning,null);assert.equal(s.overrides.radial_chip_thinning,false);
});

test('native flat-tip normalization preserves operation caps, profile and Apply receipt',()=>{
 const c=ctx('contour2d');c.tool.type='flat end mill';c.tool.geometry['tip-diameter']=0;
 const s=W.initial(c,null);W.setBoundText(c,s,'max_doc_mm','3');W.setBoundText(c,s,'max_woc_mm','1');W.setInput(s,'cutting_profile','wall_finishing');
 s.applied=s.revision;s.applied_fingerprint='after';const before=s.revision;
 const after={...c,fingerprint:'after',tool:{...c.tool,geometry:{...c.tool.geometry,'tip-diameter':6}}};
 assert.equal(W.initial(after,s),s);assert.equal(s.revision,before);assert.equal(s.max_doc_mm,3);assert.equal(s.max_woc_mm,1);assert.equal(s.cutting_profile,'wall_finishing');assert.equal(W.needsCalculation(after,s),false);
 // Previously saved identities used the raw geometry. Migrate without reset.
 const legacy=JSON.parse(s.identity);legacy[3]['tip-diameter']=0;s.identity=JSON.stringify(legacy);
 assert.equal(W.initial(after,s),s);assert.equal(s.revision,before);
});
// Live Face2 contexts before and after one native-editor Apply: Fusion re-reads DCX/RE/shoulder in
// their last bits and fills the face mill's zero tip diameter with DC-2*RE.
const live=require('./fixtures/native-face-apply-normalization.json'),liveCatalog=require('./fixtures/cutting-profile-ui-results.json').catalog;
function liveChoices(){
 const c=live.before,s=W.initial(c,null);W.ensureFacingMaterial(c,s,'aluminum');
 W.setInput(s,'cutting_profile','facing');W.setInput(s,'cut_load_percent',30);
 W.setBoundText(c,s,'max_woc_mm','100%');W.setBoundText(c,s,'min_doc_mm','0.5mm');W.setBoundText(c,s,'max_doc_mm','1.5 mm');W.setInput(s,'rpm_cap',3000);
 return s;
}
const liveKeys=['cutting_profile','cut_load_percent','max_woc_mm','min_doc_mm','max_doc_mm','rpm_cap','face_chipload_min_mm','face_chipload_max_mm','face_max_axial_doc_mm'];
const pick=s=>Object.fromEntries(liveKeys.map(k=>[k,s[k]])),explicit=s=>Object.keys(s.overrides).filter(k=>s.overrides[k]).sort();
test('a native Apply round-trip of a face mill keeps Profile, Cut load, bounds and the Apply receipt',()=>{
 const before=live.before,after=live.after;
 assert.notEqual(W.identity(before),W.identity(after));assert.notEqual(before.fingerprint,after.fingerprint);
 assert.equal(after.tool.geometry['tip-diameter'],before.tool.geometry.DC-2*after.tool.geometry.RE);
 const s=liveChoices(),choices=pick(s),overrides=explicit(s),modes={...s.bound_modes},revision=s.revision;
 assert.equal(s.max_woc_mm,50);
 s.applied=s.revision;s.applied_fingerprint=after.fingerprint;
 assert.equal(W.initial(after,s),s);assert.equal(W.ensureFacingMaterial(after,s,'aluminum'),false);
 assert.deepEqual(pick(s),choices);assert.deepEqual(explicit(s),overrides);assert.deepEqual(s.bound_modes,modes);
 assert.equal(s.revision,revision);assert.equal(s.applied,revision);assert.equal(s.identity,W.identity(after));
 assert.equal(W.needsCalculation(after,s),false);assert.deepEqual(W.invalidFields(after,s,liveCatalog),{});
 const sent=W.settings(after,s,{material:'aluminum',profile:'mymill'},null,liveCatalog);
 assert.equal(sent.cutting_profile,'facing');assert.equal(sent.cut_load_percent,30);assert.equal(sent.max_woc_mm,50);assert.equal(sent.max_doc_mm,1.5);assert.equal(sent.min_doc_mm,0.5);
 // A later edit still needs a calculation against Fusion's new values; nothing stale is reused.
 s.applied=null;assert.equal(W.needsCalculation(after,s),true);
});
test('entered and invalid bound text survive the round-trip and stay refused',()=>{
 const s=liveChoices();W.setBoundText(live.before,s,'max_doc_mm','1,5');W.setBoundText(live.before,s,'max_woc_mm','120%');
 assert.equal(W.initial(live.after,s),s);
 assert.equal(W.boundInputText(live.after,s,'max_doc_mm'),'1,5');assert.equal(W.boundInputText(live.after,s,'max_woc_mm'),'120');
 const bad=W.invalidFields(live.after,s,liveCatalog);assert.equal(bad.max_doc_mm,true);assert.equal(bad.max_woc_mm,true);
});
test('reload, repeated Apply, Cancel and legacy identities keep the same face-mill choices',()=>{
 const s=liveChoices(),choices=pick(s),overrides=explicit(s);
 // A reload restores the palette state from JSON; Fusion may then show either read-back.
 let saved=JSON.parse(JSON.stringify(s));
 for(const c of [live.after,live.after,live.before,live.after]){assert.equal(W.initial(c,saved),saved);assert.deepEqual(pick(saved),choices);assert.deepEqual(explicit(saved),overrides);assert.equal(saved.identity,W.identity(c));saved=JSON.parse(JSON.stringify(saved))}
 // An identity saved before face-mill tips were normalized holds the raw zero tip.
 const legacy=JSON.parse(W.identity(live.before));legacy[3]={...live.before.tool.geometry};s.identity=JSON.stringify(legacy);
 assert.equal(W.initial(live.after,s),s);assert.deepEqual(pick(s),choices);
});
test('a real face-mill or process change still starts from defaults',()=>{
 const after=live.after,g=after.tool.geometry;
 const variants=[{DC:63},{DC:50.000001},{RE:1.2},{NOF:5},{DCX:54.675},{LB:60},{'tip-diameter':40},{'tip-diameter':g.DC}];
 const cases=[...variants.map(v=>({...after,tool:{...after.tool,geometry:{...g,...v}}})),{...after,tool:{...after.tool,guid:'other'}},{...after,tool:{...after.tool,type:'flat end mill'}},{...after,tool:{...after.tool,unit:'inches'}},{...after,preset_id:'4a7cfa75-f7e9-479b-b8ec-69ff9bca4300'}];
 for(const c of cases){
  const s=liveChoices();s.identity=W.identity(after);const next=W.initial(c,s);
  assert.notEqual(next,s);assert.equal(next.cutting_profile,'auto');assert.equal(next.cut_load_percent,50);assert.equal(next.max_woc_mm,null);assert.equal(next.overrides.max_woc_mm,undefined);
 }
 // Tolerance is for preference identity only; the face mill's own tip is a real dimension otherwise.
 assert.equal(W.sameIdentity(W.identity(live.before),W.identity(after)),true);
 assert.equal(W.sameIdentity(W.identity(after),W.identity({...after,tool:{...after.tool,geometry:{...g,RE:g.RE+1e-6}}})),false);
});
test('real cutter dimensions and non-flat tip geometry still invalidate operation settings',()=>{
 const c=ctx();c.tool.type='flat end mill';c.tool.geometry['tip-diameter']=0;const s=W.initial(c,null);
 for(const geometry of [{DC:8},{LCF:15},{LB:30},{RE:1},{TA:10},{'tip-diameter':3}]){
  const changed={...c,tool:{...c.tool,geometry:{...c.tool.geometry,...geometry}}};assert.notEqual(W.initial(changed,s),s);
 }
 for(const type of ['chamfer mill','ball end mill','bull nose end mill','drill']){
  const other={...c,tool:{...c.tool,type}};assert.notEqual(W.initial(other,s),s);
  const saved=W.initial(other,null),tip={...other,tool:{...other.tool,geometry:{...other.tool.geometry,'tip-diameter':6}}};assert.notEqual(W.initial(tip,saved),saved);
 }
});
