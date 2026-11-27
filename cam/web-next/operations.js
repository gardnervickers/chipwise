import { activeOp, allOps, button, check, choices, coolantModes, directions, featureTargets, field, filters, fmt, h, hint, link, nameFor, note, opState, section, tag, titleCase, toolAllowed, toolName } from './ui.js';

export const operationGroups = {
  '2D': choices(['facing','Facing'],['adaptive','Adaptive pocket'],['pocket','Pocket'],['rest','Rest pocket'],['contour','Contour'],
    ['slot','Slot'],['chamfer','Chamfer/deburr'],['flatFinish','Flat finish']),
  Holes: choices(['spot','Spot drill'],['drill','Drill'],['peck','Peck drill'],['tap','Tap'],['threadMill','Thread mill'],['bore','Bore/Helical']),
  '3D': choices(['rough3d','3D rough'],['restRough','Rest rough'],['parallel','Parallel'],['waterline','Waterline'],['scallop','Scallop'],['pencil','Pencil']),
};
const options = (...values) => choices(...values.map((value) => [value,titleCase(value)]));
const num = (key, label, unit, defaultValue) => [key,label,{ type:'number', unit },defaultValue];
const select = (key, label, options, defaultValue = options[0][0]) => [key,label,{ options },defaultValue];
const direction = select('cutDirection','Cut direction',directions);
const pattern = select('pattern','Pattern',options('parallel','offset','spiral'));
const linking = select('linking','Linking',choices(['oneWay','One-way'],['zigzag','Zig-zag']));
const passAngle = num('passAngle','Pass angle','°');
const stepover = num('stepover','Stepover','mm');
const stepoverPct = num('stepoverPct','Stepover %','%');
const stepdown = num('stepdown','Stepdown','mm');
const walls = num('leaveWalls','Leave on walls','mm');
const floors = num('leaveFloors','Leave on floors','mm');
const lead = num('lead','Lead in/out','mm');
const entry = select('entry','Entry',options('helix','ramp','plunge'));
const pocket = [select('strategy','Strategy',choices(['adaptive','Adaptive'],['offset','Offset pocket'],['zigzag','Zig-zag pocket'],['rest','Rest machining'])),
  num('radialEngagementPct','Radial engagement','%'), stepdown,direction,walls,floors,entry,['restFrom','Rest from',{}]];
const rough = [select('strategy','Strategy',options('adaptive','offset','zigzag','rest')),stepdown,stepover,walls,floors];
const finish3d = [select('pattern','Pattern',options('parallel','waterline','scallop','pencil','spiral','radial')),
  stepover,num('scallopHeight','Scallop height','mm'),num('ra','Ra target','µm'),passAngle,linking,num('slopeMin','Slope limits minimum','°'),
  num('slopeMax','Slope limits maximum','°'),direction];
const drill = [select('cycle','Cycle',choices(['G81','G81'],['G83','G83 peck'],['G73','G73 chipbreak'],['G82','G82 dwell'])),
  num('peck','Peck','mm'),num('dwell','Dwell','s',0),num('depth','Depth','mm'),num('breakthrough','Breakthrough','mm'),num('retractR','Retract R','mm')];
const threads = [['thread','Thread',{}],select('mode','Mode',choices(['rigid','Rigid G84'],['floating','Floating holder'],['threadMill','Thread mill'])),num('depth','Depth','mm')];

const strategies = {
  facing:[stepoverPct,stepdown,num('totalDepth','Total depth','mm'),select('pattern','Pattern',options('parallel','spiral')),passAngle,linking],
  adaptive:pocket, pocket, rest:pocket, slot:pocket,
  rough3d:rough, restRough:rough,
  contour:[select('side','Side',options('outside','inside','on')),direction,stepdown,num('finishPasses','Finish passes','passes',1),
    select('finishStepdownMode','Finish stepdown',choices(['full','Full depth'],['value','Value'])),num('finishStepdown','Finish stepdown value','mm'),
    num('springPasses','Spring passes','passes',0),num('leave','Leave','mm'),lead],
  flatFinish:[num('ra','Surface finish Ra','µm'),stepover,pattern,passAngle,linking,direction,num('leave','Stock to leave','mm'),
    num('passes','Passes','passes',1),num('springPasses','Spring passes','passes',0)],
  parallel:finish3d, waterline:finish3d, scallop:finish3d, pencil:finish3d, finish3d,
  drill, peck:drill, spot:drill, tap:threads, threadMill:threads, bore:threads,
  chamfer:[num('chamferWidth','Chamfer width','mm'),num('angle','Angle','°'),num('tipOffset','Tool tip offset','mm')],
};
const aliases = {
  face:'facing', 'flat-finish':'flatFinish', flat_finish:'flatFinish', finish:'flatFinish',
  '3d-rough':'rough3d', rough_3d:'rough3d', 'rest-rough':'restRough', rest_rough:'restRough',
  'thread-mill':'threadMill', thread_mill:'threadMill', counterbore:'bore', 'peck-drill':'peck', deburr:'chamfer',
};
const knownFields = [...new Map(Object.values(strategies).flat().map((definition) => [definition[0],definition])).values()];
const common = [
  num('rpm','Spindle','rpm'),num('feed','Feed','mm/min'),num('plunge','Plunge / ramp','mm/min'),
  num('stickout','Stickout','mm'),num('clearance','Clearance Z','mm'),num('retract','Retract Z','mm'),lead,
  select('coolant','Coolant',choices(['job','Job setting'],...coolantModes)),
];

function parameter(op, [key,label,attrs = {}, fallback]) {
  const p = op.params?.[key];
  const value = p?.value ?? fallback;
  const source = p?.source;
  const presetField = ['cycle','dwell','finishPasses','finishStepdownMode','finishStepdown','passes'].includes(key) ||
    key === 'springPasses' && op.kind !== 'threadMill';
  const readOnly = ['coolant','stickout','totalDepth'].includes(key) || source === 'job' && presetField;
  return field(`param-${key}`,label,value,{
    ...attrs, disabled:attrs.disabled || readOnly, unit:attrs.unit || p?.unit, bind:`param:${op.id}:${key}`, source, invalid:p?.valid === false,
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
      num('tabCount','Count','tabs',4),num('tabWidth','Width','mm',3),num('tabHeight','Height','mm',1),
      select('tabPlacement','Placement',choices(['auto','Auto evenly'],['pick','Pick in view'],['typed','Typed positions table'])),
    ].map((def) => parameter(op,def)).join('') : ''}
    ${enabled && placement !== 'auto' ? `<table class="t"><thead><tr><th>Tab</th><th>X (mm)</th><th>Y (mm)</th><th>Delete</th></tr></thead><tbody>
      ${positions.map((xy, i) => `<tr><th>${i+1}</th>${['X','Y'].map((axis,j) =>
        `<td><input type="number" step="any" id="tab-${i}-${j}" aria-label="Tab ${i+1} ${axis} (mm)" value="${h(xy[j])}" data-bind="tab:${i}:${j}"></td>`).join('')}
        <td>${button('Delete','tab-delete',{name:`Delete tab ${i+1}`,value:i})}</td></tr>`).join('')}
      </tbody></table><p>${button('+ Typed position','tab-add')}</p>${placement === 'pick' ? hint('Click a location on the part, or type a position above.') : ''}` : ''}
    </fieldset>`;
}

export function opPanel(s) {
  const op = activeOp(s);
  if (!op) return `<header class="phead"><h2>Operations</h2></header><div class="sect">${note('Select an operation to inspect its geometry, tool and parameters.')}
    <p>${button('+ Add operation…','add-op')} ${button('Choose geometry…','choose-targets')}</p></div>`;
  const [status, color] = opState(op,s.planning);
  const kind = aliases[op.kind] || op.kind;
  const strategy = strategies[kind] || knownFields.filter(([key]) => op.params?.[key]);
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
  const geometry = hasTargets(op.targets)
    ? Object.entries(op.targets).map(([key,values]) => {
      if (!Array.isArray(values)) return `<div><span class="muted">Filter</span> ${h(nameFor(filters.map(([id,name]) => ({id,name})),values))}</div>`;
      if (!values.length) return '';
      const list = h(values.join(' · '));
      return values.length > 4
        ? `<details><summary>${values.length} ${h(key)}</summary><p>${list}</p></details>`
        : `<div><span class="muted">${h(titleCase(key))}</span> ${list}</div>`;
    }).join('')
    : hint('Nothing selected.');
  const limit = op.params?.containment?.value;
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
      ${section('Tool',field('op-tool','Tool',op.toolId,{options:toolOptions,bind:`op:${op.id}:toolId`,
        source:op.toolSource || (op.edited ? undefined : 'auto')}) +
        parameter(op,common[3]))}
      ${section(kind === 'flatFinish' ? 'Finish' : 'Strategy',
        (kind === 'chamfer' ? `<fieldset><legend>Edges</legend>
          ${filters.slice(1).reverse().map(([filter,label]) => {
            const count = s.features.filter((feature) => matchesFilter(feature,filter)).length;
            return check(`chamfer-${filter}`,`${filter === 'allOuterTopEdges' ? 'All top outer profile edges' : label} (${count})`,op.targets?.filter === filter || (count > 0 && s.features.filter((f) => matchesFilter(f,filter)).every((f) => op.targets?.edges?.includes(f.id))),`chamfer:${filter}`);
          }).join('')}${button('Selected edges…','edit-targets')} </fieldset>` : '') +
        strategy.filter(([key]) => key !== 'finishStepdown' || op.params?.finishStepdownMode?.value === 'value').map((definition) => parameter(op,definition)).join('') +
        extra.map(([key, p]) => typeof p.value === 'boolean' ? check(`param-${key}`,titleCase(key),p.value,`param:${op.id}:${key}`) :
          parameter(op,[key,titleCase(key),{type:typeof p.value === 'number' ? 'number' : 'text'}])).join('') +
        (kind === 'flatFinish' || kind === 'facing' ? (op.params?.linking?.value === 'oneWay' ? hint('Every pass runs in the same direction, with retracts between passes.') : '') : '') +
        (kind === 'flatFinish' ? `<div class="note">Job finish allowance ${h(fmt(s.job.settings.prefs?.finishAllowance,' mm'))}. ${link('Change roughing allowance…','settings',{value:'prefs'})}</div>` : '') +
        (kind === 'contour' ? tabs(op) : ''))}
      ${section('Feeds & speeds',`<p class="muted">${h(source)}</p>` + common.slice(0,3).map((item) => parameter(op,item)).join('') +
        `<div class="calcrow"><div>Chip load<b>${h(fmt(readouts.chipLoad,' mm'))}</b></div>
        <div>Surface speed<b>${h(fmt(readouts.surfaceSpeed,' m/min'))}</b></div>
        <div>MRR<b>${h(fmt(readouts.mrr,' cm³/min'))}</b></div></div>` +
        (readouts.powerKw == null ? '' : `<p>Spindle power · ${h(readouts.powerKw)} / ${h(fmt(power))} kW ${pct == null ? '' : `(${h(pct)}% · ${pct > 100 ? 'Limit' : 'OK'})`}</p>
          ${pct == null ? '' : `<meter min="0" max="100" value="${Math.min(100,Number(pct))}" aria-label="Spindle power usage"></meter>`}`),
        { extra:link('Reset all to calculated','reset-op') })}
      ${section('Heights & linking',common.slice(4).filter(([key]) => key !== 'lead' || kind !== 'contour').map((item) => parameter(op,item)).join('') +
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
      ${entries.map(([kind,label]) => button(label,'new-op',{value:kind})).join('')}</div></fieldset>`).join('');
}

export function operationIds(s) {
  return allOps(s.job).map(({id}) => id);
}
