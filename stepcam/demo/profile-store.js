/** Browser-owned profile records over the existing step2cam native JSON boundary.
 * No machine files, catalogs, network requests, cutting calculations or UI live here.
 */
const copy = (value) => structuredClone(value);
const object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
const finite = (value) => typeof value === 'number' && Number.isFinite(value);
const idOK = (value) => typeof value === 'string' && /^[A-Za-z0-9][A-Za-z0-9_.:-]*$/.test(value) && value.length <= 128;
const types = ['end_mill','drill','thread_mill','chamfer_mill'];
const field = (key,label,type,extra={}) => ({key,label,type,required:true,scope:'native',...extra});
const number = (key,label,unit,extra={}) => field(key,label,'number',{unit,min:0,exclusiveMin:true,max:1e6,...extra});
const integer = (key,label,extra={}) => field(key,label,'integer',{min:1,max:4294967295,...extra});
const common = [
  field('id','Stable tool ID','text',{readonly:true}),integer('revision','Revision',{readonly:true}),
  field('name','Name','text',{required:false,scope:'metadata'}),field('type','Cutter type','enum',{choices:types}),
  integer('number','Controller tool number (T)'),integer('length_register','Length-register override (default H = T)',{required:false}),
  number('diameter','Cutting diameter','mm'),number('overall_length','Overall length','mm'),number('stickout','Stickout','mm'),
  number('holder_length','Holder length above stickout','mm'),number('holder_diameter','Holder diameter','mm'),
  number('shank_diameter','Shank diameter','mm',{required:false}),integer('flutes','Flutes',{required:false,max:128}),
  field('tool_material','Tool material','enum',{choices:['carbide','hss'],required:false}),
  number('feed_mm_min','Feed','mm/min'),number('spindle_rpm','Spindle speed','rpm'),
  field('coolant','Coolant','enum',{choices:['off','flood','mist']}),
];
const geometry = {
  end_mill:[number('flute_length','Cutting length','mm'),number('plunge_mm_min','Plunge feed','mm/min'),number('stepdown_mm','Stepdown','mm'),number('stepover_mm','Stepover','mm')],
  drill:[number('flute_length','Flute length','mm'),number('point_angle','Included point angle','deg',{max:180}),number('peck_mm','Peck depth (0 disables)','mm',{required:false,exclusiveMin:false}),number('retract_feed_mm_min','Feed retract','mm/min',{required:false})],
  thread_mill:[number('tooth_height','Tooth height','mm'),number('neck_diameter','Neck diameter','mm'),number('neck_length','Neck length','mm'),number('plunge_mm_min','Plunge feed','mm/min'),number('min_pitch_mm','Minimum pitch','mm',{required:false}),number('max_pitch_mm','Maximum pitch','mm',{required:false}),integer('radial_passes','Radial passes',{required:false,max:1000}),integer('spring_passes','Spring passes',{required:false,min:0,max:1000})],
  chamfer_mill:[number('flute_length','Cutting length','mm'),field('angle','Included chamfer angle','enum',{choices:[90],readonly:true,unit:'deg'}),number('tip_diameter','Tip diameter','mm',{exclusiveMin:false}),number('plunge_mm_min','Plunge feed','mm/min')],
};
const machineFields = [
  field('id','Stable profile ID','text',{readonly:true}),integer('revision','Revision',{readonly:true}),field('name','Profile name','text',{scope:'metadata'}),
  field('dialect','Post dialect','enum',{choices:['linuxcnc'],readonly:true}),field('output_units','Output units','enum',{choices:['mm'],readonly:true}),
  field('tool_change_position_mode','Post-change pose convention','enum',{choices:['table'],readonly:true}),
  number('max_spindle_rpm','Maximum spindle speed','rpm'),number('min_spindle_rpm','Minimum running spindle speed','rpm',{required:false,exclusiveMin:false}),
  number('max_feed_mm_min','Maximum programmed feed','mm/min'),number('rapid_mm_min','Rapid speed estimate only','mm/min',{required:false,scope:'estimate'}),
  field('travel_mm','Conservative tool-tip span X / Y / Z (not machine reach)','vector3',{unit:'mm',required:false,min:0,exclusiveMin:true,max:1e6}),
  integer('decimals','Post decimal places',{min:0,max:9}),number('tolerance_mm','Motion readback tolerance','mm',{required:false,min:1e-9,max:0.1,exclusiveMin:false}),
  field('planes','Circular planes','enum-list',{choices:['xy','xz','yz']}),field('arcs','Emit circular arcs','boolean'),field('helices','Emit helices','boolean'),
  number('max_sweep_rad','Maximum posted arc sweep','rad',{required:false,max:6283.185307179586}),
  integer('max_tool_number','Maximum T number',{required:false}),integer('max_length_register','Maximum H register',{required:false}),
  field('tool_changes','Allow generated T / M6 / G43 blocks','boolean'),field('flood','Allow flood coolant M8','boolean'),field('mist','Allow mist coolant M7','boolean'),
  number('job.clearance_mm','Clearance above stock','mm'),number('job.retract_mm','Retract above stock','mm',{exclusiveMin:false}),
  number('job.tool_change_gauge_z_mm','Nominal post-change gauge Z in setup frame','mm',{required:false,min:-1e6,exclusiveMin:false}),
  field('job.tool_change_xy_mm','Nominal post-change X / Y in setup frame','vector2',{unit:'mm',required:false,min:-1e6,max:1e6}),
];
const libraryFields = [
  field('id','Stable library ID','text',{readonly:true}),integer('revision','Revision',{readonly:true}),field('name','Library name','text',{scope:'metadata'}),
  number('breakthrough_mm','Through-hole breakthrough','mm',{required:false,exclusiveMin:false}),
  number('drill_tolerance_mm','Drill diameter tolerance','mm',{required:false,exclusiveMin:false}),
  number('radial_allowance_mm','Roughing wall allowance','mm',{required:false,exclusiveMin:false}),
  number('bottom_allowance_mm','Roughing floor allowance','mm',{required:false,exclusiveMin:false}),
  number('cell_size_mm','Stock-grid size (advanced)','mm',{required:false}),
];
const jobKeys=['clearance_mm','retract_mm','tool_change_gauge_z_mm','tool_change_xy_mm'];
const defaultKeys=['breakthrough_mm','drill_tolerance_mm','radial_allowance_mm','bottom_allowance_mm','cell_size_mm','facing_tool','roughing_tool','plan'];
const get=(value,key)=>key.split('.').reduce((node,part)=>node?.[part],value);
export class ProfileError extends Error {
  constructor(code,message,issues=[{path:'',code,message}]) {super(message);this.name='ProfileError';this.code=code;this.issues=issues;}
}
function bad(path,message,code='PROFILE_INVALID') {throw new ProfileError(code,message,[{path,code,message}]);}
function keys(value,allowed,path) {
  if(!object(value))bad(path,'Expected an object');
  for(const key of Object.keys(value))if(!allowed.includes(key))bad(path?`${path}.${key}`:key,'Unsupported field');
}
function descriptors(value,fields,path='') {
  for(const spec of fields) {
    const data=get(value,spec.key),at=[path,spec.key].filter(Boolean).join('.');
    if(data===undefined){if(spec.required)bad(at,'Required field is missing');continue;}
    if(spec.type==='text') {
      if(typeof data!=='string'||!data.trim()||data.length>200)bad(at,'Expected nonempty text of at most 200 characters');
    } else if(spec.type==='number'||spec.type==='integer') {
      if(!finite(data)||(spec.type==='integer'&&!Number.isSafeInteger(data)))bad(at,`Expected a finite ${spec.type}`);
      if(spec.min!==undefined&&(spec.exclusiveMin?data<=spec.min:data<spec.min))bad(at,`Value must be ${spec.exclusiveMin?'greater than':'at least'} ${spec.min}`);
      if(spec.max!==undefined&&data>spec.max)bad(at,`Value must be at most ${spec.max}`);
    } else if(spec.type==='enum') {
      if(!spec.choices.includes(data))bad(at,`Expected one of ${spec.choices.join(', ')}`);
    } else if(spec.type==='boolean') {
      if(typeof data!=='boolean')bad(at,'Expected true or false');
    } else if(spec.type.startsWith('vector')) {
      const count=Number(spec.type.slice(-1));
      if(!Array.isArray(data)||data.length!==count||data.some(n=>!finite(n)||(spec.min!==undefined&&(spec.exclusiveMin?n<=spec.min:n<spec.min))||(spec.max!==undefined&&n>spec.max)))bad(at,`Expected ${count} finite coordinates in the stated range`);
    } else if(spec.type==='enum-list') {
      if(!Array.isArray(data)||!data.length||new Set(data).size!==data.length||data.some(item=>!spec.choices.includes(item)))bad(at,'Expected a nonempty list of distinct supported values');
    }
  }
}
function validateTool(tool,path='tool') {
  if(!types.includes(tool?.type))bad(`${path}.type`,'Unsupported cutter type');
  const fields=[...common,...geometry[tool.type]];
  keys(tool,fields.map(spec=>spec.key),path);descriptors(tool,fields,path);
  if(!idOK(tool.id))bad(`${path}.id`,'Invalid stable ID');
  const shank=tool.shank_diameter??tool.diameter;
  if(tool.holder_diameter<shank)bad(`${path}.holder_diameter`,'Holder diameter is smaller than the declared shank');
  if(tool.stickout>tool.overall_length)bad(`${path}.stickout`,'Stickout exceeds overall tool length');
  if(tool.flute_length!==undefined&&tool.flute_length>Math.min(tool.stickout,tool.overall_length))bad(`${path}.flute_length`,'Cutting length exceeds exposed or overall tool length');
  if(tool.type==='end_mill'&&(tool.stepdown_mm>tool.flute_length||tool.stepover_mm>tool.diameter))bad(path,'Stepdown/stepover exceed the declared cutting geometry');
  if(tool.type==='drill'&&tool.point_angle>=180)bad(`${path}.point_angle`,'Point angle must be below 180 degrees');
  if(tool.type==='thread_mill'){
    if(tool.neck_diameter>=tool.diameter)bad(`${path}.neck_diameter`,'Neck must be narrower than the cutting tooth');
    if(tool.tooth_height+tool.neck_length>tool.stickout)bad(path,'Tooth and neck length exceed stickout');
    if(tool.min_pitch_mm!==undefined&&tool.max_pitch_mm!==undefined&&tool.min_pitch_mm>tool.max_pitch_mm)bad(path,'Minimum pitch exceeds maximum pitch');
  }
  if(tool.type==='chamfer_mill'&&tool.tip_diameter>=tool.diameter)bad(`${path}.tip_diameter`,'Tip diameter must be smaller than cutting diameter');
}
function validateDefaults(defaults,path) {
  keys(defaults,defaultKeys,path);
  descriptors(defaults,libraryFields.filter(spec=>defaultKeys.includes(spec.key)),path);
  for(const key of ['facing_tool','roughing_tool'])if(defaults[key]!==undefined&&!idOK(defaults[key]))bad(`${path}.${key}`,'Expected a stable tool ID');
  if(defaults.plan!==undefined) {
    keys(defaults.plan,['margin','top_stock','bottom_stock','skin','rough_from','second_side'],`${path}.plan`);
    for(const [key,value]of Object.entries(defaults.plan)){
      if(['margin','top_stock','bottom_stock','skin'].includes(key)&&(!finite(value)||value<0))bad(`${path}.plan.${key}`,'Expected finite nonnegative millimetres');
      if(key==='second_side'&&typeof value!=='boolean')bad(`${path}.plan.${key}`,'Expected a boolean');
      if(key==='rough_from'&&!['top','bottom','front','back','left','right'].includes(value))bad(`${path}.plan.${key}`,'Unknown setup side');
    }
  }
}
function validateLibrary(library,path='library') {
  keys(library,['id','name','revision','defaults','tools'],path);
  descriptors(library,libraryFields.filter(spec=>['id','name','revision'].includes(spec.key)),path);
  if(!idOK(library.id))bad(`${path}.id`,'Invalid stable ID');
  validateDefaults(library.defaults,`${path}.defaults`);
  if(!Array.isArray(library.tools)||library.tools.length>10000)bad(`${path}.tools`,'Expected at most 10000 tool records');
  const ids=new Set(),numbers=new Set();
  for(const [index,tool]of library.tools.entries()){
    validateTool(tool,`${path}.tools.${index}`);
    if(ids.has(tool.id))bad(`${path}.tools.${index}.id`,'Duplicate stable tool ID');
    if(numbers.has(tool.number))bad(`${path}.tools.${index}.number`,'Each library must map a T number to one tool geometry');
    ids.add(tool.id);numbers.add(tool.number);
  }
}
function validateMachine(machine,path='machine') {
  keys(machine,[...machineFields.filter(spec=>!spec.key.startsWith('job.')).map(spec=>spec.key),'job'],path);
  keys(machine.job,jobKeys,`${path}.job`);descriptors(machine,machineFields,path);
  if(!idOK(machine.id))bad(`${path}.id`,'Invalid stable ID');
  if((machine.min_spindle_rpm??0)>machine.max_spindle_rpm)bad(path,'Minimum running RPM exceeds maximum RPM');
  if(machine.job.retract_mm>machine.job.clearance_mm)bad(`${path}.job.retract_mm`,'Retract exceeds clearance');
}
export function validateProfileState(state) {
  keys(state,['format','version','revision','libraries','machines','selection'],'');
  if(state.format!=='chipwise-browser-profiles'||state.version!==1)bad('format','Unsupported browser profile format');
  if(!Number.isSafeInteger(state.revision)||state.revision<1)bad('revision','Expected a positive revision');
  if(!Array.isArray(state.libraries)||!Array.isArray(state.machines)||state.libraries.length>1000||state.machines.length>1000)bad('','Expected bounded library and machine lists');
  const all=new Set();
  for(const [i,library]of state.libraries.entries()){
    validateLibrary(library,`libraries.${i}`);
    for(const row of [library,...library.tools]){if(all.has(row.id))bad('libraries','Profile and tool IDs must be globally unique');all.add(row.id);}
  }
  for(const [i,machine]of state.machines.entries()) {validateMachine(machine,`machines.${i}`);if(all.has(machine.id))bad('machines','Profile IDs must be globally unique');all.add(machine.id);}
  keys(state.selection,['libraryId','machineId'],'selection');
  for(const key of ['libraryId','machineId'])if(!idOK(state.selection[key]))bad(`selection.${key}`,'Expected a stable selection ID');
  return copy(state);
}
function uid(prefix){return `${prefix}-${globalThis.crypto.randomUUID()}`;}
function seedState(seed) {
  if(!object(seed)||!Array.isArray(seed.tools)||!object(seed.machine))bad('seedLibrary','Expected the existing native tools.json');
  const defaults={},job={clearance_mm:10,retract_mm:2};
  for(const key of defaultKeys)if(seed[key]!==undefined)defaults[key]=copy(seed[key]);
  for(const key of jobKeys)if(seed[key]!==undefined)job[key]=copy(seed[key]);
  const machine={...copy(seed.machine),id:'example-linuxcnc',revision:1,job};
  machine.name??='Example three-axis LinuxCNC mill';machine.dialect??='linuxcnc';machine.output_units??='mm';machine.tool_change_position_mode??='table';
  machine.tool_changes??=true;machine.flood??=true;machine.mist??=false;machine.arcs??=true;machine.helices??=true;machine.planes??=['xy','xz','yz'];
  return validateProfileState({format:'chipwise-browser-profiles',version:1,revision:1,libraries:[{id:'example-library',name:'Example tools (illustrative)',revision:1,defaults,tools:seed.tools.map(tool=>({...copy(tool),revision:1}))}],machines:[machine],selection:{libraryId:'example-library',machineId:'example-linuxcnc'}});
}
function immutable(patch,keysToReject) {if(!object(patch))bad('patch','Expected a field patch object');for(const key of keysToReject)if(Object.hasOwn(patch,key))bad(key,'Stable identity/revision cannot be edited');}
function patchRecord(row,patch) {for(const[key,value]of Object.entries(patch)){if(value===null)delete row[key];else row[key]=copy(value);}}
export function createProfileStore({seedLibrary,storage,storageKey='chipwise.profiles.v1'}={}) {
  if(storage===undefined)storage=globalThis.localStorage;
  if(storage!==null&&(!storage||typeof storage.getItem!=='function'||typeof storage.setItem!=='function'))bad('storage','Browser persistence is unavailable','PROFILE_STORAGE_UNAVAILABLE');
  let saved;
  try{saved=storage?.getItem(storageKey);}catch(error){bad('storage',`Cannot read browser profiles: ${error.message}`,'PROFILE_STORAGE_FAILED');}
  let state;
  try{state=saved==null?seedState(seedLibrary):validateProfileState(JSON.parse(saved));}catch(error){if(error instanceof ProfileError)throw error;bad('storage','Stored profiles are not valid JSON; original data was preserved','PROFILE_STORAGE_INVALID');}
  const listeners=new Set();
  function persist(next){try{storage?.setItem(storageKey,JSON.stringify(next));}catch(error){bad('storage',`Cannot save browser profiles: ${error.message}`,'PROFILE_STORAGE_FAILED');}}
  if(saved==null)persist(state);
  function lookup(kind,id){const row=state[kind].find(row=>row.id===id);if(!row)bad(`${kind}.${id}`,'Selected profile no longer exists','PROFILE_MISSING');return row;}
  function commit(kind,edit){
    const next=copy(state),result=edit(next);next.revision=state.revision+1;validateProfileState(next);
    for(const listener of listeners)listener({phase:'before',kind,revision:next.revision,state:copy(state)});
    persist(next);state=next;
    for(const listener of listeners)listener({phase:'after',kind,revision:state.revision,state:copy(state)});
    return copy(result??state);
  }
  function changeLibrary(id,kind,edit){lookup('libraries',id);return commit(kind,next=>{const row=next.libraries.find(row=>row.id===id);const result=edit(row);row.revision+=1;return result??row;});}
  const api={
    get state(){return copy(state);},get toolTypes(){return [...types];},get persistence(){return {available:storage!==null,key:storageKey};},
    subscribe(listener){if(typeof listener!=='function')throw new TypeError('Expected a listener');listeners.add(listener);return()=>listeners.delete(listener);},
    toolFields(type){if(!types.includes(type))bad('type','Unsupported cutter type');return copy([...common,...geometry[type]]);},
    machineFields(){return copy(machineFields);},libraryFields(){return copy(libraryFields);},
    toolTemplate(type){const row=state.libraries.flatMap(library=>library.tools).find(tool=>tool.type===type)??seedLibrary?.tools?.find(tool=>tool.type===type);if(!row)bad('type','No example template exists for this cutter type');const result=copy(row);delete result.id;delete result.revision;result.name=`New ${type.replaceAll('_',' ')} (example values)`;return result;},
    machineTemplate(){const row=state.machines.find(row=>row.id===state.selection.machineId)??state.machines[0]??seedState(seedLibrary).machines[0];const result=copy(row);delete result.id;delete result.revision;result.name='New LinuxCNC profile (copied settings)';return result;},
    createLibrary({name,defaults={},tools=[]}){return commit('library.create',next=>{const row={id:uid('library'),name,revision:1,defaults:copy(defaults),tools:tools.map(tool=>({...copy(tool),id:uid('tool'),revision:1}))};next.libraries.push(row);return row;});},
    copyLibrary(id,{name}={}){const original=lookup('libraries',id);return commit('library.copy',next=>{const row=copy(original),mapping=new Map();row.id=uid('library');row.name=name??`${row.name} copy`;row.revision=1;row.tools=row.tools.map(tool=>{const old=tool.id;tool.id=uid('tool');tool.revision=1;mapping.set(old,tool.id);return tool;});for(const key of ['facing_tool','roughing_tool'])if(mapping.has(row.defaults[key]))row.defaults[key]=mapping.get(row.defaults[key]);next.libraries.push(row);return row;});},
    updateLibrary(id,patch){immutable(patch,['id','revision','tools']);return changeLibrary(id,'library.update',row=>{const{defaults,...rest}=patch;patchRecord(row,rest);if(defaults!==undefined)patchRecord(row.defaults,defaults);});},
    removeLibrary(id){lookup('libraries',id);return commit('library.remove',next=>{const index=next.libraries.findIndex(row=>row.id===id);return next.libraries.splice(index,1)[0];});},
    createTool(libraryId,tool){immutable(tool,['id','revision']);return changeLibrary(libraryId,'tool.create',library=>{const row={...copy(tool),id:uid('tool'),revision:1};library.tools.push(row);return row;});},
    copyTool(libraryId,toolId,{name}={}){return changeLibrary(libraryId,'tool.copy',library=>{const source=library.tools.find(tool=>tool.id===toolId);if(!source)bad('toolId','Tool no longer exists','PROFILE_MISSING');const numbers=new Set(library.tools.map(tool=>tool.number));let number=1;while(numbers.has(number))number++;const row={...copy(source),id:uid('tool'),revision:1,name:name??`${source.name??source.id} copy`,number};library.tools.push(row);return row;});},
    updateTool(libraryId,toolId,patch){immutable(patch,['id','revision']);return changeLibrary(libraryId,'tool.update',library=>{const row=library.tools.find(tool=>tool.id===toolId);if(!row)bad('toolId','Tool no longer exists','PROFILE_MISSING');if(patch.type!==undefined&&patch.type!==row.type)bad('type','Create a new tool to change cutter type');patchRecord(row,patch);row.revision+=1;return row;});},
    removeTool(libraryId,toolId){return changeLibrary(libraryId,'tool.remove',library=>{const index=library.tools.findIndex(tool=>tool.id===toolId);if(index<0)bad('toolId','Tool no longer exists','PROFILE_MISSING');return library.tools.splice(index,1)[0];});},
    createMachine(values){immutable(values,['id','revision']);return commit('machine.create',next=>{const row={...copy(values),job:{clearance_mm:10,retract_mm:2,...copy(values.job??{})},id:uid('machine'),revision:1};next.machines.push(row);return row;});},
    copyMachine(id,{name}={}){const original=lookup('machines',id);return commit('machine.copy',next=>{const row={...copy(original),id:uid('machine'),revision:1,name:name??`${original.name} copy`};next.machines.push(row);return row;});},
    updateMachine(id,patch){immutable(patch,['id','revision']);lookup('machines',id);return commit('machine.update',next=>{const row=next.machines.find(row=>row.id===id),{job,...rest}=patch;patchRecord(row,rest);if(job!==undefined)patchRecord(row.job,job);row.revision+=1;return row;});},
    removeMachine(id){lookup('machines',id);return commit('machine.remove',next=>{const index=next.machines.findIndex(row=>row.id===id);return next.machines.splice(index,1)[0];});},
    select(selection){keys(selection,['libraryId','machineId'],'selection');lookup('libraries',selection.libraryId);lookup('machines',selection.machineId);return commit('selection.update',next=>{next.selection=copy(selection);});},
    exportJSON(){return JSON.stringify(state,null,2)+'\n';},
    importJSON(text,{mode='replace'}={}){let imported;try{imported=validateProfileState(JSON.parse(text));}catch(error){if(error instanceof ProfileError)throw error;bad('import','Import is not valid JSON','PROFILE_IMPORT_INVALID');}if(!['replace','merge'].includes(mode))bad('mode','Expected replace or merge');return commit('profiles.import',next=>{if(mode==='replace'){next.libraries=imported.libraries;next.machines=imported.machines;next.selection=imported.selection;}else{next.libraries.push(...imported.libraries);next.machines.push(...imported.machines);}});},
  };
  return Object.freeze(api);
}

const canonical=(value)=>JSON.stringify(value,(_key,item)=>object(item)?Object.fromEntries(Object.keys(item).sort().map(key=>[key,item[key]])):item);
const identityBody=value=>{const result=copy(value);if(result.selection)delete result.selection.toolRefs;return result;};
const digest=async value=>[...new Uint8Array(await globalThis.crypto.subtle.digest('SHA-256',new TextEncoder().encode(canonical(identityBody(value)))))].map(byte=>byte.toString(16).padStart(2,'0')).join('');
function nativeLibrary(library,machine,workOffset=1){
  const nativeMachine=copy(machine);delete nativeMachine.id;delete nativeMachine.revision;delete nativeMachine.job;
  return {...copy(library.defaults),...copy(machine.job),tools:library.tools.map(tool=>{const row=copy(tool);delete row.revision;return row;}),machine:nativeMachine,work_offset:workOffset};
}
function selectionShape(selection) {
  keys(selection,['libraryId','machineId','setups','toolRefs'],'selection');
  for(const key of ['libraryId','machineId'])if(!idOK(selection[key]))bad(`selection.${key}`,'Expected a stable ID');
  if(selection.setups!==undefined){keys(selection.setups,Object.keys(selection.setups),'selection.setups');for(const[id,row]of Object.entries(selection.setups)){if(!idOK(id))bad('selection.setups','Invalid setup ID');keys(row,['libraryId','machineId','work_offset'],`selection.setups.${id}`);for(const key of ['libraryId','machineId'])if(!idOK(row[key]))bad(`selection.setups.${id}.${key}`,'Expected a stable ID');if(row.work_offset!==undefined&&(!Number.isInteger(row.work_offset)||row.work_offset<1||row.work_offset>6))bad(`selection.setups.${id}.work_offset`,'Work offset must be 1 (G54) through 6 (G59)');}}
  if(selection.toolRefs!==undefined){if(!Array.isArray(selection.toolRefs))bad('selection.toolRefs','Expected a reference list');for(const[index,row]of selection.toolRefs.entries()){keys(row,['operationId','setupId','libraryId','toolId'],`selection.toolRefs.${index}`);for(const key of ['operationId','setupId','libraryId','toolId'])if(!idOK(row[key]))bad(`selection.toolRefs.${index}.${key}`,'Expected a stable ID');}}
}
export async function createProfileSnapshot(state,selection=state.selection) {
  validateProfileState(state);selectionShape(selection);
  const issues=[];
  function resolve(choice,path){
    const library=state.libraries.find(row=>row.id===choice.libraryId),machine=state.machines.find(row=>row.id===choice.machineId);
    if(!library)issues.push({path:`${path}.libraryId`,code:'PROFILE_MISSING',message:'Selected tool library was removed; choose a library explicitly'});
    if(!machine)issues.push({path:`${path}.machineId`,code:'PROFILE_MISSING',message:'Selected machine profile was removed; choose a profile explicitly'});
    if(library&&!library.tools.length)issues.push({path:`${path}.libraryId`,code:'PROFILE_EMPTY',message:'Selected library has no tools'});
    if(!library||!machine)return null;
    for(const key of ['facing_tool','roughing_tool'])if(library.defaults[key]&&!library.tools.some(tool=>tool.id===library.defaults[key]))issues.push({path:`${path}.${key}`,code:'PROFILE_MISSING',message:'A named automatic clearing tool was removed; choose it explicitly'});
    return {native:nativeLibrary(library,machine,choice.work_offset??1),binding:{library:{id:library.id,revision:library.revision},machine:{id:machine.id,revision:machine.revision}}};
  }
  const main=resolve(selection,'selection'),setupProfiles={},setups={};
  for(const[id,choice]of Object.entries(selection.setups??{})){const resolved=resolve(choice,`selection.setups.${id}`);if(resolved){setupProfiles[id]=resolved.native;setups[id]=resolved.binding;}}
  for(const[index,ref]of(selection.toolRefs??[]).entries()){
    const choice=selection.setups?.[ref.setupId]??selection;
    const library=state.libraries.find(row=>row.id===ref.libraryId);
    if(choice.libraryId!==ref.libraryId||!library?.tools.some(tool=>tool.id===ref.toolId))issues.push({path:`selection.toolRefs.${index}`,code:'PROFILE_TOOL_UNRESOLVED',message:`Operation ${ref.operationId} references a removed tool or a different library; reassign or reset that selection explicitly`});
  }
  if(issues.length)return {status:'unresolved',issues};
  const snapshot={format:'chipwise-cam-profile-snapshot',version:1,storeRevision:state.revision,selection:copy(selection),bindings:{...main.binding,setups},library:main.native,setupProfiles};
  snapshot.id=await digest(snapshot);return {status:'ready',snapshot};
}
export async function validateProfileSnapshot(snapshot) {
  keys(snapshot,['format','version','id','storeRevision','selection','bindings','library','setupProfiles'],'profileSnapshot');
  if(snapshot.format!=='chipwise-cam-profile-snapshot'||snapshot.version!==1||!Number.isSafeInteger(snapshot.storeRevision)||snapshot.storeRevision<1)bad('profileSnapshot','Unsupported profile snapshot');
  selectionShape(snapshot.selection);
  const {id,...body}=snapshot;
  if(typeof id!=='string'||!/^[a-f0-9]{64}$/.test(id)||await digest(body)!==id)bad('profileSnapshot.id','Profile snapshot no longer matches its immutable inputs','PROFILE_SNAPSHOT_MISMATCH');
  function native(value,binding,path){
    keys(binding,['library','machine'],`${path}.binding`);
    for(const kind of ['library','machine']){keys(binding[kind],['id','revision'],`${path}.${kind}`);if(!idOK(binding[kind].id)||!Number.isSafeInteger(binding[kind].revision)||binding[kind].revision<1)bad(path,'Invalid profile binding');}
    const machine={...copy(value.machine),id:binding.machine.id,revision:binding.machine.revision,job:Object.fromEntries(jobKeys.filter(key=>value[key]!==undefined).map(key=>[key,copy(value[key])]))};validateMachine(machine,path);
    const library={id:binding.library.id,name:'snapshot',revision:binding.library.revision,defaults:Object.fromEntries(defaultKeys.filter(key=>value[key]!==undefined).map(key=>[key,copy(value[key])])),tools:value.tools.map(tool=>({...copy(tool),revision:1}))};validateLibrary(library,path);
    if(!library.tools.length)bad(path,'Selected library has no tools','PROFILE_EMPTY');
    keys(value,[...defaultKeys,...jobKeys,'machine','tools','work_offset'],path);
    if(!Number.isInteger(value.work_offset)||value.work_offset<1||value.work_offset>6)bad(path,'Unsupported work offset');
  }
  keys(snapshot.bindings,['library','machine','setups'],'profileSnapshot.bindings');
  native(snapshot.library,{library:snapshot.bindings.library,machine:snapshot.bindings.machine},'profileSnapshot.library');
  if(snapshot.selection.libraryId!==snapshot.bindings.library.id||snapshot.selection.machineId!==snapshot.bindings.machine.id)bad('profileSnapshot.bindings','Profile selection and bindings differ');
  keys(snapshot.setupProfiles,Object.keys(snapshot.selection.setups??{}),'profileSnapshot.setupProfiles');
  keys(snapshot.bindings.setups,Object.keys(snapshot.selection.setups??{}),'profileSnapshot.bindings.setups');
  for(const[id,choice]of Object.entries(snapshot.selection.setups??{})){
    const binding=snapshot.bindings.setups[id];if(!snapshot.setupProfiles[id]||!binding||binding.library.id!==choice.libraryId||binding.machine.id!==choice.machineId)bad(`profileSnapshot.setupProfiles.${id}`,'Missing or mismatched per-setup profile');native(snapshot.setupProfiles[id],binding,`profileSnapshot.setupProfiles.${id}`);
  }
  for(const ref of snapshot.selection.toolRefs??[]){const value=snapshot.setupProfiles[ref.setupId]??snapshot.library,binding=snapshot.bindings.setups[ref.setupId]??snapshot.bindings;if(binding.library.id!==ref.libraryId||!value.tools.some(tool=>tool.id===ref.toolId))bad('profileSnapshot.selection.toolRefs','Referenced tool is unresolved','PROFILE_TOOL_UNRESOLVED');}
  return copy(snapshot);
}
export function retainToolReferences(selection,result) {
  const next=copy(selection);if(result?.export?.eligible!==true)return next;
  next.toolRefs=[];
  for(const program of result.programs??[])for(const row of program.settings??[]){const libraryId=selection.setups?.[program.setup]?.libraryId??selection.libraryId;if(row.tool)next.toolRefs.push({operationId:row.id,setupId:program.setup,libraryId,toolId:row.tool});}
  return next;
}
