/* Pure dashboard contracts. All dimensional data stays in millimeters. */
(function(root){
 let sequence=0;
 const revision=()=>Date.now().toString(36)+'-'+(++sequence);
 const primary=c=>(c.feeds||[]).find(p=>['tool_feedCutting','tool_feedCuttingRel','tool_feedPlunge'].includes(p.name))||(c.feeds||[])[0];
 const canonical=value=>Array.isArray(value)?value.map(canonical):value&&typeof value==='object'?Object.fromEntries(Object.keys(value).sort().map(k=>[k,canonical(value[k])])):value;
 const isIndexableFace=ctx=>ctx.operation?.strategy==='face'&&/face[ _-]*mill|facemill/i.test(ctx.tool?.type||'');
 const finishOnlyContour=ctx=>ctx.operation?.strategy==='contour2d'&&ctx.operation_context?.roughing_passes===false;
 const modeledContour=ctx=>ctx.operation?.strategy==='contour2d'&&ctx.capabilities?.mode!=='baseline';
 const modeledAdaptive=ctx=>['adaptive','adaptive2d'].includes(ctx.operation?.strategy)&&ctx.capabilities?.mode!=='baseline';
 const modeCapabilities=ctx=>ctx.capabilities?.calculation_modes||{supported_modes:["default"],radial_chip_thinning_supported:false,radial_chip_thinning_choices:[null]};
 function normalizedGeometry(type,geometry){
  // Fusion fills a flat cutter's zero tip diameter with DC on native Apply.
  // Both describe the same cutter; preserve all other geometry changes.
  if(type==='flat end mill'&&geometry&&[0,geometry.DC].includes(geometry['tip-diameter']))return {...geometry,'tip-diameter':geometry.DC};
  return geometry;
 }
 function normalizedIdentity(value){
  try{const parts=JSON.parse(value);parts[3]=normalizedGeometry(parts[1],parts[3]);return JSON.stringify(canonical(parts))}catch(_){return value}
 }
 function identity(ctx){return JSON.stringify(canonical([ctx.tool?.guid,ctx.tool?.type,ctx.tool?.unit,normalizedGeometry(ctx.tool?.type,ctx.tool?.geometry),ctx.preset_id,ctx.capabilities?.mode,"automatic-speed-v2",ctx.capabilities?.speed?.name,(ctx.capabilities?.feeds||[]).map(p=>p.name).sort(),...(isIndexableFace(ctx)?['facing-limits-v1']:[])]))}
 function initial(ctx,previous,defaultLevel=50){
  const p=ctx.parameters||{},c=ctx.capabilities||{},g=ctx.tool?.geometry||{},scale=ctx.tool?.unit==='inches'?25.4:1;
  const diameter=(g.DC||0)*scale,rpm=p.tool_spindleSpeed?.value||0;
  const state={identity:identity(ctx),revision:revision(),selected:!!ctx.supported,open:false,aggressiveness:defaultLevel,baseline:{},pass_values:{}};
  const reach=g.LB*scale,flutes=g.LCF*scale;
  state.max_doc_mm=ctx.operation?.strategy==='bore'?p.threadPitch?.mm||Math.min(flutes*.8,reach):Math.min(flutes*(finishOnlyContour(ctx)?1:.8),reach);
  state.doc_default_policy=finishOnlyContour(ctx)?'flute100':'flute80';
  state.min_doc_mm=null;state.plunge_feed_mm_min=null;
  state.face_chipload_min_mm=null;state.face_chipload_max_mm=null;state.face_max_axial_doc_mm=null;
  if(isIndexableFace(ctx)){state.max_doc_mm=null;state.doc_default_policy='declared-axial-limit'}
  const strategy=ctx.operation?.strategy;
  const width=strategy==='face'?p.stepover:strategy==='contour2d'?p.maximumStepover:p.optimalLoad||p.maximumStepover||p.stepover;
  state.max_woc_mm=diameter;
  if(finishOnlyContour(ctx))state.max_woc_mm=Math.min(.25,diameter);
  state.calculation_mode="default";state.radial_chip_thinning=null;state.adaptive_radial_policy=modeledAdaptive(ctx)?'depth_first':null;
  state.surface_speed_min_m_min=null;state.surface_speed_max_m_min=null;state.rpm_cap=null;
  state.face_feed_per_tooth_mm=g.NOF&&rpm?p.tool_feedCutting?.value/(rpm*g.NOF):0;
  // No feed per revolution on the operation: the engine takes one from its drill feed table.
  state.drill_feed_per_rev_mm=p.tool_feedPerRevolution?.mm|| (rpm?p.tool_feedPlunge?.value/rpm:0)||null;
  state.hole_depth_mm=null;state.pilot_diameter_mm=null;
  for(const f of c.feeds||[])state.baseline[f.name]=f.display_value;
  if(c.speed)state.baseline[c.speed.name]=c.speed.value;
  for(const p of c.passes||[])state.pass_values[p.name]=p.display_value;
  state.defaults={calculation_mode:"default",radial_chip_thinning:null,adaptive_radial_policy:state.adaptive_radial_policy,face_chipload_min_mm:null,face_chipload_max_mm:null,face_max_axial_doc_mm:null,min_doc_mm:null,plunge_feed_mm_min:null,max_doc_mm:state.max_doc_mm,max_woc_mm:state.max_woc_mm,face_feed_per_tooth_mm:state.face_feed_per_tooth_mm,drill_feed_per_rev_mm:state.drill_feed_per_rev_mm,operation_engagement:operationEngagement(ctx),hole_depth_mm:null,pilot_diameter_mm:null,rpm_cap:null,surface_speed_min_m_min:null,surface_speed_max_m_min:null,aggressiveness:defaultLevel};
  for(const [key,value] of Object.entries(state.baseline))state.defaults['baseline:'+key]=value;
  for(const [key,value] of Object.entries(state.pass_values))state.defaults['pass_values:'+key]=value;
  state.overrides={};state.bound_default_policy=finishOnlyContour(ctx)?'contour-flute100-allowance025-v1':'flute80-diameter100';state.plunge_default_policy='finishing-positioning-v1';state.calculation_default_policy='facing-circle-adaptive-depth-v1';
  if(previous&&normalizedIdentity(previous.identity)===state.identity){
   previous.identity=state.identity;
   const previousHadDefaults=!!previous.defaults;
   if(Object.hasOwn(previous,'adaptive_radial_policy')&&!Object.hasOwn(previous.defaults||{},'adaptive_radial_policy'))(previous.overrides||={}).adaptive_radial_policy=true;
   if(previous.bound_default_policy!==state.bound_default_policy&&c.mode!=='baseline'){
    previous.revision=revision();previous.applied=null;
   }
   if(!previous.defaults){
    previous.defaults=state.defaults;previous.overrides={};
    for(const [key,value] of Object.entries(state.defaults))if(readField(previous,key)!==value)previous.overrides[key]=true;
   }
   if(modeledContour(ctx)){
    const knownPolicy=['flute80-diameter100','contour-flute100-allowance025-v1'].includes(previous.bound_default_policy);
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
   for(const key of ['calculation_mode','radial_chip_thinning','adaptive_radial_policy','min_doc_mm','plunge_feed_mm_min']){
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
  if(key==='max_doc_mm'||key==='min_doc_mm')return isIndexableFace(ctx)?state.face_max_axial_doc_mm:ctx.operation.strategy==='bore'?state.defaults.max_doc_mm:g.LCF*factor;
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
  // The inherited default in both forms, e.g. "80% · 20.8 mm".
  const value=state.defaults?.[key],basis=boundBasis(ctx,state,key);
  if(value==null||!Number.isFinite(+value))return 'Auto';
  const length=String(+(value/unitScale).toFixed(unitScale===1?2:3))+' '+unitLabel;
  return Number.isFinite(basis)&&basis>0?String(+(value/basis*100).toFixed(1))+'% · '+length:length;
 }
 function boundText(ctx,state,key,unitScale=1){
  if(Object.hasOwn(state.bound_invalid_text||{},key))return state.bound_invalid_text[key];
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
 function reset(ctx,state,defaultLevel=50){
  const next=initial(ctx,null,defaultLevel);
  const freshDefaults=next.defaults;
  next.defaults={...state.defaults,aggressiveness:defaultLevel};
  next.defaults.adaptive_radial_policy=freshDefaults.adaptive_radial_policy;
  if(modeledContour(ctx))for(const key of ['max_doc_mm','max_woc_mm'])next.defaults[key]=freshDefaults[key];
  for(const key of Object.keys(next.defaults))setInput(next,key,null,true);
  if(isIndexableFace(ctx)){for(const key of ['face_chipload_min_mm','face_chipload_max_mm','face_max_axial_doc_mm']){next[key]=state[key];next.overrides[key]=state.overrides?.[key]||false}next.face_limits_material=state.face_limits_material;next.facing_saved_signature=state.facing_saved_signature;next.facing_dirty=state.facing_dirty;next.defaults.max_doc_mm=next.face_max_axial_doc_mm;next.max_doc_mm=next.face_max_axial_doc_mm}
  // The document's saved intensity is kept, so Apply-free resets still clear it there.
  next.open=state.open;next.selected=state.selected;for(const key of ['doc_intensity','doc_settings'])if(Object.hasOwn(state,key))next[key]=state[key];return next;
 }
 function resetSelected(workspace,states,defaultLevel=50){
  const ids=[];for(const ctx of selected(workspace,states)){const id=String(ctx.operation.id);states[id]=reset(ctx,states[id],defaultLevel);ids.push(id)}return ids;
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
 function invalidFields(ctx,state){
  const bad={},cap=ctx.capabilities||{},strategy=ctx.operation.strategy;
  const modes=modeCapabilities(ctx);
  if(!modes.supported_modes.includes(state.calculation_mode))bad.calculation_mode=true;
  if(!modes.radial_chip_thinning_choices.some(value=>Object.is(value,state.radial_chip_thinning)))bad.radial_chip_thinning=true;
  if(modeledAdaptive(ctx)&&!['depth_first','preserve'].includes(state.adaptive_radial_policy))bad.adaptive_radial_policy=true;
  const check=(key,value,zero=false)=>{if(value==null||!Number.isFinite(+value)||(zero?+value<0:+value<=0))bad[key]=true};
  if(cap.mode==='baseline'){
   if(cap.speed)check('baseline:'+cap.speed.name,state.baseline[cap.speed.name]);
   for(const f of cap.feeds||[])if(!(supportsPlunge(ctx)&&f.name==='tool_feedPlunge'))check('baseline:'+f.name,state.baseline[f.name],f!==primary(cap));
   for(const p of cap.passes||[])check('pass_values:'+p.name,state.pass_values[p.name]);
  }else{
   // An indexable face mill inherits its stepdown from the axial limit; flag only the missing limit.
   const inheritsMissingAxial=isIndexableFace(ctx)&&!state.overrides?.max_doc_mm&&!(state.face_max_axial_doc_mm>0);
   if(!['drill','thread'].includes(strategy)&&!inheritsMissingAxial)check('max_doc_mm',state.max_doc_mm);
   if(!['drill','thread'].includes(strategy)&&state.min_doc_mm!=null){
    check('min_doc_mm',state.min_doc_mm);
    if(+state.min_doc_mm>+state.max_doc_mm)bad.min_doc_mm=bad.max_doc_mm=true;
   }
   if(!['bore','drill','thread'].includes(strategy))check('max_woc_mm',state.max_woc_mm);
   if(['face','drill','thread'].includes(strategy)){
    if(state.surface_speed_min_m_min!=null||state.surface_speed_max_m_min!=null){
     check('surface_speed_min_m_min',state.surface_speed_min_m_min);check('surface_speed_max_m_min',state.surface_speed_max_m_min);
     if(+state.surface_speed_min_m_min>+state.surface_speed_max_m_min){bad.surface_speed_min_m_min=bad.surface_speed_max_m_min=true}
    }
    if(state.rpm_cap!=null)check('rpm_cap',state.rpm_cap);
   }
   if(strategy==='face'){if(isIndexableFace(ctx)){for(const key of ['face_chipload_min_mm','face_chipload_max_mm','face_max_axial_doc_mm'])check(key,state[key]);if(+state.face_chipload_min_mm>+state.face_chipload_max_mm)bad.face_chipload_min_mm=bad.face_chipload_max_mm=true}else check('face_feed_per_tooth_mm',state.face_feed_per_tooth_mm);}
   if(strategy==='drill'&&!isTapping(ctx)){
    if(state.drill_feed_per_rev_mm!=null)check('drill_feed_per_rev_mm',state.drill_feed_per_rev_mm);if(state.hole_depth_mm!=null)check('hole_depth_mm',state.hole_depth_mm);
    // A pilot hole is smaller than the drill that opens it.
    const g=ctx.tool?.geometry||{},diameter=(g.DC||0)*(ctx.tool?.unit==='inches'?25.4:1);
    if(isTwistDrill(ctx)&&state.pilot_diameter_mm!=null){check('pilot_diameter_mm',state.pilot_diameter_mm);if(+state.pilot_diameter_mm>=diameter)bad.pilot_diameter_mm=true}
   }
  }
  if(supportsPlunge(ctx)&&state.plunge_feed_mm_min!=null)check('plunge_feed_mm_min',state.plunge_feed_mm_min);
  // Max stepdown is a search ceiling; the calculator intersects it with tool
  // reach and declared axial limits. A hard minimum or radial/pass bound still
  // cannot exceed its applicable basis.
  for(const key of ['min_doc_mm','max_woc_mm',...Object.keys(state.pass_values||{}).map(k=>'pass_values:'+k)]){
   const relevant=key.startsWith('pass_values:')?cap.mode==='baseline':cap.mode!=='baseline'&&strategy!=='drill'&&(key!=='max_woc_mm'||strategy!=='bore');
   if(relevant){const basis=boundBasis(ctx,state,key);if(Number.isFinite(basis)&&readField(state,key)>basis+1e-9)bad[key]=true}
  }
  return bad;
 }
 function operationEngagement(ctx){
  // The operation's own stepdown and engagement; roughing keeps them as given.
  if(!['adaptive','adaptive2d'].includes(ctx.operation?.strategy))return undefined;
  const p=ctx.parameters||{},doc=p.maximumStepdown?.mm,woc=p.optimalLoad?.mm;
  return Number.isFinite(doc)&&doc>0&&Number.isFinite(woc)&&woc>0?{doc_mm:doc,woc_mm:woc}:undefined;
 }
 function cappedStepdown(ctx){return ctx.capabilities?.mode!=='baseline'&&!['drill','thread'].includes(ctx.operation?.strategy)}
 function supportsPlunge(ctx){
  if(ctx.capabilities?.mode!=='baseline')return cappedStepdown(ctx);
  const cap=ctx.capabilities||{},category=cap.category||{},strategy=ctx.operation?.strategy;
  const finishing=strategy==='contour2d'||category.isMillingStrategy&&category.isFinishingStrategy;
  return !!(finishing&&!['adaptive','adaptive2d','bore','drill','thread','face'].includes(strategy)&&!ctx.operation_context?.roughing_passes&&!cap.synchronized&&!cap.css&&['tool_feedPlunge','tool_feedCutting'].every(name=>cap.feeds?.some(p=>p.name===name&&p.unit_type===3&&p.enabled!==false&&p.editable!==false&&!p.deprecated)));
 }
 function settings(ctx,state,global,setup){
  const baseline={...state.baseline};
  if(supportsPlunge(ctx)&&ctx.capabilities?.mode==='baseline'&&(!Number.isFinite(+baseline.tool_feedPlunge)||baseline.tool_feedPlunge==null||+baseline.tool_feedPlunge<0))baseline.tool_feedPlunge=ctx.capabilities.feeds.find(p=>p.name==='tool_feedPlunge').display_value;
  return {calculation_mode:state.calculation_mode,radial_chip_thinning:state.radial_chip_thinning,adaptive_radial_policy:modeledAdaptive(ctx)?state.adaptive_radial_policy:undefined,facing_limits:isIndexableFace(ctx)?{chipload_mm:{minimum:state.face_chipload_min_mm,maximum:state.face_chipload_max_mm},max_axial_doc_mm:state.face_max_axial_doc_mm,source:!state.facing_dirty&&ctx.facing_metadata?.[state.face_limits_material]?.source||'User-entered facing limits',basis:!state.facing_dirty&&ctx.facing_metadata?.[state.face_limits_material]?.basis||'user_assumption'}:undefined,material:setup?.material||global.material,machine_profile:setup?.profile||global.profile,machine_overrides:{...global.machine_overrides},aggressiveness:state.aggressiveness,plunge_feed_mm_min:supportsPlunge(ctx)?state.plunge_feed_mm_min:undefined,min_doc_mm:cappedStepdown(ctx)?state.min_doc_mm:undefined,max_doc_mm:state.max_doc_mm,max_woc_mm:state.max_woc_mm,surface_speed_m_min:['face','drill','thread'].includes(ctx.operation.strategy)&&(state.surface_speed_min_m_min!=null||state.surface_speed_max_m_min!=null)?{minimum:state.surface_speed_min_m_min,maximum:state.surface_speed_max_m_min}:undefined,rpm_cap:state.rpm_cap,face_feed_per_tooth_mm:state.face_feed_per_tooth_mm,drill_feed_per_rev_mm:state.drill_feed_per_rev_mm,operation_engagement:operationEngagement(ctx),hole_depth_mm:ctx.operation.strategy==='drill'&&state.hole_depth_mm!=null?state.hole_depth_mm:undefined,pilot_diameter_mm:isTwistDrill(ctx)&&ctx.operation.strategy==='drill'&&state.pilot_diameter_mm!=null?state.pilot_diameter_mm:undefined,baseline,pass_values:{...state.pass_values}};
 }
 function needsCalculation(ctx,state){
  return !(ctx.result?.ok&&ctx.result_revision===state.revision)&&!(state.applied===state.revision&&state.applied_fingerprint===ctx.fingerprint);
 }
 function attemptKey(ctx,state){return JSON.stringify([ctx.fingerprint,state.revision])}
 function ready(ctx,state){return !!(ctx.can_apply&&ctx.result?.ok&&ctx.result_revision===state.revision)}
 function visible(workspace){return {...workspace,setups:workspace.setups.map(s=>({...s,operations:s.operations.filter(c=>!workspace.editing||c.editing)})).filter(s=>s.operations.length)}}
 function selected(workspace,states){return visible(workspace).setups.flatMap(s=>s.operations).filter(c=>(workspace.editing||states[String(c.operation.id)]?.selected)&&c.supported)}
 function sourceMetric(c){const p=c.parameters||{},base=c.capabilities||{},f=primary(base),strategy=c.operation.strategy;if(base.mode==='baseline')return [base.speed?.value,f?.display_value,base.passes?.[0]?.display_value,base.passes?.[1]?.display_value];const width=strategy==='face'?p.stepover:strategy==='contour2d'?p.maximumStepover:p.optimalLoad||p.maximumStepover||p.stepover;return [p.tool_spindleSpeed?.value,strategy==='drill'?p.tool_feedPlunge?.value:p.tool_feedCutting?.value||p.tool_feedPlunge?.value,strategy==='drill'?null:(p.maximumStepdown||p.threadPitch)?.mm,['bore','drill'].includes(strategy)?null:width?.mm]}
 const limitLabels={rpm:'Spindle RPM',feed:'Machine feed',power:'Spindle power',torque:'Spindle torque',deflection:'Deflection',bending_stress:'Tool breakage',cutting_force:'Workholding force',thrust:'Drill thrust',cusp:'Surface finish',tool_life:'Tool life'};
 function isTapping(ctx){return ctx.operation?.strategy==='drill'&&/tapping/.test(String(ctx.operation_context?.cycle_type||''))}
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
 function intensityHint(ctx){
  const strategy=ctx.operation?.strategy;
  if(ctx.capabilities?.mode==='baseline')return 'Light runs 50% of the current feeds; Heavy keeps 100%.';
  const bend=' The deflection allowance follows it too: 75% of the tool’s at Light, 100% at 50%, 125% at Heavy.';
  if(isIndexableFace(ctx))return 'Moves chipload from your minimum to maximum and the power budget from 50% to 100%.'+bend;
  if(strategy==='face')return 'Moves feed per tooth from 50% to 100% of your maximum, with the power budget.'+bend;
  if(strategy==='drill')return 'Moves feed per rev from 50% to 100% of your maximum, with the power budget.';
  if(strategy==='thread')return 'Moves chipload from the tool minimum to maximum and the power budget from 50% to 100%.';
  return 'Moves chipload from the tool minimum to maximum and the power budget from 50% to 100%.'+bend;
 }
 // Intensity saved in the Fusion document. Each entry has the palette's level and
 // override flag, the document's value now (a number or null) and the value last
 // seen there. A document value that changed since last seen (another computer,
 // undo) wins; otherwise the palette's choice is written to the document.
 function intensitySync(entry){
  const doc=Number.isFinite(entry.doc)?entry.doc:null,target=entry.override?entry.level:null;
  if(entry.seen===undefined){
   // First sight: a saved value wins; with none, a choice kept only in this palette is saved.
   if(doc!=null)return {adopt:doc,seen:doc,write:false};
   return {adopt:undefined,seen:null,write:target!=null};
  }
  if(doc!==entry.seen)return {adopt:doc,seen:doc,write:false};
  return {adopt:undefined,seen:doc,write:target!==doc};
 }
 // The setup slider is gone: a level an operation had from its setup becomes its own,
 // and resetting goes back to the middle.
 function ownIntensity(state,level=50){
  if(!state.defaults)return;
  if(!state.overrides?.aggressiveness&&state.aggressiveness!==level&&Number.isFinite(state.aggressiveness))(state.overrides||={}).aggressiveness=true;
  state.defaults.aggressiveness=level;
 }
 function strategyLabel(strategy){
  const text=String(strategy||'').replace(/^(.*?)2d$/i,'2D $1').replaceAll('_',' ').trim();
  return text?text[0].toUpperCase()+text.slice(1):'';
 }
 function changed(current,next){return Number.isFinite(+current)&&Number.isFinite(+next)&&+current>0&&Math.abs(next-current)>Math.max(1e-9,Math.abs(current)*.01)}
 function cycleEstimate(ctx){
  // Feed-only projection is useful only while the programmed path stays the same.
  // A new stepdown or stepover changes pass placement and cannot use this ratio.
  const t=ctx.machining_time;if(!t||!Number.isFinite(t.total_s))return null;
  const result=ctx.result?.ok&&ctx.result,preset=result?.preset,p=ctx.parameters||{},strategy=ctx.operation?.strategy;
  const differs=(a,b)=>Number.isFinite(a)&&Number.isFinite(b)&&Math.abs(a-b)>Math.max(1e-7,Math.abs(a)*1e-7);
  let pathChanged=!!preset&&differs((p.maximumStepdown||p.threadPitch)?.mm,preset.doc_mm);
  if(preset&&strategy==='face')pathChanged=pathChanged||differs(p.stepover?.mm,preset.woc_mm);
  if(preset&&strategy==='contour2d'&&ctx.operation_context?.roughing_passes)pathChanged=pathChanged||differs(p.maximumStepover?.mm,preset.woc_mm);
  const adaptive=result?.adaptive_engagement;
  if(preset&&['adaptive','adaptive2d'].includes(strategy)&&!adaptive)pathChanged=pathChanged||differs(p.optimalLoad?.mm,preset.woc_mm);
  if(adaptive?.radial_controls==='optimize'){
   const nominal=p.optimalLoad?.mm,peak=ctx.operation_context?.maximum_load_mm,delta=Number.isFinite(peak)&&Number.isFinite(nominal)?peak-nominal:null;
   pathChanged=pathChanged||!Number.isFinite(nominal)||!Number.isFinite(delta)||!Number.isFinite(adaptive.nominal_woc_mm)||!Number.isFinite(adaptive.load_deviation_mm)||differs(nominal,adaptive.nominal_woc_mm)||differs(delta,adaptive.load_deviation_mm);
  }
  const before=t.total_s,current=p.tool_feedCutting?.value,next=preset?.cutting_feedrate_mm_min;
  const after=!pathChanged&&Number.isFinite(+current)&&Number.isFinite(+next)&&+next>0?before-t.feed_s+t.feed_s*current/next:null;
  return {before,after,stale:!t.valid};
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
  const p=result.preset;return [p.spindle_speed_rpm,p.cutting_feedrate_mm_min,ctx.operation.strategy==='drill'?null:p.doc_mm,['bore','drill'].includes(ctx.operation.strategy)?null:p.woc_mm];
 }
 function toolReport(ctx,state){
  // Missing/assumed tool values from the current result, or from the failed attempt that named them.
  const calculated=ctx.result?.ok&&ctx.result_revision===state.revision;
  return (calculated?ctx.result.tool_values:state.tool_report)||null;
 }
 function unsavedToolValues(ctx,pending={}){const saved=ctx.tool_values||{};return Object.fromEntries(Object.entries(pending||{}).filter(([key,value])=>!Object.is(saved[key],value)))}
 function toolValueRows(ctx,state,pending={}){
  // Rows the card asks about: missing, assumed, or entered here but not yet saved to the tool.
  const unsaved=unsavedToolValues(ctx,pending);
  return (toolReport(ctx,state)||[]).filter(row=>row.status==='missing'||row.status==='assumed'||Object.hasOwn(unsaved,row.key));
 }
 function toolValues(ctx,pending={}){return {...(ctx.tool_values||{}),...(pending||{})}}
 function missingToolValues(ctx,state){return (toolReport(ctx,state)||[]).some(row=>row.status==='missing')}
 function parseToolValue(kind,text,unitScale=1){
  // Lengths arrive in display units and are stored in millimeters; empty clears the entry.
  const raw=String(text??'').trim();if(!raw)return {clear:true};
  if(kind==='choice')return ['carbide','hss'].includes(raw)?{value:raw}:{error:true};
  const value=Number(raw);if(!Number.isFinite(value)||value<=0)return {error:true};
  if(kind==='count')return Number.isInteger(value)&&value<=64?{value}:{error:true};
  if(kind==='angle')return value<90?{value}:{error:true};
  return {value:value*unitScale};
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
 // Intensity and tool facing limits are saved elsewhere; engagement comes from the operation itself.
 const unsaved=new Set(['aggressiveness','face_chipload_min_mm','face_chipload_max_mm','face_max_axial_doc_mm','operation_engagement']);
 function savedSettings(state){
  const out={},modes={};
  for(const key of Object.keys(state.defaults||{})){
   if(unsaved.has(key)||!state.overrides?.[key])continue;
   const value=readField(state,key);
   if(value===undefined||(typeof value==='number'&&!Number.isFinite(value)))continue;
   out[key]=value;if(state.bound_modes?.[key]==='length')modes[key]='length';
  }
  if(Object.keys(modes).length)out.bound_modes=modes;
  return Object.keys(out).length?out:null;
 }
 function adoptSettings(state,saved){
  // Take saved bounds and modes; anything not saved goes back to its default. Returns whether anything changed.
  saved=saved||{};let changed=false;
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
  const now=sourceMetric(ctx),applied=state.applied_values,before=state.before_values;
  if(!applied)return null;
  const edit={};
  for(const [i,key] of [[0,'rpm'],[1,'feed']]){
   if(!Number.isFinite(+now[i])||!Number.isFinite(+applied[i])||!changed(applied[i],now[i]))continue;
   if(before&&Number.isFinite(+before[i])&&!changed(before[i],now[i]))continue;
   edit[key]=[+applied[i],+now[i]];
  }
  return Object.keys(edit).length?edit:null;
 }
 const api={modeledAdaptive,finishOnlyContour,supportsPlunge,appliedCycle,fusionEdit,docSync,savedSettings,adoptSettings,intensitySync,ownIntensity,toolReport,toolValueRows,toolValues,missingToolValues,unsavedToolValues,parseToolValue,facingSources,relativeChange,constraintUsage,intensityHint,strategyLabel,isTapping,isTwistDrill,boundInputText,boundPlaceholder,limitSummary,fixedEngagement,changed,cycleEstimate,duration,selectionSummary,modeCapabilities,facingLimits,validFacingLimits,ensureFacingMaterial,isIndexableFace,revision,identity,initial,setInput,boundBasis,boundMode,boundDisplay,setBoundInput,boundText,setBoundText,reset,resetSelected,warningSummary,settings,ready,selected,metric,primary,visible,setupMaterial,invalidFields,sourceMetric,needsCalculation,attemptKey};
 if(typeof module!=='undefined')module.exports=api;root.WorkspaceState=api;
})(typeof window!=='undefined'?window:globalThis);
