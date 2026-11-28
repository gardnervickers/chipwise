import { allOps, button, check, choices, control, coolantModes, directions, displayNumber, field, finishAllowances, fmt, h, hint, link, nameFor, note, tag, time, titleCase, toolAllowed, toolName } from './ui.js';

function setting(path, label, value, options) {
  const id = path.startsWith('prefs.finishAllowance.') ? path.slice('prefs.'.length).replace('.', '-') : path.split('.').at(-1);
  return field(id, label, value, { ...options, bind:`settings:${path}` });
}
function number(path, label, value, unit) {
  return setting(path, label, value, { type:'number', unit });
}
const settingCheck = (path, label, value) => check(path.split('.').at(-1), label, value, `settings:${path}`);
const wcs = choices(...Array.from({ length:6 }, (_,i) => `G${54+i}`), 'G59.1','G59.2','G59.3');
const workholdingOptions = choices(['none','None'],['vise','Vise'],['clamps','Clamps'],['plate','Plate / spoilboard']);

export function workholdingPrompt(s) {
  if (s.loading || !s.job.settings.chooseWorkholding) return '';
  const setup = s.job.setups[0];
  if (!setup?.stockBounds) return '';
  const vise = setup.fixtures?.vise;
  const mode = s.workholdingChoice ?? 'vise';
  const grip = s.workholdingGrip ?? vise?.gripDepth ?? 0;
  const stockBottom = setup.stockBounds.min[2];
  const partBottom = setup.partBounds?.min[2] ?? stockBottom;
  const jawFloor = stockBottom + grip + Math.max(.03,vise?.clearance ?? 1);
  const jawLimited = mode === 'vise' && grip > 0 && jawFloor > partBottom;
  const floor = jawLimited ? jawFloor : partBottom;
  const consequence = jawLimited
    ? `Profile stops at Z${displayNumber(floor,2)} mm above the jaws. The part stays attached to the blank.`
    : floor > stockBottom + 1e-6
      ? `Profile stops at Z${displayNumber(floor,2)} mm. Stock below it keeps the part attached.`
      : 'The profile can release the part. Secure it before a through-cut.';
  const detail = {
    clamps:' Add clamp locations in Fixtures & keep-out.',
    plate:' Use tabs if the part must stay attached.',
    none:' No workholding will be modeled.',
  };
  return `<div class="workholding-prompt" role="group" aria-label="Import workholding">
    ${field('import-workholding','How is the part held?',mode,{options:workholdingOptions,bind:'ui:workholdingChoice'})}
    ${mode === 'vise' ? field('import-grip','Grip depth',grip,{type:'number',min:0,unit:'mm',bind:'workholding-grip'}) : ''}
    <p id="workholding-consequence" aria-live="polite">${h(consequence + (detail[mode] || ''))}</p>
    ${button('Use workholding','confirm-workholding',{disabled:s.pending || Boolean(s.offline)})}</div>`;
}
const stocks = choices(['offset','Box: offset from part'],['box','Box: fixed size'],['explicit','Box: explicit bounds'],['cylinder','Cylinder'],['body','From STEP body']);

export function stockSize(job) {
  const stock = job.settings.stock || {};
  const size = job.file.size || [0,0,0];
  if (stock.mode === 'box') return stock.size || size;
  if (stock.mode === 'explicit' && stock.min && stock.max) return stock.max.map((max,i) => max-stock.min[i]);
  if (stock.mode === 'cylinder') return [stock.diameter ?? size[0],stock.diameter ?? size[0],stock.height ?? size[2]];
  if (stock.mode === 'body') return size;
  const side = stock.sides ?? 0;
  const per = stock.perSide || {};
  return [size[0]+(per.minX ?? side)+(per.maxX ?? side), size[1]+(per.minY ?? side)+(per.maxY ?? side), size[2]+(stock.top ?? 0)+(stock.bottom ?? 0)];
}

export function stockModelBounds(job) {
  const stock = job.settings.stock || {};
  const size = job.file.size || [0,0,0];
  const part = job.file.modelBounds || { min:size.map((d) => -d/2), max:size.map((d) => d/2) };
  if (stock.mode === 'explicit' && stock.min && stock.max) return {min:stock.min,max:stock.max};
  const side = stock.sides ?? 0;
  const per = stock.perSide || {};
  if (!stock.mode || stock.mode === 'offset') {
    const lower = [per.minX ?? side,per.minY ?? side,stock.bottom ?? 0];
    const upper = [per.maxX ?? side,per.maxY ?? side,stock.top ?? 0];
    return { min:part.min.map((v,i) => v-lower[i]), max:part.max.map((v,i) => v+upper[i]) };
  }
  const dims = stockSize(job);
  const center = part.min.map((min,i) => (min+part.max[i])/2);
  return { min:center.map((v,i) => v-dims[i]/2), max:center.map((v,i) => v+dims[i]/2) };
}

const titleCaseBound = (bound) => bound === 'min' ? 'Minimum model' : 'Maximum model';
const coolantName = (mode) => nameFor(coolantModes.map(([id,name]) => ({id,name})),mode);

function materialGroups(s) {
  const groups = new Map();
  const query = s.materialSearch.toLowerCase().trim();
  for (const entry of s.materials) {
    const category = entry.group || 'Other';
    if (entry.id !== s.job.settings.material && !`${entry.name} ${entry.id} ${category}`.toLowerCase().includes(query)) continue;
    if (!groups.has(category)) groups.set(category, []);
    groups.get(category).push([entry.id,entry.name]);
  }
  return [...groups].map(([label, options]) => ({ label, options }));
}

export function fixtureXY(item, partBounds) {
  if (item.min && item.max) {
    return {
      center:[0,1].map((axis) => (item.min[axis] + item.max[axis]) / 2),
      size:[0,1].map((axis) => item.max[axis] - item.min[axis]),
    };
  }
  if (item.corner) {
    const center = partBounds && [
      item.corner.startsWith('-X') ? partBounds.min[0] + item.size[0] / 2 : partBounds.max[0] - item.size[0] / 2,
      item.corner.endsWith('-Y') ? partBounds.min[1] + item.size[1] / 2 : partBounds.max[1] - item.size[1] / 2,
    ];
    return {center,size:item.size};
  }
  return {center:item.center,size:item.size};
}

function fixtureInputs(item, ops, partBounds) {
  const {center,size} = fixtureXY(item,partBounds);
  const fromBounds = Boolean(item.min && item.max);
  const explicitZ = fromBounds && item.min.length === 3;
  const dimensions = [
    ['center.0','centre X',center?.[0]], ['center.1','centre Y',center?.[1]],
    ['size.0','size X',size[0]], ['size.1','size Y',size[1]],
  ];
  const cells = dimensions.map(([path, label, value]) =>
    `<td>${control(`${item.id}-${path}`,`${item.id} ${label}`,value,{ type:'number', unit:'mm', bind:`fixture:${item.id}:${path}`,
      disabled:fromBounds || Boolean(item.corner && path.startsWith('center.')) })}</td>`).join('');
  const hasHeight = item.height != null;
  const range = explicitZ ? [item.min[2],item.max[2]] : item.zMin == null ? null : [item.zMin,item.zMax];
  return `<tr><th scope="row"><strong>${h(item.id)}</strong> ${h(item.name || ({keepout:'Keep-out',clamp:'Clamp',box:'Box'})[item.kind])}</th>${cells}
    <td>${hasHeight ? control(`${item.id}-height`,`${item.id} height`,item.height,{ type:'number', unit:'mm',bind:`fixture:${item.id}:height` })
      : range ? h(range.map((n) => displayNumber(n,2)).join('–')) : typeof item.depth === 'number' ? h(fmt(displayNumber(item.depth,2),' mm')) : 'All'}</td>
    <td>${button('Delete','delete-fixture',{ name:`Delete ${item.id}`, value:item.id, style:'small danger' })}</td></tr>
    <tr><td colspan="7"><details id="fixture-${h(item.id)}"><summary>${h(item.id)} fixture options · ${item.appliesTo === 'all' || !item.appliesTo ? 'All ops' : 'Chosen ops'}</summary>
      ${field(`${item.id}-name`,'Name',item.name ?? item.id,{ bind:`fixture:${item.id}:name` })}
      ${item.corner ? `<p>Part corner ${h(item.corner)}</p>` : ''}
      ${fromBounds ? ['min','max'].flatMap((key) => item[key].map((value,i) => field(`${item.id}-${key}-${i}`,
        `${key === 'min' ? 'Minimum' : 'Maximum'} ${'XYZ'[i]}`,value,{type:'number',unit:'mm',bind:`fixture:${item.id}:${key}.${i}`}))).join('') : ''}
      ${!explicitZ && range ? ['zMin','zMax'].map((key) => field(`${item.id}-${key}`,key === 'zMin' ? 'Minimum Z' : 'Maximum Z',item[key],{
        type:'number',unit:'mm',bind:`fixture:${item.id}:${key}`,
      })).join('') : ''}
      ${field(`${item.id}-applies`,'Applies to',Array.isArray(item.appliesTo) ? 'chosen' : 'all',{
        options:choices(['all','All ops'],['chosen','Chosen ops']), bind:`fixture-applies:${item.id}`,
      })}
      ${Array.isArray(item.appliesTo) ? ops.map((op) => check(`${item.id}-${op.id}`,`Apply ${item.id} to op ${op.n} ${op.name}`,item.appliesTo.includes(op.id),`fixture-op:${item.id}:${op.id}`)).join('') : ''}
      ${item.kind === 'keepout' && !explicitZ && !hasHeight ? [
        field(`${item.id}-depth`,'Depth',range || typeof item.depth === 'number' ? 'range' : 'all',{
          options:choices(['all','All'],['range',item.corner ? 'Depth from part top' : 'Custom Z range']), bind:`fixture-depth:${item.id}`,
        }),
        typeof item.depth === 'number' ? field(`${item.id}-depth-mm`,'Depth from part top',item.depth,{
          type:'number',unit:'mm',min:.01,bind:`fixture:${item.id}:depth`,
        }) : '',
      ].join('') : ''}
    </details></td></tr>`;
}

function setupDisclosure(id, title, summary, content, open) {
  return `<details class="setup-section" id="setup-${id}" data-section="${id}"${open ? ' open' : ''}>
    <summary id="setup-heading-${id}"><strong>${h(title)}</strong><span>${h(summary)}</span></summary>
    <div class="setup-fields">${content}</div></details>`;
}

export function setupPanel(s, stockPreview = s.job) {
  const { job } = s;
  const { settings, fixtures } = job;
  const { machine = {}, origin = {}, stock = {}, prefs = {}, tools = {} } = settings;
  const setupSection = (id,title,summary,content) => setupDisclosure(id,title,summary,content,s.setupSections.has(id));
  const allowance = finishAllowances(prefs.finishAllowance);
  const profile = s.machines.find((item) => item.id === machine.profileId) || {};
  const vise = job.setups?.[0]?.fixtures?.vise || fixtures?.vise || {};
  const viseLimit = job.setups?.[0]?.viseLowestSideZ?.value;
  const items = fixtures?.items || [];
  const workholding = settings.workholdingStatus?.value ?? settings.workholding ?? 'vise';
  const setupWorkholding = job.setups?.[0]?.workholding?.value ?? workholding;
  const showVise = setupWorkholding === 'vise';
  const size = stockSize(job);
  const stockBounds = stockModelBounds(job);
  const coolantStatus = settings.coolantStatus;
  const overrides = allOps(job).reduce((count, op) => count + Object.values(op.params || {}).filter((p) => p?.source === 'override').length, 0);
  const changed = s.materialChange;
  const noTools = allOps(job).filter((op) => op.status === 'noTool');
  const toolDraft = s.toolDraft?.jobId === job.jobId ? s.toolDraft : null;
  const allowed = toolDraft?.allowed ?? tools.allowed;
  const restrict = toolDraft?.restrict ?? tools.restrict;
  const selectedCount = s.tools.filter((tool) => toolAllowed(tool,allowed)).length;
  const mm = (value) => displayNumber(value,2);
  const originSummary = origin.custom ? origin.custom.map(mm).join(', ') + ' mm' :
    [`${origin.x || 'center'} X`, `${origin.y || 'center'} Y`, {stockTop:'stock top',partTop:'part top',bottom:'bottom'}[origin.z || 'stockTop']].join(' · ');
  const fixtureSummary = [
    workholdingOptions.find(([key]) => key === setupWorkholding)?.[1],
    showVise && vise.gripDepth != null ? `grip ${mm(vise.gripDepth)} mm` : '',
    showVise && vise.jawWidth != null ? `jaws ${mm(vise.jawWidth)} along ${vise.axis || 'X'}` : '',
    items.length ? `${items.length} fixture item${items.length === 1 ? '' : 's'}` : '',
  ].filter(Boolean).join(' · ') || 'None';
  const material = setupSection('material','Material',nameFor(s.materials,settings.material),
    field('material-search','Find material',s.materialSearch,{ bind:'ui:materialSearch' }) +
    setting('material','Material',settings.material,{ options:materialGroups(s) }) +
    (changed ? `<div class="note warn">Changed from ${h(changed.before)}. ${h(changed.opsRecalculated ?? 0)} operations recalculated.
      ${changed.coolant ? `Recommended coolant: ${h(changed.coolant)}. ` : ''}
      ${changed.cycleTime ? `Cycle time ${time(changed.cycleTime.before)} → ${time(changed.cycleTime.after)}. ` : ''}
      ${link('Undo','undo')}</div>` : '') +
    (overrides ? `<p>${overrides} overrides kept. ${link('Reset them','reset-job')}</p>` : '') +
    `<p>${link('Scale speeds…','bulk-feeds',{value:'material'})}</p>` +
    settingCheck('tools.shortestStickout','Use the shortest tool stickout that reaches',tools.shortestStickout !== false));
  const machines = setupSection('machine','Machine & post',
    [nameFor(s.machines,machine.profileId),nameFor(s.posts,settings.post)].join(' · '),
    field('machine','Machine',machine.profileId,{ options:s.machines.map((m) => [m.id,m.name]), bind:'machine-profile' }) +
    [['powerKw','Spindle power','kW'],['rpmMin','RPM range minimum','rpm'],['rpmMax','RPM range maximum','rpm'],['maxFeed','Max feed','mm/min'],
      ['rapid','Rapid','mm/min'],['travelX','Travel X','mm'],['travelY','Travel Y','mm'],['travelZ','Travel Z','mm'],['toolSlots','Tool changer slots','slots']]
      .map(([key, label, unit]) => number(`machine.${key}`,label,machine[key] ?? profile[key],unit)).join('') +
    settingCheck('machine.rigidTap','Rigid tapping',machine.rigidTap ?? profile.rigidTap) +
    field('post-processor','Postprocessor',settings.post,{ options:s.posts.map((post) => [post.id,post.name]), bind:'settings:post' }) +
    `<p class="actions">${link('Manage machines…','machines')} ${link('Save as machine','save-machine')}</p>` +
    hint('Profile changes apply to this job.'));
  const stockMode = stockPreview.settings.stock?.mode || 'offset';
  const stockPanel = setupSection('stock','Stock',
    `${stocks.find(([key]) => key === stockMode)?.[1] || stockMode} · ${stockSize(stockPreview).map(mm).join(' × ')} mm`,
    setting('stock.mode','Stock shape',stock.mode ?? 'offset',{ options:stocks }) +
    ((stock.mode ?? 'offset') === 'offset' ? [
      number('stock.sides','Sides (X, Y)',stock.sides ?? 0,'mm'),
      number('stock.top','Top +Z',stock.top ?? 0,'mm'),
      number('stock.bottom','Bottom −Z',stock.bottom ?? 0,'mm'),
      `<details id="stock-per-side"><summary>Per side…</summary>${[['minX','−X'],['maxX','+X'],['minY','−Y'],['maxY','+Y']].map(([key,label]) =>
        number(`stock.perSide.${key}`,label,stock.perSide?.[key] ?? stock.sides ?? 0,'mm')).join('')}</details>`,
    ].join('') : stock.mode === 'box' ? ['X','Y','Z'].map((axis,i) => field(`stock-size-${i}`,`Stock size ${axis}`,size[i],{
      type:'number',unit:'mm',bind:`stock-size:${i}`,
    })).join('') : stock.mode === 'explicit' ? ['min','max'].flatMap((bound) => ['X','Y','Z'].map((axis,i) =>
      field(`stock-${bound}-${i}`,`${titleCaseBound(bound)} ${axis}`,stockBounds[bound][i],{
        type:'number',unit:'mm',bind:`stock-bound:${bound}:${i}`,
      }))).join('') : stock.mode === 'cylinder' ? number('stock.diameter','Diameter',size[0],'mm') + number('stock.height','Height',size[2],'mm') : '') +
    (stockPreview === job && settings.stockResult ? hint(settings.stockResult) : ''));
  const workOffset = setupSection('origin','Work offset & origin',`${settings.wcs || 'G54'} · ${originSummary}`,
    setting('wcs','Work offset',settings.wcs || 'G54',{ options:wcs }) +
    ['x','y','z'].map((axis) => {
      const values = axis === 'z' ? choices(['stockTop','Stock top'],['partTop','Part top'],['bottom','Bottom']) :
        choices(['min',`Min ${axis.toUpperCase()}`],['center','Center'],['max',`Max ${axis.toUpperCase()}`]);
      return field(`origin-${axis}`,`Origin ${axis.toUpperCase()}`,origin[axis] || (axis === 'z' ? 'stockTop' : 'center'),{
        options:values, bind:`origin:${axis}`, disabled:Boolean(origin.custom),
      });
    }).join('') +
    check('custom-origin','Custom origin', Boolean(origin.custom),'custom-origin') +
    (origin.custom ? ['X','Y','Z'].map((axis, i) => field(`custom-origin-${i}`,`Custom origin ${axis}`,origin.custom[i],{type:'number',unit:'mm',bind:`custom-origin:${i}`})).join('') : '') +
    hint('Origin referenced to stock unless Part top is selected.') +
    job.setups.map((setup,i) => `<fieldset class="setup-work-offset"><legend>Setup ${i+1} · ${h(setup.name)}</legend>
      ${field(`setup-offset-${setup.id}`,`Setup ${i+1} work offset`,setup.workOffsetOverride || '',{
        options:[['',`Automatic (${setup.wcs || settings.wcs || 'G54'})`],...wcs],
        bind:`setup-offset:${setup.id}`,disabled:s.planning,
      })}
      ${setup.frame ? hint(`Origin in STEP (mm) · ${setup.frame.originModel.map(mm).join(', ')}`) : ''}
      ${setup.touchOff ? `<p class="setup-touch-off">${h(setup.touchOff)}</p>` : ''}
    </fieldset>`).join(''));
  const coolant = setupSection('coolant','Coolant',
    coolantStatus?.source === 'auto' ? `Automatic · ${coolantName(coolantStatus.value)}` : coolantName(settings.coolant ?? 'auto'),
    setting('coolant','Coolant',settings.coolant ?? 'auto',{options:coolantModes}) +
    (coolantStatus?.source === 'auto'
      ? hint(coolantStatus.reason)
      : hint('Coolant applies to all operations using the job setting.')));
  const preferences = setupSection('prefs','Machining preferences',
    `${titleCase(prefs.pocketRoughing || 'zig-zag')} roughing · ${prefs.maxEngagementPct ?? 50}% engagement${prefs.keepOperationOrder ? ' · User order' : ''}`,
    setting('prefs.pocketRoughing','Pocket roughing',prefs.pocketRoughing ?? '',{options:choices(['','Automatic (Zig-zag)'],['adaptive','Adaptive'],['offset','Offset'],['zigzag','Zig-zag'])}) +
    number('prefs.maxEngagementPct','Max engagement',prefs.maxEngagementPct ?? 50,'%') +
    number('prefs.finishAllowance.walls','Finish allowance on walls',allowance.walls,'mm') +
    number('prefs.finishAllowance.floors','Finish allowance on floors',allowance.floors,'mm') +
    setting('prefs.cutDirection','Cut direction',prefs.cutDirection ?? 'climb',{options:directions}) +
    settingCheck('prefs.keepOperationOrder','Keep operation order',prefs.keepOperationOrder) +
    (!prefs.keepOperationOrder ? hint('The planner groups compatible passes by cutter.') : '') +
    settingCheck('prefs.autoChamfer','Suggest deburr chamfers on all edges',prefs.autoChamfer) +
    settingCheck('prefs.plasticFinish','Finish passes for plastics: single full-depth, no spring pass',prefs.plasticFinish));
  const fixturesPanel = setupSection('fixtures','Fixtures & keep-out',fixtureSummary,
    setting('workholding','Workholding',workholding,{options:workholdingOptions}) +
    (settings.underPartSupported || settings.underPart ? setting('underPart','Support beneath part',settings.underPart ?? '',{
      options:choices(['','Automatic'],['spoilboard','Spoilboard'],['parallels','Parallels'],['air','Air']),
    }) : '') +
    (showVise ? field('vise-grip','Vise grip depth',vise.gripDepth,{type:'number',unit:'mm',bind:'vise:gripDepth'}) +
    field('vise-width','Vise jaws',vise.jawWidth,{type:'number',unit:'mm',bind:'vise:jawWidth'}) +
    field('vise-axis','Vise jaw axis',vise.axis || 'X',{options:choices('X','Y'),bind:'vise:axis'}) +
    field('vise-thickness','Jaw thickness',vise.jawThickness ?? 15,{type:'number',unit:'mm',bind:'vise:jawThickness'}) +
    (viseLimit != null ? note(`Lowest allowed cut on sides: Z ${fmt(mm(viseLimit), ' mm')}.`)
      : vise.gripDepth == null ? '' : note(`Lowest allowed cut on sides: Z ${fmt(mm(vise.gripDepth-size[2]), ' mm')} relative to stock top.`)) : '') +
    (items.length ? `<div class="table-scroll"><table class="t"><thead><tr>${['Name','Ctr X','Ctr Y','Size X','Size Y','Height','Delete'].map((cell) => `<th scope="col">${cell}</th>`).join('')}</tr></thead>
    <tbody>${items.map((item) => fixtureInputs(item,allOps(job),job.file.bounds)).join('')}</tbody></table></div>` : '') +
    `<p class="actions">${button('+ Clamp','clamp',{disabled:s.addingFixture})}
      ${button('+ Keep-out box','keepout',{disabled:s.addingFixture})} ${button('+ Keep-out at part corner…','corner',{disabled:s.addingFixture})}
      ${button(s.drawing ? 'Cancel drawing' : 'Draw in view','draw',{disabled:s.addingFixture && !s.drawing})}</p>` +
    hint('Coordinates use the job origin and part axes. Type dimensions in the table or draw in Top view.'));
  const toolsPanel = setupSection('tools','Carousel tools',restrict ? `Carousel · ${selectedCount} of ${s.tools.length} tools` : `Full library · ${s.tools.length} tools`,
    settingCheck('tools.restrict','Use only checked tools (machine carousel)',restrict) +
    field('tool-search','Search tools',s.toolSearch,{bind:'ui:toolSearch'}) +
    `<div class="actions tool-selection"><span>${selectedCount} of ${s.tools.length} selected</span>
      ${button('Select none','select-tools',{value:'none'})} ${button('Select all','select-tools',{value:'all'})}</div>
    <div class="tool-list">${s.tools.filter((tool) => `${toolName(tool)} ${tool.id}`.toLowerCase().includes(s.toolSearch.toLowerCase())).map((tool) =>
      check(`allowed-${tool.id}`,toolName(tool),toolAllowed(tool,allowed),`allow-tool:${tool.id}`)).join('') || hint('No matching tools.')}</div>` +
    number('tools.maxStickout','Max stickout',tools.maxStickout,'mm') +
    (noTools.length ? `<div class="note warn">${tag('No tool','warn')} ${h(noTools.map((op) => `Op ${op.n}`).join(', '))} ${link('Show ops','op',{value:noTools[0].id})}</div>` : '') +
    link('Tool library…','tools'));
  const sections = [material,machines,stockPanel,workOffset,fixturesPanel,toolsPanel,coolant,preferences];
  const expanded = s.setupSections.size === sections.length;
  return `<header class="phead setup-heading"><h2>Job setup</h2><span class="spacer"></span>
    ${button(expanded ? 'Collapse all' : 'Expand all','setup-sections',{value:expanded ? 'collapse' : 'expand',style:'text-action'})}
    ${button('Close','close-setup',{name:'Close job setup'})}</header>
    <div class="pbody setup-sheet">${sections.join('')}</div>`;
}

const cutterTypes = choices(
  ['end_mill','Flat end mill'],['bull_mill','Corner-radius end mill'],['ball_mill','Ball end mill'],
  ['face_mill','Face mill'],['chamfer_mill','Chamfer mill'],['drill','Drill'],
  ['spot_drill','Spot drill'],['tap','Tap'],['thread_mill','Thread mill'],
);

const toolMeasure = (tool,key,label,{unit = 'mm',min = 0.000001,required = true} = {}) =>
  field(key,label,String(tool[key] ?? ''),{type:'number',unit,min,extra:required ? 'required' : ''});

export function toolTypeFields(tool) {
  const angle = (key) => toolMeasure(tool,key,'Included angle',{unit:'°'});
  switch (tool.type) {
    case 'bull_mill': return toolMeasure(tool,'corner_radius','Corner radius');
    case 'ball_mill': return hint('Ball radius is half the cutter diameter.');
    case 'chamfer_mill': return angle('angle') + toolMeasure(tool,'tip_diameter','Tip diameter',{min:0});
    case 'drill': case 'spot_drill': return angle('point_angle');
    case 'tap': return toolMeasure(tool,'pitch_mm','Thread pitch');
    case 'thread_mill': return toolMeasure(tool,'neck_diameter','Neck diameter') + toolMeasure(tool,'neck_length','Neck length');
    default: return toolMeasure(tool,'corner_radius','Corner radius',{min:0,required:false});
  }
}

export function toolChanger(s) {
  const machine = s.job.settings.machine;
  const profile = s.machines.find(({id}) => id === machine?.profileId);
  return {capacity:machine?.toolSlots ?? profile?.toolSlots, manual:machine?.toolSlots == null && profile?.toolChanger === 'manual'};
}

export function pocketWarning(number, {capacity,manual}) {
  return !manual && capacity > 0 && Number(number) > capacity ? `Outside the ${capacity}-pocket changer.` : '';
}

export function pocketOccupant(number, id, tools) {
  return tools.find((tool) => tool.number === Number(number) && tool.id !== id);
}

export function pocketSwap(occupant, canSwap, selected) {
  if (!occupant) return '';
  if (!canSwap) return hint(`T${occupant.number} belongs to ${occupant.name}.`);
  return `<label class="check"><input type="checkbox" name="swapWith" value="${h(occupant.id)}"${selected === occupant.id ? ' checked' : ''}>
    <span>Swap numbers with ${h(occupant.name)} (T${h(occupant.number)})</span></label>`;
}

function changerCapacity({capacity,manual}) {
  if (manual) return hint('Manual tool change · one tool loaded at a time');
  return capacity > 0 ? hint(`Tool changer capacity · ${capacity} pockets`) : '';
}

export function toolEditor(tool, changer, occupant, canSwap) {
  const warning = pocketWarning(tool.number,changer);
  return changerCapacity(changer) +
    field('number',changer.manual ? 'Tool number' : 'Pocket / T number',tool.number,{
      type:'number',min:1,max:4294967295,bind:'tool-number',extra:'aria-describedby="pocket-warning"',
    }) + `<p class="pocket-warning" id="pocket-warning" role="status"${warning ? '' : ' hidden'}>${h(warning)}</p>
    <div id="pocket-swap">${pocketSwap(occupant,canSwap,tool.swapWith)}</div>` +
    field('name','Tool name',tool.name,{extra:'required maxlength="200"'}) +
    field('type','Cutter type',tool.type,{options:cutterTypes,bind:'tool-type'}) +
    toolMeasure(tool,'diameter','Diameter') +
    field('flutes','Flutes',tool.flutes,{type:'number',min:1,max:1000,extra:'required'}) +
    toolMeasure(tool,'flute_length','Flute length') +
    toolMeasure(tool,'overall_length','Overall length') +
    `<div id="tool-type-fields">${toolTypeFields(tool)}</div>` +
    toolMeasure(tool,'shank_diameter','Shank diameter',{required:false}) +
    toolMeasure(tool,'stickout','Stickout') +
    `<fieldset><legend>Holder envelope</legend>
      ${toolMeasure(tool,'holder_diameter','Holder diameter')}
      ${toolMeasure(tool,'holder_length','Holder length')}</fieldset>`;
}

export function toolLibraryDialog(tools, changer) {
  return `${changerCapacity(changer)}<div class="actions">${button('Add tool…','add-tool',{style:'primary'})}</div>
    <div class="table-scroll"><table class="t"><thead><tr><th scope="col">Tool</th>
    <th scope="col">${changer.manual ? 'T number' : 'Pocket'}</th>
    <th scope="col">Diameter</th><th scope="col">Flute length</th><th scope="col">Actions</th></tr></thead>
    <tbody>${tools.map((tool) => {
      const warning = pocketWarning(tool.number,changer);
      return `<tr>
      <th scope="row">${h(tool.name)}</th><td>T${h(tool.number)}${warning ? `<br><small class="pocket-warning" title="${h(warning)}">Outside changer</small>` : ''}</td>
      <td>${h(fmt(tool.diameter,' mm'))}</td>
      <td>${h(fmt(tool.fluteLength,' mm'))}</td><td><div class="actions">
      ${button('Edit','edit-tool',{value:tool.id,name:`Edit ${tool.name}`})}
      ${warning ? button('Renumber','renumber-tool',{value:tool.id,name:`Renumber ${tool.name}`}) : ''}
      ${button('Duplicate','duplicate-tool',{value:tool.id,name:`Duplicate ${tool.name}`})}</div></td></tr>`;
    }).join('')}</tbody></table></div>`;
}

export function keepoutDialog() {
  return field('corner','Part corner','min-min',{ options:choices(['min-min','−X−Y'],['max-min','+X−Y'],['min-max','−X+Y'],['max-max','+X+Y']) }) +
    field('corner-x','Size X',20,{type:'number',unit:'mm',min:.01,extra:'required'}) +
    field('corner-y','Size Y',20,{type:'number',unit:'mm',min:.01,extra:'required'}) +
    field('corner-depth-mode','Depth','all',{options:choices(['all','All'],['value','Value']),bind:'corner-depth'}) +
    `<div id="corner-depth-fields" hidden>${field('corner-depth','Depth from part top',5,{type:'number',unit:'mm',min:.01})}</div>`;
}
