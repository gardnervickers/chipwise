/* Original setup dashboard; calculations and writes are owned by the local bridge. */
const W=WorkspaceState,$=id=>document.getElementById(id),esc=s=>String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
let workspace={setups:[]},states={},setups={},preferences={material:'aluminum',profile:'mymill',machine_overrides:{},defaultLevel:50,regenerate:false},catalog={materials:[],machines:[]},calculating=new Set(),attempts={},lastInputAt=0,dragging=false,renderPending=false,machineDraft=null,machinePending=false,busy=false,queue=new Set(),timer,signature='',demo=!window.adsk&&new URLSearchParams(location.search).has('demo');
let insertDraft=null,facingSaveBusy=false,layoutSignature='';
const drafts=new Map();
let units=localStorage.getItem('cutting-data-units')||'mm';
const scale=()=>units==='mm'?1:25.4,dim=x=>Number.isFinite(+x)?(+x/scale()).toFixed(units==='mm'?3:4).replace(/\.?0+$/,''):'—',feed=x=>Number.isFinite(+x)?(+x/scale()).toFixed(units==='mm'?1:2):'—';
const allOps=()=>workspace.setups.flatMap(s=>s.operations),view=()=>W.visible(workspace),ops=()=>view().setups.flatMap(s=>s.operations),get=id=>ops().find(c=>String(c.operation.id)===String(id)),group=id=>workspace.setups.find(s=>s.operations.some(c=>String(c.operation.id)===String(id)));
const storageKey=()=> 'cutting-data-dashboard-v1:'+workspace.document_id;
function persist(){if(workspace.document_id)localStorage.setItem(storageKey(),JSON.stringify({preferences,states,setups}));}
function status(text){$('status').textContent=text;}
function loadDocument(d){drafts.clear();layoutSignature='';attempts={};queue.clear();clearTimeout(timer);states={};setups={};try{const saved=JSON.parse(localStorage.getItem('cutting-data-dashboard-v1:'+d.document_id)||'null');if(saved){states=saved.states||{};setups=saved.setups||{};preferences={...preferences,...saved.preferences}}}catch(_){}signature='';}
function theme(){const value=workspace.theme;document.documentElement.classList.toggle('light',value==='light'||value==='classic'||(!value&&!matchMedia('(prefers-color-scheme: dark)').matches));document.documentElement.classList.toggle('dark-gray',value==='dark-gray')}
function fillSelect(element,rows,value,inherit){element.innerHTML=(inherit?'<option value="">Use shared setting</option>':'')+rows.map(r=>'<option value="'+esc(r.id)+'">'+esc(r.name)+'</option>').join('');if(!rows.some(r=>r.id===value)&&value)element.insertAdjacentHTML('beforeend','<option value="'+esc(value)+'">'+esc(value)+'</option>');element.value=value||'';}
function globals(){
 $('default-level').value=preferences.defaultLevel;$('default-level-value').textContent=preferences.defaultLevel+'%';$('auto-generate').checked=!!preferences.regenerate;$('units').textContent=units;
 document.querySelectorAll('.feed-unit').forEach(e=>e.textContent=units+'/min');
}
function materialFor(id){return W.setupMaterial(workspace,setups,id,preferences.material)}

function snapshot(d){
 if(d.error){status(d.error);return}
 if(d.document_id!==workspace.document_id)loadDocument(d);
 workspace=d;busy=!!d.busy;if(d.catalog)catalog=d.catalog;theme();if(machinePending&&catalog.machines.some(m=>m.id===preferences.profile)){machinePending=false;$('configure-machine').disabled=false;openMachine()}
 for(const c of allOps()){const id=String(c.operation.id);states[id]=W.initial(c,states[id],preferences.defaultLevel);if(W.ensureFacingMaterial(c,states[id],materialFor(group(id)?.id))&&states[id].selected)queue.add(id);if(W.isIndexableFace(c)&&!W.validFacingLimits(states[id]))states[id].open=true;if(states[id].applied&&states[id].applied_fingerprint!==c.fingerprint)states[id].applied=null}
 queueAutomatic();
 $('document-name').textContent=d.document_name||'No CAM document';$('editor-warning').hidden=!d.editing;$('select-all').hidden=!!d.editing;
 const next=JSON.stringify([d.document_id,d.theme,d.editing,d.busy,ops().map(c=>[c.operation.id,c.editing,c.fingerprint,c.can_apply,c.result_revision,c.error,c.insert_metadata,c.facing_metadata])]);
 if(next!==signature){signature=next;render()}
 if(!busy&&!d.editing&&allOps().some(c=>states[c.operation.id]?.facing_dirty))setTimeout(()=>flushFacingLimits(),800);
 footer();if(d.toolpath_generation&&!d.toolpath_generation.complete)status(`Generating toolpaths: ${d.toolpath_generation.completed}/${d.toolpath_generation.total}.`);if(!busy&&queue.size)schedule();
}
const sourceMetric=W.sourceMetric;
function metrics(c,s){const calculated=c.result?.ok&&c.result_revision===s.revision;const v=calculated?W.metric(c):s.applied===s.revision?sourceMetric(c):[null,null,null,null];const base=c.capabilities?.mode==='baseline';const p=calculated&&base?c.result.display.passes:base?(c.capabilities.passes||[]).map(p=>({label:p.title})):[];const f=calculated&&base?W.primary({feeds:c.result.display.feeds}):W.primary(c.capabilities||{});let captions=[c.capabilities?.css?'RPM cap':'RPM',units+'/min',c.operation.strategy==='bore'?'Pitch · '+units:'DOC · '+units,'WOC · '+units];if(base){captions[1]=f?.unit==='mm/rev'?units+'/rev':units+'/min';captions[2]=p[0]?.label||'DOC · '+units;captions[3]=p[1]?.label||'WOC · '+units}return '<div class="metrics">'+v.map((x,i)=>'<div class="metric"><div class="number">'+(x==null?'—':i===0?Math.round(x):i===1?feed(x):dim(x))+'</div><div class="caption">'+esc(captions[i])+'</div></div>').join('')+'</div>'}
function numeric(id,label,value,key,kind='length',extra=''){const shown=value==null?NaN:kind==='rpm'||kind==='scalar'?value:value/scale();return '<div class="row"><label>'+esc(label)+'</label><input aria-label="'+esc(label)+'" type="number" data-id="'+esc(id)+'" data-field="'+esc(key)+'" data-kind="'+kind+'" class="'+(!states[id].overrides?.[key]?'is-default':'')+'" title="'+(!states[id].overrides?.[key]?'Default value; enter to override, clear to restore':'Override; clear to restore default')+'" aria-invalid="'+!!W.invalidFields(get(id),states[id])[key]+'" value="'+esc(Number.isFinite(shown)?+shown.toFixed(6):'')+'" min="0.000001" step="any" '+extra+'></div>'}
function boundTitle(c,s,key){
 const basis=W.boundBasis(c,s,key),basisLabel=key==='max_woc_mm'?'diameter':key==='max_doc_mm'&&W.isIndexableFace(c)?'tool axial limit':key==='max_doc_mm'&&c.operation.strategy!=='bore'?'flute length':'source maximum';
 return 'Maximum allowed; enter '+units+' or a percentage of '+basisLabel+' ('+(basis==null?'not set':dim(basis)+' '+units)+'). Clear to restore default.';
}
function bound(id,label,key){
 const c=get(id),s=states[id];
 return '<div class="bound-control"><label>'+esc(label)+' <span>'+units+' / %</span><button class="field-reset" type="button" data-action="reset-field" data-id="'+esc(id)+'" data-key="'+esc(key)+'" aria-label="Reset '+esc(label)+'" title="Restore default">↺</button></label><input aria-label="'+esc(label)+'" type="text" data-id="'+esc(id)+'" data-field="'+esc(key)+'" data-bound="true" class="bound-value '+(!s.overrides?.[key]?'is-default':'')+'" title="'+esc(boundTitle(c,s,key))+'" aria-invalid="'+!!W.invalidFields(c,s)[key]+'" value="'+esc(W.boundText(c,s,key,scale()))+'" placeholder="Auto" autocomplete="off" spellcheck="false"></div>';
}
const operationLabels={adaptive2d:'Adaptive roughing',face:'Facing',contour2d:'Contour milling',bore:'Boring',drill:'Drilling'};
function operationLabel(c){return operationLabels[c.operation.strategy]||c.operation.name.replace(/\d+/g,'').trim()||c.operation.strategy}
function hasDraft(id){return [...drafts.values()].some(d=>d.id===String(id))}
function writeInput(s,input){
 if(input.kind==='choice')return W.setInput(s,input.field,input.field==='radial_chip_thinning'?(input.text==='auto'?null:input.text==='engine'):input.text,input.field==='calculation_mode'?input.text==='default':input.text==='auto');
 if(input.bound)return W.setBoundText(get(input.id),s,input.field,input.text,scale());
 const optional=['rpm_cap','surface_speed_min_m_min','surface_speed_max_m_min'].includes(input.field);
 let value=input.text===''?(optional?null:NaN):Number(input.text);
 if(input.kind==='length')value*=scale();
 return W.setInput(s,input.field,value,input.text==='');
}
function draftState(c,s){
 if(!hasDraft(c.operation.id))return s;
 const copy={...s,baseline:{...s.baseline},pass_values:{...s.pass_values},defaults:{...s.defaults},overrides:{...s.overrides},bound_modes:{...s.bound_modes},bound_invalid_text:{...s.bound_invalid_text}};
 for(const d of drafts.values())if(d.id===String(c.operation.id)){
  if(d.bound)W.setBoundText(c,copy,d.field,d.text,scale());else writeInput(copy,d);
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
 if(bad)return {kind:'error',text:W.isIndexableFace(c)?'Tool data needed':'Check inputs'};
 if(s.error||c.error)return {kind:'error',text:'Calculation failed'};
 if(s.applied===s.revision)return {kind:'applied',text:workspace.editing?'In open editor':'Applied'};
 if(c.result?.ok&&c.result_revision===s.revision)return {kind:'ready',text:'Ready'};
 return {kind:'idle',text:'Waiting'};
}
function phaseHtml(c,s){const p=phase(c,s);return '<span class="phase '+p.kind+'">'+(p.spinner?'<span class="spinner" aria-hidden="true"></span>':'')+esc(p.text)+'</span>'}
const modeLabels={default:'From toolpath',roughing:'Roughing',finishing:'Finishing',hsm:'HSM'};
function choice(id,label,key,value,rows){
 return '<div class="row mode-control"><label for="'+key+'-'+id+'">'+esc(label)+'</label><select id="'+key+'-'+id+'" aria-label="'+esc(label)+' for '+esc(get(id).operation.name)+'" data-id="'+id+'" data-field="'+key+'" data-kind="choice">'+rows.map(([v,text])=>'<option value="'+v+'" '+(v===value?'selected':'')+'>'+esc(text)+'</option>').join('')+'</select></div>';
}
function modeControl(c,s){
 const modes=W.modeCapabilities(c).supported_modes;
 return modes.length>1?choice(String(c.operation.id),'Cutting mode','calculation_mode',s.calculation_mode,modes.map(mode=>[mode,modeLabels[mode]||mode])):'';
}
function detailControls(c,s){
 const id=String(c.operation.id),cap=c.capabilities||{},strategy=c.operation.strategy;let html='';
 if(cap.mode==='baseline'){
  html+='<p class="hint">Uses the operation’s existing feeds as a starting point.</p>';
  if(cap.speed)html+=numeric(id,cap.css?'RPM cap':'Starting RPM',s.baseline[cap.speed.name],'baseline:'+cap.speed.name,'rpm');
  if(!cap.synchronized)for(const p of cap.feeds||[])html+=numeric(id,p.title+' · '+(p.unit==='mm/rev'?units+'/rev':units+'/min'),s.baseline[p.name],'baseline:'+p.name,'length','min="0"');
  if(cap.passes?.length)html+='<div class="geometry-grid">'+cap.passes.map(p=>bound(id,p.title,'pass_values:'+p.name)).join('')+'</div>';
 }else{
  html+='<div class="geometry-grid">';
  if(strategy!=='drill')html+=bound(id,strategy==='bore'?'Max helix pitch':'Max stepdown','max_doc_mm');
  if(!['bore','drill'].includes(strategy))html+=bound(id,strategy==='contour2d'&&!c.operation_context?.roughing_passes?'Radial engagement':'Max engagement','max_woc_mm');
  html+='</div>';
  if(strategy!=='drill')html+='<p class="hint">Caps for the calculation. Clear a field to restore its default.</p>';
  if(W.isIndexableFace(c)){
   html+='<section class="tool-limits"><div class="section-label">Tool cutting limits <span class="tool-save" data-tool-save="'+id+'"></span></div>';
   html+=numeric(id,'Axial depth · '+units,s.face_max_axial_doc_mm,'face_max_axial_doc_mm');
   html+=numeric(id,'Chipload min · '+units+'/tooth',s.face_chipload_min_mm,'face_chipload_min_mm');
   html+=numeric(id,'Chipload max · '+units+'/tooth',s.face_chipload_max_mm,'face_chipload_max_mm');
   html+='<p class="hint">Saved for this tool and material.</p></section>';
  }
  if(strategy==='face'&&!W.isIndexableFace(c))html+=numeric(id,'Max feed/tooth · '+units,s.face_feed_per_tooth_mm,'face_feed_per_tooth_mm');
  if(strategy==='drill')html+=numeric(id,'Max feed/rev · '+units,s.drill_feed_per_rev_mm,'drill_feed_per_rev_mm');
  if(W.modeCapabilities(c).radial_chip_thinning_supported){
   html+=choice(id,'Radial chip thinning','radial_chip_thinning',s.radial_chip_thinning==null?'auto':s.radial_chip_thinning?'engine':'off',[['auto','From cutting mode'],['engine','Engine correction'],['off','Off / handled in CAM']]);
   html+='<p class="hint">Engine correction uses declared engagement. Apply leaves Fusion’s feed-optimization settings unchanged.</p>';
  }
  if(['face','drill'].includes(strategy)){
   html+=numeric(id,'Maximum RPM',s.rpm_cap,'rpm_cap','rpm','placeholder="Machine limit"');
   html+='<details class="advanced" data-advanced="'+id+'" '+(s.advanced_open?'open':'')+'><summary>Advanced <span data-speed-active="'+id+'"></span></summary><p class="hint">Surface speed controls spindle RPM. Blank uses automatic tool/material data.</p>';
   html+=numeric(id,'Surface speed min · m/min',s.surface_speed_min_m_min,'surface_speed_min_m_min','scalar');
   html+=numeric(id,'Surface speed max · m/min',s.surface_speed_max_m_min,'surface_speed_max_m_min','scalar');
   html+='</details>';
  }
 }
 html+='<div class="tool-description" data-tool-description="'+id+'"></div><div class="diagnostics" data-diagnostics="'+id+'"></div>';
 html+='<div class="detail-actions"><button class="quiet" data-action="calculate" data-id="'+id+'" hidden>Retry calculation</button><button class="quiet" data-action="reset" data-id="'+id+'">Reset to defaults</button>'+(W.isIndexableFace(c)?'<button class="quiet" data-action="insert" data-id="'+id+'">Insert information</button>':'')+'</div>';
 return html;
}
function card(c){
 const id=String(c.operation.id),s=states[id],g=c.tool?.geometry||{},factor=c.tool?.unit==='inches'?25.4:1;
 return '<article class="card" data-card="'+id+'"><div class="card-head"><input aria-label="Include '+esc(c.operation.name)+'" type="checkbox" '+(workspace.editing?'hidden':'')+' data-action="select" data-id="'+id+'" '+(s.selected?'checked':'')+' '+(!c.supported?'disabled':'')+'><span class="toolnum">T'+esc(c.tool?.['post-process']?.number||'—')+'</span><span class="opname" title="'+esc(c.operation.name)+'">'+esc(c.operation.name)+'</span><button class="details-button" data-action="details" data-id="'+id+'" aria-expanded="'+!!s.open+'" aria-label="Details for '+esc(c.operation.name)+'">Details</button></div>'+
 '<div class="opmeta"><span>'+esc(operationLabel(c))+'</span><span>'+dim(g.DC*factor)+' '+units+' · '+esc(g.NOF||'—')+' flutes</span></div>'+
 modeControl(c,s)+'<div class="tuning"><label for="level-'+id+'">Intensity</label><span class="intensity-end">Light</span><input id="level-'+id+'" aria-label="Intensity for '+esc(c.operation.name)+'" type="range" data-id="'+id+'" data-field="aggressiveness" min="0" max="100" value="'+s.aggressiveness+'" '+(!c.supported?'disabled':'')+'><span class="intensity-end">Heavy</span><output data-level="'+id+'">'+s.aggressiveness+'%</output></div>'+metrics(c,s)+
 '<div class="card-state"><div data-phase="'+id+'" role="status"></div><button class="primary apply-one" data-action="apply" data-id="'+id+'" disabled>Apply</button></div>'+
 '<div class="notice error" data-error="'+id+'" role="alert" hidden></div><div class="op-details" data-detail="'+id+'" '+(!s.open?'hidden':'')+'>'+detailControls(c,s)+'</div></article>';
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
   [Number.isFinite(preset.plunge_feedrate_mm_min)?feed(preset.plunge_feedrate_mm_min):'—','Plunge · '+units+'/min'],
   [Number.isFinite(cut.power_kw)?cut.power_kw.toFixed(3):'—','Est. kW']
  ].map(([value,label])=>'<div><strong>'+value+'</strong><span>'+label+'</span></div>').join('')+'</div>';
 }
 const notes=W.warningSummary(r.warnings),provenance=r.facing_limits?.source,mode=r.calculation_mode;
 if(notes.details.length||provenance||mode||r.mode==='baseline')html+='<details class="assumptions"><summary>Calculation details</summary><ul>'+(provenance?'<li>Tool limits: '+esc(provenance)+'</li>':'')+(r.speed_resolution?'<li>Cutting-speed data: '+esc(r.speed_resolution.source.replaceAll('_',' '))+'</li>':'')+(mode?'<li>Cutting mode: '+esc(modeLabels[mode.requested]||mode.requested)+'. Radial chip thinning: '+(mode.radial_chip_thinning_enabled?'enabled':'disabled')+'. Uses declared engagement; finish quality and transient engagement are not predicted.</li>':'')+(r.mode==='baseline'?'<li>Existing-data tuning: no material-specific load prediction.</li>':'')+notes.details.map(note=>'<li>'+esc(note)+'</li>').join('')+'</ul></details>';
 return html;
}
function setHtml(el,html){if(el&&el.innerHTML!==html)el.innerHTML=html}
function updateCards(){
 for(const c of ops()){
  const id=String(c.operation.id),s=states[id],article=document.querySelector('[data-card="'+id+'"]');if(!article)continue;
  const invalid=invalidFields(c,s),p=phase(c,s);
  article.classList.toggle('calculating',p.kind==='pending');article.classList.toggle('error',p.kind==='error');article.classList.toggle('editing',!!c.editing);article.classList.toggle('excluded',!workspace.editing&&!s.selected);
  setHtml(article.querySelector('[data-phase]'),phaseHtml(c,s));
  const values=document.createElement('div');values.innerHTML=metrics(c,s);const metric=article.querySelector('.metrics');if(metric.innerHTML!==values.firstElementChild.innerHTML)metric.innerHTML=values.firstElementChild.innerHTML;
  const error=article.querySelector('[data-error]');error.textContent=s.error||c.error||(!c.supported?c.capabilities?.reason:'')||'';error.hidden=!error.textContent;
  const retry=article.querySelector('[data-action="calculate"]');retry.hidden=p.text!=='Calculation failed'||!c.supported;retry.disabled=busy;
  const detail=article.querySelector('[data-detail]');detail.hidden=!s.open;const toggle=article.querySelector('[data-action="details"]');toggle.textContent=s.open?'Hide details':'Details';toggle.setAttribute('aria-expanded',!!s.open);
  const selected=article.querySelector('[data-action="select"]');selected.checked=!!s.selected;
  const level=article.querySelector('[data-level]');level.textContent=s.aggressiveness+'%';level.classList.toggle('is-default',!s.overrides?.aggressiveness);
  article.querySelectorAll('[data-field]').forEach(input=>{
   const key=input.dataset.field;input.setAttribute('aria-invalid',!!invalid[key]);input.classList.toggle('is-default',!s.overrides?.[key]);
   if(document.activeElement===input||drafts.has(id+':'+key))return;
   let value;if(input.dataset.kind==='choice')value=key==='radial_chip_thinning'?(s[key]==null?'auto':s[key]?'engine':'off'):s[key];else if(input.dataset.bound)value=W.boundText(c,s,key,scale());else {const parts=key.split(':'),raw=parts.length===2?s[parts[0]][parts[1]]:s[key],shown=input.dataset.kind==='length'?raw/scale():raw;value=raw==null||!Number.isFinite(+shown)?'':String(+Number(shown).toFixed(6));}
   if(input.value!==value)input.value=value;
   input.title=input.dataset.bound?boundTitle(c,s,key):s.overrides?.[key]?'Override; clear to restore default':'Default value; enter to override';
  });
  const save=article.querySelector('[data-tool-save]');if(save)save.textContent=s.facing_dirty?(workspace.editing?'Saves after editor closes':'Saving…'):W.validFacingLimits(s)?'Saved':'';
  const active=article.querySelector('[data-speed-active]');if(active)active.textContent=s.surface_speed_min_m_min!=null||s.surface_speed_max_m_min!=null?'Override active':'';
  const advanced=article.querySelector('[data-advanced]');if(advanced&&(invalid.surface_speed_min_m_min||invalid.surface_speed_max_m_min))advanced.open=true;
  const g=c.tool?.geometry||{},factor=c.tool?.unit==='inches'?25.4:1;
  setHtml(article.querySelector('[data-tool-description]'),esc(c.tool?.description||'')+'<span>Flutes '+dim(g.LCF*factor)+' '+units+' · Reach '+dim(g.LB*factor)+' '+units+'</span>');
  const d=article.querySelector('[data-diagnostics]'),key=JSON.stringify([c.result_revision,s.revision,!!c.result]);if(d.dataset.key!==key){d.dataset.key=key;setHtml(d,diagnostics(c,s))}
 }
 for(const setup of view().setups){const el=document.querySelector('[data-setup="'+setup.id+'"]');if(el){const index=workspace.setups.findIndex(g=>g.id===setup.id),value=setups[setup.id]?.material||(index===0?preferences.material:'');if(el.value!==value)el.value=value;el.setAttribute('aria-invalid',!materialFor(setup.id));el.classList.toggle('is-default',!value)}}
}
function render(){
 const visible=view(),next=JSON.stringify([workspace.document_id,workspace.editing,units,catalog.materials.map(m=>m.id),visible.setups.map(g=>[g.id,g.name,g.operations.map(c=>[c.operation.id,c.operation.name,states[c.operation.id].identity,W.modeCapabilities(c)])])]);
 if(next!==layoutSignature){
  layoutSignature=next;let html='';
  for(const setup of visible.setups){
   const index=workspace.setups.findIndex(g=>g.id===setup.id),chosen=setups[setup.id]?.material||(index===0?preferences.material:'');
   html+='<section class="setup"><div class="setup-head"><span class="setup-title">'+esc(setup.name)+'</span><span class="sub">'+setup.operations.length+' op'+(setup.operations.length===1?'':'s')+'</span></div><div class="setup-material"><label for="material-'+esc(setup.id)+'">Material</label><select id="material-'+esc(setup.id)+'" aria-label="Material for '+esc(setup.name)+'" data-setup="'+esc(setup.id)+'" data-setup-field="material">'+(index>0?'<option value="">Use previous setup</option>':'<option value="">Choose material</option>')+options(catalog.materials.length?catalog.materials:[{id:'aluminum',name:'Aluminum'}],chosen,false)+'</select></div>'+setup.operations.map(card).join('')+'</section>';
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
 $('selection-count').textContent=workspace.editing?'Editing one toolpath':selected.length+' selected · '+ready.length+' ready';
 $('apply-selected').disabled=busy||!ready.length;
 $('apply-selected').textContent=workspace.editing?'Apply to open toolpath':'Apply feeds & speeds'+(ready.length?' ('+ready.length+')':'');
 $('reset-selected').disabled=busy||!selected.length;const selectable=ops().filter(c=>c.supported).length;$('select-all').hidden=!!workspace.editing;$('select-all').disabled=!selectable;$('select-all').textContent=selectable&&selected.length===selectable?'Deselect all':'Select all';
 $('calculate-selected').disabled=busy||!selected.length;
 for(const b of document.querySelectorAll('[data-action="apply"]'))b.disabled=busy||!canApply(get(b.dataset.id),states[b.dataset.id]);
}
function change(ids){
 lastInputAt=Date.now();for(const id of ids){const s=states[id];s.revision=W.revision();s.error='';s.applied=null;queue.add(String(id))}
 persist();render();schedule();
}
function schedule(){clearTimeout(timer);if(!busy&&!dragging&&queue.size)timer=setTimeout(()=>{if(dragging)return;const ids=[...queue].filter(id=>!hasDraft(id));ids.forEach(id=>queue.delete(id));if(ids.length)calculate(ids)},Math.max(0,750-(Date.now()-lastInputAt)))}
$('operations').addEventListener('pointerdown',e=>{if(e.target.matches('input[type="range"]')){dragging=true;e.target.setPointerCapture(e.pointerId);clearTimeout(timer)}});
for(const event of ['pointerup','pointercancel'])document.addEventListener(event,()=>{if(dragging){dragging=false;lastInputAt=Date.now();schedule()}});
function commitInput(el){
 const id=el.dataset.id,s=states[id];if(!s||!el.dataset.field||el.isConnected===false)return;
 const key=id+':'+el.dataset.field,input=drafts.get(key)||{id,field:el.dataset.field,text:el.value,kind:el.dataset.kind,bound:!!el.dataset.bound};
 drafts.delete(key);const changed=writeInput(s,input);
 if(['face_chipload_min_mm','face_chipload_max_mm','face_max_axial_doc_mm'].includes(input.field)&&changed)s.facing_dirty=true;
 if(changed)change([id]);else {render();schedule()}
}

function validate(c,s){const request=W.settings(c,s,preferences,{material:materialFor(group(c.operation.id)?.id)});if(!request.material)throw Error('Choose a setup material.');if(hasDraft(c.operation.id))throw Error('Finish editing the input.');if(Object.keys(W.invalidFields(c,s)).length)throw Error('Fill in the required fields highlighted in red.');return request}
async function bridge(action,data={}){if(demo)return demoBridge(action,data);if(!window.adsk)throw Error('Fusion bridge unavailable.');const r=JSON.parse(await adsk.fusionSendData(action,JSON.stringify(data)));if(r.error)throw Error(r.error);return r}
async function read(){try{snapshot(await bridge('workspace'));globals()}catch(e){status(e.message)}}
async function calculate(ids,force=false){if(facingSaveBusy){ids.forEach(id=>queue.add(String(id)));clearTimeout(timer);timer=setTimeout(()=>schedule(),200);return}await flushFacingLimits();if(busy){ids.forEach(id=>queue.add(String(id)));return}const selected=[];for(const id of ids){const c=get(id),s=states[id];if(!c?.supported||!s||(!force&&!W.needsCalculation(c,s)))continue;try{selected.push({id:String(id),revision:s.revision,settings:validate(c,s)})}catch(e){s.error=e.message;s.open=true}}if(!selected.length){render();return}for(const row of selected)attempts[row.id]=W.attemptKey(get(row.id),states[row.id]);busy=true;calculating=new Set(selected.map(r=>r.id));render();status('Calculating '+selected.length+' operation'+(selected.length===1?'':'s')+'…');try{await bridge('calculate_batch',{document_id:workspace.document_id,operations:selected})}catch(e){busy=false;calculating.clear();status(e.message);render()}}
async function apply(ids){
 const eligible=ids.filter(id=>canApply(get(id),states[id]));if(!eligible.length)return;
 const documentId=workspace.document_id,submitted=new Map(eligible.map(id=>[String(id),{state:states[id],revision:states[id].revision}]));
 busy=true;footer();
 try{
  const result=await bridge('apply_batch',{document_id:documentId,regenerate:preferences.regenerate,operations:eligible.map(id=>({id:String(id),revision:submitted.get(String(id)).revision}))});
  if(workspace.document_id!==documentId||result.workspace.document_id!==documentId){await read();return}
  let count=0,newer=0;const failures=result.results.filter(r=>!r.applied).length;
  for(const r of result.results){
   const old=submitted.get(String(r.id)),s=states[r.id],current=old&&s===old.state&&s.revision===old.revision&&!hasDraft(r.id);
   if(r.applied){
    count++;if(current){s.applied=old.revision;s.applied_fingerprint=result.workspace.setups.flatMap(g=>g.operations).find(c=>String(c.operation.id)===String(r.id))?.fingerprint;s.error=''}else newer++;
   }else if(current)s.error=r.error;
  }
  busy=false;snapshot(result.workspace);render();
  status('Updated and read back '+count+' operation'+(count===1?'':'s')+'. '+(failures?failures+' failed; see their cards. ':'')+(newer?'Newer edits still need Apply.':workspace.editing?'Review the open editor, then OK or Cancel.':(result.generation_note||'Regenerate and review in Fusion.')));persist();
 }catch(e){
  if(workspace.document_id!==documentId){await read();return}
  busy=false;status(e.message);footer();
 }
}

function receive(action,data){if(action==='workspace')snapshot(data);if(action==='catalog'){$('configure-machine').disabled=false;if(data.ok){catalog=data.catalog;globals();render();if(machinePending){machinePending=false;openMachine()}}else {machinePending=false;status(data.error)}}if(action==='batch_result'){busy=false;calculating.clear();if(data.error)status(data.error);else {for(const r of data.results||[]){const s=states[r.id];if(s&&s.revision===r.revision&&!r.payload.ok)s.error=r.payload.error}status('Calculation complete. Review each recipe before Apply.')}render();if(queue.size)schedule()}if(action==='save_machine'){if(data.ok){catalog=data.catalog;preferences.machine_overrides={};$('machine-config').close();change(allOps().map(c=>String(c.operation.id)));status('Machine configuration saved.')}else $('machine-error').textContent=data.error;$('machine-save').disabled=false}if(action==='error')status(data.error)}
window.fusionJavaScriptHandler={handle(action,data){try{receive(action,JSON.parse(data))}catch(e){status(e.message)}return 'OK'}};
$('operations').addEventListener('input',e=>{
 const el=e.target,id=el.dataset.id,s=states[id];if(!s||!el.dataset.field)return;
 if(el.dataset.kind==='choice')return;
 if(el.type==='range'){if(W.setInput(s,el.dataset.field,Number(el.value)))change([id]);return}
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
 const b=e.target.closest('button[data-action]');if(!b)return;const id=b.dataset.id,s=states[id];
 if(b.dataset.action==='details'){s.open=!s.open;persist();render()}
 if(b.dataset.action==='apply')apply([id]);
 if(b.dataset.action==='calculate')calculate([id],true);
 if(b.dataset.action==='reset-field'){drafts.delete(id+':'+b.dataset.key);W.setInput(s,b.dataset.key,null,true);delete s.bound_invalid_text?.[b.dataset.key];if(s.bound_modes)s.bound_modes[b.dataset.key]='percent';change([id])}
 if(b.dataset.action==='reset'){for(const [key,d] of drafts)if(d.id===id)drafts.delete(key);states[id]=W.reset(get(id),s,preferences.defaultLevel);change([id])}
});

const machineFields={min_rpm:'Minimum RPM',max_rpm:'Maximum RPM',peak_torque_rpm:'Peak torque RPM',max_feed_mm_min:'Maximum feed · mm/min',spindle_power_kw:'Spindle power · kW',power_scale:'Power calibration scale',torque_scale:'Torque calibration scale',surface_speed_scale:'Surface speed scale',chipload_scale:'Chipload scale'};
function openMachine(){const m=catalog.machines.find(m=>m.id===preferences.profile);if(!m){status('Machine configuration '+preferences.profile+' is unavailable.');return}machineDraft=m;$('machine-description').textContent=m.name;$('machine-error').textContent='';$('machine-fields').innerHTML=Object.entries(machineFields).map(([key,label])=>'<div class="row machine-field"><label for="machine-'+key+'">'+label+'</label><input id="machine-'+key+'" type="number" min="0.000001" step="any" required value="'+esc(m[key])+'"></div>').join('');status('Machine configuration loaded.');$('machine-config').showModal()}
$('configure-machine').onclick=async()=>{if(catalog.machines.some(m=>m.id===preferences.profile)){openMachine();return}machinePending=true;$('configure-machine').disabled=true;status('Loading machine configuration…');try{await bridge('catalog')}catch(e){machinePending=false;$('configure-machine').disabled=false;status(e.message)}};
$('machine-cancel').onclick=()=>$('machine-config').close();
$('machine-fields').oninput=e=>{const v=e.target.value;e.target.setAttribute('aria-invalid',v===''||!Number.isFinite(Number(v))||Number(v)<=0)};
$('auto-generate').onchange=()=>{preferences.regenerate=$('auto-generate').checked;persist()};
$('machine-form').onsubmit=async e=>{e.preventDefault();const values=Object.fromEntries(Object.keys(machineFields).map(k=>[k,Number($('machine-'+k).value)]));if(Object.values(values).some(v=>!Number.isFinite(v)||v<=0)){ $('machine-error').textContent='Enter positive values for all fields.';return}const expected={...machineDraft};delete expected.id;$('machine-save').disabled=true;try{await bridge('save_machine',{id:machineDraft.id,values,expected})}catch(e){$('machine-error').textContent=e.message;$('machine-save').disabled=false}};
$('default-level').oninput=()=>{preferences.defaultLevel=+$('default-level').value;$('default-level-value').textContent=preferences.defaultLevel+'%';persist()};
$('use-defaults').onclick=()=>{const ids=W.selected(workspace,states).map(c=>String(c.operation.id));ids.forEach(id=>{states[id].defaults.aggressiveness=preferences.defaultLevel;W.setInput(states[id],'aggressiveness',null,true)});change(ids);render()};
$('reset-selected').onclick=()=>{if(busy)return;const chosen=new Set(W.selected(workspace,states).map(c=>String(c.operation.id)));for(const [key,d] of drafts)if(chosen.has(d.id))drafts.delete(key);const ids=W.resetSelected(workspace,states,preferences.defaultLevel);change(ids);render();status('Defaults restored. Review calculations before Apply.')};
$('calculate-selected').onclick=()=>calculate(W.selected(workspace,states).map(c=>String(c.operation.id)));
$('apply-selected').onclick=()=>apply(W.selected(workspace,states).map(c=>String(c.operation.id)));
$('select-all').onclick=()=>{const list=ops().filter(c=>c.supported),value=!list.every(c=>states[c.operation.id].selected);list.forEach(c=>{states[c.operation.id].selected=value;if(!value)queue.delete(String(c.operation.id))});persist();queueAutomatic();render();schedule()};
$('units').onclick=()=>{if(drafts.size){status('Finish editing the input before changing units.');return}units=units==='mm'?'in':'mm';localStorage.setItem('cutting-data-units',units);globals();render()};
let demoWorkspace;
async function demoBridge(action,data){if(action==='save_facing_limits'){for(const c of demoWorkspace.setups.flatMap(g=>g.operations))if(c.tool.guid===data.tool_guid)(c.facing_metadata||={})[data.material]=data.limits;return {limits:data.limits,workspace:demoWorkspace}}if(action==='save_insert'){for(const c of demoWorkspace.setups.flatMap(g=>g.operations))if(c.tool.guid===data.tool_guid)c.insert_metadata=data.metadata;return {metadata:data.metadata,workspace:demoWorkspace}}if(action==='workspace')return demoWorkspace;if(action==='catalog'){receive('catalog',{ok:true,catalog:demoWorkspace.catalog});return {started:true}}if(action==='save_machine'){const m=demoWorkspace.catalog.machines.find(m=>m.id===data.id);Object.assign(m,data.values);receive('save_machine',{ok:true,catalog:demoWorkspace.catalog});return {started:true}}if(action==='calculate_batch'){demoWorkspace.busy=true;setTimeout(()=>{const results=[];for(const job of data.operations){const ctx=get(job.id),r=JSON.parse(JSON.stringify(ctx.sample_result)),f=.5+.5*job.settings.aggressiveness/100;if(r.mode==='baseline'){r.display.feeds.forEach(p=>p.value*=f);r.display.passes.forEach(p=>p.value=job.settings.pass_values[p.name]||p.value)}else{r.preset.cutting_feedrate_mm_min*=f;r.preset.doc_mm=Math.min(r.preset.doc_mm,job.settings.max_doc_mm);r.preset.woc_mm=Math.min(r.preset.woc_mm,job.settings.max_woc_mm)}ctx.result=r;ctx.result_revision=job.revision;ctx.can_apply=true;results.push({id:job.id,revision:job.revision,payload:r})}demoWorkspace.busy=false;receive('batch_result',{ok:true,results});snapshot(demoWorkspace)},250);return {started:true}}if(action==='apply_batch'){const results=[];for(const row of data.operations){const ctx=get(row.id);const r=ctx.result;if(r.mode==='baseline'){ctx.capabilities.feeds.forEach(p=>{const f=r.display.feeds.find(f=>f.name===p.name);if(f){p.display_value=f.value;p.value=p.unit_type===1?f.value/10:f.value}});ctx.capabilities.passes.forEach(p=>{const v=r.display.passes.find(v=>v.name===p.name);if(v){p.display_value=v.value;p.value=v.value/10}});if(ctx.capabilities.speed)ctx.capabilities.speed.value=r.display.rpm}else{ctx.parameters.tool_spindleSpeed.value=r.preset.spindle_speed_rpm;ctx.parameters.tool_feedCutting.value=r.preset.cutting_feedrate_mm_min;const name=ctx.operation.strategy==='bore'?'threadPitch':'maximumStepdown';ctx.parameters[name].mm=r.preset.doc_mm;const width=ctx.operation.strategy==='face'?'stepover':'optimalLoad';ctx.parameters[width].mm=r.preset.woc_mm}ctx.fingerprint+='-applied';ctx.can_apply=false;ctx.result=null;results.push({id:row.id,applied:true})}return {results,workspace:demoWorkspace}}return {}}
async function init(){theme();if(demo){$('demo-banner').hidden=false;demoWorkspace=await(await fetch('demo-workspace.json')).json()}await read();await bridge('catalog').catch(e=>status(e.message));status(demo?'Interaction preview · no Fusion changes.':'Calculations update automatically. Apply writes the ready values to Fusion.');setInterval(()=>{if(!demo&&!busy)read()},2500)}init();

const insertFields={manufacturer:['Manufacturer','text'],part_number:['Part number','text'],grade:['Grade','text'],entering_angle_deg:['Entering angle · degrees','number'],nose_radius_mm:['Nose radius · mm','number'],cutting_edge_length_mm:['Cutting edge length · mm','number']};
function openInsert(id){const c=get(id);insertDraft={id:String(id),tool_guid:c.tool.guid,expected:c.insert_metadata||null};$('insert-description').textContent=c.tool.description||c.operation.name;$('insert-fields').innerHTML=Object.entries(insertFields).map(([key,[label,type]])=>'<div class="row"><label for="insert-'+key+'">'+esc(label)+'</label><input id="insert-'+key+'" type="'+type+'" '+(type==='number'?'min="0.000001" step="any" '+(key==='entering_angle_deg'?'max="90"':''):'maxlength="200"')+' value="'+esc(c.insert_metadata?.insert?.[key]??'')+'"></div>').join('');$('insert-error').textContent=workspace.editing?'Finish the toolpath editor before saving shared tool information.':'';$('insert-save').disabled=!!workspace.editing;$('insert-config').showModal()}
$('operations').addEventListener('click',e=>{const button=e.target.closest('[data-action="insert"]');if(button)openInsert(button.dataset.id)});
$('insert-cancel').onclick=()=>$('insert-config').close();
$('insert-form').onsubmit=async e=>{e.preventDefault();const insert=Object.fromEntries(Object.entries(insertFields).map(([key,[,type]])=>{const value=$('insert-'+key).value;return [key,type==='number'?(value===''?null:Number(value)):value]}));$('insert-save').disabled=true;try{const result=await bridge('save_insert',{document_id:workspace.document_id,...insertDraft,metadata:{version:1,insert}});$('insert-config').close();snapshot(result.workspace);status('Insert information saved to tool. Calculations are unchanged.')}catch(error){$('insert-error').textContent=error.message}finally{$('insert-save').disabled=false}};

async function flushFacingLimits(){
 if(facingSaveBusy||busy||workspace.editing||drafts.size||Date.now()-lastInputAt<700)return;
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
