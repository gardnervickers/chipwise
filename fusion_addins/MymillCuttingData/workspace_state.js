/* Pure dashboard contracts. All dimensional data stays in millimeters. */
(function(root){
 let sequence=0;
 const revision=()=>Date.now().toString(36)+'-'+(++sequence);
 const primary=c=>(c.feeds||[]).find(p=>['tool_feedCutting','tool_feedCuttingRel','tool_feedPlunge'].includes(p.name))||(c.feeds||[])[0];
 const canonical=value=>Array.isArray(value)?value.map(canonical):value&&typeof value==='object'?Object.fromEntries(Object.keys(value).sort().map(k=>[k,canonical(value[k])])):value;
 const isIndexableFace=ctx=>ctx.operation?.strategy==='face'&&/face[ _-]*mill|facemill/i.test(ctx.tool?.type||'');
 const finishOnlyContour=ctx=>ctx.operation?.strategy==='contour2d'&&ctx.operation_context?.roughing_passes===false;
 const isAdaptive=ctx=>['adaptive','adaptive2d'].includes(ctx.operation?.strategy);
 const modeledAdaptive=ctx=>isAdaptive(ctx)&&profileScope(ctx).mode==='model';
 const modeCapabilities=ctx=>ctx.capabilities?.calculation_modes||{supported_modes:["default"],radial_chip_thinning_supported:false,radial_chip_thinning_choices:[null]};
 // Profiles and Cut load replace Cutting mode and Intensity. The version invalidates
 // older recipes once; saved bounds and choices are migrated, not discarded.
 const PROFILE_POLICY='cut-profiles-v1',variableRoles=['command','assumption','fixed','helix_pitch','none'];
 const legacyModeProfiles={roughing:'roughing',finishing:'wall_finishing',hsm:'roughing'};
 // An inherited mode becomes Auto; an unknown one stays visible as the saved value and is refused.
 function legacyProfile(mode){return mode==null||mode==='default'?'auto':Object.hasOwn(legacyModeProfiles,mode)?legacyModeProfiles[mode]:String(mode)}
 function profileCatalog(catalog){const p=catalog?.cutting_profiles;return p&&p.schema_version===1&&Array.isArray(p.profiles)?p:null}
 // Calculations wait while the catalogue loads; a backend without one is reported, never treated as Intensity mode.
 function catalogStatus(catalog,loaded){return profileCatalog(catalog)?'ready':catalog?.cutting_profiles?'unsupported':loaded?'missing':'loading'}
 // Tool families as the worker derives them (mymill_feeds/profile_cli.py _family and
 // fusion_tool_types.py): exact Fusion type, then the entered flute count or corner radius.
 const fusionFamilies={'flat end mill':'flat_endmill','bull nose end mill':'bullnose_endmill','ball end mill':'ball_endmill','face mill':'face_mill','chamfer mill':'chamfer_mill','engrave/chamfer mill':'chamfer_mill','drill':'drill','spot drill':'spot_drill'};
 const chipwiseFamilies=new Set([...Object.values(fusionFamilies),'single_flute_endmill']);
 const normalizedType=type=>String(type||'').toLowerCase().split(/\s+/).filter(Boolean).join(' ');
 function toolFamily(ctx,pending={}){
  // A type with no load model is 'unsupported': only Existing cutting data fits it, never an invented end mill.
  const type=normalizedType(ctx.tool?.type);
  if(type==='tap right hand'||type==='tap left hand')return 'tap';
  if(type==='thread mill')return 'thread_mill';
  if(type==='reamer')return 'reamer';
  const family=chipwiseFamilies.has(type)?type:fusionFamilies[type];if(!family)return 'unsupported';
  const values={...(ctx.tool_values||{}),...(pending||{})},g=ctx.tool?.geometry||{};
  const flutes=values.flutes??g.NOF,corner=values.corner_radius_mm??g.RE;
  if(family==='flat_endmill'){if(typeof corner==='number'&&corner>0)return 'bullnose_endmill';if(flutes===1)return 'single_flute_endmill'}
  return family;
 }
 // The adapter's profile scope decides whether a modeled profile may be offered; the legacy capabilities.mode does not.
 function profileScope(ctx){
  const scope=ctx.capabilities?.profile_scope,reason=ctx.operation_context?.profile_model_unavailable_reason;
  if(scope?.mode==='source_data')return {mode:'source_data',reason:String(scope.reason||reason||'This operation needs its existing cutting data; a modeled cut isn’t available.')};
  if(typeof reason==='string'&&reason)return {mode:'source_data',reason};
  return {mode:'model',reason:''};
 }
 const DRILL_CYCLES=['drilling','chip-breaking','deep-drilling'],TAP_CYCLES=['tapping','left-tapping','right-tapping','tapping-with-chip-breaking','left-tapping-with-chip-breaking','right-tapping-with-chip-breaking'];
 function operationProcess(ctx){
  // The one modeled process this native operation can take; hole cycles are matched by their actual cycle.
  const strategy=String(ctx.operation?.strategy||'').trim().toLowerCase(),category=ctx.capabilities?.category,context=ctx.operation_context||{},cycle=context.cycle_type;
  if(strategy==='drill'){
   if(cycle==null||DRILL_CYCLES.includes(cycle))return {process:'drilling',reason:''};
   if(TAP_CYCLES.includes(cycle))return {process:'tapping',reason:''};
   if(cycle==='reaming')return {process:'reaming',reason:''};
   return {process:null,reason:'This drilling cycle keeps its own process geometry; no modeled profile matches it.'};
  }
  if(strategy==='thread')return ctx.capabilities&&context.compensation_type!=='computer'?{process:null,reason:'Thread milling needs computer compensation for its tool-center feed.'}:{process:'thread_milling',reason:''};
  if(category&&!category.isMillingStrategy)return {process:null,reason:'This operation type has no milling load model.'};
  return {process:strategy==='bore'||strategy==='circular'?'boring':'milling',reason:''};
 }
 function feedGate(ctx,process){
  // As the worker: a modeled cut writes spindle RPM and a mm/min feed, so both controls must accept them.
  const cap=ctx.capabilities||{};if(!Array.isArray(cap.feeds)||!['milling','boring','drilling','thread_milling','reaming'].includes(process))return '';
  const name=['drilling','reaming'].includes(process)?'tool_feedPlunge':'tool_feedCutting',on=(f,key)=>!Object.hasOwn(f,key)||!!f[key];
  const writable=cap.feeds.some(f=>f?.name===name&&f.unit_type===3&&on(f,'enabled')&&on(f,'editable')&&!f.deprecated);
  return writable&&cap.speed?.name==='tool_spindleSpeed'?'':'This operation’s feed mode can’t take a calculated spindle speed and mm/min feed.';
 }
 function profileChoices(ctx,catalog,pending){
  // Profiles this operation can use, the native Auto suggestion, and why modeled ones are unavailable.
  const cat=profileCatalog(catalog);if(!cat)return null;
  const family=toolFamily(ctx,pending),scope=profileScope(ctx),op=operationProcess(ctx);
  const byId=id=>cat.profiles.find(p=>p?.id===id)||null,fits=p=>!!p&&typeof p.id==='string'&&Array.isArray(p.families)&&(p.families.includes(family)||p.families.includes('*'));
  const source=cat.profiles.find(p=>fits(p)&&p.process==='source_data')||null;
  let reason=scope.mode==='source_data'?scope.reason:op.process?feedGate(ctx,op.process):op.reason;
  const modeled=reason?[]:cat.profiles.filter(p=>fits(p)&&p.process===op.process);
  if(!reason&&!modeled.length)reason=family==='unsupported'?'This tool type has no load model.':'No cutting profile fits this tool on this operation.';
  // The native resolver: the first rule naming the operation whose profile fits the tool; a family
  // default only for an unnamed operation; otherwise Existing cutting data.
  const operation=String(ctx.operation?.strategy??'').trim().toLowerCase();
  const rule=(cat.suggestion_rules||[]).find(r=>Array.isArray(r?.operations)&&r.operations.includes(operation)&&fits(byId(r.profile)));
  const suggested=rule?.profile||(!operation&&typeof cat.family_defaults?.[family]==='string'?cat.family_defaults[family]:'source_data');
  // Like the worker, Auto keeps the existing data when the suggestion can't be modeled here.
  const auto=modeled.some(p=>p.id===suggested)?suggested:source?.id||null;
  return {process:op.process,family,rows:[...modeled,...(source?[source]:[])],modeled,catalog:cat,suggested,auto,reason,scope};
 }
 function resolution(result){
  // The worker's profile resolution, only in its canonical shape with the full catalogue entry.
  const pr=result?.ok&&result.profile_resolution;
  return pr&&typeof pr==='object'&&typeof pr.requested==='string'&&typeof pr.resolved==='string'&&pr.profile&&typeof pr.profile==='object'&&pr.profile.id===pr.resolved?pr:null;
 }
 function selectedProfile(ctx,state,catalog){
  // What the card's Profile stands for. Auto shows the worker's own resolution once it has one.
  const choices=profileChoices(ctx,catalog);if(!choices)return {choices:null,id:null,profile:null,problem:null};
  const value=state.cutting_profile,find=id=>choices.catalog.profiles.find(p=>p?.id===id)||null;
  if(value==='auto'){
   const pr=resolution(ctx.result),own=pr?.requested==='auto',id=own?pr.resolved:choices.auto,profile=own?pr.profile:find(id);
   return {choices,id,profile,auto:true,resolved:own?pr:null,label:profile?.label||id||'',problem:id?null:'none'};
  }
  if(choices.rows.some(p=>p.id===value)){const profile=find(value);return {choices,id:value,profile,auto:false,label:profile.label,problem:null}}
  const known=find(value);
  return {choices,id:value,profile:null,known,auto:false,label:known?.label||String(value??''),problem:known?'incompatible':'unknown'};
 }
 function effectiveProcess(ctx,state,catalog){
  // The process the next calculation uses: the selected profile's, or (before the catalogue) the operation's own.
  const sel=selectedProfile(ctx,state,catalog);
  if(sel.choices)return sel.profile?.process||null;
  return state.cutting_profile==='source_data'||profileScope(ctx).mode==='source_data'?'source_data':operationProcess(ctx).process;
 }
 function usesSourceData(ctx,state,catalog){return effectiveProcess(ctx,state,catalog)==='source_data'}
 function sourceReason(ctx,state,catalog){
  // Why only the existing data is used, when that is not simply the user's choice.
  const sel=selectedProfile(ctx,state,catalog),pr=sel.resolved;
  if(pr?.source==='native_context_unavailable'&&typeof pr.reason==='string'&&pr.reason)return pr.reason;
  if(!sel.choices||sel.profile?.process!=='source_data'||!sel.auto&&sel.choices.modeled.length)return '';
  return sel.choices.reason||(sel.choices.modeled.length?'Chipwise has no suggestion for this operation type; choose a profile to model it.':'');
 }
 function loadAnchors(catalog){const anchors=profileCatalog(catalog)?.load_control?.anchors;return Array.isArray(anchors)&&anchors.length?anchors:[{percent:0,label:'Chill'},{percent:50,label:'Normal'},{percent:100,label:'Heavy'}]}
 // Cut load is a position on the profile's load scale, not a percentage of force.
 function loadLabel(percent,catalog){
  if(typeof percent!=='number'||!Number.isFinite(percent)||percent<0||percent>100)return null;
  const exact=loadAnchors(catalog).find(a=>a?.percent===percent),middle=profileCatalog(catalog)?.load_control?.default_percent??50;
  return (exact?.label||(percent<middle?'Lighter':'Heavier'))+' · '+String(+percent.toFixed(1));
 }
 function freshResult(ctx,state){return ctx.result?.ok&&ctx.result_revision===state.revision?ctx.result:null}
 // Process-specific Cut load: only spindle speed moves; what stays fixed differs by process.
 const processLoadNotes={
  tapping:'Tapping: Cut load sets spindle speed within the tap’s speed range. Pitch stays fixed, so the synchronized feed follows RPM; tapping torque doesn’t drop with speed.',
  reaming:'Reaming: Cut load sets spindle speed within the reaming speed range. Feed per revolution stays fixed, so the feed follows RPM; torque doesn’t drop with speed.'};
 function loadControl(ctx,state,catalog){
  // Whether the slider can act on this profile, and the caveat to show beside it.
  if(!profileCatalog(catalog))return {enabled:false,reason:'Cut load waits for the cutting profiles to load.',note:''};
  const sel=selectedProfile(ctx,state,catalog),process=sel.profile?.process;
  if(sel.problem)return {enabled:false,reason:'Choose an available profile to use Cut load.',note:''};
  if(process==='source_data'){const why=sourceReason(ctx,state,catalog);return {enabled:false,reason:(why?'Existing cutting data only: '+why+' ':'')+'Existing cutting data has no load model, so Cut load doesn’t change it.',note:''}}
  const load=freshResult(ctx,state)?.load_diagnostics;
  const note=load&&load.status!=='applied'?'Cut load wasn’t applied to this result.':processLoadNotes[process]||'';
  return {enabled:true,reason:'',note};
 }
 function planNotes(ctx){
  // Structured notes from the result plan; an unknown severity is shown as a warning.
  const notes=ctx.result?.ok&&ctx.result.plan?.notes;
  return (Array.isArray(notes)?notes:[]).filter(n=>n&&typeof n.text==='string'&&n.text).map(n=>({code:String(n.code??''),severity:['info','warning','error'].includes(n.severity)?n.severity:'warning',text:n.text}));
 }
 function resultBlocker(ctx,state,catalog){
  // A calculated result that must not be applied as it stands, with the reason. New results
  // carry the full profile, a Cut load report and a pass plan; anything else is refused.
  const r=ctx.result;if(!r?.ok)return null;
  const pr=resolution(r);
  if(!pr)return 'This Chipwise backend returned no cutting profile; update the add-in before Apply.';
  const cat=profileCatalog(catalog);if(cat&&pr.catalog_version!==cat.catalog_version)return 'This result used another version of the cutting profiles; recalculate before Apply.';
  if(pr.requested!==state.cutting_profile)return 'This result was calculated for another profile.';
  if(state.cutting_profile!=='auto'&&pr.resolved!==state.cutting_profile)return 'Chipwise calculated '+(pr.profile.label||pr.resolved)+' instead of the selected profile.';
  const load=r.load_diagnostics,source=pr.profile.process==='source_data';
  if(!load||typeof load!=='object')return 'This result has no Cut load report; update the add-in before Apply.';
  // Existing cutting data has no load model, so its result ignores the slider.
  if(source?load.status!=='not_modeled':load.status!=='applied')return 'Cut load wasn’t applied to this result; recalculate before Apply.';
  if(!source&&(typeof load.cut_load_percent!=='number'||Math.abs(load.cut_load_percent-state.cut_load_percent)>1e-9))return 'This result was calculated for another Cut load position.';
  const vars=r.plan?.variables;if(!vars||typeof vars!=='object')return 'This result has no pass plan; update the add-in before Apply.';
  for(const axis of ['doc','woc'])if(vars[axis]&&!variableRoles.includes(vars[axis].role))return 'The result plan has an unrecognized '+(axis==='doc'?'stepdown':'width')+' role; update the palette before Apply.';
  const error=planNotes(ctx).find(n=>n.severity==='error');
  return error?error.text:null;
 }
 function resolvedBounds(ctx,state){const r=ctx.result,b=resolution(r)?.requested===state.cutting_profile&&r.resolved_bounds;return b&&typeof b==='object'?b:null}
 function fixedWidth(ctx,state,catalog){
  // The width a profile fixes, in mm, when it is a share of the cutter diameter.
  const sel=selectedProfile(ctx,state,catalog),woc=sel.profile?.bounds?.woc,g=ctx.tool?.geometry||{},d=g.DC*(ctx.tool?.unit==='inches'?25.4:1);
  return woc?.fixed===true&&(woc.basis||'diameter')==='diameter'&&Number.isFinite(woc.minimum_ratio*d)?{profile:sel.profile,ratio:woc.minimum_ratio,mm:woc.minimum_ratio*d}:null;
 }
 function unusedBound(ctx,state,key,catalog){
  // A saved Max WOC below the width a profile fixes is a conflict the worker refuses; say so beside it.
  const fixed=key==='max_woc_mm'&&state.overrides?.[key]&&fixedWidth(ctx,state,catalog);if(!fixed)return '';
  const share=String(+(fixed.ratio*100).toFixed(1))+'% of diameter';
  return state.max_woc_mm<fixed.mm-1e-9?fixed.profile.label+' fixes WOC at '+share+'; this smaller Max WOC conflicts. Clear it to calculate.':fixed.profile.label+' fixes WOC at '+share+'.';
 }
 function noteMigration(state,from){state.profile_migration={from:{...state.profile_migration?.from,...from},notice:true}}
 function adoptLegacyLoad(state,legacy,saved){
  // The old Intensity attribute is read once, only while the document has no Cut load
  // of its own, keeping its numeric position. It is never written or cleared.
  if(state.load_migrated)return false;
  state.load_migrated=true;
  if(saved&&typeof saved==='object'&&Object.hasOwn(saved,'cut_load_percent'))return false;
  if(typeof legacy!=='number'||!Number.isFinite(legacy))return false;
  state.legacy_load_seen=true;noteMigration(state,{intensity:legacy});
  return setInput(state,'cut_load_percent',legacy);
 }
 // Tool JSON read back after a native Apply differs from what was read before it only in the
 // last bits of a millimeter value (54.665127 -> 54.66512700000001), far below any real change.
 const sameLength=(a,b)=>Math.abs(a-b)<=1e-9*Math.max(1,Math.abs(a),Math.abs(b));
 // Fusion fills an unset (zero) tip diameter on native Apply: a flat end mill's with DC, a face
 // mill's with DC-2*RE. Both describe the same cutter; any other tip diameter is a real change.
 const nativeTips={'flat end mill':g=>g.DC,'face mill':g=>g.DC-2*g.RE};
 function normalizedGeometry(type,geometry){
  const fill=nativeTips[normalizedType(type)],tip=geometry?.['tip-diameter'],value=fill&&geometry?fill(geometry):NaN;
  if(Number.isFinite(value)&&(tip===0||typeof tip==='number'&&sameLength(tip,value)))return {...geometry,'tip-diameter':value};
  return geometry;
 }
 function sameGeometry(a,b){
  if(typeof a==='number'&&typeof b==='number')return sameLength(a,b);
  if(!a||!b||typeof a!=='object'||typeof b!=='object'||Array.isArray(a)!==Array.isArray(b))return Object.is(a,b);
  const keys=Object.keys(a);return keys.length===Object.keys(b).length&&keys.every(k=>Object.hasOwn(b,k)&&sameGeometry(a[k],b[k]));
 }
 function sameIdentity(saved,current){
  // Whether saved palette choices belong to this operation's tool. Only this match is tolerant:
  // calculations, fingerprints and stale-result checks still use Fusion's exact values.
  if(saved===current)return true;
  try{
   const a=JSON.parse(saved),b=JSON.parse(current);if(!Array.isArray(a)||!Array.isArray(b)||a.length!==b.length)return false;
   return a.every((part,i)=>i===3?sameGeometry(normalizedGeometry(a[1],part),normalizedGeometry(b[1],b[3])):JSON.stringify(canonical(part))===JSON.stringify(canonical(b[i])));
  }catch(_){return false}
 }
 function identity(ctx){return JSON.stringify(canonical([ctx.tool?.guid,ctx.tool?.type,ctx.tool?.unit,normalizedGeometry(ctx.tool?.type,ctx.tool?.geometry),ctx.preset_id,ctx.capabilities?.mode,"automatic-speed-v2",ctx.capabilities?.speed?.name,(ctx.capabilities?.feeds||[]).map(p=>p.name).sort(),...(isIndexableFace(ctx)?['facing-limits-v1']:[])]))}
 // The feed per revolution older palettes seeded from the operation's current feeds.
 function legacyDrillFeed(p,rpm){return p.tool_feedPerRevolution?.mm||(rpm?p.tool_feedPlunge?.value/rpm:0)||null}
 function initial(ctx,previous){
  const p=ctx.parameters||{},c=ctx.capabilities||{},g=ctx.tool?.geometry||{},scale=ctx.tool?.unit==='inches'?25.4:1;
  const rpm=p.tool_spindleSpeed?.value||0;
  const state={identity:identity(ctx),revision:revision(),selected:!!ctx.supported,open:false,baseline:{},pass_values:{}};
  // Bounds search the selected profile's range until the user enters one. Existing cutting
  // data uses its own pass values instead, so no operation needs another default.
  state.max_doc_mm=null;state.doc_default_policy='profile';
  state.min_doc_mm=null;state.plunge_feed_mm_min=null;
  state.face_chipload_min_mm=null;state.face_chipload_max_mm=null;state.face_max_axial_doc_mm=null;
  if(isIndexableFace(ctx))state.doc_default_policy='declared-axial-limit';
  state.max_woc_mm=null;
  state.cutting_profile='auto';state.cut_load_percent=50;state.radial_chip_thinning=null;state.adaptive_radial_policy=isAdaptive(ctx)?'depth_first':null;
  state.surface_speed_min_m_min=null;state.surface_speed_max_m_min=null;state.rpm_cap=null;
  state.face_feed_per_tooth_mm=g.NOF&&rpm?p.tool_feedCutting?.value/(rpm*g.NOF):0;
  // Max feed/rev is a hard ceiling only when the user enters one; the profile's drill data decides
  // otherwise. Fusion's current feed is never the reference, so Apply and reload can't ratchet it down.
  state.drill_feed_per_rev_mm=null;
  state.hole_depth_mm=null;state.pilot_diameter_mm=null;
  for(const f of c.feeds||[])state.baseline[f.name]=f.display_value;
  if(c.speed)state.baseline[c.speed.name]=c.speed.value;
  for(const p of c.passes||[])state.pass_values[p.name]=p.display_value;
  state.defaults={cutting_profile:'auto',cut_load_percent:50,radial_chip_thinning:null,adaptive_radial_policy:state.adaptive_radial_policy,face_chipload_min_mm:null,face_chipload_max_mm:null,face_max_axial_doc_mm:null,min_doc_mm:null,plunge_feed_mm_min:null,max_doc_mm:state.max_doc_mm,max_woc_mm:state.max_woc_mm,face_feed_per_tooth_mm:state.face_feed_per_tooth_mm,drill_feed_per_rev_mm:state.drill_feed_per_rev_mm,operation_engagement:operationEngagement(ctx),hole_depth_mm:null,pilot_diameter_mm:null,rpm_cap:null,surface_speed_min_m_min:null,surface_speed_max_m_min:null};
  for(const [key,value] of Object.entries(state.baseline))state.defaults['baseline:'+key]=value;
  for(const [key,value] of Object.entries(state.pass_values))state.defaults['pass_values:'+key]=value;
  state.overrides={};state.bound_default_policy='profile-auto-v1';state.plunge_default_policy='finishing-positioning-v1';state.calculation_default_policy='facing-circle-adaptive-depth-v1';state.profile_policy=PROFILE_POLICY;
  if(previous&&sameIdentity(previous.identity,state.identity)){
   // The saved identity follows Fusion's latest read-back, so a later Apply compares with it.
   previous.identity=state.identity;
   const previousHadDefaults=!!previous.defaults;
   if(Object.hasOwn(previous,'adaptive_radial_policy')&&!Object.hasOwn(previous.defaults||{},'adaptive_radial_policy'))(previous.overrides||={}).adaptive_radial_policy=true;
   if(previous.bound_default_policy!==state.bound_default_policy){
    previous.revision=revision();previous.applied=null;
   }
   if(previous.profile_policy!==PROFILE_POLICY){
    // Cutting mode and Intensity become Profile and Cut load. Explicit choices keep
    // their meaning or numeric position; inherited ones take the new defaults.
    const mode=previous.calculation_mode,level=previous.aggressiveness,from={};
    const explicit=key=>previous.overrides?.[key]===true||!previousHadDefaults&&Object.hasOwn(previous,key)&&previous[key]!==(key==='aggressiveness'?50:'default');
    if(!Object.hasOwn(previous,'cutting_profile')){previous.cutting_profile=explicit('calculation_mode')?legacyProfile(mode):'auto';if(previous.cutting_profile!=='auto'){(previous.overrides||={}).cutting_profile=true;from.calculation_mode=mode}}
    if(!Object.hasOwn(previous,'cut_load_percent')){const own=explicit('aggressiveness')&&level!==undefined;previous.cut_load_percent=own?level:50;if(own){(previous.overrides||={}).cut_load_percent=true;from.intensity=level}}
    for(const key of ['calculation_mode','aggressiveness']){delete previous[key];if(previous.defaults)delete previous.defaults[key];if(previous.overrides)delete previous.overrides[key]}
    if(Object.keys(from).length)noteMigration(previous,from);
    previous.profile_policy=PROFILE_POLICY;previous.revision=revision();previous.applied=null;
   }
   // Older palettes seeded Max feed/rev from Fusion's current feed. That inherited value becomes the
   // profile's own data; a declared ceiling, or its invalid text, stays the user's.
   const drillKey='drill_feed_per_rev_mm',drillDeclared=Object.hasOwn(previous.bound_invalid_text||{},drillKey)||(previousHadDefaults?previous.overrides?.[drillKey]===true:previous[drillKey]!=null&&!Object.is(previous[drillKey],legacyDrillFeed(p,rpm)));
   if(!drillDeclared){
    if(previous[drillKey]!=null){previous.revision=revision();previous.applied=null}
    previous[drillKey]=null;if(previous.overrides)previous.overrides[drillKey]=false;
   }
   if(!previous.defaults){
    previous.defaults=state.defaults;previous.overrides={};
    for(const [key,value] of Object.entries(state.defaults))if(readField(previous,key)!==value)previous.overrides[key]=true;
   }
   previous.defaults[drillKey]=null;
   if(!isIndexableFace(ctx)){
    const knownPolicy=['flute80-diameter100','contour-flute100-allowance025-v1','profile-auto-v1'].includes(previous.bound_default_policy);
    for(const key of ['max_doc_mm','max_woc_mm']){
     const inherited=previousHadDefaults&&knownPolicy&&previous.overrides&&previous.overrides[key]!==true&&Object.hasOwn(previous.defaults,key)&&Object.is(previous[key],previous.defaults[key]);
     // Legacy scalars without inherited-value provenance remain user choices,
     // even when they happen to equal the newly introduced default.
     if(!inherited&&Object.hasOwn(previous,key))(previous.overrides||={})[key]=true;
     if(!Object.is(previous.defaults[key],state.defaults[key])){
      if(inherited)previous[key]=state[key];
      previous.defaults[key]=state.defaults[key];previous.revision=revision();previous.applied=null;
     }
    }
    previous.doc_default_policy=state.doc_default_policy;
   }
   // New controls inherit defaults without resetting saved operation bounds.
   for(const key of ['cutting_profile','cut_load_percent','radial_chip_thinning','adaptive_radial_policy','min_doc_mm','plunge_feed_mm_min']){
    if(!Object.hasOwn(previous,key)){previous[key]=state[key];previous.revision=revision();previous.applied=null}
    previous.defaults[key]=state.defaults[key];
   }
   if(previous.plunge_default_policy!==state.plunge_default_policy){previous.plunge_default_policy=state.plunge_default_policy;previous.revision=revision();previous.applied=null}
   if(previous.calculation_default_policy!==state.calculation_default_policy){previous.calculation_default_policy=state.calculation_default_policy;previous.revision=revision();previous.applied=null}
   previous.bound_default_policy=state.bound_default_policy;
   return previous;
  }
  return state;
 }
 function ensureFacingMaterial(ctx,state,material){
  if(!isIndexableFace(ctx))return false;
  const saved=ctx.facing_metadata?.[material],signature=JSON.stringify(saved||null),same=state.face_limits_material===material;
  if(same&&(state.facing_dirty||state.facing_saved_signature===signature))return false;
  const keys=['face_chipload_min_mm','face_chipload_max_mm','face_max_axial_doc_mm'];
  const values=saved?[saved.chipload_mm.minimum,saved.chipload_mm.maximum,saved.max_axial_doc_mm]:[null,null,null];
  const changed=keys.some((key,i)=>state[key]!==values[i])||!same;
  keys.forEach((key,i)=>{state[key]=values[i];state.defaults[key]=values[i];delete state.overrides[key]});
  // The operation's Max stepdown follows the material's axial limit only while inherited;
  // an explicit value (or invalid text) is the user's own ceiling and survives the change.
  state.defaults.max_doc_mm=values[2];if(!state.overrides.max_doc_mm)state.max_doc_mm=values[2];
  state.face_limits_material=material;state.facing_saved_signature=signature;state.facing_dirty=false;
  if(!same&&!state.overrides.max_doc_mm)delete state.bound_invalid_text?.max_doc_mm;
  if(changed){state.revision=revision();state.applied=null;state.error=''}
  return changed;
 }
 function facingSources(ctx,state){
  // Limits already saved on this tool for other materials; the face mill has no built-in defaults.
  return Object.entries(ctx.facing_metadata||{}).filter(([material,saved])=>material!==state.face_limits_material&&saved&&[saved.chipload_mm?.minimum,saved.chipload_mm?.maximum,saved.max_axial_doc_mm].every(v=>typeof v==='number'&&Number.isFinite(v)&&v>0)&&saved.chipload_mm.minimum<=saved.chipload_mm.maximum).map(([material,saved])=>({material,saved}));
 }
 function facingLimits(state){return {chipload_mm:{minimum:state.face_chipload_min_mm,maximum:state.face_chipload_max_mm},max_axial_doc_mm:state.face_max_axial_doc_mm,source:'User-entered tool facing limits',basis:'user_assumption'}}
 function validFacingLimits(state){const v=[state.face_chipload_min_mm,state.face_chipload_max_mm,state.face_max_axial_doc_mm];return v.every(x=>typeof x==='number'&&Number.isFinite(x)&&x>0)&&v[0]<=v[1]}
 function readField(state,key){const parts=key.split(':');return parts.length===2?state[parts[0]][parts[1]]:state[key]}
 function setInput(state,key,value,empty=false){
  const inherited=empty&&Object.hasOwn(state.defaults||{},key),next=inherited?state.defaults[key]:value;
  const override=!empty,changed=!Object.is(readField(state,key),next)||!!state.overrides?.[key]!==override;
  const parts=key.split(':');if(parts.length===2)state[parts[0]][parts[1]]=next;else state[key]=next;
  (state.overrides||= {})[key]=override;
  if(key==='face_max_axial_doc_mm'&&state.doc_default_policy==='declared-axial-limit'){state.defaults.max_doc_mm=next;if(!state.overrides.max_doc_mm)state.max_doc_mm=next}
  return changed;
 }
 function boundBasis(ctx,state,key){
  const g=ctx.tool?.geometry||{},factor=ctx.tool?.unit==='inches'?25.4:1;
  // A bore's percentage is of the operation's own helix pitch.
  if(key==='max_doc_mm'||key==='min_doc_mm')return isIndexableFace(ctx)?state.face_max_axial_doc_mm:ctx.operation.strategy==='bore'?ctx.parameters?.threadPitch?.mm??state.defaults.max_doc_mm:g.LCF*factor;
  if(key==='max_woc_mm')return g.DC*factor;
  return state.defaults?.[key];
 }
 function boundMode(state,key){return state.bound_modes?.[key]||'percent'}
 function boundDisplay(ctx,state,key,unitScale=1){const value=readField(state,key);return boundMode(state,key)==='percent'?value/boundBasis(ctx,state,key)*100:value/unitScale}
 function setBoundInput(ctx,state,key,value,empty=false,unitScale=1){return setInput(state,key,boundMode(state,key)==='percent'?value*boundBasis(ctx,state,key)/100:value*unitScale,empty)}
 function boundInputText(ctx,state,key,unitScale=1){
  // Overridden value without its unit (the toggle shows the unit); empty when inherited.
  if(Object.hasOwn(state.bound_invalid_text||{},key))return state.bound_invalid_text[key];
  if(!state.overrides?.[key])return '';
  const value=boundDisplay(ctx,state,key,unitScale);
  return Number.isFinite(value)?String(+value.toFixed(boundMode(state,key)==='percent'?2:unitScale===1?3:4)):'';
 }
 function boundPlaceholder(ctx,state,key,unitScale=1,unitLabel='mm'){
  // The inherited default in both forms, e.g. "80% · 20.8 mm"; a profile range once calculated.
  const value=state.defaults?.[key],basis=boundBasis(ctx,state,key),text=v=>String(+(v/unitScale).toFixed(unitScale===1?2:3))+' '+unitLabel;
  if(value==null||!Number.isFinite(+value)){
   if(!['min_doc_mm','max_doc_mm','max_woc_mm'].includes(key))return 'Auto';
   const range=resolvedBounds(ctx,state)?.[key==='max_woc_mm'?'woc_mm':'doc_mm'],v=range?.[key==='min_doc_mm'?'minimum':'maximum'];
   return typeof v==='number'&&Number.isFinite(v)?'Profile · '+text(v):'Profile default';
  }
  const length=text(value);
  return Number.isFinite(basis)&&basis>0?String(+(value/basis*100).toFixed(1))+'% · '+length:length;
 }
 function boundText(ctx,state,key,unitScale=1){
  if(Object.hasOwn(state.bound_invalid_text||{},key))return state.bound_invalid_text[key];
  if(readField(state,key)==null)return '';  // the profile's own range
  const value=boundDisplay(ctx,state,key,unitScale);
  return Number.isFinite(value)?String(+value.toFixed(boundMode(state,key)==='percent'?2:6))+(boundMode(state,key)==='percent'?'%':''):'';
 }
 function setBoundText(ctx,state,key,text,unitScale=1,bareMode='length'){
  // Empty text restores the default. A trailing % or a length unit picks the
  // mode; a bare number uses bareMode (the palette passes its unit toggle).
  const raw=text.trim();(state.bound_invalid_text||={});
  if(!raw){delete state.bound_invalid_text[key];(state.bound_modes||={})[key]='percent';return setInput(state,key,null,true)}
  const match=raw.match(/^([+]?(?:\d+(?:\.\d*)?|\.\d+))\s*(%|mm|in|")?$/i);
  if(!match){const changed=state.bound_invalid_text[key]!==text;state.bound_invalid_text[key]=text;return setInput(state,key,NaN)||changed}
  delete state.bound_invalid_text[key];(state.bound_modes||={})[key]=match[2]==='%'?'percent':match[2]?'length':bareMode;
  return setBoundInput(ctx,state,key,Number(match[1]),false,unitScale);
 }
 function reset(ctx,state){
  // Auto profile, Normal load and inherited bounds; original source values, facing limits and selection stay.
  const next=initial(ctx,null);
  const freshDefaults=next.defaults;
  next.defaults={...state.defaults};
  for(const key of ['cutting_profile','cut_load_percent','adaptive_radial_policy'])next.defaults[key]=freshDefaults[key];
  for(const key of ['calculation_mode','aggressiveness'])delete next.defaults[key];
  if(!isIndexableFace(ctx))for(const key of ['max_doc_mm','max_woc_mm'])next.defaults[key]=freshDefaults[key];
  for(const key of Object.keys(next.defaults))setInput(next,key,null,true);
  if(isIndexableFace(ctx)){for(const key of ['face_chipload_min_mm','face_chipload_max_mm','face_max_axial_doc_mm']){next[key]=state[key];next.overrides[key]=state.overrides?.[key]||false}next.face_limits_material=state.face_limits_material;next.facing_saved_signature=state.facing_saved_signature;next.facing_dirty=state.facing_dirty;next.defaults.max_doc_mm=next.face_max_axial_doc_mm;next.max_doc_mm=next.face_max_axial_doc_mm}
  // What the document holds is kept, so the reset is written rather than undone, and an
  // old Intensity attribute that was already migrated is not read again.
  next.open=state.open;next.selected=state.selected;for(const key of ['doc_settings','load_migrated','legacy_load_seen'])if(Object.hasOwn(state,key))next[key]=state[key];return next;
 }
 function resetSelected(workspace,states){
  const ids=[];for(const ctx of selected(workspace,states)){const id=String(ctx.operation.id);states[id]=reset(ctx,states[id]);ids.push(id)}return ids;
 }
 // Engine notes that report a real problem with the cut, by type; each gets a short card line and flags
 // Needs attention, however long the engine's own text is. Everything else is an assumption or explanation.
 const problemNotes=[
  [/deflects about [\d.]+ mm, ([\d.]+)x its/i,m=>'Deflection '+m[1]+'× the tool’s limit.'],
  [/No cut fits the normal envelope/i,()=>'Lighter fallback cut: tool too flexible.'],
  [/below the chipload range minimum/i,()=>'Chip below minimum: cutter may rub.'],
  [/outside the usual reaming allowance/i,()=>'Reaming stock outside 0.1–0.2 mm.'],
  [/Spindle minimum exceeds the tap speed range/i,()=>'Spindle too fast for this tap.'],
  [/major diameter is estimated/i,()=>'Thread diameter estimated.'],
 ];
 function warningSummary(warnings){
  // Older engines reported a ramp that does not exist with a raw reason code; drop those.
  const details=[...new Set((warnings||[]).filter(text=>text&&!/^Ramp feed preserved or omitted: (unsupported_operation_entry|entry_disabled_or_unknown)\.?$/.test(text)))],short=[],issues=[];
  for(const text of details){
   const problem=problemNotes.map(([pattern,label])=>{const m=text.match(pattern);return m&&label(m)}).find(Boolean);
   if(problem){short.push(problem);issues.push(problem)}
   else if(/stickout.*proxy/i.test(text))short.push('Verify tool stickout.');
   else if(/missing helix angle/i.test(text))short.push('Helix angle assumed.');
   else if(/face.*generic|facing.*generic|insert.*not modeled/i.test(text))short.push('Generic face-mill estimate.');
   else if(!/generic cutting.speed starting|RPM is calculated|previous RPM/i.test(text))short.push(text);
  }
  // Cards show only short notes; long engine explanations stay in Details and are counted.
  const unique=[...new Set(short)],brief=unique.filter(text=>text.length<=60);
  return {summary:unique.join(' '),details,brief,more:unique.length-brief.length,issues:[...new Set(issues)]};
 }
 function setupMaterial(workspace,configs,id,fallback){
  let material=fallback||'';
  for(const setup of workspace.setups){material=configs[setup.id]?.material||material;if(String(setup.id)===String(id))return material}
  return material;
 }
 function invalidFields(ctx,state,catalog){
  const bad={},cap=ctx.capabilities||{},strategy=ctx.operation.strategy;
  const modes=modeCapabilities(ctx);
  // An unknown or incompatible profile stays visible and is refused once the catalogue is known.
  if(catalog!==undefined&&selectedProfile(ctx,state,catalog).problem)bad.cutting_profile=true;
  if(typeof state.cut_load_percent!=='number'||!Number.isFinite(state.cut_load_percent)||state.cut_load_percent<0||state.cut_load_percent>100)bad.cut_load_percent=true;
  if(!modes.radial_chip_thinning_choices.some(value=>Object.is(value,state.radial_chip_thinning)))bad.radial_chip_thinning=true;
  const process=effectiveProcess(ctx,state,catalog),source=process==='source_data';
  if(isAdaptive(ctx)&&!source&&!['depth_first','preserve'].includes(state.adaptive_radial_policy))bad.adaptive_radial_policy=true;
  const check=(key,value,zero=false)=>{if(value==null||!Number.isFinite(+value)||(zero?+value<0:+value<=0))bad[key]=true};
  // Only the fields the selected profile uses are checked, so a hidden field never blocks.
  if(source){
   if(cap.speed)check('baseline:'+cap.speed.name,state.baseline[cap.speed.name]);
   for(const f of cap.feeds||[])check('baseline:'+f.name,state.baseline[f.name],f!==primary(cap));
   for(const p of cap.passes||[])check('pass_values:'+p.name,state.pass_values[p.name]);
  }else{
   // An indexable face mill inherits its stepdown from the axial limit; flag only the missing limit.
   const inheritsMissingAxial=isIndexableFace(ctx)&&!state.overrides?.max_doc_mm&&!(state.face_max_axial_doc_mm>0);
   // An inherited empty bound is the profile's own range.
   const profileRange=key=>!state.overrides?.[key]&&state[key]==null,depth=passDepth(process),width=process==='milling';
   if(depth&&!inheritsMissingAxial&&!profileRange('max_doc_mm'))check('max_doc_mm',state.max_doc_mm);
   if(depth&&state.min_doc_mm!=null){
    check('min_doc_mm',state.min_doc_mm);
    if(state.max_doc_mm!=null&&+state.min_doc_mm>+state.max_doc_mm)bad.min_doc_mm=bad.max_doc_mm=true;
   }
   if(width&&!profileRange('max_woc_mm')){check('max_woc_mm',state.max_woc_mm);const fixed=fixedWidth(ctx,state,catalog);if(fixed&&+state.max_woc_mm<fixed.mm-1e-9)bad.max_woc_mm=true}
   if(['face','drill','thread'].includes(strategy)){
    if(speedRange(ctx,process)&&(state.surface_speed_min_m_min!=null||state.surface_speed_max_m_min!=null)){
     check('surface_speed_min_m_min',state.surface_speed_min_m_min);check('surface_speed_max_m_min',state.surface_speed_max_m_min);
     if(+state.surface_speed_min_m_min>+state.surface_speed_max_m_min){bad.surface_speed_min_m_min=bad.surface_speed_max_m_min=true}
    }
    if(state.rpm_cap!=null)check('rpm_cap',state.rpm_cap);
   }
   if(strategy==='face'){if(isIndexableFace(ctx)){for(const key of ['face_chipload_min_mm','face_chipload_max_mm','face_max_axial_doc_mm'])check(key,state[key]);if(+state.face_chipload_min_mm>+state.face_chipload_max_mm)bad.face_chipload_min_mm=bad.face_chipload_max_mm=true}else check('face_feed_per_tooth_mm',state.face_feed_per_tooth_mm);}
   if(process==='drilling'&&state.drill_feed_per_rev_mm!=null)check('drill_feed_per_rev_mm',state.drill_feed_per_rev_mm);
   if(['drilling','reaming'].includes(process)&&state.hole_depth_mm!=null)check('hole_depth_mm',state.hole_depth_mm);
   // A pilot hole is smaller than the tool that opens or finishes it.
   if(pilotProcess(ctx,process)&&state.pilot_diameter_mm!=null){const g=ctx.tool?.geometry||{},diameter=(g.DC||0)*(ctx.tool?.unit==='inches'?25.4:1);check('pilot_diameter_mm',state.pilot_diameter_mm);if(+state.pilot_diameter_mm>=diameter)bad.pilot_diameter_mm=true}
  }
  if(supportsPlunge(ctx,state,catalog)&&state.plunge_feed_mm_min!=null)check('plunge_feed_mm_min',state.plunge_feed_mm_min);
  // Max stepdown is a search ceiling; the calculator intersects it with tool
  // reach and declared axial limits. A hard minimum or radial/pass bound still
  // cannot exceed its applicable basis.
  for(const key of ['min_doc_mm','max_woc_mm',...Object.keys(state.pass_values||{}).map(k=>'pass_values:'+k)]){
   const relevant=key.startsWith('pass_values:')?source:key==='max_woc_mm'?process==='milling':passDepth(process);
   if(relevant){const basis=boundBasis(ctx,state,key);if(Number.isFinite(basis)&&readField(state,key)>basis+1e-9)bad[key]=true}
  }
  return bad;
 }
 // A surface-speed range for facing, drilling, tapping and thread milling; reaming uses its own speed table.
 function speedRange(ctx,process){return ['face','drill','thread'].includes(ctx.operation?.strategy)&&process!=='reaming'&&process!=='source_data'}
 // Processes with an ordinary stepdown (or a bore's helix pitch) to bound.
 function passDepth(process){return process==='milling'||process==='boring'}
 // Twist drills, taps (their tap drill) and reamers take a pilot hole; spot drills don't.
 function pilotProcess(ctx,process){return process==='tapping'||process==='reaming'||process==='drilling'&&isTwistDrill(ctx)}
 const pilotLabels={drilling:'Pilot hole',tapping:'Tap drill',reaming:'Pilot hole'};
 function missingInputs(ctx,state,catalog){
  // Declared inputs the selected profile needs and the operation doesn't provide, plus any the worker
  // reported for this revision. Each names its palette field, or none when Fusion owns it.
  if(usesSourceData(ctx,state,catalog))return [];
  const process=effectiveProcess(ctx,state,catalog),context=ctx.operation_context||{},rows=[];
  const known=v=>typeof v==='number'&&Number.isFinite(v)&&v>0;
  if(process==='drilling'&&state.hole_depth_mm==null&&!known(context.hole_depth_mm)&&!known(context.cut_depth_mm))rows.push({key:'hole_depth_mm',label:'Hole depth',unit:'mm',field:'hole_depth_mm'});
  if(process==='reaming'&&state.pilot_diameter_mm==null&&!known(context.pilot_diameter_mm))rows.push({key:'pilot_diameter_mm',label:'Pilot hole',unit:'mm',field:'pilot_diameter_mm'});
  const failure=state.failure?.revision===state.revision?state.failure:null;
  for(const m of Array.isArray(failure?.missing)?failure.missing:[])if(m&&typeof m.key==='string'&&!rows.some(r=>r.key===m.key))rows.push({key:m.key,label:String(m.label||m.key),unit:m.unit,field:['hole_depth_mm','pilot_diameter_mm'].includes(m.key)?m.key:null});
  return rows;
 }
 function operationEngagement(ctx){
  // The operation's own stepdown and engagement; roughing keeps them as given.
  if(!['adaptive','adaptive2d'].includes(ctx.operation?.strategy))return undefined;
  const p=ctx.parameters||{},doc=p.maximumStepdown?.mm,woc=p.optimalLoad?.mm;
  return Number.isFinite(doc)&&doc>0&&Number.isFinite(woc)&&woc>0?{doc_mm:doc,woc_mm:woc}:undefined;
 }
 function supportsPlunge(ctx,state,catalog){
  // The plunge override applies to ordinary milling profiles only; hole, thread and bore
  // processes keep their own entry feed, and existing cutting data edits its plunge feed directly.
  const cap=ctx.capabilities||{};
  return effectiveProcess(ctx,state||{},catalog)==='milling'&&!cap.synchronized&&!cap.css&&!['drill','thread'].includes(ctx.operation?.strategy);
 }
 function settings(ctx,state,global,setup,catalog){
  const baseline={...state.baseline},process=effectiveProcess(ctx,state,catalog),drill=ctx.operation.strategy==='drill';
  // Every request sends Profile and Cut load; existing cutting data also gets its starting values.
  return {cutting_profile:state.cutting_profile,cut_load_percent:state.cut_load_percent,radial_chip_thinning:state.radial_chip_thinning,adaptive_radial_policy:isAdaptive(ctx)&&process!=='source_data'?state.adaptive_radial_policy:undefined,facing_limits:isIndexableFace(ctx)?{chipload_mm:{minimum:state.face_chipload_min_mm,maximum:state.face_chipload_max_mm},max_axial_doc_mm:state.face_max_axial_doc_mm,source:!state.facing_dirty&&ctx.facing_metadata?.[state.face_limits_material]?.source||'User-entered facing limits',basis:!state.facing_dirty&&ctx.facing_metadata?.[state.face_limits_material]?.basis||'user_assumption'}:undefined,material:setup?.material||global.material,machine_profile:setup?.profile||global.profile,machine_overrides:{...global.machine_overrides},plunge_feed_mm_min:supportsPlunge(ctx,state,catalog)?state.plunge_feed_mm_min:undefined,min_doc_mm:passDepth(process)?state.min_doc_mm:undefined,max_doc_mm:state.max_doc_mm,max_woc_mm:state.max_woc_mm,surface_speed_m_min:speedRange(ctx,process)&&(state.surface_speed_min_m_min!=null||state.surface_speed_max_m_min!=null)?{minimum:state.surface_speed_min_m_min,maximum:state.surface_speed_max_m_min}:undefined,rpm_cap:state.rpm_cap,face_feed_per_tooth_mm:state.face_feed_per_tooth_mm,drill_feed_per_rev_mm:state.drill_feed_per_rev_mm,operation_engagement:operationEngagement(ctx),hole_depth_mm:drill&&['drilling','reaming'].includes(process)&&state.hole_depth_mm!=null?state.hole_depth_mm:undefined,pilot_diameter_mm:drill&&pilotProcess(ctx,process)&&state.pilot_diameter_mm!=null?state.pilot_diameter_mm:undefined,baseline,pass_values:{...state.pass_values}};
 }
 function needsCalculation(ctx,state){
  return !(ctx.result?.ok&&ctx.result_revision===state.revision)&&!(state.applied===state.revision&&state.applied_fingerprint===ctx.fingerprint);
 }
 function attemptKey(ctx,state){return JSON.stringify([ctx.fingerprint,state.revision])}
 function ready(ctx,state,catalog){return !!(ctx.can_apply&&ctx.result?.ok&&ctx.result_revision===state.revision&&!resultBlocker(ctx,state,catalog))}
 function visible(workspace){return {...workspace,setups:workspace.setups.map(s=>({...s,operations:s.operations.filter(c=>!workspace.editing||c.editing)})).filter(s=>s.operations.length)}}
 function selected(workspace,states){return visible(workspace).setups.flatMap(s=>s.operations).filter(c=>(workspace.editing||states[String(c.operation.id)]?.selected)&&c.supported)}
 // Fusion's current values in the order the card shows them: existing-data controls, or the modeled cut's own parameters.
 function sourceMetric(c,sourceData=false){const p=c.parameters||{},base=c.capabilities||{},f=primary(base),strategy=c.operation.strategy;if(sourceData)return [base.speed?.value,f?.display_value,base.passes?.[0]?.display_value,base.passes?.[1]?.display_value];const width=strategy==='face'?p.stepover:strategy==='contour2d'?p.maximumStepover:p.optimalLoad||p.maximumStepover||p.stepover;return [p.tool_spindleSpeed?.value,strategy==='drill'?p.tool_feedPlunge?.value:p.tool_feedCutting?.value||p.tool_feedPlunge?.value,strategy==='drill'?null:(p.maximumStepdown||p.threadPitch)?.mm,['bore','drill'].includes(strategy)?null:width?.mm]}
 const limitLabels={rpm:'Spindle RPM',feed:'Machine feed',power:'Spindle power',torque:'Spindle torque',deflection:'Deflection',bending_stress:'Tool breakage',cutting_force:'Cut load budget',thrust:'Drill thrust',cusp:'Surface finish',tool_life:'Tool life'};
 function isTapping(ctx){return ctx.operation?.strategy==='drill'&&TAP_CYCLES.includes(ctx.operation_context?.cycle_type)}
 // A twist drill can open a pilot hole; a spot drill cannot.
 function isTwistDrill(ctx){return String(ctx.tool?.type||'').toLowerCase().split(/\s+/).filter(Boolean).join(' ')==='drill'}
 function limitSummary(ctx){
  // The constraint closest to its limit, for the card's "limited by" readout.
  const r=ctx.result?.ok&&ctx.result.result;if(!r)return null;
  const entries=Object.entries(r.constraint_utilization||{}).filter(([,v])=>Number.isFinite(v));
  if(!entries.length)return null;
  const [name,value]=entries.sort((a,b)=>b[1]-a[1])[0];
  return {name,label:limitLabels[name]||name.replaceAll('_',' '),percent:Math.round(value*100)};
 }
 function fixedEngagement(ctx){
  const d=ctx.result?.ok&&ctx.result.result?.recommendation_diagnostics;
  return !!d&&['doc_mm','woc_mm'].every(n=>(d.fixed_variables||[]).includes(n))&&['adaptive','adaptive2d'].includes(ctx.operation?.strategy);
 }
 function relativeChange(current,next){return Number.isFinite(+current)&&Number.isFinite(+next)&&+current>0?(next-current)/current:null}
 function constraintUsage(ctx){
  // Every measured limit, highest share first, for the Adjust panel.
  const r=ctx.result?.ok&&ctx.result.result;if(!r)return [];
  return Object.entries(r.constraint_utilization||{}).filter(([,v])=>Number.isFinite(v)).sort((a,b)=>b[1]-a[1]).map(([name,value])=>({name,label:limitLabels[name]||name.replaceAll('_',' '),percent:Math.round(value*100)}));
 }
 function strategyLabel(strategy){
  const text=String(strategy||'').replace(/^(.*?)2d$/i,'2D $1').replaceAll('_',' ').trim();
  return text?text[0].toUpperCase()+text.slice(1):'';
 }
 function changed(current,next){return Number.isFinite(+current)&&Number.isFinite(+next)&&+current>0&&Math.abs(next-current)>Math.max(1e-9,Math.abs(current)*.01)}
 function cycleEstimate(ctx){
  // Fusion's own machining time for the current toolpath. Chipwise predicts no cycle time
  // (plan.cycle_time_predicted is false), so a calculation never projects one; Fusion measures it after Apply.
  const t=ctx.machining_time;if(!t||!Number.isFinite(t.total_s))return null;
  return {before:t.total_s,stale:!t.valid};
 }
 function duration(seconds){if(!Number.isFinite(seconds))return '—';const s=Math.round(seconds),h=Math.floor(s/3600),m=Math.floor(s%3600/60),r=s%60;return h?h+':'+String(m).padStart(2,'0')+':'+String(r).padStart(2,'0'):m+':'+String(r).padStart(2,'0')}
 function selectionSummary(workspace,states,canApply){
  const chosen=selected(workspace,states);let applied=0,ready=0;
  for(const c of chosen){const s=states[c.operation.id];if(s.applied===s.revision)applied++;else if(canApply(c,s))ready++}
  const parts=[chosen.length+' selected'];if(applied)parts.push(applied+' applied');parts.push(ready+' ready');
  const rest=chosen.length-applied-ready;if(rest)parts.push(rest+' pending');
  return {text:parts.join(' · '),ready};
 }
 function metric(ctx){
  const result=ctx.result;
  if(!result?.ok)return [null,null,null,null];
  if(result.mode==='baseline'){
   const f=primary({feeds:result.display.feeds});const p=result.display.passes;
   return [result.display.rpm,f?.value,p[0]?.value,p[1]?.value];
  }
  // Stepdown and WOC are the values Fusion receives (or the declared assumption), never a modeled peak.
  // Hole and thread processes keep their own geometry: a drill's diameter is not a WOC.
  const p=result.preset||{},plan=variablePlan(ctx),passes=passDepth(resolution(result)?.profile.process);
  return [p.spindle_speed_rpm,p.cutting_feedrate_mm_min,passes?plan.doc.value:null,passes?plan.woc.value:null];
 }
 function variablePlan(ctx){
  // Each pass variable's role and values, from the result plan. A result without one shows no pass
  // values (and is refused for Apply). Hole and thread processes have no ordinary pass variables.
  const r=ctx.result?.ok&&ctx.result;if(!r||r.mode==='baseline')return null;
  const finite=v=>typeof v==='number'&&Number.isFinite(v),vars=r.plan?.variables,kept=r.adaptive_engagement?.radial_controls==='preserve';
  const axis=(v,name)=>{
   if(!v||typeof v!=='object')return {role:'none',parameter:null,native:null,modeled:null,fixed:false,value:null};
   const role=variableRoles.includes(v.role)?v.role:'unknown',native=finite(v.native_value_mm)?v.native_value_mm:null,modeled=finite(v.modeled_value_mm)?v.modeled_value_mm:null;
   return {role,parameter:typeof v.native_parameter==='string'?v.native_parameter:null,native,modeled,fixed:role==='fixed'||v.fixed_by_profile===true,kept:name==='woc'&&kept&&role==='command',value:role==='assumption'?modeled??native:role==='fixed'?native??modeled:['command','helix_pitch'].includes(role)?native:null};
  };
  return vars&&typeof vars==='object'?{source:'plan',doc:axis(vars.doc,'doc'),woc:axis(vars.woc,'woc')}:{source:'missing',doc:axis(null),woc:axis(null)};
 }
 function toolReport(ctx,state){
  // Missing/assumed tool values from the current result, or from the failed attempt that named them.
  const calculated=ctx.result?.ok&&ctx.result_revision===state.revision;
  return (calculated?ctx.result.tool_values:state.tool_report)||null;
 }
 function unsavedToolValues(ctx,pending={}){const saved=ctx.tool_values||{};return Object.fromEntries(Object.entries(pending||{}).filter(([key,value])=>!Object.is(saved[key],value)))}
 function toolValueRows(ctx,state,pending={}){
  // Rows the card asks about: missing, assumed, or entered here but not yet saved to the tool.
  // A chamfer mill's included angle and tip diameter are declared together, so one missing shows both.
  const unsaved=unsavedToolValues(ctx,pending),report=toolReport(ctx,state)||[],contact=['included_angle_deg','tip_diameter_mm'];
  const pair=report.some(row=>contact.includes(row.key)&&row.status==='missing');
  return report.filter(row=>row.status==='missing'||row.status==='assumed'||Object.hasOwn(unsaved,row.key)||pair&&contact.includes(row.key));
 }
 function toolValues(ctx,pending={}){return {...(ctx.tool_values||{}),...(pending||{})}}
 // Existing cutting data has no load model, so tool data only a modeled profile needs never blocks it.
 function missingToolValues(ctx,state,catalog){return !(catalog!==undefined&&usesSourceData(ctx,state,catalog))&&(toolReport(ctx,state)||[]).some(row=>row.status==='missing')}
 // Accepted ranges, as mymill_feeds/tool_values.py FIELDS (mm, degrees, count). Only a tip
 // diameter may be zero (a pointed tip); helix angles stay above zero as before.
 const toolValueRanges={stickout_mm:[0.1,1000],flute_length_mm:[0.01,1000],flutes:[1,64],helix_angle_deg:[0,89],included_angle_deg:[0.01,179.99],tip_diameter_mm:[0,1000]};
 function parseToolValue(kind,text,unitScale=1,key){
  // Lengths arrive in display units and are stored in millimeters; empty clears the entry.
  const raw=String(text??'').trim();if(!raw)return {clear:true};
  if(kind==='choice')return ['carbide','hss'].includes(raw)?{value:raw}:{error:true};
  const number=Number(raw),value=kind==='length'?number*unitScale:number,zero=key==='tip_diameter_mm';
  if(!Number.isFinite(value)||(zero?value<0:value<=0))return {error:true};
  if(kind==='count'&&!Number.isInteger(value))return {error:true};
  const range=toolValueRanges[key]||(kind==='count'?[1,64]:kind==='angle'?[0,89]:null);
  if(range&&(value<range[0]-1e-9||value>range[1]+1e-9))return {error:true};
  return {value};
 }
 // Palette choices saved in the Fusion document (operation bounds and modes, setup material).
 // Same rule as intensity: a document value changed since last seen wins; otherwise the palette's is written.
 const same=(a,b)=>JSON.stringify(canonical(a??null))===JSON.stringify(canonical(b??null));
 function docSync(entry){
  const doc=entry.doc??null,local=entry.local??null;
  if(entry.seen===undefined){
   if(doc!=null)return {adopt:doc,seen:doc,write:false};
   return {adopt:undefined,seen:null,write:local!=null};
  }
  if(!same(doc,entry.seen))return {adopt:doc,seen:doc,write:false};
  return {adopt:undefined,seen:doc,write:!same(local,doc)};
 }
 // Tool facing limits are saved on the tool; engagement comes from the operation itself.
 // The retired Intensity and Cutting mode are never written.
 const unsaved=new Set(['aggressiveness','calculation_mode','face_chipload_min_mm','face_chipload_max_mm','face_max_axial_doc_mm','operation_engagement']);
 function savedSettings(state){
  const out={},modes={};
  for(const key of Object.keys(state.defaults||{})){
   if(unsaved.has(key)||!state.overrides?.[key])continue;
   const value=readField(state,key);
   if(value===undefined||(typeof value==='number'&&!Number.isFinite(value)))continue;
   out[key]=value;if(state.bound_modes?.[key]==='length')modes[key]='length';
  }
  // Once an old Intensity attribute was migrated, the document always carries a Cut load, so the attribute is not read again.
  if(state.legacy_load_seen&&!Object.hasOwn(out,'cut_load_percent')&&typeof state.cut_load_percent==='number'&&Number.isFinite(state.cut_load_percent))out.cut_load_percent=state.cut_load_percent;
  if(Object.keys(modes).length)out.bound_modes=modes;
  return Object.keys(out).length?out:null;
 }
 function adoptSettings(state,saved){
  // Take saved bounds and modes; anything not saved goes back to its default. Returns whether anything changed.
  saved=saved||{};let changed=false;
  // A document saved by an older palette carries a Cutting mode instead of a profile.
  if(!Object.hasOwn(saved,'cutting_profile')&&Object.hasOwn(saved,'calculation_mode')){const profile=legacyProfile(saved.calculation_mode);if(profile!=='auto'){saved={...saved,cutting_profile:profile};if(state.cutting_profile!==profile)noteMigration(state,{calculation_mode:saved.calculation_mode})}}
  for(const key of Object.keys(state.defaults||{})){
   if(unsaved.has(key))continue;
   if(Object.hasOwn(saved,key))changed=setInput(state,key,saved[key])||changed;
   else if(state.overrides?.[key])changed=setInput(state,key,null,true)||changed;
   if(state.bound_invalid_text)delete state.bound_invalid_text[key];
  }
  const modes={};for(const key of Object.keys(state.bound_modes||{}))modes[key]=saved.bound_modes?.[key]==='length'?'length':'percent';
  for(const [key,mode] of Object.entries(saved.bound_modes||{}))modes[key]=mode==='length'?'length':'percent';
  state.bound_modes=modes;
  return changed;
 }
 // After Apply: the cycle time before it, and Fusion's time now once the toolpath is regenerated.
 function appliedCycle(ctx,state){
  if(state.applied!==state.revision||!Number.isFinite(state.cycle_before))return null;
  const t=ctx.machining_time,fresh=!!t&&t.valid&&Number.isFinite(t.total_s);
  return {before:state.cycle_before,now:fresh?t.total_s:null,stale:!fresh};
 }
 // RPM or feed changed in Fusion after Apply, other than back to the values before it (Cancel, undo).
 function fusionEdit(ctx,state){
  const now=sourceMetric(ctx,!!state.applied_source_data),applied=state.applied_values,before=state.before_values;
  if(!applied)return null;
  const edit={};
  for(const [i,key] of [[0,'rpm'],[1,'feed']]){
   if(!Number.isFinite(+now[i])||!Number.isFinite(+applied[i])||!changed(applied[i],now[i]))continue;
   if(before&&Number.isFinite(+before[i])&&!changed(before[i],now[i]))continue;
   edit[key]=[+applied[i],+now[i]];
  }
  return Object.keys(edit).length?edit:null;
 }
 // A worker reply for the state's current revision: tool rows, missing profile inputs and an infeasible load are kept to explain it.
 function recordOutcome(state,payload){
  const ok=!!payload?.ok;
  state.tool_report=ok?null:payload?.tool_values||null;state.error=ok?'':String(payload?.error||'Calculation failed.');
  state.failure=ok?null:{revision:state.revision,missing:Array.isArray(payload?.missing_profile_inputs)?payload.missing_profile_inputs:[],load_status:typeof payload?.load_diagnostics?.status==='string'?payload.load_diagnostics.status:null};
 }
 function failureText(state){
  // The worker's infeasible statuses, in plain words; floors and limits are never relaxed to make a cut fit.
  const status=state.failure?.revision===state.revision?state.failure.load_status:null;
  return status==='budget_infeasible'?'No cut fits this lighter Cut load without going below the chipload and speed floors. Raise Cut load, or choose Existing cutting data.'
   :status==='reference_infeasible'?'This profile’s full-load reference cut doesn’t fit the tool and machine limits, so Cut load has nothing to scale. Choose another profile or Existing cutting data.':'';
 }
 const api={PROFILE_POLICY,legacyProfile,profileCatalog,catalogStatus,toolFamily,profileScope,operationProcess,effectiveProcess,usesSourceData,sourceReason,missingInputs,recordOutcome,failureText,resolution,passDepth,pilotProcess,speedRange,pilotLabels,isAdaptive,fixedWidth,profileChoices,selectedProfile,loadLabel,loadControl,planNotes,resultBlocker,resolvedBounds,unusedBound,adoptLegacyLoad,variablePlan,modeledAdaptive,finishOnlyContour,supportsPlunge,appliedCycle,fusionEdit,docSync,savedSettings,adoptSettings,toolReport,toolValueRows,toolValues,missingToolValues,unsavedToolValues,parseToolValue,facingSources,relativeChange,constraintUsage,strategyLabel,isTapping,isTwistDrill,boundInputText,boundPlaceholder,limitSummary,fixedEngagement,changed,cycleEstimate,duration,selectionSummary,modeCapabilities,facingLimits,validFacingLimits,ensureFacingMaterial,isIndexableFace,revision,identity,sameIdentity,initial,setInput,boundBasis,boundMode,boundDisplay,setBoundInput,boundText,setBoundText,reset,resetSelected,warningSummary,settings,ready,selected,metric,primary,visible,setupMaterial,invalidFields,sourceMetric,needsCalculation,attemptKey};
 if(typeof module!=='undefined')module.exports=api;root.WorkspaceState=api;
})(typeof window!=='undefined'?window:globalThis);
