import { activeOp, allOps, blocksPosting, button, calculatedValue, check, choices, displayNumber, featureLabel, field, filters, fmt, h, hint, link, nameFor, note, opState, operationTool, problemList, quantity, refusalSetupPoint, section, selectionProblems, targetFilters, time, titleCase, toolAllowed, toolName } from './ui.js';

import { isDedicatedExtra, matchesVisibility, operationKind, strategyHooks } from './strategies/index.js';
import { axisPatch } from './axis-panel.js';
import { geometryControls, geometryDraft, geometryPatch, geometryRows, geometrySummary } from './geometry-panels.js';
import { wearControls, wearPatch, wearSummary } from './wear.js';
import { isTargetPanel, matchesFilter, targetControls, targetDraft, targetPatch, targetRow, targetSummary } from './target-panel.js';

export const operationGroups = {
  '2D': choices(['facing','Facing'],['adaptive','Adaptive pocket'],['pocket','Pocket'],['contour','Contour'],
    ['slot','Slot'],['chamfer','Chamfer/deburr'],['flatFinish','Flat finish'],['wallFinish','Wall finish']),
  Holes: choices(['spot','Spot drill'],['drill','Drill'],['peck','Peck drill'],['tap','Tap'],['threadMill','Thread mill'],['bore','Bore/Helical'],['counterbore','Counterbore']),
  '3D': choices(['rough3d','3D rough'],['restRough','Rest roughing'],['rest','Rest finishing'],['parallel','Parallel'],['waterline','Waterline'],['scallop','Scallop'],['pencil','Pencil']),
};

export function selectionRows(s, op) {
  const catalog = operationKind(s,op.kind);
  const kind = catalog?.id ?? op.kind;
  const rows = [targetRow(s,op,kind),...geometryRows(s,op,kind)];
  const compensation = catalog?.schema?.fields.find(({key,tier}) => key === 'compensation' && tier === 'panel');
  if (compensation) {
    const axis = rows.findIndex(({key}) => key === 'axis');
    rows.splice(axis < 0 ? rows.length : axis,0,{
      key:compensation.key,label:compensation.label,value:wearSummary(s,op),
      changed:op.params?.compensation?.value === 'wear',editable:compensation.editable,
    });
  }
  return rows;
}

export function startPanel(s, op, row, bounds) {
  const {key} = row;
  const targets = isTargetPanel(key);
  const draft = targets ? targetDraft(s,op,key) : key === 'compensation'
    ? {mode:op.params?.compensation?.value ?? 'computer'} : geometryDraft(s,op,key,bounds);
  const mode = draft.features?.length ? 'Features' : draft.edges?.length || operationKind(s,op.kind)?.id === 'chamfer' ||
    key === 'walls' && !draft.faces?.length ? 'Edges' : 'Faces';
  return {...row,opId:op.id,rev:s.job.rev,draft,initial:structuredClone(draft),mode,
    filter:mode.toLowerCase(),query:'',tangent:false,angle:5};
}

export function panelPatch(s, op, panel) {
  const {key,draft,initial} = panel;
  if (isTargetPanel(key)) return targetPatch(panel);
  if (key === 'axis') return axisPatch(s,op,panel);
  if (key === 'compensation') return initial.mode === draft.mode ? null : wearPatch(draft.mode);
  return geometryPatch(s,op,key,draft);
}

export function panelFooter(s, op, panel) {
  const {key,draft} = panel;
  const change = panelPatch(s,op,panel);
  const before = key === 'boundary' ? geometrySummary(s,op,key,panel.initial) : panel.value;
  let updated;
  if (isTargetPanel(key)) updated = change ? targetSummary(key,draft) : before;
  else if (key === 'compensation') updated = wearSummary(s,op,draft.mode);
  else updated = geometrySummary(s,op,key,draft);
  return `<p>${h(before)} → <strong>${h(updated)}</strong></p><div class="actions">
    ${button('Cancel','cancel-panel')}${button('Apply and plan','apply-panel',{style:'primary',disabled:!change || s.pending})}</div>`;
}

function focusedPanel(s, op, panel) {
  const {key,draft} = panel;
  const controls = isTargetPanel(key) ? targetControls(s,op,panel) : key === 'compensation'
    ? wearControls(s,op,draft.mode) : geometryControls(s,op,key,draft);
  return `<header class="op-heading">${link('‹ '+op.name,'cancel-panel')}<h2>${h(panel.label)}</h2></header>
    <div class="pbody op-inspector focused-panel">${controls}</div>
    <footer class="panel-footer">${panelFooter(s,op,panel)}</footer>`;
}

function rowMarkup(row, disabled) {
  const contents = `<span>${h(row.label)}</span><span class="row-value${row.changed ? ' changed' : ''}">${h(row.value)}</span>`;
  return row.editable ? `<button type="button" class="selection-row" data-action="open-panel" data-value="${h(row.key)}" ${disabled ? 'disabled' : ''}>
    ${contents}<span aria-hidden="true">›</span></button>` : `<div class="selection-row">${contents}</div>`;
}

// Why no toolpath can be generated for this kind of operation. Empty when one can.
export function noStrategy(s, op) {
  const entry = operationKind(s,op.kind);
  return !entry?.schema?.fields || entry.available === false ? entry?.reason || 'No strategy available yet.' : '';
}

function resetControl(key, label, calculated, unit) {
  return `<div class="param-reset">${calculated == null ? '' : `Calculated ${h(fmt(calculated,unit ? ' '+unit : ''))} · `}${link('Reset','reset-param',{value:key,name:`Reset ${label} to calculated`})}</div>`;
}

function parameter(op, definition, hooks) {
  const {key,label,editable,default:fallback} = definition;
  const p = op.params?.[key];
  if (!editable && p?.value == null) return '';
  let value = definition.value ?? p?.value ?? fallback;
  if (key === 'linking' && value === 'one-way') value = 'oneWay';
  // Compound inputs take a coordinate expression. A unit suffix is only meaningful for a scalar.
  const type = definition.type === 'compound' ? 'text' : definition.type;
  const unit = definition.type === 'compound' ? '' : definition.unit || p?.unit;
  const options = definition.choices?.map(({value,label}) => [value,label]);
  const calculated = calculatedValue(p,fallback);
  const regionValues = calculated == null ? (op.regions || []).map((region) =>
    calculatedValue(region.params?.[key],p?.source === 'override' ? undefined : region[key])).filter(Number.isFinite) : [];
  const regionRange = regionValues.length ? [...new Set([Math.min(...regionValues),Math.max(...regionValues)]
    .map((n) => quantity(n,unit)))].join('–') : '';
  const placeholder = calculated ?? (regionRange ? `${regionRange} by region` : 'Unset');
  const source = p?.source;
  const presetField = ['cycle','dwell','finishPasses','finishStepdownMode','finishStepdown','passes'].includes(key) ||
    key === 'springPasses' && hooks.jobPreset?.(key) !== false;
  const synchronized = hooks.readOnlyText?.(op,key);
  const readOnly = synchronized || !editable || source === 'job' && presetField;
  const numeric = type === 'number' && !readOnly;
  return field(`param-${key}`,label,numeric && source !== 'override' ? '' : value,{
    options, unit, type:synchronized ? 'text' : type, placeholder:numeric || value == null && type === 'number' ? placeholder : undefined,
    min:p?.min, max:p?.max,
    extra:p?.min === 0 && ['stepdown','stepover'].includes(key) ? 'data-positive' : undefined,
    disabled:readOnly, bind:readOnly ? undefined : `param:${op.id}:${key}`,
    source, invalid:p?.valid === false,
  }) + (source === 'override' ? resetControl(key,label,p.calc,unit) : '') +
    (p?.valid === false ? `<p class="note bad">${h(p.message || 'The server marked this value invalid.')}
      ${p.suggested == null ? '' : link(`Use ${fmt(p.suggested,unit ? ' '+unit : '')} (calculated)`,'fix-param',{value:key})}</p>` : '');
}

function booleanParameter(op, definition, id = `param-${definition.key}`) {
  const {key,label,editable} = definition;
  const p = op.params?.[key];
  if (!editable && p?.value == null) return '';
  return check(id,label,Boolean(p?.value ?? definition.default),editable ? `param:${op.id}:${key}` : undefined,editable ? '' : 'disabled') +
    (p?.source === 'override' ? resetControl(key,label,p.calc) : '');
}

function tabs(op, fields, workholdingKeys, param) {
  const {holdingTabs,tabPlacement,tabPositions,tabCount} = fields;
  const enabled = op.params?.holdingTabs?.value ?? holdingTabs.default;
  const placement = op.params?.tabPlacement?.value ?? tabPlacement?.default;
  const positions = op.params?.tabPositions?.value || [];
  const controls = Object.values(fields).filter((f) => workholdingKeys.includes(f.key) &&
    f !== holdingTabs && f !== tabPositions).map((f) => f === tabCount && placement !== 'auto'
    ? field(`param-${f.key}`,f.label,positions.length,{type:f.type,unit:f.unit,disabled:true})
    : param(f));
  return `<fieldset><legend>Tabs</legend>${booleanParameter(op,holdingTabs,'holding-tabs')}
    ${enabled ? controls.join('') : ''}
    ${enabled && tabPositions && placement !== 'auto' ? `<table class="t"><thead><tr><th>Tab</th><th>X (mm)</th><th>Y (mm)</th><th>Delete</th></tr></thead><tbody>
      ${positions.map((xy, i) => `<tr><th>${i+1}</th>${['X','Y'].map((axis,j) =>
        `<td><input type="number" step="any" id="tab-${i}-${j}" aria-label="Tab ${i+1} ${axis} (mm)" value="${h(displayNumber(xy[j],2))}" data-bind="tab:${op.id}:${i}:${j}"></td>`).join('')}
        <td>${button('Delete','tab-delete',{name:`Delete tab ${i+1}`,value:i})}</td></tr>`).join('')}
      </tbody></table><p>${button('+ Typed position','tab-add')}</p>
      ${op.params?.tabPositions?.source === 'override' ? resetControl(tabPositions.key,tabPositions.label) : ''}${placement === 'pick' ? hint('Click a location on the part, or type a position above.') : ''}` : ''}
    </fieldset>`;
}

function regions(s, op) {
  if (!op.regions?.length) return '';
  const value = (number, unit) => h(fmt(number,unit));
  const showStickout = op.regions.some((region) => region.params?.stickout?.value != null);
  const headings = ['Region','Tool',...(showStickout ? ['Stickout'] : []),'Spindle','Feed','Plunge','Status'];
  return section('Machining regions',`<div class="table-scroll"><table class="t"><thead><tr>${headings.map((title) => `<th scope="col">${title}</th>`).join('')}</tr></thead>
    <tbody>${op.regions.map((region) => `<tr><th scope="row">${h(region.name)}</th><td>${h(operationTool(s,region))}</td>
      ${showStickout ? `<td>${value(region.params?.stickout?.value,' mm')}</td>` : ''}
      <td>${value(region.rpm,' rpm')}</td><td>${value(region.feed,' mm/min')}</td><td>${value(region.plunge,' mm/min')}</td>
      <td>${h(titleCase(region.status))}${region.reason ? `<br>${h(region.reason)}` : ''}</td></tr>`).join('')}</tbody></table></div>`);
}

function cycleTime(op) {
  const breakdown = op.timeBreakdown;
  if (!breakdown) return '';
  const rows = [
    ['cutting','Cutting'], ['rapids','Rapids'], ['ramps','Ramps / plunges'],
    ['linking','Linking'], ['toolChange','Tool change'],
  ];
  if (breakdown.dwell > 0) rows.push(['dwell','Dwell']);
  return `<details class="op-cycle" id="cycle-${h(op.id)}">
    <summary>Cycle time <span>${h(time(op.time))}</span></summary>
    <dl>${rows.map(([key,label]) => `<div><dt>${label}</dt><dd>${breakdown[key] == null ? 'No estimate' :
      h(breakdown[key] < 60 ? fmt(breakdown[key],' s') : time(Math.round(breakdown[key])))}</dd></div>`).join('')}</dl>
    ${op.dominatesTime ? hint(`${op.timeSharePct}% of the job’s estimated cycle time.`) : ''}
  </details>`;
}

function refusalPanel(s, op, color, fields) {
  const {title,detail,code,actions = []} = op.refusal;
  const buttons = [];
  const xyz = refusalSetupPoint(op);
  if (xyz) buttons.push(button(code === 'entry_blocked' ? 'Show entry' : 'Show location','refusal-location'));
  for (const [i,action] of actions.entries()) {
    if (action.patch) buttons.push(button(action.label,'refusal-patch',{value:i,style:i === 0 ? 'primary' : 'small',disabled:s.pending}));
    else if (action.field) buttons.push(button(action.label,'refusal-field',{value:action.field}));
  }
  const lead = actions.find(({patch}) => patch?.params?.leadInType)?.patch.params;
  const oldLead = op.params?.leadInType?.value;
  const leadName = (type) => fields.leadInType?.choices?.find(({value}) => value === type)?.label || type;
  const change = oldLead && lead && Number.isFinite(lead.leadInSize)
    ? `Lead in ${leadName(oldLead)} → ${leadName(lead.leadInType)} ${lead.leadInSize.toFixed(2)} mm` : '';
  return `<section class="op-refusal note ${color}">
    <strong>${h(title)}</strong>${detail ? `<p>${h(detail)}</p>` : ''}
    ${xyz ? `<p class="mono">Setup ${xyz.map((v,i) => 'XYZ'[i] + v.toFixed(2)).join(' ')}</p>` : ''}
    ${buttons.length ? `<div class="actions">${buttons.join('')}</div>` : ''}
    ${change ? `<p>${h(change)}</p>` : ''}
    ${op.reason && op.reason !== detail && op.reason !== title ? `<details id="refusal-${h(op.id)}"><summary>Planner message</summary><p>${h(op.reason)}</p></details>` : ''}
  </section>`;
}

function primaryKeys(available, priority = []) {
  const keys = available.map(({key}) => key);
  const essential = available.filter(({tier}) => tier === 'essential').map(({key}) => key);
  const ranked = new Set([...priority.filter((key) => keys.includes(key)),...essential,...keys]);
  return new Set([...ranked].slice(0,3));
}

function scalarExtras(op, catalog, schema, fixed, hooks, param) {
  const declared = new Set([...schema.filter((f) => f.tier !== 'hidden'),...fixed].map((f) => f.key));
  // Saved job and machine context can also occur in the legacy params map.
  const reserved = new Set(['material','tool','wcs','rigidTap']);
  for (const entry of catalog) {
    for (const f of entry.schema?.fields ?? []) {
      if (f.tier === 'panel' && f.type === 'compound') reserved.add(f.key);
    }
  }
  return Object.entries(op.params || {}).map(([key,p]) => {
    if (declared.has(key) && !hooks.useExtra?.(op,key)) return '';
    if (reserved.has(key) || isDedicatedExtra(key)) return '';
    const scalar = typeof p?.value;
    if (!['string','number','boolean'].includes(scalar)) return '';
    const editable = schema.find((f) => f.key === key)?.editable ?? false;
    const type = scalar === 'boolean' && editable ? 'bool' : scalar === 'number' ? 'number' : 'text';
    return param({key,label:titleCase(key),type,editable});
  }).join('');
}

export function opPanel(s) {
  const op = activeOp(s);
  if (!op) return `<header class="phead"><h2>Operations</h2></header><div class="sect">${note('Select an operation to inspect its geometry, tool and parameters.')}
    <p>${button('+ Add operation…','add-op')} ${button('Choose geometry…','choose-targets')}</p></div>`;
  if (s.panel?.opId === op.id) return focusedPanel(s,op,s.panel);
  const rows = selectionRows(s,op);
  const [status, color, reason] = opState(op,s.planning);
  const catalog = operationKind(s,op.kind);
  const kind = catalog?.id;
  const unavailable = noStrategy(s,op);
  // Cutting values would suggest that the operation can be switched on.
  if (unavailable) return `<header class="op-heading">
      <div class="op-caption"><span>Operation ${h(op.n)}</span><span class="op-status off">Unavailable</span></div>
      <h2>${h(op.name)}</h2>
    </header>
    <div class="pbody op-inspector"><div class="sect">${note(`${unavailable}${op.enabled === false ? ' This operation cannot be enabled.' : ' Disable it to post the rest of the program.'}`,'warn')}</div>
      <section class="selection-rows" aria-label="Operation geometry">${rows.map((row) => rowMarkup(row,s.pending || s.planning)).join('')}</section>
    </div>`;
  const schema = catalog.schema.fields;
  const hooks = strategyHooks(catalog);
  const definitions = hooks.field ? schema.map((f) => hooks.field(op,f,schema,matchesVisibility)).filter(Boolean) : schema;
  const fields = Object.fromEntries(definitions.map((f) => [f.key,f]));
  const panel = Object.fromEntries(definitions.filter((f) => f.tier === 'panel').map((f) => [f.key,f]));
  const param = (f) => f.type === 'bool' ? booleanParameter(op,f) : parameter(op,f,hooks);
  const readouts = op.readouts || {};
  const contourPasses = readouts.contourPasses;

  // The catalog supplies the controls. These bindings place common values in their named sections.
  const feedFields = [], cuttingData = [], heights = [], strategy = [];
  for (const f of definitions) {
    if (['hidden','panel'].includes(f.tier)) continue;
    if (['rpm','feed'].includes(f.key)) feedFields.push(f);
    else if (['plunge','stickout'].includes(f.key)) cuttingData.push(f);
    else if (['clearance','retract','lead','coolant'].includes(f.key)) heights.push(f);
    else strategy.push(f);
  }
  const fixed = hooks.strategyFields?.(op,strategy,s.operationKinds) ?? strategy;
  const available = fixed.filter((f) => f.tier !== 'advanced' && (f.editable || op.params?.[f.key]?.value != null));
  const keyFields = primaryKeys(available,hooks.primary?.(op));
  const strategyFields = (primary) => fixed.filter((f) => keyFields.has(f.key) === primary && f.key !== hooks.afterExtras)
    .map(param).join('');
  const extras = scalarExtras(op,s.operationKinds,schema,fixed,hooks,param);
  const trailing = fields[hooks.afterExtras];
  const advancedStrategy = strategyFields(false) + extras + (trailing ? param(trailing) : '');
  const source = `${nameFor(s.materials,s.job.settings.material)} · ${nameFor(s.machines,s.job.settings.machine?.profileId)}`;
  const toolSettings = s.job.settings.tools || {};
  const allowed = (tool) => !toolSettings.restrict || toolAllowed(tool,toolSettings.allowed);
  const toolOptions = s.tools.map((tool) => {
    const restricted = !allowed(tool);
    return [tool.id,toolName(tool) + (restricted ? ' — Outside carousel' : ''),restricted];
  });
  const regionalTools = new Set((op.regions || []).map((region) => region.toolId).filter(Boolean));
  if (!op.toolId && regionalTools.size) toolOptions.unshift(['',`Automatic · ${regionalTools.size} regional tool${regionalTools.size === 1 ? '' : 's'}`,true]);
  const machine = s.machines.find((m) => m.id === s.job.settings.machine?.profileId);
  const power = s.job.settings.machine?.powerKw ?? machine?.powerKw;
  const finishNote = hooks.note?.(s,op) ?? '';
  const overridden = op.toolSource === 'override' || Object.values(op.params || {}).some((p) => p?.source === 'override');
  const invalidAdvanced = Object.entries(op.params || {}).some(([key,p]) =>
    p?.valid === false && !keyFields.has(key) && !feedFields.some((f) => f.key === key));
  const regionalReasons = kind === 'chamfer' ? [] : (op.regions || [])
    .filter(({status,reason}) => reason && reason !== op.reason && ['blocked','noTool','refused','uncertain'].includes(status));
  const calculationNotes = op.calculationNotes || [];
  const powerNotes = [...new Set([...calculationNotes,
    ...(op.regions || []).flatMap((region) => region.calculationNotes || [])]
    .filter((text) => text.includes('limited by machine power')))];
  const explained = new Set(powerNotes);
  const explanations = Object.entries(op.params || {}).flatMap(([key,p]) => {
    const lines = [...new Set([p?.reason,...(p?.explanations || []).map(({text}) => text)])]
      .filter((text) => text && !explained.has(text));
    if (!lines.length) return [];
    lines.forEach((text) => explained.add(text));
    const label = fields[key]?.label || titleCase(key);
    return [`<li><strong>${h(label)}</strong> · ${h(lines.join(' '))}</li>`];
  });
  explanations.push(...[...new Set(calculationNotes)].filter((text) => !explained.has(text)).map((text) => `<li>${h(text)}</li>`));
  const tool = panel.toolId;
  const toolField = tool ? field('op-tool',tool.label,op.toolId ?? '',{options:toolOptions,bind:`op:${op.id}:${tool.key}`,
    disabled:!tool.editable,source:op.toolSource}) +
    (op.toolSource === 'override' ? resetControl(tool.key,tool.label) : '') : '';
  const restNotes = (readouts.restNotes || []).map(({kind,location,volumeMm3,levelZMm}) => {
    const point = location.map((axis) => fmt(axis)).join(', ');
    if (kind === 'open_part_section')
      return `Skipped a region at chart Z ${fmt(levelZMm,' mm')} because the part section is open near part coordinates (${point}) mm.`;
    const reason = kind === 'below_minimum_volume' ? 'Residue below minimum volume' : 'No reachable pass found';
    return `${reason}. ${fmt(volumeMm3,' mm³')} near part coordinates (${point}) mm.`;
  });
  const statusText = s.planning ? s.job.outline ? 'Planning…' : 'Re-planning…' : status === 'OK' ? 'Generated' : status === 'New' ? 'Planning' : status;
  const findings = s.step === 'paths' ? selectionProblems(s).filter((p) => !(op.refusal && p.source === 'operationOutcome')) : [];
  const openFindings = findings.filter((p) => !p.accepted);
  return `<header class="op-heading">
      <div class="op-caption"><span>Operation ${h(op.n)}</span><span class="op-status ${openFindings.some(blocksPosting) ? 'bad' : color}">${h(statusText)}${openFindings.length ? ` · ${openFindings.length} problem${openFindings.length === 1 ? '' : 's'}` : ''}</span></div>
      <h2>${h(op.name)}</h2>
    </header>
    <div class="pbody op-inspector">
      ${op.refusal && !s.planning && op.enabled !== false ? refusalPanel(s,op,color,fields) :
        op.enabled === false && op.switchedOff && !s.planning ? `<div class="sect">${note(`Switched off. ${op.switchedOff}`,'warn')}</div>` :
        status === 'No strategy' ? `<div class="sect">${hint(reason)}</div>` :
        op.reason && ['bad','warn'].includes(color) ? `<div class="sect">${note(op.reason,color)}${link('Review tools','settings',{value:'tools'})}</div>` : ''}
      ${regionalReasons.length ? `<div class="sect">${regionalReasons.map(({name,reason}) => note(`${name} · ${reason}`,'warn')).join('')}</div>` : ''}
      ${findings.length ? section('Problems',problemList(s,'focus',findings)) : ''}
      ${s.opMessage?.id === op.id ? `<div class="sect"><div class="note">${h(s.opMessage.text)} ${link('Move up','move-op',{value:'-1'})} ${link('Move down','move-op',{value:'1'})}</div></div>` : ''}
      <section class="selection-rows" aria-label="Operation geometry">${rows.map((row) => rowMarkup(row,s.pending || s.planning)).join('')}</section>
      ${op.edgeNotes?.length ? section('Edges to review',`<ul>${op.edgeNotes.map(({id,reason}) => {
        const edge = s.features.find((feature) => feature.id === id);
        return `<li>${h(edge ? `${featureLabel(edge)} · ${id}` : id)}. ${h(reason)}</li>`;
      }).join('')}</ul>`) : ''}
      ${section('Cutting parameters',toolField + strategyFields(true) + (op.params?.ra?.overriddenBy
        ? hint(`Ra ${fmt(op.params.ra.value,' µm')} (overridden by ${op.params.ra.overriddenBy})`) : ''),{extra:link('Tool library…','tools')})}
      ${section('Feeds & speeds',feedFields.map(param).join('') + contourCutReadouts(contourPasses) +
        wallCutReadouts(readouts.wallFinish) + feedReadouts(readouts) +
        [...powerNotes,...(readouts.operationNotes || []),...restNotes].map(hint).join(''),
        {extra:link('Bulk edit…','bulk-feeds')})}
      ${s.planning || s.job.planRevision === null ? '' : cycleTime(op)}
      <details class="op-more" id="more-${h(op.id)}" ${invalidAdvanced ? 'open' : ''}>
        <summary>More parameters</summary>
        ${section('Operation',field('op-name','Operation name',op.name,{bind:`op:${op.id}:name`}) +
          (op.skippedFeatures || []).map(({feature,reason}) => note(feature ? `${feature} · ${reason}` : reason,'warn')).join(''))}
        ${section('Geometry',`<p>Job fixtures &amp; keep-outs · ${s.job.fixtures?.items?.length || 0}</p>` +
          (kind === 'chamfer' ? `<fieldset><legend>Edge filters</legend>
            ${filters.slice(1).reverse().map(([filter,label]) => {
              const edges = s.features.filter((feature) => matchesFilter(feature,filter));
              return check(`chamfer-${filter}`,`${filter === 'allOuterTopEdges' ? 'All top outer profile edges' : label} (${edges.length})`,
                targetFilters(op.targets?.filter).includes(filter) || (edges.length > 0 && edges.every((f) => op.targets?.edges?.includes(f.id))),`chamfer:${filter}`);
            }).join('')}</fieldset>` : ''))}
        ${regions(s,op)}
        ${panel.holdingTabs && hooks.workholdingKeys ? section('Workholding',tabs(op,panel,hooks.workholdingKeys,param)) : ''}
        ${advancedStrategy || finishNote ? section('Strategy',advancedStrategy + finishNote) : ''}
        ${section('Cutting data',`<p class="muted">${h(source)}</p>` + cuttingData.map(param).join('') +
          (readouts.mrr == null ? '' : hint(`Material removal rate ${fmt(readouts.mrr,' cm³/min')}`)) +
          (readouts.powerKw == null ? '' : hint(`Spindle power ${fmt(readouts.powerKw,' kW')} / ${fmt(power,' kW')}`)))}
        ${section('Heights & linking',heights.map(param).join('') +
          hint('Auto clearance is above the highest fixture.'))}
        ${explanations.length ? section('Calculation notes',`<ul>${explanations.join('')}</ul>`) : ''}
        ${overridden ? `<p class="op-reset-all">${link('Reset all to calculated','reset-op')}</p>` : ''}
      </details>
    </div>`;
}

function contourCutReadouts(passes) {
  if (!passes) return '';
  const kinds = [['slotting','Slotting'],['roughing','Roughing'],['finishing','Finishing']];
  const rows = kinds.filter(([key]) => passes[key]).map(([key,label]) => {
    const {stepdownMm,feedMmMin} = passes[key];
    return `<div><dt>${label}</dt><dd>${h(fmt(stepdownMm,' mm'))} at ${h(fmt(feedMmMin,' mm/min'))}</dd></div>`;
  });
  return `<dl class="feed-readouts" aria-label="Programmed contour passes">${rows.join('')}</dl>`;
}

function feedReadouts(readouts) {
  const { arcFeed, chipLoad, chipLoadUnit, surfaceSpeed, powerPct } = readouts;
  const values = [
    ['Chip load',chipLoad,` ${chipLoadUnit || 'mm/tooth'}`],
    ['Surface speed',surfaceSpeed,' m/min'],
    ['Spindle power',powerPct,'%'],
  ].filter(([,value]) => value != null);
  const range = (values) => [...new Set(values.map(Math.round))].join('–') + ' mm/min';
  return `<dl class="feed-readouts">${values.map(([label,value,unit]) =>
    `<div><dt>${h(label)}</dt><dd${label === 'Spindle power' && value > 100 ? ' class="bad"' : ''}>${h(fmt(value,unit))}</dd></div>`).join('')}</dl>
    ${arcFeed?.center ? `<dl class="feed-readouts arc-feed" aria-label="Arc and helix feeds">
      <div><dt>Arc tool centre</dt><dd>${h(range(arcFeed.center))}</dd></div>
      <div><dt>Outer edge equivalent</dt><dd>${h(range(arcFeed.outerEdge))}</dd></div>
      ${arcFeed.innerEdge ? `<div><dt>Inner edge equivalent</dt><dd>${h(range(arcFeed.innerEdge))}</dd></div>` : ''}
    </dl>` : ''}`;
}

function wallCutReadouts(wall) {
  if (!wall?.bands?.length) return '';
  return `<dl class="cut-readouts">${wall.bands.map((band, index) =>
    `<div><dt>${wall.bands.length === 1 ? 'Wall levels' : `Wall band ${index + 1}`}</dt>` +
    `<dd>${h(band.depthsMm.map((z) => fmt(z,' mm')).join(', '))} · ${h(band.passes)} passes</dd></div>`
  ).join('')}<div><dt>Floor clearance</dt><dd>${h(fmt(wall.floorClearanceMm,' mm'))}</dd></div>` +
    `<div><dt>Finishing radial stock limit</dt><dd>${h(fmt(wall.radialStockLimitMm,' mm'))}</dd></div></dl>`;
}

export function bulkFeedsDialog(s, material) {
  const ops = allOps(s.job);
  const usedTools = new Map(ops.flatMap((op) => [op,...(op.regions || [])])
    .filter((op) => op.toolId).map((op) => [op.toolId,operationTool(s,op)]));
  const scopes = [
    ['ops','Selected operations'],
    ...[...usedTools].map(([id,name]) => [`tool:${id}`,`All ops using ${name}`]),
    [`material:${s.job.settings.material}`,`All ${nameFor(s.materials,s.job.settings.material)} operations`],
  ];
  return field('bulk-scope','Apply to',material ? scopes.at(-1)[0] : 'ops',{options:scopes,bind:'bulk-scope'}) +
    `<fieldset id="bulk-ops"${material ? ' hidden' : ''}><legend>Operations</legend><div class="target-list">
    ${ops.map((op) => check(`bulk-op-${op.id}`,`${op.n} ${op.name} · ${operationTool(s,op)}`,op.id === s.op,'bulk-op')).join('')}</div></fieldset>` +
    field('bulk-field','Cutting value',material ? 'scaleSpeeds' : 'feed',{bind:'bulk-field',options:choices(
      ['feed','Feed (mm/min)'],['rpm','Spindle (rpm)'],['surfaceSpeed','Surface speed (m/min)'],
      ['chipLoad','Chip load (mm/tooth)'],['scaleSpeeds','Scale spindle and feeds (%)'])}) +
    field('bulk-value','Value',material ? 100 : '',{type:'number',min:1e-9,extra:'required'}) +
    `<p id="bulk-scale-help" class="hint"${material ? '' : ' hidden'}>100% keeps the current rates. Relative edits use the planned cutting values.</p>`;
}

export function setupForOp(job, id) {
  return job?.setups.find((setup) => setup.ops.some((op) => op.id === id));
}

export function fillAddDialog(s, setup) {
  const selected = Object.entries(s.selected).filter(([,ids]) => ids.length).map(([key, ids]) => `${ids.length} ${key}`).join(' · ');
  const chamfer = operationKind(s,'chamfer');
  const canDeburr = chamfer?.available !== false && (!s.operationKinds?.length || Boolean(chamfer));
  return field('operation-setup','Setup',setup,{options:s.job.setups.map(({id,name}) => [id,name]),bind:'dialog-setup'}) +
    hint(selected ? `Targets: ${selected}` : 'Choose an operation type, then pick its machining targets.') +
    (canDeburr ? `<fieldset><legend>Chamfer / deburr</legend><div class="actions">
      ${button('All outer top edges','deburr-preset',{value:'allOuterTopEdges'})}
      ${button('All hole edges','deburr-preset',{value:'allHoleEdges'})}
      ${button('Outer top and hole edges','deburr-preset',{value:'allOuterTopEdges,allHoleEdges'})}
      ${button('Pick edges…','deburr-pick')}</div>
      ${check('suggest-deburr','Suggest deburr chamfers on all edges',s.job.settings.prefs?.autoChamfer,'settings:prefs.autoChamfer')}
      </fieldset>` : '') +
    Object.entries(operationGroups).map(([group,entries]) => {
      const items = entries.filter(([kind]) => kind !== 'chamfer' || !canDeburr).map(([kind,label]) => {
        const entry = operationKind(s,kind);
        const unavailable = entry?.available === false || Boolean(s.operationKinds?.length && !entry);
        const reason = unavailable ? entry?.reason || 'The planner has no native operation for this strategy.' : null;
        return {kind,label,unavailable,reason};
      });
      return `<fieldset><legend>${h(group)}</legend><div class="actions">
        ${items.map(({kind,label,unavailable,reason}) => button(unavailable ? `${label} (unavailable)` : label,'new-op',{
          value:kind,disabled:unavailable,extra:reason ? `aria-describedby="why-op-${h(kind)}"` : '',
        })).join('')}</div>
        ${items.filter(({reason}) => reason).map(({kind,label,reason}) =>
          `<p id="why-op-${h(kind)}" class="hint">${h(label)} · ${h(reason)}</p>`).join('')}</fieldset>`;
    }).join('');
}

export function operationIds(s) {
  return allOps(s.job).map(({id}) => id);
}
