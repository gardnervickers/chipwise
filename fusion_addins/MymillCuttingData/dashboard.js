/* Original setup dashboard; calculations and writes are owned by the local bridge. */
const W=WorkspaceState,$=id=>document.getElementById(id),esc=s=>String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
let workspace={setups:[]},states={},setups={},preferences={material:'aluminum',profile:'mymill',machine_overrides:{},defaultLevel:50,regenerate:true,regenerate_v:2},catalog={materials:[],machines:[]},calculating=new Set(),attempts={},lastInputAt=0,dragging=false,renderPending=false,machineDraft=null,machinePending=false,busy=false,queue=new Set(),timer,signature='',demo=!window.adsk&&new URLSearchParams(location.search).has('demo');
let insertDraft=null,facingSaveBusy=false,layoutSignature='',toolPending={},toolSaveDraft=null;
let openDetailsId;
const drafts=new Map();
let units=localStorage.getItem('cutting-data-units')||'mm';
const scale=()=>units==='mm'?1:25.4,dim=x=>Number.isFinite(+x)?(+x/scale()).toFixed(units==='mm'?3:4).replace(/\.?0+$/,''):'—',feed=x=>Number.isFinite(+x)?(+x/scale()).toFixed(units==='mm'?1:2):'—';
const allOps=()=>workspace.setups.flatMap(s=>s.operations),view=()=>W.visible(workspace),ops=()=>view().setups.flatMap(s=>s.operations),get=id=>ops().find(c=>String(c.operation.id)===String(id)),group=id=>workspace.setups.find(s=>s.operations.some(c=>String(c.operation.id)===String(id)));
const storageKey=()=> 'cutting-data-dashboard-v1:'+workspace.document_id;
function persist(){if(workspace.document_id){localStorage.setItem(storageKey(),JSON.stringify({preferences,states,setups,tool_pending:toolPending}));saveJob()}}
function status(text){$('status').textContent=text;}
function loadDocument(d){drafts.clear();layoutSignature='';openDetailsId=undefined;attempts={};queue.clear();clearTimeout(timer);states={};setups={};toolPending={};try{const saved=JSON.parse(localStorage.getItem('cutting-data-dashboard-v1:'+d.document_id)||'null');if(saved){states=saved.states||{};setups=saved.setups||{};toolPending=saved.tool_pending||{};preferences={...preferences,...saved.preferences};if(preferences.regenerate_v!==2){preferences.regenerate=true;preferences.regenerate_v=2}}}catch(_){}signature='';}
function theme(){const value=workspace.theme;document.documentElement.classList.toggle('light',value==='light'||value==='classic'||(!value&&!matchMedia('(prefers-color-scheme: dark)').matches));document.documentElement.classList.toggle('dark-gray',value==='dark-gray')}
function fillSelect(element,rows,value,inherit){element.innerHTML=(inherit?'<option value="">Use shared setting</option>':'')+rows.map(r=>'<option value="'+esc(r.id)+'">'+esc(r.name)+'</option>').join('');if(!rows.some(r=>r.id===value)&&value)element.insertAdjacentHTML('beforeend','<option value="'+esc(value)+'">'+esc(value)+'</option>');element.value=value||'';}
function globals(){
 $('auto-generate').checked=!!preferences.regenerate;
 document.querySelectorAll('[data-unit]').forEach(b=>b.setAttribute('aria-pressed',b.dataset.unit===units));
 const machine=catalog.machines.find(m=>m.id===preferences.profile);$('configure-machine').textContent=machine?(machine.name||machine.id)+' · '+Math.round(machine.max_rpm)+' RPM':'Machine';
 document.querySelectorAll('.feed-unit').forEach(e=>e.textContent=units+'/min');
}
function materialFor(id){return W.setupMaterial(workspace,setups,id,preferences.material)}
// Every operation has its own intensity; a new one starts in the middle.
function setupLevel(){return preferences.defaultLevel}
// Intensity lives in the Fusion document: each operation carries its own as an attribute.
let intensityBusy=false,intensityTimer;
function syncIntensity(){
 // Take values changed in the document since last seen; returns operations whose level changed.
 if(intensityBusy)return [];
 const ids=new Set();
 for(const c of allOps()){
  const id=String(c.operation.id),s=states[id];if(!s||!c.supported)continue;
  const plan=W.intensitySync({level:s.aggressiveness,override:!!s.overrides?.aggressiveness,doc:c.intensity,seen:s.doc_intensity});
  s.doc_intensity=plan.seen;
  if(plan.adopt!==undefined&&(plan.adopt==null?W.setInput(s,'aggressiveness',setupLevel(),true):W.setInput(s,'aggressiveness',plan.adopt)))ids.add(id);
 }
 return [...ids];
}
function saveIntensity(delay=400){clearTimeout(intensityTimer);intensityTimer=setTimeout(writeIntensity,delay)}
async function writeIntensity(){
 if(intensityBusy||workspace.editing||!workspace.document_id)return;
 const rows={operations:[]};
 for(const c of allOps()){const id=String(c.operation.id),s=states[id];if(!s||!c.supported)continue;if(W.intensitySync({level:s.aggressiveness,override:!!s.overrides?.aggressiveness,doc:c.intensity,seen:s.doc_intensity}).write)rows.operations.push({id,value:s.overrides?.aggressiveness?s.aggressiveness:null})}
 if(!rows.operations.length)return;
 intensityBusy=true;let result=null;
 try{result=await bridge('save_intensity',{document_id:workspace.document_id,...rows})}catch(e){status('Intensity is kept in this palette but was not saved in the document: '+e.message)}
 intensityBusy=false;
 if(result?.workspace){
  // What was written is now what the document holds, so it is not read back as someone else's change.
  for(const row of rows.operations)if(states[row.id])states[row.id].doc_intensity=row.value;
  snapshot(result.workspace);
 }
}

// Bounds, modes and setup materials also live in the Fusion document, so a reopened or shared job keeps them.
let jobBusy=false,jobTimer;
function setupSettings(g){const st=setups[g.id],first=workspace.setups[0]?.id===g.id,material=st?.material||(first?preferences.material:'');return material?{material}:null}
function syncJob(){
 // Take settings changed in the document since last seen; returns operations to recalculate.
 if(jobBusy)return [];
 const ids=new Set(),before=new Map(allOps().map(c=>[String(c.operation.id),materialFor(group(c.operation.id)?.id)]));
 for(const g of workspace.setups){
  const st=setups[g.id]||(setups[g.id]={}),plan=W.docSync({local:setupSettings(g),doc:g.saved_settings,seen:st.doc_settings});st.doc_settings=plan.seen;
  if(plan.adopt!==undefined){if(plan.adopt?.material){st.material=plan.adopt.material;if(workspace.setups[0]?.id===g.id)preferences.material=st.material}else delete st.material}
 }
 for(const c of allOps()){const id=String(c.operation.id),material=materialFor(group(id)?.id);if(states[id]&&before.get(id)!==material){W.ensureFacingMaterial(c,states[id],material);ids.add(id)}}
 for(const c of allOps()){
  const id=String(c.operation.id),s=states[id];if(!s||!c.supported||hasDraft(id))continue;
  const plan=W.docSync({local:W.savedSettings(s),doc:c.saved_settings,seen:s.doc_settings});s.doc_settings=plan.seen;
  if(plan.adopt!==undefined&&W.adoptSettings(s,plan.adopt))ids.add(id);
 }
 return [...ids];
}
function saveJob(delay=600){clearTimeout(jobTimer);jobTimer=setTimeout(writeJob,delay)}
async function writeJob(){
 if(jobBusy||workspace.editing||!workspace.document_id)return;
 const documentId=workspace.document_id,rows={setups:[],operations:[]};
 for(const g of workspace.setups){const st=setups[g.id];if(!st)continue;const local=setupSettings(g);if(W.docSync({local,doc:g.saved_settings,seen:st.doc_settings}).write)rows.setups.push({id:g.id,value:local})}
 for(const c of allOps()){const id=String(c.operation.id),s=states[id];if(!s||!c.supported||hasDraft(id))continue;const local=W.savedSettings(s);if(W.docSync({local,doc:c.saved_settings,seen:s.doc_settings}).write)rows.operations.push({id,value:local})}
 if(!rows.setups.length&&!rows.operations.length)return;
 jobBusy=true;let result=null;
 try{result=await bridge('save_job_settings',{document_id:documentId,...rows})}catch(e){status('Settings are kept in this palette but were not saved in the document: '+e.message)}
 jobBusy=false;
 if(result?.workspace&&workspace.document_id===documentId){
  // What was written is now what the document holds, so it is not read back as someone else's change.
  for(const row of rows.setups)if(setups[row.id])setups[row.id].doc_settings=row.value;
  for(const row of rows.operations)if(states[row.id])states[row.id].doc_settings=row.value;
  snapshot(result.workspace);
 }
}

function snapshot(d){
 if(d.error){status(d.error);return}
 if(d.document_id!==workspace.document_id)loadDocument(d);
 workspace=d;busy=!!d.busy;if(d.catalog)catalog=d.catalog;theme();if(machinePending&&catalog.machines.some(m=>m.id===preferences.profile)){machinePending=false;$('configure-machine').disabled=false;openMachine()}
 for(const c of allOps()){const id=String(c.operation.id);states[id]=W.initial(c,states[id],setupLevel());W.ownIntensity(states[id],setupLevel());if(W.ensureFacingMaterial(c,states[id],materialFor(group(id)?.id))&&states[id].selected)queue.add(id);const s=states[id];if(s.applied&&s.applied_fingerprint!==c.fingerprint){
  // Feeds edited by hand after Apply: keep them out of the next Apply-all unless chosen again.
  const edit=W.fusionEdit(c,s);if(edit){s.fusion_edit=edit;if(!d.editing&&s.selected){s.selected=false;queue.delete(id)}}s.applied=null}}
 if(openDetailsId===undefined){
  const initial=ops().find(c=>states[c.operation.id].open)||ops().find(c=>W.isIndexableFace(c)&&!W.validFacingLimits(states[c.operation.id]));
  openDetailsId=initial?String(initial.operation.id):null;
  if(initial)states[openDetailsId].open=true;
 }
 const adopted=[...new Set([...syncIntensity(),...syncJob()])];if(adopted.length)change(adopted);saveIntensity();saveJob();
 queueAutomatic();
 $('document-name').textContent=d.document_name||'No CAM document';$('editor-warning').hidden=!d.editing;$('select-all').hidden=!!d.editing;
 const next=JSON.stringify([d.document_id,d.theme,d.editing,d.busy,ops().map(c=>[c.operation.id,c.editing,c.fingerprint,c.can_apply,c.result_revision,c.error,c.insert_metadata,c.facing_metadata,c.tool_values])]);
 if(next!==signature){signature=next;render()}
 if(!busy&&!d.editing&&allOps().some(c=>states[c.operation.id]?.facing_dirty))setTimeout(()=>flushFacingLimits(),800);
 footer();if(d.toolpath_generation&&!d.toolpath_generation.complete)status(`Generating toolpaths: ${d.toolpath_generation.completed}/${d.toolpath_generation.total}.`);if(!busy&&queue.size)schedule();
}
const sourceMetric=W.sourceMetric;
function delta(current,next){
 // Percent change from the value in Fusion, only for changes of 25% or more; old -> new already shows smaller moves.
 if(!W.changed(current,next))return '';const r=W.relativeChange(current,next);if(r==null||Math.abs(r)<.25)return '';
 return '<span class="delta big">'+(r>0?'+':'−')+Math.abs(Math.round(r*100))+'%</span>';
}
// Inputs show values at a readable precision; untouched fields keep the exact stored value.
function fieldText(raw,kind){const shown=raw==null?NaN:kind==='length'?raw/scale():+raw;if(!Number.isFinite(shown))return '';if(kind==='rpm')return String(Math.round(shown));const size=Math.abs(shown),places=(size>=100?1:size>=10?2:size>=1?3:4)+(kind==='length'&&units==='in'?1:0);return String(+shown.toFixed(places))}
function metrics(c,s,recalculating=false){
 // While a new calculation is pending (a slider drag, a queued run), keep showing the last result,
 // dimmed by the card, so values, chips and notes do not vanish and the list does not jump.
 const calculated=c.result?.ok&&(c.result_revision===s.revision||(recalculating&&s.applied!==s.revision));
 const v=calculated?W.metric(c):s.applied===s.revision?sourceMetric(c):[null,null,null,null];
 const was=calculated&&s.applied!==s.revision?sourceMetric(c):[null,null,null,null];
 const base=c.capabilities?.mode==='baseline';
 const p=calculated&&base?c.result.display.passes:base?(c.capabilities.passes||[]).map(p=>({label:p.title})):[];
 const f=calculated&&base?W.primary({feeds:c.result.display.feeds}):W.primary(c.capabilities||{});
 const feedUnit=base&&f?.unit==='mm/rev'?units+'/rev':units+'/min';
 const show=(x,i)=>x==null?'—':i===0?Math.round(x):i===1?feed(x):dim(x);
 const big=[[c.capabilities?.css?'RPM cap':'RPM',0],[c.operation.strategy==='drill'?'Plunge · '+feedUnit:'Feed · '+feedUnit,1]].map(([label,i])=>
  '<div class="output"><div class="value">'+(W.changed(was[i],v[i])?'<span class="from" title="Current value in Fusion">'+esc(show(was[i],i))+'</span><span class="arrow" aria-label="changes to">→</span>':'')+'<span class="number">'+show(v[i],i)+'</span>'+delta(was[i],v[i])+'</div><div class="caption">'+esc(label)+'</div></div>').join('');
 const chips=[];
 const notes=calculated?W.warningSummary(c.result.warnings):null;
 // Assumed helix and stickout have their own rows with an input; do not repeat them as notes.
 if(notes&&c.result.tool_values)notes.brief=notes.brief.filter(text=>!['Helix angle assumed.','Verify tool stickout.'].includes(text));
 // Further notes stay under Adjust › Calculation details; the card shows only the brief ones.
 const edit=s.fusion_edit,editText=edit?'Changed in Fusion after Apply: '+[edit.rpm?'RPM '+Math.round(edit.rpm[0])+' → '+Math.round(edit.rpm[1]):'',edit.feed?'feed '+feed(edit.feed[0])+' → '+feed(edit.feed[1]):''].filter(Boolean).join(', ')+'.'+(s.selected?' Apply will replace it.':' Left out of Apply; tick it to replace.'):'';
 const noteLine=(editText?'<div class="card-note fusion-edit">'+esc(editText)+'</div>':'')+(notes?.brief.length?'<div class="card-note">'+esc(notes.brief.join(' · '))+'</div>':'');
 const passLabel=i=>base?(p[i-2]?.label||''):i===2?(['bore','thread'].includes(c.operation.strategy)?'Pitch':'Stepdown'):(c.operation.strategy==='thread'?'Radial/pass':'WOC');
 for(const i of [2,3])if(v[i]!=null)chips.push('<span class="chip">'+esc(passLabel(i))+' <b>'+show(v[i],i)+'</b>'+(base?'':' '+units)+'</span>');
 const limit=calculated&&!base?W.limitSummary(c):null;
 // "Limited by" only when the constraint is (nearly) saturated; otherwise the cut is set by tool data and caps.
 if(limit)chips.push('<span class="chip limit'+(limit.percent>=99?' at':'')+'" title="The constraint closest to its limit">'+(limit.percent>=95?'Limited by':'Highest load:')+' <b>'+esc(limit.label)+'</b> '+limit.percent+'%</span>');
 const cycle=W.cycleEstimate(c),pending=calculated&&s.applied!==s.revision,done=W.appliedCycle(c,s);
 if(done)chips.push('<span class="chip" title="'+(done.stale?'Regenerate the toolpath to see its new machining time':'Fusion machining time after Apply')+'">'+(done.stale?'Cycle was <b>'+W.duration(done.before)+'</b> · regenerate ⟳':'Cycle <b>'+W.duration(done.now)+'</b> (was '+W.duration(done.before)+')')+'</span>');
 else if(cycle)chips.push('<span class="chip" title="Fusion machining time'+(cycle.stale?'; toolpath needs regenerating':'')+'">Cycle <b>'+W.duration(cycle.before)+'</b>'+(pending&&cycle.after!=null?' → ≈'+W.duration(cycle.after):'')+(cycle.stale?' ⟳':'')+'</span>');
 // Nothing calculated yet (tool data needed, waiting): no row of dashes; the status pill says why.
 const empty=v[0]==null&&v[1]==null;
 return '<div class="metrics"'+(empty&&!chips.length&&!noteLine?' hidden':'')+'>'+(empty?'':'<div class="outputs">'+big+'</div>')+(chips.length?'<div class="chips">'+chips.join('')+'</div>':'')+noteLine+'</div>';
}
// The default shows as the placeholder, so it must follow saved tool data as well as the first render.
function numericPlaceholder(s,key,kind,invalid){return fieldText(s.defaults?.[key],kind)||(invalid?'Required':'Auto')}
function numeric(id,label,value,key,kind='length',extra=''){
 const s=states[id],shown=v=>fieldText(v,kind);
 const fixed=(extra.match(/placeholder="([^"]*)"/)||[])[1],placeholder=fixed||numericPlaceholder(s,key,kind,W.invalidFields(get(id),s)[key]);
 extra=extra.replace(/placeholder="[^"]*"/,'');
 return '<label class="field"><span class="field-label">'+esc(label)+'</span><input aria-label="'+esc(label)+'" type="number" data-id="'+esc(id)+'" data-field="'+esc(key)+'" data-kind="'+kind+'" placeholder="'+esc(placeholder)+'"'+(fixed?' data-fixed-placeholder="true"':'')+' title="Leave empty to use the default" aria-invalid="'+!!W.invalidFields(get(id),s)[key]+'" value="'+esc(s.overrides?.[key]?shown(value):'')+'" min="0.000001" step="any" '+extra+'></label>'
}
function boundTitle(c,s,key){
 const basis=W.boundBasis(c,s,key),isDoc=['min_doc_mm','max_doc_mm'].includes(key),basisLabel=key==='max_woc_mm'?'diameter':isDoc&&W.isIndexableFace(c)?'tool axial limit':isDoc&&c.operation.strategy!=='bore'?'flute length':'source maximum';
 if(key==='max_woc_mm'&&W.finishOnlyContour(c))return 'Assumed incoming radial stock removed by this finishing cut, not outgoing Stock to Leave or measured stock. Enter '+units+' or a percentage of cutter diameter. Clear to restore the default.';
 return (key==='min_doc_mm'?'Minimum calculated stepdown; no fallback below this value. Fusion may use smaller final or even depth passes; enter ':'Maximum allowed; enter ')+units+' or a percentage of '+basisLabel+' ('+(basis==null?'not set':dim(basis)+' '+units)+'). Clear to restore default.';
}
function boundHint(c,s,key){const text=W.boundPlaceholder(c,s,key,scale(),units);return text==='Auto'&&W.invalidFields(c,s)[key]?'Required':text}
function bound(id,label,key){
 const c=get(id),s=states[id],percent=W.boundMode(s,key)==='percent';
 return '<div class="field"><span class="field-label">'+esc(label)+'</span><div class="unit-input"><input aria-label="'+esc(label)+'" type="text" inputmode="decimal" data-id="'+esc(id)+'" data-field="'+esc(key)+'" data-bound="true" title="'+esc(boundTitle(c,s,key))+'" aria-invalid="'+!!W.invalidFields(c,s)[key]+'" value="'+esc(W.boundInputText(c,s,key,scale()))+'" placeholder="'+esc(boundHint(c,s,key))+'" autocomplete="off" spellcheck="false"><button class="unit-toggle" type="button" data-action="bound-unit" data-id="'+esc(id)+'" data-key="'+esc(key)+'" title="Switch between '+units+' and % of '+(key==='max_woc_mm'?'diameter':'flute length')+'">'+(percent?'%':units)+'</button></div></div>';
}
const operationLabels={adaptive2d:'2D adaptive',adaptive:'3D adaptive',face:'Facing',contour2d:'2D contour',bore:'Bore',drill:'Drilling',thread:'Thread milling'};
function operationLabel(c){if(W.isTapping(c))return 'Tapping';return operationLabels[c.operation.strategy]||W.strategyLabel(c.operation.strategy)||'Operation'}
function hasDraft(id){return [...drafts.values()].some(d=>d.id===String(id))}
function writeInput(s,input){
 if(input.kind==='choice')return W.setInput(s,input.field,input.field==='radial_chip_thinning'?(input.text==='auto'?null:input.text==='engine'):input.text,input.field==='calculation_mode'?input.text==='default':input.field==='adaptive_radial_policy'?input.text==='depth_first':input.text==='auto');
 if(input.bound)return W.setBoundText(get(input.id),s,input.field,input.text,scale(),W.boundMode(s,input.field));
 if(input.text.trim()==='')return W.setInput(s,input.field,null,true);  // empty restores the default
 let value=Number(input.text);
 if(input.kind==='length')value*=scale();
 return W.setInput(s,input.field,value,input.text==='');
}
function draftState(c,s){
 if(!hasDraft(c.operation.id))return s;
 const copy={...s,baseline:{...s.baseline},pass_values:{...s.pass_values},defaults:{...s.defaults},overrides:{...s.overrides},bound_modes:{...s.bound_modes},bound_invalid_text:{...s.bound_invalid_text}};
 for(const d of drafts.values())if(d.id===String(c.operation.id)){
  if(d.bound)W.setBoundText(c,copy,d.field,d.text,scale(),W.boundMode(copy,d.field));else writeInput(copy,d);
 }
 return copy;
}
function invalidFields(c,s){return W.invalidFields(c,draftState(c,s))}
function canApply(c,s){return !!c&&W.ready(c,s)&&!hasDraft(c.operation.id)&&!Object.keys(invalidFields(c,s)).length}
function phase(c,s){
 const id=String(c.operation.id),bad=Object.keys(invalidFields(c,s)).length;
 if(hasDraft(id))return {kind:'pending',text:'Editing inputs'};
 if(calculating.has(id))return {kind:'pending',text:'Calculating',spinner:true};
 if(queue.has(id))return {kind:'pending',text:dragging?'Adjusting':'Queued',spinner:true};
 if(!c.supported)return {kind:'error',text:'Unavailable'};
 if(bad)return {kind:'error',text:W.isIndexableFace(c)&&!W.validFacingLimits(draftState(c,s))?'Tool data needed':'Check inputs'};
 if(!c.error&&W.missingToolValues(c,s))return {kind:'error',text:'Tool data needed'};
 if(s.error||c.error)return {kind:'error',text:'Calculation failed'};
 if(s.applied===s.revision)return {kind:'applied',text:workspace.editing?'In open editor':'Applied'};
 if(c.result?.ok&&c.result_revision===s.revision)return {kind:'ready',text:'Ready'};
 return {kind:'idle',text:'Waiting'};
}
function phaseHtml(c,s){const p=phase(c,s);return '<span class="phase '+p.kind+'" title="'+esc(p.text)+'">'+(p.spinner?'<span class="spinner" aria-hidden="true"></span>':'<span class="dot" aria-hidden="true"></span>')+esc(p.text)+'</span>'}
// A card needs attention when it is blocked, carries a non-routine warning, or would change RPM or feed by 25% or more.
function needsAttention(c,s){
 if(!c.supported)return false;
 if(phase(c,s).kind==='error'||s.fusion_edit)return true;
 const calculated=c.result?.ok&&c.result_revision===s.revision;if(!calculated||s.applied===s.revision)return false;
 // Routine assumptions and informational engine notes appear on many cards, so they do not count here.
 if(W.warningSummary(c.result.warnings).issues.length)return true;
 const next=W.metric(c),now=sourceMetric(c);
 return [0,1].some(i=>{const r=W.relativeChange(now[i],next[i]);return r!=null&&Math.abs(r)>=.25});
}
const modeLabels={default:'From toolpath',roughing:'Roughing',finishing:'Finishing',hsm:'HSM'};
// A saved value the palette does not offer stays visible (and refused by validation) instead of showing as another choice.
function unknownChoice(value){const text=String(value??'');return '<option value="'+esc(text)+'" selected disabled>Unrecognized saved value: '+esc(text||'(empty)')+'</option>'}
function showChoice(select,value){const text=String(value??'');if(![...select.options].some(o=>o.value===text))select.insertAdjacentHTML('afterbegin',unknownChoice(text));return text}
function choice(id,label,key,value,rows){
 return '<div class="row mode-control"><label for="'+key+'-'+id+'">'+esc(label)+'</label><select id="'+key+'-'+id+'" aria-label="'+esc(label)+' for '+esc(get(id).operation.name)+'" data-id="'+id+'" data-field="'+key+'" data-kind="choice">'+(rows.some(([v])=>v===value)?'':unknownChoice(value))+rows.map(([v,text])=>'<option value="'+v+'" '+(v===value?'selected':'')+'>'+esc(text)+'</option>').join('')+'</select></div>';
}
function modeControl(c,s){
 const modes=W.modeCapabilities(c).supported_modes;
 const cutting=modes.length>1?choice(String(c.operation.id),'Cutting mode','calculation_mode',s.calculation_mode,modes.map(mode=>[mode,modeLabels[mode]||mode])):'';
 const radial=W.modeledAdaptive(c)?choice(String(c.operation.id),'Engagement','adaptive_radial_policy',s.adaptive_radial_policy,[['depth_first','Prefer deeper cuts'],['preserve','Keep current engagement']]):'';
 return cutting+radial;
}
function detailControls(c,s){
 const id=String(c.operation.id),cap=c.capabilities||{},strategy=c.operation.strategy;let html='';
 const section=(title,body,note='')=>body||note?'<section class="group"><h3>'+esc(title)+'</h3>'+body+(note?'<p class="hint">'+note+'</p>':'')+'</section>':'';
 if(cap.mode==='baseline'){
  let body='';
  if(cap.speed)body+=numeric(id,cap.css?'RPM cap':'Starting RPM',s.baseline[cap.speed.name],'baseline:'+cap.speed.name,'rpm');
  if(!cap.synchronized)for(const p of cap.feeds||[])if(!(W.supportsPlunge(c)&&p.name==='tool_feedPlunge'))body+=numeric(id,p.title+' · '+(p.unit==='mm/rev'?units+'/rev':units+'/min'),s.baseline[p.name],'baseline:'+p.name,'length','min="0"');
  if(cap.passes?.length)body+=cap.passes.map(p=>bound(id,p.title,'pass_values:'+p.name)).join('');
  html+=section('Starting values','<div class="fields">'+body+'</div>','This operation type has no load model, so its existing feeds are scaled within machine limits.');
 }else{
  html+=section('Cutting',modeControl(c,s)+(W.modeCapabilities(c).radial_chip_thinning_supported?choice(id,'Chip thinning','radial_chip_thinning',s.radial_chip_thinning==null?'auto':s.radial_chip_thinning?'engine':'off',[['auto','From cutting mode'],['engine','Calculated here'],['off','Handled in CAM']]):''));
  const opDoc=c.parameters?.maximumStepdown?.mm,opWoc=c.parameters?.optimalLoad?.mm,fromOperation=['adaptive','adaptive2d'].includes(strategy)&&opDoc>0&&opWoc>0;
  let caps='';const tapping=W.isTapping(c);
  if(!['drill','thread'].includes(strategy))caps+=bound(id,strategy==='bore'?'Min helix pitch':'Min stepdown','min_doc_mm')+bound(id,strategy==='bore'?'Max helix pitch':'Max stepdown','max_doc_mm');
  if(!['bore','drill','thread'].includes(strategy))caps+=bound(id,W.finishOnlyContour(c)?'Finish allowance':'Max WOC','max_woc_mm');
  if(strategy==='face'&&!W.isIndexableFace(c))caps+=numeric(id,'Max feed/tooth · '+units,s.face_feed_per_tooth_mm,'face_feed_per_tooth_mm');
  if(strategy==='drill'&&!tapping){caps+=numeric(id,'Max feed/rev · '+units,s.drill_feed_per_rev_mm,'drill_feed_per_rev_mm');caps+=numeric(id,'Hole depth · '+units,s.hole_depth_mm,'hole_depth_mm','length','placeholder="Not set"');if(W.isTwistDrill(c))caps+=numeric(id,'Pilot hole · '+units,s.pilot_diameter_mm,'pilot_diameter_mm','length','placeholder="None"')}
  html+=section('Limits',caps?'<div class="fields">'+caps+'</div>':'',
   fromOperation||W.modeledAdaptive(c)?'Targets Max stepdown. Prefer deeper cuts may reduce Fusion’s nominal optimal load; the calculation includes its allowed peak-load deviation. With Keep current engagement, radial controls are preserved.'
   :W.finishOnlyContour(c)?'Finish allowance is assumed incoming radial stock remaining for this cut, not outgoing Stock to Leave or a measurement. The calculation prefers deeper stepdowns at this allowance.'
   :tapping?'Feed follows the tap pitch; only spindle speed is calculated and written.':strategy==='thread'?'Pitch and thread diameter come from the operation; radial passes are added when one pass is too heavy.':strategy==='drill'?'Holes 3×D and deeper reduce speed and feed.'+(W.isTwistDrill(c)?' A pilot hole lowers the torque this drill needs.':''):'');
  if(W.isIndexableFace(c)){
   html+='<section class="group tool-limits"><h3>Tool cutting limits <span class="tool-save" data-tool-save="'+id+'"></span></h3><div class="fields">'+
    numeric(id,'Axial depth · '+units,s.face_max_axial_doc_mm,'face_max_axial_doc_mm')+
    numeric(id,'Chipload min · '+units+'/tooth',s.face_chipload_min_mm,'face_chipload_min_mm')+
    numeric(id,'Chipload max · '+units+'/tooth',s.face_chipload_max_mm,'face_chipload_max_mm')+'</div><div class="facing-help" data-facing-help="'+id+'"></div><p class="hint">Saved on this tool for the setup material. Indexable face mills have no built-in defaults; use the insert maker’s data.</p></section>';
  }
  if(['face','drill','thread'].includes(strategy)){
   html+=section('Speed','<div class="fields">'+numeric(id,'Maximum RPM',s.rpm_cap,'rpm_cap','rpm','placeholder="Machine limit"')+'</div>'+
    '<details class="advanced" data-advanced="'+id+'" '+(s.advanced_open?'open':'')+'><summary>Surface speed <span data-speed-active="'+id+'"></span></summary><div class="fields">'+
    numeric(id,'Min · m/min',s.surface_speed_min_m_min,'surface_speed_min_m_min','scalar','placeholder="Automatic"')+
    numeric(id,'Max · m/min',s.surface_speed_max_m_min,'surface_speed_max_m_min','scalar','placeholder="Automatic"')+'</div></details>');
  }
 }
 if(W.supportsPlunge(c))html+=section('Entry','<div class="fields">'+numeric(id,'Plunge feed · '+units+'/min',s.plunge_feed_mm_min,'plunge_feed_mm_min')+'</div>','Auto uses cutting feed for finishing with an assumed clear entry; other entries use the plunge estimate. Ramp feed is separate.');
 html+='<section class="group"><h3>Details</h3><div class="tool-description" data-tool-description="'+id+'"></div><div class="diagnostics" data-diagnostics="'+id+'"></div></section>';
 html+='<div class="detail-actions"><button class="quiet" data-action="calculate" data-id="'+id+'" hidden>Retry calculation</button><button class="quiet" data-action="reset" data-id="'+id+'">Reset this operation</button>'+(W.isIndexableFace(c)?'<button class="quiet" data-action="insert" data-id="'+id+'">Insert information</button>':'')+'</div>';
 return html;
}
function intensityRow(c,s){
 // Per-operation intensity, on the card itself; what it moves is in the label's tooltip.
 const id=String(c.operation.id),hint=W.intensityHint(c)+' New operations start at 50%. Saved in the Fusion document.';
 return '<div class="card-intensity" title="'+esc(hint)+'"><label for="level-'+id+'">Intensity</label><div class="slider"><input id="level-'+id+'" aria-label="Intensity for '+esc(c.operation.name)+'" type="range" data-id="'+id+'" data-field="aggressiveness" min="0" max="100" value="'+s.aggressiveness+'" '+(!c.supported?'disabled':'')+'><output data-level="'+id+'">'+s.aggressiveness+'%</output></div></div>';
}
function card(c){
 const id=String(c.operation.id),s=states[id],g=c.tool?.geometry||{},factor=c.tool?.unit==='inches'?25.4:1;
 const tool=[c.tool?.['post-process']?.number?'T'+c.tool['post-process'].number:null,Number.isFinite(g.DC*factor)?dim(g.DC*factor)+' '+units:null,g.NOF?g.NOF+'-flute':null,operationLabel(c)].filter(Boolean).join(' · ');
 return '<article class="card" data-card="'+id+'"><div class="card-head"><input aria-label="Include '+esc(c.operation.name)+'" type="checkbox" '+(workspace.editing?'hidden':'')+' data-action="select" data-id="'+id+'" '+(s.selected?'checked':'')+' '+(!c.supported?'disabled':'')+'>'+
 '<div class="title"><div class="opname" title="'+esc(c.operation.name)+'">'+esc(c.operation.name)+'</div><div class="opmeta">'+esc(tool)+'</div></div><div data-phase="'+id+'" role="status"></div></div>'+
 metrics(c,s,phase(c,s).kind==='pending')+intensityRow(c,s)+'<div class="tool-values" data-tool-values="'+id+'"></div><div class="notice error" data-error="'+id+'" role="alert" hidden></div>'+
 '<div class="card-actions"><button class="details-button" data-action="details" data-id="'+id+'" aria-expanded="'+!!s.open+'" aria-label="Adjust '+esc(c.operation.name)+'">Adjust</button><span data-cycle="'+id+'"></span><button class="apply-one" data-action="apply" data-id="'+id+'" disabled>Apply</button></div>'+
 '<div class="op-details" data-detail="'+id+'" '+(!s.open?'hidden':'')+'>'+detailControls(c,s)+'</div></article>';
}
function diagnostics(c,s){
 const r=c.result?.ok&&c.result_revision===s.revision?c.result:null;
 if(!r)return '';
 let html='';
 if(r.result){
  const cut=r.result,preset=r.preset||{};
  html+='<div class="extra-metrics">'+[
   [Number.isFinite(cut.surface_speed_m_min)?cut.surface_speed_m_min.toFixed(1):'—','Vc · m/min'],
   [Number.isFinite(cut.chipload_mm)?dim(cut.chipload_mm):'—',units+(c.operation.strategy==='drill'?'/rev':'/tooth')],
   ...(c.operation_context?.ramp?.enabled===true?[[Number.isFinite(preset.ramp_feedrate_mm_min)?feed(preset.ramp_feedrate_mm_min):'—','Ramp · '+units+'/min']]:[]),
   ...(c.operation_context?.ramp?.enabled===true&&r.ramp_feed?.status==='estimated'&&Number.isFinite(r.ramp_feed.axial_feed_mm_min)?[[feed(r.ramp_feed.axial_feed_mm_min),(r.ramp_feed.axial_feed_is_upper_bound?'Ramp Z ceiling':'Ramp Z feed')+' · '+units+'/min']]:[]),
   [Number.isFinite(preset.plunge_feedrate_mm_min)?feed(preset.plunge_feedrate_mm_min):'—','Plunge · '+units+'/min'],
   [Number.isFinite(cut.power_kw)?cut.power_kw.toFixed(3):'—','Est. kW'],
   ...(c.operation.strategy==='drill'?(Number.isFinite(cut.thrust_force_n)?[[Math.round(cut.thrust_force_n),'Thrust · N']]:[]):[
    [Number.isFinite(cut.peak_cutting_force_n)?Math.round(cut.peak_cutting_force_n):'—','Peak force · N'],
    [Number.isFinite(cut.deflection_mm)?dim(cut.deflection_mm):'—','Deflection · '+units]])
  ].map(([value,label])=>'<div><strong>'+value+'</strong><span>'+label+'</span></div>').join('')+'</div>';
  const usage=W.constraintUsage(c);
  if(usage.length)html+='<div class="usage" aria-label="Share of each limit used">'+usage.map(u=>'<div class="usage-row'+(u.percent>=99?' at':'')+'"><span>'+esc(u.label)+'</span><span class="usage-bar"><span style="width:'+Math.min(100,u.percent)+'%"></span></span><span>'+u.percent+'%</span></div>').join('')+'</div>';
 }
 const facing=r.facing_selection;
 if(facing){
  const depth=facing.selected_mm,total=facing.total_depth_mm,levels=Number.isFinite(total)&&total>0&&Number.isFinite(depth)&&depth>0?Math.max(1,Math.ceil(total/depth-1e-9)):null;
  const parts=[levels?levels+' estimated depth '+(levels===1?'pass':'passes'):null,Number.isFinite(facing.estimated_time_s)?'modeled traverse time '+W.duration(facing.estimated_time_s):'traverse-time estimate unavailable'].filter(Boolean);
  html+='<p class="hint">Facing plan: '+esc(parts.join(' · '))+'.'+(Number.isFinite(facing.estimated_time_s)?' Rectangular travel estimate; Fusion’s generated path may differ.':'')+'</p>';
 }
 const circular=r.circular_feed;
 if(circular?.status==='converted'&&Number.isFinite(circular.contour_feed_mm_min)&&Number.isFinite(circular.tool_center_feed_mm_min)){
  const diameter=circular.controlling_contour_diameter_mm??circular.contour_diameter_mm;
  html+='<p class="hint">'+(Number.isFinite(diameter)?'Internal circle Ø'+esc(dim(diameter))+' '+units+': ':'Circular feed: ')+esc(feed(circular.contour_feed_mm_min))+' '+units+'/min peripheral reference → '+esc(feed(circular.tool_center_feed_mm_min))+' '+units+'/min tool center, applied as Feed.</p>';
 }else if(circular)html+='<p class="hint">Internal-circle feed conversion not shown (status: '+esc(circular.status||'missing')+').</p>';
 const adaptive=r.adaptive_engagement;
 if(adaptive?.radial_controls==='optimize'&&Number.isFinite(adaptive.nominal_woc_mm)&&Number.isFinite(adaptive.modeled_peak_woc_mm))html+='<p class="hint">Adaptive plan: '+esc(dim(adaptive.nominal_woc_mm))+' '+units+' nominal engagement · '+esc(dim(adaptive.modeled_peak_woc_mm))+' '+units+' peak. Engagement may be reduced to reach a deeper cut.</p>';
 const notes=W.warningSummary(r.warnings),provenance=r.facing_limits?.source,mode=r.calculation_mode;
 if(c.operation_context?.ramp?.enabled===true&&r.ramp_feed?.status==='estimated'){const angle=r.ramp_feed.nominal_ramp_angle_deg??c.operation_context.ramp.angle_deg;if(Number.isFinite(angle))html+='<p class="hint">Helical entry is configured at '+esc(angle)+'°. The axial rate is a configured-geometry estimate; angle and helix diameter also affect entry time.</p>'}
 if(notes.details.length||provenance||mode||r.mode==='baseline')html+='<details class="assumptions"><summary>Calculation details</summary><ul>'+(provenance?'<li>Tool limits: '+esc(provenance)+'</li>':'')+(r.speed_resolution?'<li>Cutting-speed data: '+esc(r.speed_resolution.source.replaceAll('_',' '))+'</li>':'')+(mode?'<li>Cutting mode: '+esc(modeLabels[mode.requested]||mode.requested)+'. Radial chip thinning: '+(mode.radial_chip_thinning_enabled?'enabled':'disabled')+'. Uses declared engagement; finish quality and transient engagement are not predicted.</li>':'')+(r.mode==='baseline'?'<li>Existing-data tuning: no material-specific load prediction.</li>':'')+notes.details.map(note=>'<li>'+esc(note)+'</li>').join('')+'</ul></details>';
 return html;
}
function setHtml(el,html){if(el&&el.innerHTML!==html)el.innerHTML=html}
function updateCards(){
 for(const c of ops()){
  const id=String(c.operation.id),s=states[id],article=document.querySelector('[data-card="'+id+'"]');if(!article)continue;
  const invalid=invalidFields(c,s),p=phase(c,s);
  article.classList.toggle('calculating',p.kind==='pending');article.classList.toggle('error',p.kind==='error');article.classList.toggle('editing',!!c.editing);article.classList.toggle('excluded',!workspace.editing&&!s.selected);article.classList.toggle('open',!!s.open);
  // The filter is not re-applied while a card recalculates; it settles once the new result arrives.
  const filtering=!!preferences.attention_only&&!workspace.editing&&!s.open;
  if(!filtering)article.hidden=false;else if(p.kind!=='pending')article.hidden=!needsAttention(c,s);
  setHtml(article.querySelector('[data-phase]'),phaseHtml(c,s));

  const fresh=document.createElement('div');fresh.innerHTML=metrics(c,s,p.kind==='pending');const metric=article.querySelector('.metrics');if(metric.innerHTML!==fresh.firstElementChild.innerHTML)metric.innerHTML=fresh.firstElementChild.innerHTML;metric.hidden=fresh.firstElementChild.hidden;
  // While fields are invalid the status pill already says so; a stale validation error would repeat it.
  const values=article.querySelector('[data-tool-values]');if(!(values.contains(document.activeElement)&&document.activeElement.matches('input,select')))setHtml(values,toolValuesHtml(c,s));
  // The tool-data rows already name what is missing; a repeated error line would only restate them.
  const error=article.querySelector('[data-error]');error.textContent=((Object.keys(invalid).length||W.missingToolValues(c,s))&&!c.error?'':s.error)||c.error||(!c.supported?c.capabilities?.reason:'')||'';error.hidden=!error.textContent;
  const retry=article.querySelector('[data-action="calculate"]');retry.hidden=p.text!=='Calculation failed'||!c.supported;retry.disabled=busy;
  const detail=article.querySelector('[data-detail]');detail.hidden=!s.open;const toggle=article.querySelector('[data-action="details"]');toggle.textContent=s.open?'Done':'Adjust';toggle.classList.toggle('open',!!s.open);toggle.setAttribute('aria-expanded',!!s.open);
  const selected=article.querySelector('[data-action="select"]');selected.checked=!!s.selected;
  const level=article.querySelector('[data-level]');if(level){level.textContent=s.aggressiveness+'%';level.classList.toggle('is-default',!s.overrides?.aggressiveness)}
  article.querySelectorAll('[data-field]').forEach(input=>{
   const key=input.dataset.field;input.setAttribute('aria-invalid',!!invalid[key]);input.classList.toggle('is-default',!s.overrides?.[key]);
   if(document.activeElement===input||drafts.has(id+':'+key))return;
   let value;if(input.dataset.kind==='choice')value=showChoice(input,key==='radial_chip_thinning'?(s[key]==null?'auto':s[key]?'engine':'off'):s[key]);
   else if(input.type==='range')value=String(s[key]);
   else if(input.dataset.bound){value=W.boundInputText(c,s,key,scale());const placeholder=boundHint(c,s,key);if(input.placeholder!==placeholder)input.placeholder=placeholder;const unit=input.parentElement?.querySelector('.unit-toggle');if(unit){const label=W.boundMode(s,key)==='percent'?'%':units;if(unit.textContent!==label)unit.textContent=label}}
   else {const parts=key.split(':'),raw=parts.length===2?s[parts[0]][parts[1]]:s[key];value=!s.overrides?.[key]?'':fieldText(raw,input.dataset.kind);if(!input.dataset.fixedPlaceholder){const placeholder=numericPlaceholder(s,key,input.dataset.kind,invalid[key]);if(input.placeholder!==placeholder)input.placeholder=placeholder}}
   if(input.value!==value)input.value=value;
   if(input.dataset.bound)input.title=boundTitle(c,s,key);
  });
  const help=article.querySelector('[data-facing-help]');
  if(help){
   const insert=c.insert_metadata?.insert||{},name=m=>catalog.materials.find(x=>x.id===m)?.name||m;
   const copies=W.facingSources(c,s).map(({material,saved})=>'<button class="quiet copy-facing" type="button" data-action="copy-facing" data-id="'+id+'" data-material="'+esc(material)+'" title="Chipload '+esc(dim(saved.chipload_mm.minimum))+'–'+esc(dim(saved.chipload_mm.maximum))+' '+units+', axial '+esc(dim(saved.max_axial_doc_mm))+' '+units+'">Copy from '+esc(name(material))+'</button>').join('');
   const edge=Number.isFinite(insert.cutting_edge_length_mm)?'<span class="hint">Insert cutting edge: '+esc(dim(insert.cutting_edge_length_mm))+' '+units+(insert.manufacturer||insert.part_number?' ('+esc([insert.manufacturer,insert.part_number].filter(Boolean).join(' '))+')':'')+'</span>':'';
   setHtml(help,copies+edge);
  }
  const save=article.querySelector('[data-tool-save]');if(save)save.textContent=s.facing_dirty?(workspace.editing?'Saves after editor closes':'Saving…'):W.validFacingLimits(s)?'Saved':'';
  const active=article.querySelector('[data-speed-active]');if(active)active.textContent=s.surface_speed_min_m_min!=null||s.surface_speed_max_m_min!=null?'Override active':'';
  const advanced=article.querySelector('[data-advanced]');if(advanced&&(invalid.surface_speed_min_m_min||invalid.surface_speed_max_m_min))advanced.open=true;
  const g=c.tool?.geometry||{},factor=c.tool?.unit==='inches'?25.4:1;
  setHtml(article.querySelector('[data-tool-description]'),esc(c.tool?.description||'')+'<span>Flutes '+dim(g.LCF*factor)+' '+units+' · Reach '+dim(g.LB*factor)+' '+units+'</span>');
  const d=article.querySelector('[data-diagnostics]'),key=JSON.stringify([c.result_revision,s.revision,!!c.result]);if(d.dataset.key!==key){d.dataset.key=key;setHtml(d,diagnostics(c,s))}
 }
 for(const setup of view().setups){
  const section=document.querySelector('[data-setup-section="'+setup.id+'"]');
  if(section){const collapsed=!!setups[setup.id]?.collapsed&&!workspace.editing;section.classList.toggle('collapsed',collapsed);const b=section.querySelector('[data-action="collapse-setup"]');b.setAttribute('aria-expanded',!collapsed);b.setAttribute('aria-label',(collapsed?'Expand ':'Collapse ')+setup.name);
   section.hidden=!!preferences.attention_only&&!workspace.editing&&[...section.querySelectorAll('.card')].every(card=>card.hidden)}
 }
 for(const setup of view().setups){const total=setup.operations.map(W.cycleEstimate).filter(Boolean);setHtml(document.querySelector('[data-setup-cycle="'+setup.id+'"]'),total.length?' · cycle '+W.duration(total.reduce((a,t)=>a+t.before,0)):'');
 }
 for(const setup of view().setups){const el=document.querySelector('select[data-setup="'+setup.id+'"]');if(el){const index=workspace.setups.findIndex(g=>g.id===setup.id),value=setups[setup.id]?.material||(index===0?preferences.material:'');if(el.value!==value)el.value=value;el.setAttribute('aria-invalid',!materialFor(setup.id));el.classList.toggle('is-default',!value)}}
}
function normalizeDetails(){
 // Keep the user's current card when background validation also requests details.
 const chosen=openDetailsId&&states[openDetailsId]?.open?openDetailsId:Object.keys(states).find(id=>states[id].open);
 for(const [id,s] of Object.entries(states))s.open=id===chosen;
 openDetailsId=chosen||null;
}
function toggleDetails(id,open=!states[id]?.open){
 if(!states[id])return;
 const article=document.querySelector('[data-card="'+id+'"]'),top=article?.getBoundingClientRect().top;
 for(const [key,s] of Object.entries(states))s.open=key===String(id)&&open;
 openDetailsId=open?String(id):null;
 persist();render();
 // Measure after layout (including browser scroll anchoring), then compensate
 // for the space removed by another card. Preserve the card the user clicked.
 if(article?.isConnected&&Number.isFinite(top)){
  const shift=article.getBoundingClientRect().top-top;
  if(Math.abs(shift)>.5)window.scrollBy({top:shift,left:0,behavior:'instant'});
 }
}
function render(){
 normalizeDetails();
 const visible=view(),next=JSON.stringify([workspace.document_id,workspace.editing,units,catalog.materials.map(m=>m.id),visible.setups.map(g=>[g.id,g.name,g.operations.map(c=>[c.operation.id,c.operation.name,states[c.operation.id].identity,W.modeCapabilities(c),W.finishOnlyContour(c)])])]);
 if(next!==layoutSignature){
  layoutSignature=next;let html='';
  for(const setup of visible.setups){
   const index=workspace.setups.findIndex(g=>g.id===setup.id),chosen=setups[setup.id]?.material||(index===0?preferences.material:'');
   const opsLabel=setup.operations.length+' operation'+(setup.operations.length===1?'':'s');
   html+='<section class="setup" data-setup-section="'+esc(setup.id)+'"><div class="setup-head"><button class="collapse" type="button" data-action="collapse-setup" data-setup="'+esc(setup.id)+'" aria-label="Collapse '+esc(setup.name)+'" aria-expanded="true"></button><h2 class="setup-title">'+esc(setup.name)+'</h2><span class="sub">'+opsLabel+'<span data-setup-cycle="'+esc(setup.id)+'"></span></span></div>'+
    '<div class="setup-controls"><label class="field"><span class="field-label">Material</span><select id="material-'+esc(setup.id)+'" aria-label="Material for '+esc(setup.name)+'" data-setup="'+esc(setup.id)+'" data-setup-field="material">'+(index>0?'<option value="">Same as previous setup</option>':'<option value="">Choose material</option>')+options(catalog.materials.length?catalog.materials:[{id:'aluminum',name:'Aluminum'}],chosen,false)+'</select></label>'+
    '</div>'+
    setup.operations.map(card).join('')+'</section>';
  }
  $('operations').innerHTML=html||'<div class="empty"><h2>Select a toolpath</h2><p class="sub">Open a Manufacture document to see its operations.</p></div>';
 }
 renderPending=false;updateCards();footer();
}
function queueAutomatic(){
 for(const c of ops()){
  const id=String(c.operation.id),s=states[id];if(!c.supported||(!workspace.editing&&!s.selected)||hasDraft(id)||!materialFor(group(id)?.id)||Object.keys(W.invalidFields(c,s)).length)continue;
  if(W.needsCalculation(c,s)&&attempts[id]!==W.attemptKey(c,s)&&!calculating.has(id))queue.add(id);
 }
}

function options(rows,value,inherit){return (inherit?'<option value="">Use shared setting</option>':'')+rows.map(r=>'<option value="'+esc(r.id)+'" '+(r.id===value?'selected':'')+'>'+esc(r.name)+'</option>').join('')}
function footer(){
 const selected=W.selected(workspace,states),ready=selected.filter(c=>canApply(c,states[c.operation.id]));
 $('selection-count').textContent=workspace.editing?'Editing one toolpath':W.selectionSummary(workspace,states,canApply).text;
 $('apply-selected').disabled=busy||!ready.length;
 $('apply-selected').textContent=workspace.editing?'Apply to open toolpath':'Apply feeds & speeds'+(ready.length?' ('+ready.length+')':'');
 $('reset-selected').disabled=busy||!selected.length;const selectable=ops().filter(c=>c.supported).length;$('select-all').hidden=!!workspace.editing;$('select-all').disabled=!selectable;$('select-all').textContent=selectable&&selected.length===selectable?'Deselect all':'Select all';
 $('calculate-selected').disabled=busy||!selected.length;
 const attention=ops().filter(c=>needsAttention(c,states[c.operation.id])).length;
 $('attention-filter').textContent='Needs attention'+(attention?' ('+attention+')':'');$('attention-filter').setAttribute('aria-pressed',!!preferences.attention_only);$('compact-toggle').setAttribute('aria-pressed',!!preferences.compact);
 $('operations').classList.toggle('compact',!!preferences.compact&&!workspace.editing);$('view-bar').hidden=!!workspace.editing;
 for(const b of document.querySelectorAll('[data-action="apply"]'))b.disabled=busy||!canApply(get(b.dataset.id),states[b.dataset.id]);
}
function change(ids){
 lastInputAt=Date.now();for(const id of ids){const s=states[id];s.revision=W.revision();s.error='';s.applied=null;queue.add(String(id))}
 persist();render();schedule();
}
function schedule(){clearTimeout(timer);if(!busy&&!dragging&&queue.size)timer=setTimeout(()=>{if(dragging)return;const ids=[...queue].filter(id=>!hasDraft(id));ids.forEach(id=>queue.delete(id));if(ids.length)calculate(ids)},Math.max(0,300-(Date.now()-lastInputAt)))}
$('operations').addEventListener('pointerdown',e=>{if(e.target.matches('input[type="range"]')){dragging=true;e.target.setPointerCapture(e.pointerId);clearTimeout(timer)}});
for(const event of ['pointerup','pointercancel'])document.addEventListener(event,()=>{if(dragging){dragging=false;lastInputAt=Date.now();schedule()}});
function commitInput(el){
 const id=el.dataset.id,s=states[id];if(!s||!el.dataset.field||el.isConnected===false)return;
 const key=id+':'+el.dataset.field,input=drafts.get(key)||{id,field:el.dataset.field,text:el.value,kind:el.dataset.kind,bound:!!el.dataset.bound};
 drafts.delete(key);const changed=writeInput(s,input);
 if(['face_chipload_min_mm','face_chipload_max_mm','face_max_axial_doc_mm'].includes(input.field)&&changed)s.facing_dirty=true;
 if(changed)change([id]);else {render();schedule()}
}

function validate(c,s){const request=W.settings(c,s,preferences,{material:materialFor(group(c.operation.id)?.id)});if(!request.material)throw Error('Choose a setup material.');if(hasDraft(c.operation.id))throw Error('Finish editing the input.');if(Object.keys(W.invalidFields(c,s)).length)throw Error('Fill in the required fields highlighted in red.');request.tool_values=W.toolValues(c,toolPending[c.tool?.guid]);return request}
async function bridge(action,data={}){if(demo)return demoBridge(action,data);if(!window.adsk)throw Error('Fusion bridge unavailable.');const r=JSON.parse(await adsk.fusionSendData(action,JSON.stringify(data)));if(r.error)throw Error(r.error);return r}
async function read(){try{snapshot(await bridge('workspace'));globals()}catch(e){status(e.message)}}
async function calculate(ids,force=false){if(facingSaveBusy){ids.forEach(id=>queue.add(String(id)));clearTimeout(timer);timer=setTimeout(()=>schedule(),200);return}await flushFacingLimits();if(busy){ids.forEach(id=>queue.add(String(id)));return}const selected=[];for(const id of ids){const c=get(id),s=states[id];if(!c?.supported||!s||(!force&&!W.needsCalculation(c,s)))continue;try{selected.push({id:String(id),revision:s.revision,settings:validate(c,s)})}catch(e){s.error=e.message;s.open=true}}if(!selected.length){render();return}for(const row of selected)attempts[row.id]=W.attemptKey(get(row.id),states[row.id]);busy=true;calculating=new Set(selected.map(r=>r.id));render();status('Calculating '+selected.length+' operation'+(selected.length===1?'':'s')+'…');try{await bridge('calculate_batch',{document_id:workspace.document_id,operations:selected})}catch(e){busy=false;calculating.clear();status(e.message);render()}}
async function apply(ids){
 const eligible=ids.filter(id=>canApply(get(id),states[id]));if(!eligible.length)return;
 const documentId=workspace.document_id,submitted=new Map(eligible.map(id=>{const c=get(id);return [String(id),{state:states[id],revision:states[id].revision,applied_values:c?.operation?W.metric(c).slice(0,2):null,before_values:c?.operation?sourceMetric(c).slice(0,2):null,cycle_before:c?.machining_time?.total_s??null}]}));
 busy=true;footer();
 try{
  const result=await bridge('apply_batch',{document_id:documentId,regenerate:preferences.regenerate,operations:eligible.map(id=>({id:String(id),revision:submitted.get(String(id)).revision}))});
  if(workspace.document_id!==documentId||result.workspace.document_id!==documentId){await read();return}
  let count=0,newer=0;const failures=result.results.filter(r=>!r.applied).length;
  for(const r of result.results){
   const old=submitted.get(String(r.id)),s=states[r.id],current=old&&s===old.state&&s.revision===old.revision&&!hasDraft(r.id);
   if(r.applied){
    count++;if(current){s.applied_values=old.applied_values;s.before_values=old.before_values;s.cycle_before=old.cycle_before;s.fusion_edit=null;s.applied=old.revision;s.applied_fingerprint=result.workspace.setups.flatMap(g=>g.operations).find(c=>String(c.operation.id)===String(r.id))?.fingerprint;s.error=''}else newer++;
   }else if(current)s.error=r.error;
  }
  busy=false;snapshot(result.workspace);render();
  status('Updated and read back '+count+' operation'+(count===1?'':'s')+'. '+(failures?failures+' failed; see their cards. ':'')+(newer?'Newer edits still need Apply.':workspace.editing?'Review the open editor, then OK or Cancel.':(result.generation_note||'Regenerate and review in Fusion.')));persist();
 }catch(e){
  if(workspace.document_id!==documentId){await read();return}
  busy=false;status(e.message);footer();
 }
}

function receive(action,data){if(action==='workspace')snapshot(data);if(action==='catalog'){$('configure-machine').disabled=false;if(data.ok){catalog=data.catalog;globals();render();if(machinePending){machinePending=false;openMachine()}}else {machinePending=false;status(data.error)}}if(action==='batch_result'){busy=false;calculating.clear();if(data.error)status(data.error);else {for(const r of data.results||[]){const s=states[r.id];if(s&&s.revision===r.revision){s.tool_report=r.payload.ok?null:r.payload.tool_values||null;s.error=r.payload.ok?'':r.payload.error}}persist();status('Calculation complete. Review each recipe before Apply.')}render();if(queue.size)schedule()}if(action==='save_machine'){if(data.ok){catalog=data.catalog;preferences.machine_overrides={};$('machine-config').close();change(allOps().map(c=>String(c.operation.id)));status('Machine configuration saved.')}else $('machine-error').textContent=data.error;$('machine-save').disabled=false}if(action==='error')status(data.error)}
window.fusionJavaScriptHandler={handle(action,data){try{receive(action,JSON.parse(data))}catch(e){status(e.message)}return 'OK'}};
$('operations').addEventListener('input',e=>{
 const el=e.target,id=el.dataset.id,s=states[id];if(!s||!el.dataset.field)return;
 if(el.dataset.kind==='choice')return;
 if(el.type==='range'){if(W.setInput(s,el.dataset.field,Number(el.value))){change([id]);saveIntensity(800)}return}
 drafts.set(id+':'+el.dataset.field,{id,field:el.dataset.field,text:el.value,kind:el.dataset.kind,bound:!!el.dataset.bound});
 clearTimeout(timer);render();
});
$('operations').addEventListener('change',e=>{
 const el=e.target;
 if(el.dataset.setupField){
  const before=new Map(allOps().map(c=>[String(c.operation.id),materialFor(group(c.operation.id)?.id)]));
  const st=setups[el.dataset.setup]||(setups[el.dataset.setup]={});if(st.material===el.value)return;st.material=el.value;
  if(workspace.setups[0]?.id===el.dataset.setup)preferences.material=el.value;
  const ids=[];for(const c of allOps()){const id=String(c.operation.id),material=materialFor(group(id)?.id);if(before.get(id)!==material){W.ensureFacingMaterial(c,states[id],material);ids.push(id)}}
  if(ids.length)change(ids);else {persist();render()}return;
 }
 const id=el.dataset.id,s=states[id];if(!s)return;
 if(el.dataset.action==='select'){s.selected=el.checked;if(!s.selected)queue.delete(id);else if(W.needsCalculation(get(id),s))queue.add(id);persist();render();schedule();return}
 if(el.dataset.field&&el.type!=='range')commitInput(el);
});
$('operations').addEventListener('keydown',e=>{if(e.key==='Enter'&&e.target.dataset.field&&e.target.type!=='range'&&e.target.dataset.kind!=='choice'){e.preventDefault();commitInput(e.target);e.target.blur()}});
$('operations').addEventListener('focusout',e=>{if(e.target.dataset.field&&drafts.has(e.target.dataset.id+':'+e.target.dataset.field))commitInput(e.target)});
$('operations').addEventListener('toggle',e=>{const d=e.target;if(d.dataset.advanced){states[d.dataset.advanced].advanced_open=d.open;persist()}},true);
$('operations').addEventListener('click',e=>{
 // In compact view the row itself opens the full card.
 if(preferences.compact&&!e.target.closest('button,input,select,label,.op-details')){const row=e.target.closest('.card:not(.open)');if(row){toggleDetails(row.dataset.card,true);return}}
 const b=e.target.closest('button[data-action]');if(!b)return;
 if(b.dataset.action==='collapse-setup'){const st=setups[b.dataset.setup]||(setups[b.dataset.setup]={});st.collapsed=!st.collapsed;persist();updateCards();return}
 const id=b.dataset.id,s=states[id];
 if(b.dataset.action==='details')toggleDetails(id);
 if(b.dataset.action==='apply')apply([id]);
 if(b.dataset.action==='calculate')calculate([id],true);
 if(b.dataset.action==='copy-facing'){
  // Copy another material's saved limits as a starting point; they save for this material once accepted.
  const source=W.facingSources(get(id),s).find(x=>x.material===b.dataset.material);if(!source)return;
  for(const key of ['face_chipload_min_mm','face_chipload_max_mm','face_max_axial_doc_mm'])drafts.delete(id+':'+key);
  W.setInput(s,'face_chipload_min_mm',source.saved.chipload_mm.minimum);W.setInput(s,'face_chipload_max_mm',source.saved.chipload_mm.maximum);W.setInput(s,'face_max_axial_doc_mm',source.saved.max_axial_doc_mm);
  s.facing_dirty=true;change([id]);status('Copied facing limits from '+(catalog.materials.find(x=>x.id===source.material)?.name||source.material)+'. Check them for this material before Apply.');return}
 if(b.dataset.action==='bound-unit'){const key=b.dataset.key;(s.bound_modes||={})[key]=W.boundMode(s,key)==='percent'?'length':'percent';persist();render();return}
 if(b.dataset.action==='reset-field'){drafts.delete(id+':'+b.dataset.key);W.setInput(s,b.dataset.key,null,true);delete s.bound_invalid_text?.[b.dataset.key];if(s.bound_modes)s.bound_modes[b.dataset.key]='percent';change([id])}
 if(b.dataset.action==='reset'){for(const [key,d] of drafts)if(d.id===id)drafts.delete(key);states[id]=W.reset(get(id),s,setupLevel());change([id]);saveIntensity()}
});

const machineFields={min_rpm:'Minimum RPM',max_rpm:'Maximum RPM',peak_torque_rpm:'Peak torque RPM',max_feed_mm_min:'Maximum feed · mm/min',spindle_power_kw:'Spindle power · kW',power_scale:'Power calibration scale',torque_scale:'Torque calibration scale',surface_speed_scale:'Surface speed scale',chipload_scale:'Chipload scale'};
const machineGroups=[['Machine limits',['min_rpm','max_rpm','peak_torque_rpm','max_feed_mm_min','spindle_power_kw']],['Calibration',['power_scale','torque_scale','surface_speed_scale','chipload_scale']]];
const machineHelp={power_scale:'Share of rated spindle power the calculator may use. Lower is more conservative.',torque_scale:'Share of rated spindle torque the calculator may use. Lower is more conservative.',surface_speed_scale:'Multiplies the top of every tool/material cutting-speed range.',chipload_scale:'Multiplies the top of every tool/material chipload range.'};
function openMachine(){const m=catalog.machines.find(m=>m.id===preferences.profile);if(!m){status('Machine configuration '+preferences.profile+' is unavailable.');return}machineDraft=m;$('machine-description').textContent=m.name;$('machine-error').textContent='';$('machine-fields').innerHTML=machineGroups.map(([title,keys])=>'<h3 class="machine-group">'+title+'</h3>'+keys.map(key=>'<div class="row machine-field"><label for="machine-'+key+'">'+machineFields[key]+'</label><input id="machine-'+key+'" type="number" min="0.000001" step="any" required value="'+esc(m[key])+'"></div>'+(machineHelp[key]?'<p class="field-help">'+machineHelp[key]+'</p>':'')).join('')).join('');status('Machine configuration loaded.');$('machine-config').showModal()}
$('configure-machine').onclick=async()=>{if(catalog.machines.some(m=>m.id===preferences.profile)){openMachine();return}machinePending=true;$('configure-machine').disabled=true;status('Loading machine configuration…');try{await bridge('catalog')}catch(e){machinePending=false;$('configure-machine').disabled=false;status(e.message)}};
$('machine-cancel').onclick=()=>$('machine-config').close();
$('machine-fields').oninput=e=>{const v=e.target.value;e.target.setAttribute('aria-invalid',v===''||!Number.isFinite(Number(v))||Number(v)<=0)};
$('auto-generate').onchange=()=>{preferences.regenerate=$('auto-generate').checked;persist()};
$('machine-form').onsubmit=async e=>{e.preventDefault();const values=Object.fromEntries(Object.keys(machineFields).map(k=>[k,Number($('machine-'+k).value)]));if(Object.values(values).some(v=>!Number.isFinite(v)||v<=0)){ $('machine-error').textContent='Enter positive values for all fields.';return}const expected={...machineDraft};delete expected.id;$('machine-save').disabled=true;try{await bridge('save_machine',{id:machineDraft.id,values,expected})}catch(e){$('machine-error').textContent=e.message;$('machine-save').disabled=false}};
$('reset-selected').onclick=()=>{if(busy)return;const chosen=new Set(W.selected(workspace,states).map(c=>String(c.operation.id)));for(const [key,d] of drafts)if(chosen.has(d.id))drafts.delete(key);const ids=W.resetSelected(workspace,states,preferences.defaultLevel);for(const id of ids){const level=setupLevel(group(id)?.id);states[id].defaults.aggressiveness=level;W.setInput(states[id],'aggressiveness',level,true)}change(ids);render();saveIntensity();status('Defaults restored. Review calculations before Apply.')};
$('compact-toggle').onclick=()=>{preferences.compact=!preferences.compact;persist();updateCards();footer()};
$('attention-filter').onclick=()=>{preferences.attention_only=!preferences.attention_only;persist();updateCards();footer()};
$('calculate-selected').onclick=()=>calculate(W.selected(workspace,states).map(c=>String(c.operation.id)));
$('apply-selected').onclick=()=>apply(W.selected(workspace,states).map(c=>String(c.operation.id)));
$('select-all').onclick=()=>{const list=ops().filter(c=>c.supported),value=!list.every(c=>states[c.operation.id].selected);list.forEach(c=>{states[c.operation.id].selected=value;if(!value)queue.delete(String(c.operation.id))});persist();queueAutomatic();render();schedule()};
document.querySelectorAll('[data-unit]').forEach(b=>b.onclick=()=>{if(b.dataset.unit===units)return;if(drafts.size){status('Finish editing the input before changing units.');return}units=b.dataset.unit;localStorage.setItem('cutting-data-units',units);globals();render()});
let demoWorkspace;
async function demoBridge(action,data){if(action==='check_job'){const ops=demoWorkspace.setups.flatMap(g=>g.operations);return {document_id:demoWorkspace.document_id,ok:false,issues:[{level:'block',code:'zero_z_offset',message:'T14 has no measured Z offset in tool.tbl. Measure its length before running.',operations:['1']},{level:'block',code:'stale_toolpath',message:'1 toolpath is out of date: Alignment bores. Regenerate before posting.',operations:['3']}],tools:[{number:14,description:'50 mm APKT face mill',diameter_mm:50,stickout_mm:48,z_offset_mm:0,in_tool_table:true,operations:[ops[0].operation.name]},{number:22,description:'6.35 mm carbide end mill',diameter_mm:6.35,stickout_mm:25,z_offset_mm:66.038826,in_tool_table:true,operations:ops.slice(1).map(c=>c.operation.name)}]}}if(action==='save_job_settings'){for(const row of data.setups||[]){const g=demoWorkspace.setups.find(g=>g.id===row.id);if(g)g.saved_settings=row.value}for(const row of data.operations||[]){const c=demoWorkspace.setups.flatMap(g=>g.operations).find(c=>String(c.operation.id)===row.id);if(c)c.saved_settings=row.value}return {workspace:demoWorkspace}}if(action==='tool_libraries')return {libraries:[{url:'hub:/Shop/mymill rack',name:'mymill rack',location:'Hub',folder:'Shop'},{url:'hub:/Shop/Borrowed',name:'Borrowed',location:'Hub',folder:'Shop'},{url:'local:/Local tools',name:'Local tools',location:'Local',folder:''}],source_url:get(data.id)?.tool?.guid==='demo-t22'?'hub:/Shop/mymill rack':null};if(action==='save_tool_values'){for(const c of demoWorkspace.setups.flatMap(g=>g.operations))if(c.tool.guid===data.tool_guid){c.tool_values={...(c.tool_values||{}),...data.values};c.fingerprint+='-tool';c.result=null}return {values:data.values,library:data.library_url?{ok:true,url:data.library_url,name:data.library_url.split('/').pop(),action:'updated'}:null,workspace:demoWorkspace}}if(action==='save_facing_limits'){for(const c of demoWorkspace.setups.flatMap(g=>g.operations))if(c.tool.guid===data.tool_guid)(c.facing_metadata||={})[data.material]=data.limits;return {limits:data.limits,workspace:demoWorkspace}}if(action==='save_insert'){for(const c of demoWorkspace.setups.flatMap(g=>g.operations))if(c.tool.guid===data.tool_guid)c.insert_metadata=data.metadata;return {metadata:data.metadata,workspace:demoWorkspace}}if(action==='save_intensity'){for(const row of data.operations||[]){const c=demoWorkspace.setups.flatMap(g=>g.operations).find(c=>String(c.operation.id)===row.id);if(c)c.intensity=row.value}return {workspace:demoWorkspace}}if(action==='workspace')return demoWorkspace;if(action==='catalog'){receive('catalog',{ok:true,catalog:demoWorkspace.catalog});return {started:true}}if(action==='save_machine'){const m=demoWorkspace.catalog.machines.find(m=>m.id===data.id);Object.assign(m,data.values);receive('save_machine',{ok:true,catalog:demoWorkspace.catalog});return {started:true}}if(action==='calculate_batch'){demoWorkspace.busy=true;setTimeout(()=>{const results=[];for(const job of data.operations){const ctx=get(job.id),r=JSON.parse(JSON.stringify(ctx.sample_result)),f=.5+.5*job.settings.aggressiveness/100;if(ctx.sample_tool_values){const entered=job.settings.tool_values||{},report=ctx.sample_tool_values.map(row=>Object.hasOwn(entered,row.key)?{...row,status:'entered',value:entered[row.key]}:row),missing=report.filter(row=>row.status==='missing');if(missing.length){results.push({id:job.id,revision:job.revision,payload:{ok:false,error:toolName(ctx)+' has no '+missing.map(row=>row.label.toLowerCase()).join(' and ')+'. Enter it on the card to calculate.',tool_values:report}});continue}r.tool_values=report}if(r.mode==='baseline'){r.display.feeds.forEach(p=>p.value*=f);r.display.passes.forEach(p=>p.value=job.settings.pass_values[p.name]||p.value)}else{r.preset.cutting_feedrate_mm_min*=f;r.preset.doc_mm=Math.min(r.preset.doc_mm,job.settings.max_doc_mm);r.preset.woc_mm=Math.min(r.preset.woc_mm,job.settings.max_woc_mm);if(job.settings.plunge_feed_mm_min!=null)r.preset.plunge_feedrate_mm_min=job.settings.plunge_feed_mm_min}ctx.result=r;ctx.result_revision=job.revision;ctx.can_apply=true;results.push({id:job.id,revision:job.revision,payload:r})}demoWorkspace.busy=false;receive('batch_result',{ok:true,results});snapshot(demoWorkspace)},250);return {started:true}}if(action==='apply_batch'){const results=[];for(const row of data.operations){const ctx=get(row.id);const r=ctx.result;if(r.mode==='baseline'){ctx.capabilities.feeds.forEach(p=>{const f=r.display.feeds.find(f=>f.name===p.name);if(f){p.display_value=f.value;p.value=p.unit_type===1?f.value/10:f.value}});ctx.capabilities.passes.forEach(p=>{const v=r.display.passes.find(v=>v.name===p.name);if(v){p.display_value=v.value;p.value=v.value/10}});if(ctx.capabilities.speed)ctx.capabilities.speed.value=r.display.rpm}else{ctx.parameters.tool_spindleSpeed.value=r.preset.spindle_speed_rpm;ctx.parameters.tool_feedCutting.value=r.preset.cutting_feedrate_mm_min;const name=ctx.operation.strategy==='bore'?'threadPitch':'maximumStepdown';ctx.parameters[name].mm=r.preset.doc_mm;const width=ctx.operation.strategy==='face'?'stepover':'optimalLoad';ctx.parameters[width].mm=r.preset.woc_mm}ctx.fingerprint+='-applied';ctx.can_apply=false;ctx.result=null;results.push({id:row.id,applied:true})}return {results,workspace:demoWorkspace}}return {}}
async function init(){theme();if(demo){$('demo-banner').hidden=false;demoWorkspace=await(await fetch('demo-workspace.json')).json()}await read();await bridge('catalog').catch(e=>status(e.message));status(demo?'Interaction preview · no Fusion changes.':'Calculations update automatically. Apply writes the ready values to Fusion.');setInterval(()=>{if(!demo&&!busy)read()},2500)}init();

const insertFields={manufacturer:['Manufacturer','text'],part_number:['Part number','text'],grade:['Grade','text'],entering_angle_deg:['Entering angle · degrees','number'],nose_radius_mm:['Nose radius · mm','number'],cutting_edge_length_mm:['Cutting edge length · mm','number']};
function openInsert(id){const c=get(id);insertDraft={id:String(id),tool_guid:c.tool.guid,expected:c.insert_metadata||null};$('insert-description').textContent=c.tool.description||c.operation.name;$('insert-fields').innerHTML=Object.entries(insertFields).map(([key,[label,type]])=>'<div class="row"><label for="insert-'+key+'">'+esc(label)+'</label><input id="insert-'+key+'" type="'+type+'" '+(type==='number'?'min="0.000001" step="any" '+(key==='entering_angle_deg'?'max="90"':''):'maxlength="200"')+' value="'+esc(c.insert_metadata?.insert?.[key]??'')+'"></div>').join('');$('insert-error').textContent=workspace.editing?'Finish the toolpath editor before saving shared tool information.':'';$('insert-save').disabled=!!workspace.editing;$('insert-config').showModal()}
$('operations').addEventListener('click',e=>{const button=e.target.closest('[data-action="insert"]');if(button)openInsert(button.dataset.id)});
$('insert-cancel').onclick=()=>$('insert-config').close();
$('insert-form').onsubmit=async e=>{e.preventDefault();const insert=Object.fromEntries(Object.entries(insertFields).map(([key,[,type]])=>{const value=$('insert-'+key).value;return [key,type==='number'?(value===''?null:Number(value)):value]}));$('insert-save').disabled=true;try{const result=await bridge('save_insert',{document_id:workspace.document_id,...insertDraft,metadata:{version:1,insert}});$('insert-config').close();snapshot(result.workspace);status('Insert information saved to tool. Calculations are unchanged.')}catch(error){$('insert-error').textContent=error.message}finally{$('insert-save').disabled=false}};

async function flushFacingLimits(){
 if(facingSaveBusy||busy||workspace.editing||drafts.size||Date.now()-lastInputAt<250)return;
 facingSaveBusy=true;
 try{
  for(const c of allOps()){
   const id=String(c.operation.id),s=states[id];
   if(!s?.facing_dirty||!W.validFacingLimits(s)||!s.face_limits_material)continue;
   if(s.facing_save_attempt===JSON.stringify([c.fingerprint,s.revision]))continue;
   const material=s.face_limits_material,limits=W.facingLimits(s),revision=s.revision;
   s.facing_save_attempt=JSON.stringify([c.fingerprint,s.revision]);
   try{
    const result=await bridge('save_facing_limits',{document_id:workspace.document_id,id,tool_guid:c.tool.guid,material,limits,expected:c.facing_metadata?.[material]||null});
    if(states[id]===s&&s.revision===revision)s.facing_dirty=false;
    snapshot(result.workspace);persist();status('Facing limits saved for this tool and material.');
   }catch(error){s.error=error.message;status(error.message);render();break}
  }
 }finally{facingSaveBusy=false}
}

// Missing and assumed tool values: named on the card with an input, used right away
// for every operation with that tool, and kept by "Save to tool".
function toolName(c){const n=c.tool?.['post-process']?.number;return n?'T'+n:(c.tool?.description||'This tool')}
function toolValueText(row,value){if(value==null||value==='')return '';if(row.kind==='length')return fieldText(value,'length');if(row.kind==='choice')return value==='hss'?'HSS':value==='carbide'?'Carbide':String(value);return String(+(+value).toFixed(2))}
function toolValueWithUnit(row,value){const text=toolValueText(row,value);return !text?'':row.kind==='length'?text+' '+units:row.kind==='angle'?text+'°':row.kind==='count'?text+' flutes':text}
function toolValueInput(c,row,own,value){
 const id=String(c.operation.id),bad=row.status==='missing'&&!own,attrs=' data-tool-value="'+esc(row.key)+'" data-kind="'+esc(row.kind)+'" data-id="'+esc(id)+'" aria-label="'+esc(row.label+' for '+toolName(c))+'" aria-invalid="'+bad+'"';
 if(row.kind==='choice')return '<select'+attrs+'><option value="">'+(row.status==='missing'?'Choose…':'Assumed: '+esc(toolValueText(row,row.value)))+'</option>'+['carbide','hss'].map(m=>'<option value="'+m+'" '+(value===m?'selected':'')+'>'+(m==='hss'?'HSS':'Carbide')+'</option>').join('')+'</select>';
 const hint=row.value==null?'Required':(row.status==='missing'?'e.g. ':'')+toolValueText(row,row.value);
 return '<input type="text" inputmode="decimal" autocomplete="off" spellcheck="false"'+attrs+' placeholder="'+esc(hint)+'" value="'+esc(own?toolValueText(row,value):'')+'">';
}
function shownCard(o){
 // Whether a card's tool-value rows can be seen: not folded into a compact row, filtered out, or in a collapsed setup.
 const st=states[o.operation.id];if(!st||workspace.editing)return !!st;
 if(preferences.compact&&!st.open)return false;if(preferences.attention_only&&!st.open&&!needsAttention(o,st))return false;
 return !setups[group(o.operation.id)?.id]?.collapsed;
}
function toolValuesOwner(c){
 // Values are per tool, so only the first visible card using it asks for them.
 const guid=c.tool?.guid;if(!guid)return c;
 const peers=ops().filter(o=>o.supported&&o.tool?.guid===guid&&W.toolValueRows(o,states[o.operation.id],toolPending[guid]||{}).length);
 return peers.find(shownCard)||c;
}
function toolValuesHtml(c,s){
 const pending=toolPending[c.tool?.guid]||{},rows=c.supported?W.toolValueRows(c,s,pending):[];if(!rows.length)return '';
 const id=String(c.operation.id),missing=rows.some(r=>r.status==='missing'),unsaved=Object.keys(W.unsavedToolValues(c,pending)).length;
 const owner=toolValuesOwner(c);
 if(owner!==c&&(missing||unsaved))return '<div class="tv-elsewhere">'+esc(toolName(c))+(missing?' tool data is entered':' values are saved')+' on '+esc(owner.operation.name)+'.</div>';
 if(!missing&&!unsaved&&!s.tool_values_open)return '<button type="button" class="tv-summary" data-action="toggle-tool-values" data-id="'+esc(id)+'" title="Values the calculator assumed for '+esc(toolName(c))+'; review to keep or replace them">Assumed: '+esc(rows.map(r=>r.label+' '+toolValueWithUnit(r,r.value)).join(' · '))+'</button>';
 // While a value is missing, ask only for that; assumed values can be reviewed once it calculates.
 const body=rows.filter(r=>!missing||r.status==='missing'||Object.hasOwn(pending,r.key)).map(r=>{
  const own=Object.hasOwn(pending,r.key),[text,tone]=own?['not saved','warn']:r.status==='missing'?['needed','bad']:['assumed','dim'];
  const keep=r.status==='assumed'&&!own&&r.value!=null?'<button type="button" class="quiet tv-keep" data-action="keep-tool-value" data-id="'+esc(id)+'" data-key="'+esc(r.key)+'" title="Use the assumed value as this tool\'s value">Keep</button>':'';
  return '<div class="tv-row"'+(r.note?' title="'+esc(r.note)+'"':'')+'><span class="tv-label">'+esc(r.label+(r.kind==='length'?' · '+units:r.kind==='angle'?' · °':''))+'</span>'+toolValueInput(c,r,own,pending[r.key])+'<span class="tv-badge '+tone+'">'+text+'</span>'+keep+'</div>';
 }).join('');
 const head=toolName(c)+' tool data';
 const action=unsaved?'<button type="button" class="apply-one" data-action="save-tool" data-id="'+esc(id)+'"'+(workspace.editing?' disabled title="Close the toolpath editor first"':'')+'>Save to tool…</button><span class="hint">Used now for every operation with '+esc(toolName(c))+'.</span>'
  :missing?'':'<span class="hint"></span><button type="button" class="quiet" data-action="toggle-tool-values" data-id="'+esc(id)+'">Hide</button>';
 return '<div class="tv-head" title="Used right away for every operation with '+esc(toolName(c))+'">'+esc(head)+'</div>'+body+'<div class="tv-actions">'+action+'</div>';
}
function setToolValue(c,key,result){
 const guid=c.tool?.guid;if(!guid)return;const pending=toolPending[guid]||(toolPending[guid]={});
 if(result.clear){if(!Object.hasOwn(pending,key))return;delete pending[key]}else{if(Object.is(pending[key],result.value))return;pending[key]=result.value}
 if(!Object.keys(pending).length)delete toolPending[guid];
 const id=String(c.operation.id);if(states[id])states[id].tool_values_open=true;
 change(allOps().filter(o=>o.tool?.guid===guid&&o.supported).map(o=>String(o.operation.id)));
}
$('operations').addEventListener('change',e=>{
 const el=e.target;if(!el.dataset.toolValue)return;const c=get(el.dataset.id);if(!c)return;
 const result=W.parseToolValue(el.dataset.kind,el.value,scale());
 if(result.error){el.setAttribute('aria-invalid','true');status(el.dataset.kind==='count'?'Enter a whole number of flutes.':el.dataset.kind==='angle'?'Enter a helix angle below 90°.':'Enter a positive length.');return}
 setToolValue(c,el.dataset.toolValue,result);
});
$('operations').addEventListener('keydown',e=>{if(e.key==='Enter'&&e.target.dataset.toolValue){e.preventDefault();e.target.blur()}});
$('operations').addEventListener('click',e=>{
 const b=e.target.closest('button[data-action]');if(!b)return;const id=b.dataset.id,c=get(id),s=states[id];if(!c||!s)return;
 if(b.dataset.action==='toggle-tool-values'){s.tool_values_open=!s.tool_values_open;persist();updateCards()}
 if(b.dataset.action==='keep-tool-value'){const row=(W.toolReport(c,s)||[]).find(r=>r.key===b.dataset.key);if(row&&row.value!=null)setToolValue(c,row.key,{value:row.value})}
 if(b.dataset.action==='save-tool')openToolSave(id);
});
function libraryLabel(l){return (l.folder?l.folder+' / ':'')+l.name}
async function openToolSave(id){
 const c=get(id),guid=c?.tool?.guid,values=W.unsavedToolValues(c||{},toolPending[guid]);if(!c||!Object.keys(values).length)return;
 const rows=Object.entries(values).map(([key,value])=>{const row=(W.toolReport(c,states[id])||[]).find(r=>r.key===key)||{key,label:key,kind:key.endsWith('_mm')?'length':key==='flutes'?'count':key==='tool_material'?'choice':'angle'};return '<li><span>'+esc(row.label)+'</span><b>'+esc(toolValueWithUnit(row,value))+'</b></li>'}).join('');
 toolSaveDraft={id:String(id),tool_guid:guid,values,expected:c.tool_values||{}};
 $('tool-save-description').textContent=toolName(c)+(c.tool?.description?' · '+c.tool.description:'');$('tool-save-values').innerHTML=rows;
 const select=$('tool-save-library');select.innerHTML='<option value="">Loading libraries…</option>';select.disabled=true;$('tool-save-hint').textContent='';
 $('tool-save-error').textContent=workspace.editing?'Finish the toolpath editor before saving to the tool.':'';$('tool-save-submit').disabled=true;$('tool-save').showModal();
 try{
  const r=await bridge('tool_libraries',{id:String(id)});if(toolSaveDraft?.id!==String(id))return;
  const libraries=r.libraries||[],has=url=>libraries.some(l=>l.url===url);
  const groups=[...new Set(libraries.map(l=>l.location))].map(location=>'<optgroup label="'+esc(location)+'">'+libraries.filter(l=>l.location===location).map(l=>'<option value="'+esc(l.url)+'">'+esc(libraryLabel(l))+(l.url===r.source_url?' (this tool’s library)':'')+'</option>').join('')+'</optgroup>').join('');
  select.innerHTML=groups+'<option value="">Only this document</option>';
  const chosen=has(r.source_url)?r.source_url:has(preferences.last_library_url)?preferences.last_library_url:libraries[0]?.url||'';select.value=chosen;
  $('tool-save-hint').textContent=(chosen&&chosen===r.source_url?'Preselected: the library this tool came from. ':chosen&&chosen===preferences.last_library_url?'Preselected: the library you saved to last. ':'')+'Saved on this document’s tool too. If the library doesn’t have this tool, it is added.';
  if(!libraries.length)$('tool-save-hint').textContent='No writable tool libraries found; the values will be saved on this document’s tool only.';
 }catch(error){select.innerHTML='<option value="">Only this document</option>';$('tool-save-hint').textContent='Tool libraries could not be listed: '+error.message}
 select.disabled=false;$('tool-save-submit').disabled=!!workspace.editing;
}
$('tool-save-cancel').onclick=()=>{toolSaveDraft=null;$('tool-save').close()};
$('tool-save-library').onchange=()=>{$('tool-save-hint').textContent=$('tool-save-library').value?'Saved on this document’s tool too. If the library doesn’t have this tool, it is added.':'Saved on this document’s tool only; other jobs will not see it.'};
$('tool-save-form').onsubmit=async e=>{
 e.preventDefault();const draft=toolSaveDraft;if(!draft)return;const url=$('tool-save-library').value,name=$('tool-save-library').selectedOptions[0]?.textContent||'';
 $('tool-save-submit').disabled=true;$('tool-save-error').textContent='';
 try{
  const r=await bridge('save_tool_values',{document_id:workspace.document_id,id:draft.id,tool_guid:draft.tool_guid,values:draft.values,expected:draft.expected,library_url:url||null});
  const pending=toolPending[draft.tool_guid]||{};for(const [key,value] of Object.entries(draft.values))if(Object.is(pending[key],value))delete pending[key];if(!Object.keys(pending).length)delete toolPending[draft.tool_guid];
  if(url&&r.library?.ok)preferences.last_library_url=url;
  toolSaveDraft=null;$('tool-save').close();persist();snapshot(r.workspace);
  const lib=r.library;status(!lib?'Saved on this document’s tool only. Recalculating.':lib.ok?'Saved on this document’s tool and '+(lib.action==='added'?'added to ':'in ')+(lib.name||name)+'. Recalculating.':'Saved on this document’s tool, but '+(lib.name||name)+' was not updated: '+lib.error);
 }catch(error){$('tool-save-error').textContent=error.message;$('tool-save-submit').disabled=false}
};

// Check before posting: tool numbers against tool.tbl, probing on T99, manual tool change,
// rigid tapping and stale toolpaths come from Fusion; unapplied palette results are added here.
function unappliedOperations(){return allOps().filter(c=>{const s=states[c.operation.id];return c.supported&&s&&canApply(c,s)&&s.applied!==s.revision})}
function jobCheckHtml(r){
 const issues=[...(r.issues||[])],pending=unappliedOperations();
 if(pending.length)issues.push({level:'warn',code:'not_applied',message:pending.length+' operation'+(pending.length===1?' has':'s have')+' calculated feeds not applied: '+pending.slice(0,3).map(c=>c.operation.name).join(', ')+(pending.length>3?' and '+(pending.length-3)+' more':'')+'.',operations:pending.map(c=>String(c.operation.id))});
 const blocks=issues.filter(i=>i.level==='block').length,warns=issues.length-blocks;
 const summary=blocks?'<p class="check-summary bad">'+blocks+' to fix before posting'+(warns?' · '+warns+' to check':'')+'</p>':'<p class="check-summary ok">Ready to post'+(warns?' · '+warns+' to check':'')+'</p>';
 const list=issues.length?'<ul class="check-issues">'+issues.map(i=>'<li><span class="check-level '+esc(i.level)+'">'+(i.level==='block'?'Fix':'Check')+'</span><span>'+esc(i.message)+'</span></li>').join('')+'</ul>':'';
 const tools=(r.tools||[]).map(t=>'<tr><td>T'+esc(t.number)+'</td><td>'+esc(t.description||'—')+'</td><td>'+(t.diameter_mm!=null?esc(dim(t.diameter_mm)):'—')+'</td><td>'+(t.stickout_mm!=null?esc(dim(t.stickout_mm)):'—')+'</td><td class="'+(t.in_tool_table&&t.z_offset_mm?'':'missing')+'">'+(t.in_tool_table?(t.z_offset_mm?esc(dim(t.z_offset_mm)):'not measured'):'not in tool.tbl')+'</td><td>'+t.operations.length+'</td></tr>').join('');
 return summary+list+(tools?'<div class="check-heading">Tools to load</div><table class="tool-list"><thead><tr><th>Tool</th><th>Description</th><th>Ø '+units+'</th><th>Stickout</th><th>Z offset</th><th>Ops</th></tr></thead><tbody>'+tools+'</tbody></table>':'');
}
async function checkJob(){
 const body=$('job-check-body');body.innerHTML='<p class="sub">Checking the job…</p>';if(!$('job-check').open)$('job-check').showModal();
 try{const r=await bridge('check_job');body.innerHTML=jobCheckHtml(r);const blocks=body.querySelectorAll('.check-level.block').length;status(blocks?'Job check: '+blocks+' to fix before posting.':'Job check passed.')}
 catch(e){body.innerHTML='<p class="notice error">'+esc(e.message)+'</p>'}
}
$('check-job').onclick=checkJob;$('job-check-again').onclick=checkJob;
