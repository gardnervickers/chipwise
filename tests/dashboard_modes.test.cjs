const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
function ctx(strategy='adaptive2d'){
 const modes=strategy==='adaptive2d'?['default','roughing','hsm']:strategy==='contour2d'?['default','roughing','finishing']:['default'];
 return {operation:{id:'1',name:strategy,strategy},supported:true,tool:{guid:'t',geometry:{DC:6,LCF:18,LB:25}},capabilities:{mode:'model',calculation_modes:{supported_modes:modes,radial_chip_thinning_supported:modes.length>1,radial_chip_thinning_choices:modes.length>1?[null,false,true]:[null]}},parameters:{threadPitch:{mm:.25}}};
}
test('mode and chip-thinning choices retain user bounds and remain operation-local',()=>{
 const c=ctx(),s=W.initial(c,null),other=W.initial({...c,operation:{...c.operation,id:'2'}},null);
 W.setBoundText(c,s,'max_doc_mm','5');W.setBoundText(c,s,'max_woc_mm','20%');
 W.setInput(s,'calculation_mode','hsm');W.setInput(s,'radial_chip_thinning',true);
 const r=W.settings(c,s,{material:'aluminum',profile:'mymill'});
 assert.equal(r.calculation_mode,'hsm');assert.equal(r.radial_chip_thinning,true);assert.equal(r.max_doc_mm,5);assert.equal(r.max_woc_mm,1.2);
 assert.equal(other.calculation_mode,'default');assert.equal(other.radial_chip_thinning,null);
 const reset=W.reset(c,s);assert.equal(reset.calculation_mode,'default');assert.equal(reset.radial_chip_thinning,null);
});
test('new mode fields migrate saved bounds without resetting overrides',()=>{
 const c=ctx(),s=W.initial(c,null);W.setBoundText(c,s,'max_doc_mm','4');W.setInput(s,'aggressiveness',30);
 delete s.calculation_mode;delete s.radial_chip_thinning;delete s.defaults.calculation_mode;delete s.defaults.radial_chip_thinning;
 const revision=s.revision,migrated=W.initial(c,s);
 assert.equal(migrated,s);assert.equal(s.max_doc_mm,4);assert.equal(s.aggressiveness,30);assert.equal(s.overrides.max_doc_mm,true);
 assert.equal(s.calculation_mode,'default');assert.equal(s.radial_chip_thinning,null);assert.notEqual(s.revision,revision);
});
test('unsupported persisted modes or chip policies block calculation',()=>{
 const c=ctx('contour2d'),s=W.initial(c,null);s.calculation_mode='hsm';assert.equal(W.invalidFields(c,s).calculation_mode,true);
 s.calculation_mode='finishing';s.radial_chip_thinning='true';assert.equal(W.invalidFields(c,s).radial_chip_thinning,true);
 const bore=ctx('bore'),b=W.initial(bore,null);b.radial_chip_thinning=true;assert.equal(W.invalidFields(bore,b).radial_chip_thinning,true);
});
test('native operation capability lists control the visible mode menu',()=>{
 let c=ctx();const sandbox={W,get:()=>c,esc:x=>String(x)};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('const modeLabels='),source.indexOf('function detailControls(')),sandbox);
 sandbox.c=c;sandbox.s=W.initial(c,null);let html=vm.runInContext('modeControl(c,s)',sandbox);
 assert.match(html,/From toolpath/);assert.match(html,/HSM/);assert.doesNotMatch(html,/Finishing/);
 c=ctx('contour2d');sandbox.c=c;sandbox.s=W.initial(c,null);html=vm.runInContext('modeControl(c,s)',sandbox);
 assert.match(html,/Finishing/);assert.doesNotMatch(html,/HSM/);
 c=ctx('bore');sandbox.c=c;sandbox.s=W.initial(c,null);assert.equal(vm.runInContext('modeControl(c,s)',sandbox),'');
});
test('select values stay typed and defaults clear overrides without numeric drafts',()=>{
 const c=ctx(),s=W.initial(c,null),sandbox={W,get:()=>c,scale:()=>1};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('function writeInput('),source.indexOf('function draftState(')),sandbox);
 sandbox.s=s;sandbox.input={id:'1',field:'calculation_mode',text:'roughing',kind:'choice'};
 vm.runInContext('writeInput(s,input)',sandbox);assert.equal(s.calculation_mode,'roughing');assert.equal(s.overrides.calculation_mode,true);
 sandbox.input={id:'1',field:'radial_chip_thinning',text:'off',kind:'choice'};
 vm.runInContext('writeInput(s,input)',sandbox);assert.equal(s.radial_chip_thinning,false);
 sandbox.input.text='auto';vm.runInContext('writeInput(s,input)',sandbox);assert.equal(s.radial_chip_thinning,null);assert.equal(s.overrides.radial_chip_thinning,false);
});

test('native flat-tip normalization preserves operation caps, mode and Apply receipt',()=>{
 const c=ctx('contour2d');c.tool.type='flat end mill';c.tool.geometry['tip-diameter']=0;
 const s=W.initial(c,null);W.setBoundText(c,s,'max_doc_mm','3');W.setBoundText(c,s,'max_woc_mm','1');W.setInput(s,'calculation_mode','finishing');
 s.applied=s.revision;s.applied_fingerprint='after';const before=s.revision;
 const after={...c,fingerprint:'after',tool:{...c.tool,geometry:{...c.tool.geometry,'tip-diameter':6}}};
 assert.equal(W.initial(after,s),s);assert.equal(s.revision,before);assert.equal(s.max_doc_mm,3);assert.equal(s.max_woc_mm,1);assert.equal(s.calculation_mode,'finishing');assert.equal(W.needsCalculation(after,s),false);
 // Previously saved identities used the raw geometry. Migrate without reset.
 const legacy=JSON.parse(s.identity);legacy[3]['tip-diameter']=0;s.identity=JSON.stringify(legacy);
 assert.equal(W.initial(after,s),s);assert.equal(s.revision,before);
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
