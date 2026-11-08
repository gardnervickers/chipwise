const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
function contour(roughing=false){return {operation:{id:'1',strategy:'contour2d'},operation_context:{roughing_passes:roughing},supported:true,tool:{guid:'t',geometry:{DC:6.35,LCF:26,LB:28}},parameters:{},capabilities:{mode:'model'}}}
function oldState(c){const s=W.initial(c,null);s.bound_default_policy='flute80-diameter100';s.doc_default_policy='flute80';delete s.calculation_default_policy;s.max_doc_mm=s.defaults.max_doc_mm=20.8;s.max_woc_mm=s.defaults.max_woc_mm=6.35;return s}

test('native finish-only contours default to incoming allowance and full available flute depth',()=>{
 const c=contour(),s=W.initial(c,null);assert.equal(s.max_doc_mm,26);assert.equal(s.max_woc_mm,.25);
 assert.equal(W.boundDisplay(c,s,'max_doc_mm'),100);assert.match(W.boundPlaceholder(c,s,'max_woc_mm'),/0.25 mm/);
 const short={...c,tool:{...c.tool,geometry:{DC:.1,LCF:26,LB:10}}},small=W.initial(short,null);
 assert.equal(small.max_doc_mm,10);assert.equal(small.max_woc_mm,.1);
 const inches={...c,tool:{...c.tool,unit:'inches',geometry:{DC:.25,LCF:1,LB:1.2}}};
 assert.equal(W.initial(inches,null).max_doc_mm,25.4);assert.equal(W.initial(inches,null).max_woc_mm,.25);
});

test('native roughing passes and unknown contour geometry retain existing defaults',()=>{
 for(const c of [contour(true),{...contour(),operation_context:{}}]){
  const s=W.initial(c,null);assert.equal(s.max_doc_mm,20.8);assert.equal(s.max_woc_mm,6.35);
 }
 const c=contour(),s=W.initial(c,null);W.setInput(s,'calculation_mode','roughing');
 assert.equal(W.initial(c,s).max_doc_mm,26);assert.equal(s.max_woc_mm,.25);
});

test('only proven inherited contour bounds migrate and policy changes invalidate receipts once',()=>{
 const c=contour(),s=oldState(c);s.applied=s.revision;s.applied_fingerprint='old';const before=s.revision;
 W.initial(c,s);assert.equal(s.max_doc_mm,26);assert.equal(s.max_woc_mm,.25);assert.equal(s.applied,null);assert.notEqual(s.revision,before);
 const migrated=s.revision;W.initial(c,s);assert.equal(s.revision,migrated);assert.equal(W.savedSettings(s),null);
});

test('explicit full-width and depth choices survive migration and document round trips',()=>{
 const c=contour(),s=oldState(c);W.setBoundText(c,s,'max_doc_mm','26 mm');W.setBoundText(c,s,'max_woc_mm','100%');
 W.initial(c,s);assert.equal(s.max_doc_mm,26);assert.equal(s.max_woc_mm,6.35);assert.equal(s.defaults.max_woc_mm,.25);
 assert.equal(s.overrides.max_doc_mm,true);assert.equal(s.overrides.max_woc_mm,true);
 const saved=W.savedSettings(s),reopened=W.initial(c,null);W.adoptSettings(reopened,saved);
 assert.equal(reopened.max_doc_mm,26);assert.equal(reopened.max_woc_mm,6.35);assert.equal(saved.max_doc_mm,26);
});

test('ambiguous legacy scalars remain explicit even when equal to a new default',()=>{
 const c=contour();
 for(const missingDefaults of [false,true]){
  const s=oldState(c);delete s.bound_default_policy;s.max_doc_mm=13;s.max_woc_mm=.25;if(missingDefaults)delete s.defaults;
  W.initial(c,s);assert.equal(s.max_doc_mm,13);assert.equal(s.max_woc_mm,.25);assert.equal(s.overrides.max_woc_mm,true);
  W.initial(contour(true),s);assert.equal(s.max_doc_mm,13);assert.equal(s.max_woc_mm,.25);
 }
});

test('native roughing-pass changes refresh inherited defaults without discarding overrides',()=>{
 const c=contour(),s=W.initial(c,null),identity=s.identity;
 W.initial(contour(true),s);assert.equal(s.identity,identity);assert.equal(s.max_doc_mm,20.8);assert.equal(s.max_woc_mm,6.35);
 W.setInput(s,'max_doc_mm',12);W.initial(c,s);assert.equal(s.max_doc_mm,12);assert.equal(s.max_woc_mm,.25);assert.equal(s.defaults.max_doc_mm,26);
 const reset=W.reset(c,s);assert.equal(reset.max_doc_mm,26);assert.equal(reset.max_woc_mm,.25);
});

test('Reset refreshes contour bounds while preserving unrelated original source defaults',()=>{
 const c=contour(),s=oldState(c);s.defaults.face_feed_per_tooth_mm=.04;s.face_feed_per_tooth_mm=.02;
 const reset=W.reset(c,s);assert.equal(reset.max_doc_mm,26);assert.equal(reset.max_woc_mm,.25);assert.equal(reset.face_feed_per_tooth_mm,.04);
 const base={...c,operation:{id:'b',strategy:'parallel'},capabilities:{mode:'baseline',feeds:[{name:'tool_feedCutting',display_value:500}],passes:[]}};
 const saved=W.initial(base,null);saved.baseline.tool_feedCutting=200;delete saved.calculation_default_policy;
 const updated={...base,capabilities:{...base.capabilities,feeds:[{name:'tool_feedCutting',display_value:200}]}};
 W.initial(updated,saved);assert.equal(saved.defaults['baseline:tool_feedCutting'],500);assert.equal(W.reset(updated,saved).baseline.tool_feedCutting,500);
});

function controls(c){
 const sandbox={W,units:'mm',dim:String,esc:String,get:()=>c,modeControl:()=>'',bound:(id,label)=>label,numeric:(id,label)=>label};
 vm.createContext(sandbox);vm.runInContext(source.slice(source.indexOf('function detailControls('),source.indexOf('function card(')),sandbox);
 sandbox.c=c;sandbox.s=W.initial(c,null);return vm.runInContext('detailControls(c,s)',sandbox);
}

test('contour labels describe assumed incoming stock and adaptive hints describe target depth',()=>{
 const finish=controls(contour());assert.match(finish,/Finish allowance/);assert.match(finish,/assumed incoming radial stock/);assert.match(finish,/not outgoing Stock to Leave or a measurement/);
 assert.doesNotMatch(controls(contour(true)),/Finish allowance/);
 const adaptive={...contour(),operation:{id:'1',strategy:'adaptive'},parameters:{maximumStepdown:{mm:6},optimalLoad:{mm:1}}};
 const html=controls(adaptive);assert.match(html,/Targets Max stepdown/);assert.match(html,/radial controls are preserved/);assert.match(html,/nominal optimal load/);assert.match(html,/peak-load deviation/);
});
