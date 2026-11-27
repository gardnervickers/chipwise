import { activeOp, allOps, button, check, choices, coolantModes, directions, featureTargets, field, filters, finishAllowances, fmt, h, hint, link, nameFor, note, opState, operationTool, section, tag, targetFilters, titleCase, toolAllowed, toolName } from './ui.js';

export const operationGroups = {
  '2D': choices(['facing','Facing'],['adaptive','Adaptive pocket'],['pocket','Pocket'],['rest','Rest pocket'],['contour','Contour'],
    ['slot','Slot'],['chamfer','Chamfer/deburr'],['flatFinish','Flat finish'],['wallFinish','Wall finish']),
  Holes: choices(['spot','Spot drill'],['drill','Drill'],['peck','Peck drill'],['tap','Tap'],['threadMill','Thread mill'],['bore','Bore/Helical'],['counterbore','Counterbore']),
  '3D': choices(['rough3d','3D rough'],['restRough','Rest rough'],['parallel','Parallel'],['waterline','Waterline'],['scallop','Scallop'],['pencil','Pencil']),
};
const options = (...values) => choices(...values.map((value) => [value,titleCase(value)]));
const num = (key, label, unit, defaultValue) => [key,label,{ type:'number', unit },defaultValue];
const select = (key, label, options, defaultValue = options[0][0]) => [key,label,{ options },defaultValue];
const direction = select('cutDirection','Cut direction',directions);
const pattern = select('pattern','Pattern',choices(['parallel','Parallel'],['zigzag','Zig-zag'],['offset','Offset']));
const linking = select('linking','Linking',choices(['oneWay','One-way'],['zigzag','Zig-zag']));
const passAngle = num('passAngle','Pass angle','°');
const stepover = num('stepover','Stepover','mm');
const stepoverPct = num('stepoverPct','Stepover %','%');
const stepdown = num('stepdown','Stepdown','mm');
const walls = num('leaveWalls','Leave on walls','mm');
const floors = num('leaveFloors','Leave on floors','mm');
const engagement = num('radialEngagementPct','Radial engagement','%');
const ra = num('ra','Surface finish Ra','µm');
const lead = num('lead','Lead in/out','mm');
const entry = select('entry','Entry',options('helix','ramp','plunge'));
const pocket = [select('strategy','Strategy',choices(['adaptive','Adaptive'],['offset','Offset pocket'],['zigzag','Zig-zag pocket'],['rest','Rest machining'])),
  engagement,stepdown,direction,walls,floors,entry,['restFrom','Rest from',{}]];
const rough = [select('strategy','Strategy',options('adaptive','offset','zigzag','rest')),engagement,stepdown,stepover,direction,walls,floors];
const finish3d = [select('finishStrategy','Finish strategy',options('parallel','waterline','scallop')),
  stepover,stepdown,num('floorZ','Finish depth limit Z','mm'),ra,num('slopeMin','Slope limits minimum','°'),num('slopeMax','Slope limits maximum','°'),direction];
const drill = [select('cycle','Cycle',choices(['G81','G81'],['G83','G83 peck'],['G73','G73 chipbreak'],['G82','G82 dwell'])),
  num('peck','Peck','mm'),num('dwell','Dwell','s',0),num('depth','Depth','mm'),num('breakthrough','Breakthrough','mm'),num('retractR','Retract R','mm'),
  num('holeEntryZ','Hole entry Z','mm'),num('boreEntryZ','Bore entry Z','mm'),num('modelBoreEndZ','Modeled bore end Z','mm'),
  num('modelBoreDepth','Modeled bore depth','mm'),num('drillTipZ','Drill tip Z','mm'),num('drillDepth','Drill tip travel','mm'),num('fullDiameterDepth','Full-diameter depth','mm')];
const tapModes = choices(['rigid','Rigid tapping (G33.1)'],['floating','Floating holder (G84)'],['threadMill','Thread mill'],['manual','Manual']);
const threads = [['thread','Thread',{}],select('tapMode','Mode',tapModes),num('pitch','Thread pitch','mm'),num('depth','Depth','mm')];
const bore = [num('depth','Depth','mm'),stepdown,stepover];

const strategies = {
  facing:[stepoverPct,stepover,stepdown,num('totalDepth','Total depth','mm'),pattern,passAngle,linking,direction],
  adaptive:pocket, pocket, rest:pocket, slot:pocket,
  rough3d:rough, restRough:rough,
  contour:[select('side','Side',options('outside','inside','on')),direction,stepdown,num('finishPasses','Finish passes','passes',1),
    select('finishStepdownMode','Finish stepdown',choices(['full','Full depth'],['value','Value'])),num('finishStepdown','Finish stepdown value','mm'),
    num('springPasses','Spring passes','passes',0),num('leave','Leave','mm'),ra,lead],
  wallFinish:[direction,stepdown,ra],
  flatFinish:[ra,stepover,pattern,passAngle,linking,direction,num('leave','Stock to leave','mm'),
    num('passes','Passes','passes',1),num('springPasses','Spring passes','passes',0)],
  parallel:finish3d, waterline:finish3d, scallop:finish3d, pencil:finish3d, finish3d,
  drill, peck:drill, spot:drill, tap:threads, threadMill:threads, bore, counterbore:bore,
  chamfer:[num('chamferWidth','Chamfer width','mm'),num('angle','Angle','°'),num('tipOffset','Tool tip offset','mm'),direction],
};
const aliases = {
  face:'facing', 'flat-finish':'flatFinish', flat_finish:'flatFinish', finish:'flatFinish',
  roughing:'rough3d', '3d-rough':'rough3d', rough_3d:'rough3d', 'rest-rough':'restRough', rest_rough:'restRough',
  parallel_finish:'parallel', waterline_finish:'waterline', scallop_finish:'scallop',
  wall_finish:'wallFinish', outside_profile:'contour', edge_chamfer:'chamfer', holes:'drill',
  'thread-mill':'threadMill', thread_mill:'threadMill', 'peck-drill':'peck', deburr:'chamfer',
};
const knownFields = [...new Map(Object.values(strategies).flat().map((definition) => [definition[0],definition])).values()];
const common = [
  num('rpm','Spindle','rpm'),num('feed','Feed','mm/min'),num('plunge','Plunge / ramp','mm/min'),
  num('stickout','Stickout','mm'),num('clearance','Clearance Z','mm'),num('retract','Retract Z','mm'),lead,
  select('coolant','Coolant',choices(['job','Job setting'],...coolantModes)),
];

function operationKind(s, kind) {
  return s.operationKinds?.find((entry) => entry.id === kind);
}

function parameter(op, [key,label,attrs = {}, fallback], editable = true) {
  const p = op.params?.[key];
  if (!editable && p?.value == null) return '';
  let value = p?.value ?? fallback;
  if (key === 'finishStrategy' && editable && p?.source !== 'override') value = '';
  if (['tapMode','mode'].includes(key) && value === 'floating_holder') value = 'floating';
  if (key === 'linking' && value === 'one-way') value = 'oneWay';
  const source = p?.source;
  const presetField = ['cycle','dwell','finishPasses','finishStepdownMode','finishStepdown','passes'].includes(key) ||
    key === 'springPasses' && op.kind !== 'threadMill';
  const readOnly = !editable || attrs.disabled || ['coolant','stickout','totalDepth'].includes(key) || source === 'job' && presetField;
  return field(`param-${key}`,label,value,{
    ...attrs, disabled:readOnly, unit:attrs.unit || p?.unit, bind:readOnly ? undefined : `param:${op.id}:${key}`,
    source, invalid:p?.valid === false,
  }) + (p?.reason ? hint(p.reason) : '') +
    (p?.explanations || []).filter(({text}) => text).slice(0,1).map(({text}) => hint(text)).join('') +
    (source === 'override' ? `<div class="hint">${p.calc == null ? '' : `Calculated: ${h(p.calc)} ${h(attrs.unit || p.unit)} · `}${link('Reset to calculated','reset-param',{value:key,name:`Reset ${label} to calculated`})}</div>` : '') +
    (p?.valid === false ? `<p class="note bad">${h(p.message || 'The server marked this value invalid.')}
      ${p.suggested == null ? '' : link(`Use ${p.suggested} (calculated)`,'fix-param',{value:key})}</p>` : '');
}

const hasTargets = (targets) => targets?.filter || ['faces','edges','features'].some((type) => targets?.[type]?.length);

function tabs(op) {
  const enabled = Boolean(op.params?.holdingTabs?.value);
  const placement = op.params?.tabPlacement?.value || 'auto';
  const positions = op.params?.tabPositions?.value || [];
  return `<fieldset><legend>Tabs</legend>${check('holding-tabs','Holding tabs',enabled,`param:${op.id}:holdingTabs`)}
    ${enabled ? [
      placement === 'auto' ? parameter(op,num('tabCount','Count','tabs',4)) : field('param-tabCount','Count',positions.length,{type:'number',unit:'tabs',disabled:true}),
      ...[num('tabWidth','Width','mm',3),num('tabHeight','Height','mm',1),
        select('tabPlacement','Placement',choices(['auto','Auto evenly'],['pick','Pick in view'],['typed','Typed positions table'],...(placement === 'positions' ? [['positions','Explicit positions']] : []))),
      ].map((def) => parameter(op,def)),
    ].join('') : ''}
    ${enabled && placement !== 'auto' ? `<table class="t"><thead><tr><th>Tab</th><th>X (mm)</th><th>Y (mm)</th><th>Delete</th></tr></thead><tbody>
      ${positions.map((xy, i) => `<tr><th>${i+1}</th>${['X','Y'].map((axis,j) =>
        `<td><input type="number" step="any" id="tab-${i}-${j}" aria-label="Tab ${i+1} ${axis} (mm)" value="${h(xy[j])}" data-bind="tab:${i}:${j}"></td>`).join('')}
        <td>${button('Delete','tab-delete',{name:`Delete tab ${i+1}`,value:i})}</td></tr>`).join('')}
      </tbody></table><p>${button('+ Typed position','tab-add')}</p>${placement === 'pick' ? hint('Click a location on the part, or type a position above.') : ''}` : ''}
    </fieldset>`;
}

function regions(s, op) {
  if (!op.regions?.length) return '';
  const value = (number, unit) => h(fmt(number,unit));
  return section('Machining regions',`<div class="table-scroll"><table class="t"><thead><tr>${['Region','Tool','Spindle','Feed','Plunge','Status'].map((title) => `<th scope="col">${title}</th>`).join('')}</tr></thead>
    <tbody>${op.regions.map((region) => `<tr><th scope="row">${h(region.name)}</th><td>${h(operationTool(s,region))}</td>
      <td>${value(region.rpm,' rpm')}</td><td>${value(region.feed,' mm/min')}</td><td>${value(region.plunge,' mm/min')}</td>
      <td>${h(titleCase(region.status))}${region.reason ? `<br>${h(region.reason)}` : ''}</td></tr>`).join('')}</tbody></table></div>`);
}

export function opPanel(s) {
  const op = activeOp(s);
  if (!op) return `<header class="phead"><h2>Operations</h2></header><div class="sect">${note('Select an operation to inspect its geometry, tool and parameters.')}
    <p>${button('+ Add operation…','add-op')} ${button('Choose geometry…','choose-targets')}</p></div>`;
  const [status, color] = opState(op,s.planning);
  const kind = aliases[op.kind] || op.kind;
  const catalog = operationKind(s,kind);
  const canEdit = (key) => catalog ? catalog.editableParams?.includes(key) : kind !== 'tap' || !['feed','plunge'].includes(key);
  const param = (definition) => parameter(op,definition,canEdit(definition[0]));
  const strategy = (strategies[kind] || knownFields.filter(([key]) => op.params?.[key])).map((definition) => {
    if (definition[0] === 'tapMode' && !op.params?.tapMode && op.params?.mode) return select('mode','Mode',tapModes);
    if (definition[0] === 'finishStrategy') {
      const effective = op.params?.finishStrategy?.value ?? kind;
      const automatic = effective ? `Automatic (${titleCase(effective)})` : 'Automatic';
      return select('finishStrategy','Finish strategy',[['',automatic],...options(...(catalog?.finishStrategies || ['parallel','waterline','scallop']))]);
    }
    if (definition[0] === 'strategy' && catalog?.strategies?.length) {
      const choices = catalog.strategies.filter(({value}) => value !== 'raster').map(({value,label}) => [value,label]);
      return select('strategy','Strategy',choices);
    }
    return definition;
  });
  const existing = new Set([...common,...strategy].map(([key]) => key));
  const extra = Object.entries(op.params || {}).filter(([key,p]) =>
    !existing.has(key) && !['holdingTabs','tabCount','tabWidth','tabHeight','tabPlacement','tabPositions','containment','material','tool','wcs','rigidTap'].includes(key) &&
    ['string','number','boolean'].includes(typeof p?.value));
  const source = `${nameFor(s.materials,s.job.settings.material)} · ${nameFor(s.machines,s.job.settings.machine?.profileId)}`;
  const toolSettings = s.job.settings.tools || {};
  const allowed = (tool) => !toolSettings.restrict || toolAllowed(tool,toolSettings.allowed);
  const toolOptions = s.tools.map((tool) => {
    const reason = op.toolReasons?.[tool.id] || (!allowed(tool) ? 'Outside carousel' : kind === 'chamfer' && tool.kind && !/chamfer|spot/i.test(tool.kind) ? 'Needs a chamfer mill or spot drill' : '');
    return [tool.id,toolName(tool) + (reason ? ` — ${reason}` : ''), Boolean(reason)];
  });
  const readouts = op.readouts || {};
  const power = s.job.settings.machine?.powerKw ?? s.machines.find((m) => m.id === s.job.settings.machine?.profileId)?.powerKw;
  const pct = readouts.powerPct;
  const selectedFilters = targetFilters(op.targets?.filter);
  const geometry = hasTargets(op.targets)
    ? Object.entries(op.targets).map(([key,values]) => {
      if (key === 'filter') return `<div><span class="muted">Filter</span> ${h(selectedFilters.map((id) => filters.find(([key]) => key === id)?.[1] || id).join(' · '))}</div>`;
      if (!values.length) return '';
      const list = h(values.join(' · '));
      return values.length > 4
        ? `<details><summary>${values.length} ${h(key)}</summary><p>${list}</p></details>`
        : `<div><span class="muted">${h(titleCase(key))}</span> ${list}</div>`;
    }).join('')
    : hint('Nothing selected.');
  const limit = op.params?.containment?.value;
  const allowance = finishAllowances(s.job.settings.prefs?.finishAllowance);
  return `<header class="phead"><span class="sub mono">Op ${h(op.n)}</span><label for="op-name">Operation name</label>
    <input type="text" id="op-name" data-bind="op:${h(op.id)}:name" value="${h(op.name)}" aria-label="Operation name" style="flex:1;width:0"> ${tag(status,color)}</header>
    <div class="pbody">
      ${op.skippedFeatures?.length ? `<div class="sect">${op.skippedFeatures.map(({feature,reason}) =>
        note(feature ? `${feature} · ${reason}` : reason,'warn')).join('')}</div>` : ''}
      ${op.reason && color === 'bad' ? `<div class="sect">${note(op.reason,'bad')}${link('Review tools','settings',{value:'tools'})}</div>` : ''}
      ${s.opMessage?.id === op.id ? `<div class="sect"><div class="note info">${h(s.opMessage.text)} ${link('Move up','move-op',{value:'-1'})} ${link('Move down','move-op',{value:'1'})}</div></div>` : ''}
      ${section('What it machines',`<div class="actions">${geometry}<span class="spacer"></span>
        ${button('Edit…','edit-targets',{name:'Edit what it machines'})}</div>
        ${!hasTargets(op.targets) ? `<p class="actions">${button('Pick in view','pick-in-view')}${button('Choose from list…','edit-targets')}</p>` : ''}
        <p><span class="muted">Avoid</span> · Job fixtures + keep-outs (${s.job.fixtures?.items?.length || 0}) ${tag('Job','info')}</p>
        <p class="actions"><span class="muted">Limit to region</span> ${h(limit ? Object.values(limit).join(', ') : 'Whole part')} <span class="spacer"></span>
        ${button(limit ? 'Edit region…' : 'Add…','containment',{name:'Edit containment region'})}${limit ? button('Clear region','clear-containment') : ''}</p>`)}
      ${section('Tool',field('op-tool','Tool',op.toolId,{options:toolOptions,bind:`op:${op.id}:toolId`,disabled:catalog && !canEdit('toolId'),
        source:op.toolSource || (op.edited ? undefined : 'auto')}) +
        param(common[3]))}
      ${regions(s,op)}
      ${section(kind === 'flatFinish' || kind === 'wallFinish' ? 'Finish' : 'Strategy',
        (kind === 'chamfer' ? `<fieldset><legend>Edges</legend>
          ${filters.slice(1).reverse().map(([filter,label]) => {
            const count = s.features.filter((feature) => matchesFilter(feature,filter)).length;
            return check(`chamfer-${filter}`,`${filter === 'allOuterTopEdges' ? 'All top outer profile edges' : label} (${count})`,selectedFilters.includes(filter) || (count > 0 && s.features.filter((f) => matchesFilter(f,filter)).every((f) => op.targets?.edges?.includes(f.id))),`chamfer:${filter}`);
          }).join('')}${button('Selected edges…','edit-targets')} </fieldset>` : '') +
        strategy.filter(([key]) => key !== 'finishStepdown' || op.params?.finishStepdownMode?.value === 'value').map(param).join('') +
        extra.map(([key, p]) => typeof p.value === 'boolean' && canEdit(key) ? check(`param-${key}`,titleCase(key),p.value,`param:${op.id}:${key}`) :
          param([key,titleCase(key),{type:typeof p.value === 'number' ? 'number' : 'text'}])).join('') +
        (['flatFinish','facing'].includes(kind) && ['oneWay','one-way'].includes(op.params?.linking?.value)
          ? hint(op.params?.passAngle?.value === 0 ? 'Every pass runs in +X, with retracts between passes.' : 'Every pass runs in the same direction, with retracts between passes.') : '') +
        (['flatFinish','wallFinish'].includes(kind) ? `<div class="note">Job finish allowance ${h(fmt(kind === 'wallFinish' ? allowance.walls : allowance.floors,' mm'))}. ${link('Change roughing allowance…','settings',{value:'prefs'})}</div>` : '') +
        (kind === 'contour' ? tabs(op) : ''))}
      ${section('Feeds & speeds',`<p class="muted">${h(source)}</p>` + common.slice(0,3).map(param).join('') +
        `<div class="calcrow"><div>Chip load<b>${h(fmt(readouts.chipLoad,' mm'))}</b></div>
        <div>Surface speed<b>${h(fmt(readouts.surfaceSpeed,' m/min'))}</b></div>
        <div>MRR<b>${h(fmt(readouts.mrr,' cm³/min'))}</b></div></div>` +
        (readouts.powerKw == null ? '' : `<p>Spindle power · ${h(readouts.powerKw)} / ${h(fmt(power))} kW ${pct == null ? '' : `(${h(pct)}% · ${pct > 100 ? 'Limit' : 'OK'})`}</p>
          ${pct == null ? '' : `<meter min="0" max="100" value="${Math.min(100,Number(pct))}" aria-label="Spindle power usage"></meter>`}`),
        { extra:link('Reset all to calculated','reset-op') })}
      ${section('Heights & linking',common.slice(4).filter(([key]) => key !== 'lead' || kind !== 'contour').map(param).join('') +
        hint('Auto clearance is above the highest fixture.'))}
    </div>`;
}

export function matchesFilter(feature, filter) {
  const tags = feature.tags || [];
  return (filter === 'allTopFaces' && feature.kind === 'face' && tags.includes('top')) ||
    (filter === 'allHoleEdges' && feature.kind === 'edge' && tags.includes('hole-edge')) ||
    (filter === 'allOuterTopEdges' && feature.kind === 'edge' && tags.includes('outer') && tags.includes('top'));
}

export function featuresPanel(s, draft, filter, query) {
  const list = s.features.filter((feature) => {
    const category = featureTargets(feature);
    return (!filter || (filter === 'holes' ? feature.kind === 'hole' : filter === 'faces' || filter === 'edges' || filter === 'features' ? category === filter : matchesFilter(feature,filter))) &&
      `${feature.id} ${feature.kind} ${feature.dia ?? ''} ${feature.name || ''} ${feature.tags?.join(' ') || ''}`.toLowerCase().includes(query.toLowerCase());
  });
  const count = Object.values(draft).flat().length;
  return field('target-filter','Show geometry',filter,{options:choices(['','All geometry'],['faces','Faces'],['edges','Edges'],['features','Features'],...filters,['holes','All holes']),bind:'target-filter'}) +
    field('target-search','Find by ID, size, or hole diameter',query,{bind:'target-search'}) +
    `<p class="actions">${button('Select all shown','all-targets')}${button('Clear checked','clear-targets')} <span>${count} selected</span></p>
    <div class="target-list">${list.map((feature) => check(`geometry-${feature.id}`,
      [feature.id,feature.name || titleCase(feature.kind),feature.z == null ? '' : `Z ${feature.z} mm`,feature.size ? `${[].concat(feature.size).join(' × ')} mm` : '',
        feature.dia ? `Ø${feature.dia} mm` : ''].filter(Boolean).join(' · '), draft[featureTargets(feature)]?.includes(feature.id),`target-row:${feature.id}`)).join('') || hint('No matching geometry.')}</div>`;
}

export function setupForOp(job, id) {
  return job?.setups.find((setup) => setup.ops.some((op) => op.id === id));
}

export function fillAddDialog(s, setup) {
  const selected = Object.entries(s.selected).map(([key, ids]) => `${ids.length} ${key}`).join(' · ');
  return field('operation-setup','Setup',setup,{options:s.job.setups.map(({id,name}) => [id,name]),bind:'dialog-setup'}) +
    hint(selected ? `Targets: ${selected}` : 'Choose targets in the inspector after adding the operation.') +
    Object.entries(operationGroups).map(([group,entries]) => `<fieldset><legend>${h(group)}</legend><div class="actions">
      ${entries.map(([kind,label]) => {
        const unavailable = s.operationKinds?.length && !operationKind(s,kind);
        return button(unavailable ? `${label} (unavailable)` : label,'new-op',{value:kind,disabled:unavailable});
      }).join('')}</div></fieldset>`).join('');
}

export function operationIds(s) {
  return allOps(s.job).map(({id}) => id);
}
