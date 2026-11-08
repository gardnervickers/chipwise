// Palette startup through the real init(): the whole dashboard runs against a stub DOM, a fake clock and a
// scripted Fusion bridge that may be injected after the page starts. Covers delayed and immediate bridges,
// catalogue failures and Retry, duplicate messages and polls, the demo, and that nothing is calculated or
// written before the catalogue loads.
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
const demo=()=>JSON.parse(fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/demo-workspace.json'),'utf8'));
const READY='Calculations update automatically. Apply writes the ready values to Fusion.';
const WRITES=['apply_batch','save_job_settings','save_machine','save_tool_values','save_facing_limits','save_insert','save_intensity'];
const flush=async()=>{for(let i=0;i<20;i++)await new Promise(r=>setImmediate(r))};

function element(){
 const noop=()=>{};
 return {innerHTML:'',textContent:'',hidden:false,disabled:false,value:'',dataset:{},style:{},classList:{toggle:noop,add:noop,remove:noop},
  addEventListener:noop,setAttribute:noop,insertAdjacentHTML:noop,showModal:noop,close:noop,focus:noop,querySelector:()=>null,querySelectorAll:()=>[],closest:()=>null,contains:()=>false,getBoundingClientRect:()=>({top:0})};
}
// A native-shaped workspace: the demo operations with no stored results, and no catalogue until the worker succeeds.
function nativeWorkspace(){
 const workspace=demo(),catalog=workspace.catalog;workspace.catalog=null;
 for(const c of workspace.setups.flatMap(g=>g.operations)){c.result=null;c.result_revision=null;c.can_apply=false}
 return {workspace,catalog};
}
// Fusion as the add-in implements it: 'workspace' answers the snapshot, 'catalog' answers {started:true} and the
// worker's reply is pushed later through fusionJavaScriptHandler. A handler may throw to make the promise reject,
// or return {error} as the native Read does when it raises.
function fusion(overrides={}){
 const {workspace,catalog}=nativeWorkspace(),calls=[];
 // save_job_settings stores what it is sent, as the native job_store does, so the existing sync settles.
 const save=d=>{for(const row of d.setups||[]){const g=workspace.setups.find(g=>g.id===row.id);if(g)g.saved_settings=row.value}for(const row of d.operations||[]){const c=workspace.setups.flatMap(g=>g.operations).find(c=>String(c.operation.id)===row.id);if(c)c.saved_settings=row.value}return {workspace}};
 const handlers={workspace:()=>workspace,catalog:()=>({started:true}),calculate_batch:()=>({started:true}),save_job_settings:save,...overrides};
 return {calls,workspace,catalog,adsk:{fusionSendData(action,data){
  calls.push(action);
  try{const h=handlers[action];return Promise.resolve(JSON.stringify(h?h(JSON.parse(data)):{}))}catch(e){return Promise.reject(e)}
 }}};
}
function palette({adsk,search=''}={}){
 const elements={},$=id=>elements[id]||(elements[id]=element());
 // Initial markup from panel.html.
 $('status').textContent='Reading Fusion…';$('retry-profiles').hidden=true;$('demo-banner').hidden=true;
 let now=1000,next=0;const timers=new Map();
 class FakeDate extends Date{static now(){return now}}
 const sandbox={WorkspaceState:W,console,JSON,Math,Number,String,Object,Array,Set,Map,Error,Promise,URLSearchParams,Date:FakeDate,
  localStorage:{getItem:()=>null,setItem:()=>{}},location:{search},matchMedia:()=>({matches:false}),
  setTimeout:(fn,ms=0)=>{timers.set(++next,{fn,due:now+ms});return next},clearTimeout:id=>timers.delete(id),
  setInterval:(fn,ms)=>{const id=++next;timers.set(id,{fn,due:now+ms,every:ms});return id},
  fetch:async()=>({json:async()=>demo()}),
  document:{getElementById:$,addEventListener:()=>{},querySelectorAll:()=>[],querySelector:()=>null,documentElement:{classList:{toggle:()=>{}}},activeElement:null}};
 if(adsk)sandbox.adsk=adsk;
 sandbox.window=sandbox;vm.createContext(sandbox);vm.runInContext(source,sandbox);
 // Runs due timers in time order (intervals repeat) and lets each one's promises settle.
 async function advance(ms){
  const end=now+ms;
  for(;;){
   await flush();
   let id=null,t=null;for(const [k,v] of timers)if(v.due<=end&&(!t||v.due<t.due)){id=k;t=v}
   if(!t)break;now=Math.max(now,t.due);
   if(t.every)t.due+=t.every;else timers.delete(id);
   t.fn();
  }
  now=end;await flush();
 }
 const run=code=>vm.runInContext(code,sandbox);
 return {$,run,advance,status:()=>$('status').textContent,retry:()=>!$('retry-profiles').hidden,
  inject:a=>{sandbox.adsk=a},
  deliver:(action,data)=>sandbox.fusionJavaScriptHandler.handle(action,JSON.stringify(data)),
  click:id=>$(id).onclick(),
  phases:()=>run('ops().filter(c=>c.supported).map(c=>phase(c,states[c.operation.id]).text)'),
  cardText:()=>$('operations').innerHTML.replace(/<[^>]*>/g,' ')};
}
const count=(calls,action)=>calls.filter(a=>a===action).length;
// Writes other than the existing job-settings sync, which stores the palette's settings in a new document once.
const writes=calls=>{assert.ok(count(calls,'save_job_settings')<=1,'job settings written '+count(calls,'save_job_settings')+' times');return calls.filter(a=>WRITES.includes(a)&&a!=='save_job_settings')};

test('a bridge injected after the page starts still loads the catalogue; nothing calculates before it',async()=>{
 const f=fusion(),p=palette();await p.advance(0);
 const early=[p.status(),p.retry()];await p.advance(2500);early.push(p.status());
 p.inject(f.adsk);await p.advance(2500);
 // The bridge traffic first: the first answered read is followed by the catalogue request.
 assert.deepEqual(f.calls,['workspace','catalog']);
 // Before that, not connected: the initial text stayed, with no error and no Retry.
 assert.deepEqual(early,['Reading Fusion…',false,'Reading Fusion…']);
 // Facing operations queued by the material sync stay queued; validate() refuses them until profiles load.
 assert.equal(p.status(),'Loading cutting profiles…');assert.ok(p.phases().every(t=>t==='Loading profiles'||t==='Queued'),p.phases().join());
 assert.ok(p.phases().includes('Loading profiles'));
 assert.throws(()=>p.run('validate(get("2"),states["2"])'),/still loading/);
 // Polls while the request is outstanding never ask again and never calculate or write.
 await p.advance(20000);
 assert.equal(count(f.calls,'catalog'),1);assert.equal(count(f.calls,'calculate_batch'),0);assert.deepEqual(writes(f.calls),[]);
 assert.equal(p.run('canApply(get("2"),states["2"])'),false);
 // The worker's reply arrives: profiles are ready and the selected operations calculate.
 p.deliver('catalog',{ok:true,catalog:f.catalog});await p.advance(500);
 assert.equal(p.status(),'Calculating '+p.run('[...calculating].length')+' operation'+(p.run('calculating.size')===1?'':'s')+'…');
 assert.ok(count(f.calls,'calculate_batch')>=1);assert.equal(p.run('profileStatus()'),'ready');assert.equal(p.retry(),false);
 assert.ok(!p.phases().includes('Loading profiles'));
});

test('a bridge that is there at once: the reply may come as a message before the request resolves, or only in a snapshot',async()=>{
 // Message first, then the {started:true} answer; a duplicate message changes nothing.
 let p;const early=fusion({catalog:()=>{p.deliver('catalog',{ok:true,catalog:early.catalog});return {started:true}}});
 p=palette({adsk:early.adsk});await p.advance(0);
 assert.deepEqual(early.calls.slice(0,2),['workspace','catalog']);assert.equal(p.run('profileStatus()'),'ready');assert.equal(p.status(),READY);
 p.deliver('catalog',{ok:true,catalog:early.catalog});await p.advance(10000);
 assert.equal(count(early.calls,'catalog'),1);assert.equal(p.run('catalogSince'),0);
 // The pushed message is lost, but the native worker stored the catalogue, so the next poll carries it.
 const lost=fusion(),q=palette({adsk:lost.adsk});await q.advance(0);
 assert.equal(q.status(),'Loading cutting profiles…');
 lost.workspace.catalog=lost.catalog;await q.advance(2500);
 assert.equal(q.run('profileStatus()'),'ready');assert.equal(count(lost.calls,'catalog'),1);
 await q.advance(400);assert.ok(count(lost.calls,'calculate_batch')>=1);
});

test('a catalogue failure is shown with Retry, is not requested again by polls, and Retry recovers',async()=>{
 const f=fusion(),p=palette({adsk:f.adsk});await p.advance(0);
 p.deliver('catalog',{ok:false,error:'runtime.json is missing'});
 assert.equal(p.status(),'Cutting profiles didn’t load: runtime.json is missing');assert.equal(p.retry(),true);
 await p.advance(1000);assert.ok(p.phases().every(t=>t==='Profiles unavailable'),p.phases().join());assert.equal(p.run('profileProblem()'),'Cutting profiles didn’t load, so nothing is calculated. Use Retry profiles below.');
 assert.equal(p.run('states["2"].error'),'Cutting profiles didn’t load, so nothing is calculated. Use Retry profiles below.');
 await p.advance(30000);
 assert.equal(count(f.calls,'catalog'),1);assert.equal(count(f.calls,'calculate_batch'),0);assert.deepEqual(writes(f.calls),[]);
 // Polls do not replace the error with the ready message.
 assert.equal(p.status(),'Cutting profiles didn’t load: runtime.json is missing');
 p.click('retry-profiles');await p.advance(0);
 assert.equal(count(f.calls,'catalog'),2);assert.equal(p.retry(),false);assert.equal(p.status(),'Loading cutting profiles…');
 // A second click while the request is outstanding sends nothing.
 p.click('retry-profiles');await p.advance(0);assert.equal(count(f.calls,'catalog'),2);
 p.deliver('catalog',{ok:true,catalog:f.catalog});await p.advance(500);
 assert.equal(p.run('profileStatus()'),'ready');assert.ok(count(f.calls,'calculate_batch')>=1);
});

test('the native Read raising for catalog fails visibly instead of loading forever',async()=>{
 const f=fusion({catalog:()=>({error:'Expecting value: line 1 column 1 (char 0)'})}),p=palette({adsk:f.adsk});await p.advance(0);
 assert.equal(p.status(),'Cutting profiles didn’t load: Expecting value: line 1 column 1 (char 0)');assert.equal(p.retry(),true);
 assert.equal(p.run('profileStatus()'),'failed');
 // A rejected bridge promise is the same failure.
 const r=fusion({catalog:()=>{throw new Error('bridge rejected')}}),q=palette({adsk:r.adsk});await q.advance(0);
 assert.equal(q.status(),'Cutting profiles didn’t load: bridge rejected');
});

test('a request Fusion accepts but never answers ends in a visible failure, and a late success still recovers',async()=>{
 const f=fusion(),p=palette({adsk:f.adsk});await p.advance(0);
 await p.advance(57500);assert.equal(p.status(),'Loading cutting profiles…');
 await p.advance(5000);
 assert.equal(p.status(),'Cutting profiles didn’t load: No answer from the calculator within a minute.');assert.equal(p.retry(),true);
 assert.equal(count(f.calls,'catalog'),1);
 // The worker finally stored a catalogue: the next poll picks it up without Retry.
 f.workspace.catalog=f.catalog;await p.advance(2500);
 assert.equal(p.run('profileStatus()'),'ready');assert.equal(p.retry(),false);assert.equal(count(f.calls,'catalog'),1);
 // The ready message, or the calculation it starts, replaces the failure.
 assert.match(p.status(),/^(Calculations update automatically|Calculating \d+ operations?…)/);assert.ok(count(f.calls,'calculate_batch')>=1);
});

test('a bridge that never appears is reported after the wait and still recovers if it arrives',async()=>{
 const p=palette();await p.advance(12500);assert.equal(p.status(),'Reading Fusion…');
 // Machine before Fusion answers: no request and no stuck button.
 p.click('configure-machine');assert.equal(p.status(),'Machine configuration loads once Fusion answers.');assert.equal(p.$('configure-machine').disabled,false);
 await p.advance(5000);assert.equal(p.status(),'Fusion bridge unavailable.');
 const f=fusion();p.inject(f.adsk);await p.advance(2500);
 assert.deepEqual(f.calls,['workspace','catalog']);assert.equal(p.status(),'Loading cutting profiles…');
});

test('the first read never settling does not stop polling',async()=>{
 const f=fusion();let first=true;const adsk={fusionSendData(action,data){if(first&&action==='workspace'){first=false;f.calls.push('workspace (hung)');return new Promise(()=>{})}return f.adsk.fusionSendData(action,data)}};
 const p=palette({adsk});await p.advance(2500);
 assert.deepEqual(f.calls,['workspace (hung)','workspace','catalog']);assert.equal(p.status(),'Loading cutting profiles…');
});

test('Machine shares the outstanding request and retries a failed one; a reload failure keeps loaded profiles',async()=>{
 const f=fusion(),p=palette({adsk:f.adsk});await p.advance(0);
 p.click('configure-machine');assert.equal(count(f.calls,'catalog'),1);assert.equal(p.$('configure-machine').disabled,true);
 p.deliver('catalog',{ok:false,error:'worker crashed'});assert.equal(p.$('configure-machine').disabled,false);assert.equal(p.run('machinePending'),false);
 p.click('configure-machine');await p.advance(0);assert.equal(count(f.calls,'catalog'),2);
 p.deliver('catalog',{ok:true,catalog:f.catalog});assert.equal(p.run('profileStatus()'),'ready');assert.equal(p.status(),'Machine configuration loaded.');
 // A failed reload while profiles are ready reports the error and changes nothing else.
 p.run('preferences.profile="other"');p.click('configure-machine');await p.advance(0);assert.equal(count(f.calls,'catalog'),3);
 p.deliver('catalog',{ok:false,error:'worker crashed again'});
 assert.equal(p.status(),'worker crashed again');assert.equal(p.run('profileStatus()'),'ready');assert.equal(p.retry(),false);
});

test('writes are never retried: a failed apply is not sent again by polls, retries or catalogue recovery',async()=>{
 const f=fusion({apply_batch:()=>({error:'Document changed; refresh the operations'})}),p=palette({adsk:f.adsk});await p.advance(0);
 p.deliver('catalog',{ok:false,error:'first try failed'});p.click('retry-profiles');
 p.deliver('catalog',{ok:true,catalog:f.catalog});await p.advance(500);
 assert.deepEqual(writes(f.calls),[]);
 // The worker answers the batch the way the add-in does: results message, then snapshots carry them.
 const results=p.run('[...calculating].map(id=>{const c=get(id),s=states[id];return {id,revision:s.revision,payload:demoCalculate(c,validate(c,s))}})');
 assert.ok(results.some(r=>r.payload.ok),JSON.stringify(results.map(r=>r.payload.error)));
 for(const r of results.filter(r=>r.payload.ok)){const c=f.workspace.setups.flatMap(g=>g.operations).find(c=>String(c.operation.id)===r.id);Object.assign(c,{result:r.payload,result_revision:r.revision,can_apply:true})}
 p.deliver('batch_result',{ok:true,results});await p.advance(2500);
 const ready=p.run('W.selected(workspace,states).filter(c=>canApply(c,states[c.operation.id])).length');assert.ok(ready>=1);
 // One Apply, which Fusion refuses; nothing afterwards sends it again.
 await p.run('apply(W.selected(workspace,states).map(c=>String(c.operation.id)))');
 assert.equal(p.status(),'Document changed; refresh the operations');
 await p.advance(30000);p.click('retry-profiles');await p.advance(30000);
 assert.equal(count(f.calls,'apply_batch'),1);assert.deepEqual(writes(f.calls),['apply_batch']);
});

test('the demo loads its catalogue at once, shows the preview message, then calculates',async()=>{
 const p=palette({search:'?demo'});await p.advance(0);
 assert.equal(p.run('demo'),true);assert.equal(p.$('demo-banner').hidden,false);assert.equal(p.run('profileStatus()'),'ready');
 assert.equal(p.status(),'Interaction preview · no Fusion changes.');assert.equal(p.retry(),false);
 await p.advance(1000);assert.equal(p.status(),'Calculation complete. Review each recipe before Apply.');
 assert.ok(p.phases().includes('Ready'),p.phases().join());
});
