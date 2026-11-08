// The whole palette against a stub DOM: the demo workspace renders every card, and each demo
// calculation renders its card values and Details without errors or stray undefined/NaN text.
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
const demo=()=>JSON.parse(fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/demo-workspace.json'),'utf8'));
function element(){
 const noop=()=>{},list=()=>[],self={innerHTML:'',textContent:'',hidden:false,disabled:false,value:'',dataset:{},style:{},classList:{toggle:noop,add:noop,remove:noop},
  addEventListener:noop,setAttribute:noop,insertAdjacentHTML:noop,showModal:noop,close:noop,focus:noop,querySelector:()=>null,querySelectorAll:list,closest:()=>null,contains:()=>false,getBoundingClientRect:()=>({top:0})};
 return self;
}
function palette(){
 const elements={},$=id=>elements[id]||(elements[id]=element());
 const sandbox={WorkspaceState:W,console,JSON,Math,Number,String,Object,Array,Set,Map,Date,Error,Promise,URLSearchParams,
  localStorage:{getItem:()=>null,setItem:()=>{}},location:{search:''},matchMedia:()=>({matches:false}),setTimeout:()=>0,clearTimeout:()=>{},setInterval:()=>0,
  document:{getElementById:$,addEventListener:()=>{},querySelectorAll:()=>[],querySelector:()=>null,documentElement:{classList:{toggle:()=>{}}},activeElement:null}};
 sandbox.window=sandbox;vm.createContext(sandbox);vm.runInContext(source,sandbox);
 return {run:code=>vm.runInContext(code,sandbox),sandbox,$};
}
const visible=html=>html.replace(/<[^>]*>/g,' ');

test('the demo workspace renders every card through the real render path',()=>{
 // The palette's own top-level binding, which the sandbox property can't reach.
 const p=palette(),workspace=demo();p.sandbox.loaded=workspace;
 p.run('demoWorkspace=loaded;snapshot(demoWorkspace)');
 const html=p.$('operations').innerHTML,cards=html.match(/<article class="card" data-card="/g)||[];
 assert.equal(cards.length,workspace.setups.flatMap(g=>g.operations).length);
 assert.doesNotMatch(visible(html),/\bundefined\b|\bNaN\b/);
 // The source-only circle shows existing data as text; the drill asks for its hole depth on the card.
 assert.match(html,/data-profile-text="6"[^>]*>Existing cutting data</);
 assert.match(html,/data-profile-inputs="7"><label class="field need">/);
 // Operation 4 keeps the legacy mode 'baseline' and still offers modeled profiles with Auto suggesting one.
 assert.match(html,/id="profile-4"[^>]*>.*?<option value="auto" selected>Auto · Surface finishing<\/option>/s);
 assert.equal(p.run('W.usesSourceData(get("4"),states["4"],catalog)'),false);
});

test('each demo calculation renders card values and Details without errors',()=>{
 const p=palette(),workspace=demo();p.sandbox.loaded=workspace;p.run('demoWorkspace=loaded;snapshot(demoWorkspace)');
 // Fill what the demo operations need so every card can calculate.
 p.run('states["1"].face_max_axial_doc_mm=1;states["1"].face_chipload_min_mm=.05;states["1"].face_chipload_max_mm=.1;states["7"].hole_depth_mm=12;states["7"].overrides.hole_depth_mm=true');
 for(const profile of ['auto','source_data']){
  for(const c of workspace.setups.flatMap(g=>g.operations)){
   const id=String(c.operation.id);p.sandbox.id=id;
   p.run('states[id].cutting_profile='+JSON.stringify(profile)+';states[id].revision=W.revision()');
   const settings=p.run('W.settings(get(id),states[id],preferences,{material:"aluminum"},catalog)');
   settings.tool_values={stickout_mm:25};p.sandbox.settings=settings;
   const result=p.run('demoCalculate(get(id),settings)');assert.equal(result.ok,true,id+' '+profile+': '+result.error);
   p.run('get(id).result=demoCalculate(get(id),settings);get(id).result_revision=states[id].revision;get(id).can_apply=true;states[id].open=true');
   const card=p.run('metrics(get(id),states[id])'),details=p.run('diagnostics(get(id),states[id])'),adjust=p.run('detailControls(get(id),states[id])');
   for(const [part,html] of [['metrics',card],['details',details],['adjust',adjust]])assert.doesNotMatch(visible(html),/\bundefined\b|\bNaN\b/,id+' '+profile+' '+part);
   assert.equal(p.run('W.resultBlocker(get(id),states[id],catalog)'),null,id+' '+profile);
   assert.match(details,/class="hint load-summary"/,id);
   if(profile==='source_data')assert.match(adjust,/<h3>Starting values<\/h3>/,id);
  }
 }
});
