export const h = (value = '') => String(value ?? '').replace(/[&<>"']/g, (character) => ({
  '&':'&amp;', '<':'&lt;', '>':'&gt;', '"':'&quot;', "'":'&#39;',
})[character]);

export const titleCase = (text = '') => text.replace(/([a-z])([A-Z])/g, '$1 $2').replace(/[-_]/g, ' ').replace(/^./, (c) => c.toUpperCase());
export const displayNumber = (value, digits) => Number.isFinite(value) ? Number(value.toFixed(digits)) : value;
// Use the same precision on editable controls, calculated readouts and reset suggestions.
// Formatting leaves the job snapshot intact. Only a user edit commits a new quantity.
export function quantity(value, unit) {
  if (!Number.isFinite(value)) return value;
  switch (unit?.trim()) {
    case 'rpm': case 'mm/min': return Math.round(value);
    case 'mm': case '°': case '%': case 'kW': case 'µm': case 'm/min': case 'cm³/min': return displayNumber(value,2);
    default: return value;
  }
}
export const fmt = (value, suffix = '') => value == null ? '—' : `${quantity(value,suffix)}${suffix}`;
export const calculatedValue = (param, fallback) =>
  (param?.source === 'override' ? param.calc : param?.value) ?? fallback;
export function time(value) {
  if (typeof value === 'string') return value;
  if (!Number.isFinite(value)) return '—';
  return `${Math.floor(value/60)}:${String(Math.floor(value%60)).padStart(2,'0')}`;
}
// The stock and playhead clock omits the machine's estimated tool-change time.
export function treeTime(item) {
  return item.playbackTime ?? item.time - (item.toolChangeTime ?? item.timeBreakdown?.toolChange ?? 0);
}
export const tag = (text, variant = 'calc') => `<span class="tag ${variant}">${h(text)}</span>`;
export const button = (text, action, { id, value, name, disabled, style = 'small', pressed, extra = '' } = {}) =>
  `<button type="button" class="btn ${style}" data-action="${action}" ${id ? `id="${h(id)}"` : ''} ${value == null ? '' : `data-value="${h(value)}"`} ${name ? `aria-label="${h(name)}"` : ''} ${disabled ? 'disabled' : ''} ${pressed == null ? '' : `aria-pressed="${pressed}"`} ${extra}>${h(text)}</button>`;
export const link = (text, action, options) => button(text, action, { ...options, style:'link' });
export const section = (title, contents, { id, extra = '' } = {}) =>
  `<section class="sect" ${id ? `id="${h(id)}"` : ''}><h3>${h(title)}${extra}</h3>${contents}</section>`;
export const hint = (text) => `<p class="hint">${h(text)}</p>`;
export const note = (text, style = '') => `<p class="note ${style}">${h(text)}</p>`;
export const choices = (...items) => items.map((item) => typeof item === 'string' ? [item, item] : item);
const bindings = (binding) => binding ? ` data-bind="${h(binding)}"` : '';

export function control(id, label, value, { type = 'text', options, unit = '', bind, min, max, invalid, source, placeholder, extra = '', disabled } = {}) {
  const attrs = `id="${h(id)}" name="${h(id)}" aria-label="${h(unit ? `${label} (${unit})` : label)}"${bindings(bind)}${invalid ? ' aria-invalid="true"' : ''}${disabled ? ' disabled' : ''} ${extra}`;
  if (options) {
    const option = ([key, name, unavailable]) => `<option value="${h(key)}"${String(key) === String(value) ? ' selected' : ''}${unavailable ? ' disabled' : ''}>${h(name)}</option>`;
    const found = options.some((item) => Array.isArray(item) ? String(item[0]) === String(value) : item.options.some(([id]) => String(id) === String(value)));
    return `<select ${attrs} class="${source === 'override' ? 'ovr' : ''}">
      ${found ? '' : option([value ?? '', value ?? 'Choose…'])}
      ${options.map((item) => Array.isArray(item) ? option(item) : `<optgroup label="${h(item.label)}">${item.options.map(option).join('')}</optgroup>`).join('')}
    </select>`;
  }
  const display = (value) => {
    const rounded = quantity(value,unit);
    if (type === 'number' && Number.isFinite(value) &&
        (max != null && rounded > max || min != null && rounded < min ||
          extra === 'data-positive' && value > 0 && rounded === 0)) return value;
    return rounded;
  };
  return `<input type="${type}" ${attrs}${placeholder == null ? '' : ` placeholder="${h(display(placeholder))}"`} value="${h(type === 'number' && !invalid ? display(value) : value)}" class="${invalid ? 'err' : source === 'override' ? 'ovr' : ''}"
    ${type === 'number' ? `step="any"${min == null ? '' : ` min="${min}"`}${max == null ? '' : ` max="${max}"`}` : ''}>`;
}

export function field(id, label, value, options = {}) {
  const { unit, source, invalid } = options;
  return `<div class="f"><label for="${h(id)}">${h(label)}</label><div class="ctl">${control(id, label, value, options)}
    ${unit ? `<span class="unit">${h(unit)}</span>` : ''}</div>
    ${invalid ? '<span class="src">Invalid</span>' : source === 'override' ? '<span class="src override-mark">Edited</span>' : ''}
    </div>`;
}

export function check(id, label, value, bind, extra = '') {
  return `<label class="check" for="${h(id)}"><input type="checkbox" id="${h(id)}" name="${h(id)}"${bindings(bind)}${value ? ' checked' : ''} ${extra}><span>${h(label)}</span></label>`;
}

export function segmented(label, items, value, action) {
  return `<div class="seg" role="radiogroup" aria-label="${h(label)}">${items.map(([id, name]) =>
    `<button type="button" role="radio" tabindex="${String(id) === String(value) ? 0 : -1}" aria-checked="${String(id) === String(value)}" data-action="${action}" data-value="${h(id)}">${h(name)}</button>`).join('')}</div>`;
}

export const allOps = (job) => (job?.setups || []).flatMap((setup) => setup.ops);
export const steps = [['setup','Job setup'],['paths','Toolpaths'],['post','Post']];
export const displaySetup = (s) => s.step === 'setup' ? s.job?.setups[0]?.id : s.simSetup;
export const activeOp = (s) => allOps(s.job).find(({id}) => id === s.op);
export function toolName(tool) {
  if (!tool) return 'No tool';
  const label = tool.description || tool.name || 'Cutter';
  return [tool.number == null ? '' : `T${tool.number}`,label,
    tool.fluteLength == null ? '' : `${fmt(tool.fluteLength,' mm')} flute`].filter(Boolean).join(' · ');
}
export function operationTool(s, op) {
  const tools = op?.tools;
  if (tools?.length > 1 || (!op?.toolId && tools?.length)) {
    return tools.map((tool) => operationTool(s,tool)).join(' / ');
  }
  if (!op?.toolId) return 'No tool';
  const tool = s.tools.find(({id}) => id === op.toolId);
  const description = op.toolDescription || tool?.description || tool?.name || 'Unlisted cutter';
  const number = op.toolNumber ?? tool?.number;
  return number == null ? description : `T${number} · ${description}`;
}
export const nameFor = (entries, id) => entries.find((entry) => entry.id === id)?.name || id || '—';
export const coolantModes = choices(['auto','Auto'],['flood','Flood (M8)'],['mist','Mist (M7)'],['air','Air blast (M7)'],['off','Off']);
export const toolAllowed = (tool, allowed) => !Array.isArray(allowed) || allowed.includes(tool.id) || (tool.number != null && allowed.includes(`T${tool.number}`));
export const directions = choices(['climb','Climb'],['conventional','Conventional']);
export const finishAllowances = (value) => typeof value === 'number'
  ? {walls:value, floors:value}
  : {walls:value?.walls ?? .3, floors:value?.floors ?? .2};

export const emptyProgramMessage = (job) => job?.programEmpty === true
  ? job.programMessage || 'no toolpaths yet: no strategies are available' : '';

export function opState(op, pending) {
  if (op.enabled === false) return ['Disabled','off',''];
  if (pending || op.status === 'planning') return ['New','info','planning…'];
  if (op.status === 'unavailable') return ['No strategy','off',op.reason || `no strategy available yet for ${op.kind}`];
  if (Object.values(op.params || {}).some((param) => param?.valid === false)) return ['Problem','bad','Invalid field'];
  return ({
    generated:['OK','ok','generated'], uncertain:['Note','warn',op.reason || 'uncertain'],
    skipped:['Skipped','warn',op.reason || 'Skipped'],
    noTool:['No tool','bad',op.reason || 'No available tool'], refused:['Refused','bad',op.reason || 'Planning refused'],
    blocked:['Problem','bad',op.reason || 'Blocked'],
  })[op.status] || [titleCase(op.status),'off',op.reason || ''];
}

export const filters = choices(
  ['allTopFaces','All top faces'], ['allHoleEdges','All hole edges'], ['allOuterTopEdges','All outer top edges'],
);
export const targetFilters = (value) => [].concat(value ?? []);

export function featureTargets(feature) {
  if (feature.kind === 'face') return 'faces';
  if (feature.kind === 'edge') return 'edges';
  return 'features';
}

export function featureLabel(feature) {
  if (feature.kind === 'edge' && feature.name) return feature.name;
  const size = feature.size == null ? '' : `${[].concat(feature.size).map((value) => displayNumber(value,2)).join(' × ')} mm`;
  return [feature.name || titleCase(feature.kind),size,feature.dia ? `Ø${fmt(feature.dia,' mm')}` : '',
    feature.z == null ? '' : `Z ${fmt(feature.z,' mm')}`].filter(Boolean).join(' · ');
}

export function hasProblemMove(s, problem) {
  if (!s.verified || !Number.isInteger(problem.moveIndex)) return false;
  if (s.job?.setups && displaySetup(s) !== simulationProblemSetup(s,problem)) return false;
  const move = s.moves?.[problem.moveIndex];
  return Boolean(move && (!problem.op || move.op === problem.op));
}

export const blocksPosting = (problem) => !problem.accepted && (problem.severity === 'error' || problem.blocksPost === true);

export function problemLocations(verification) {
  const groups = new Map((verification?.problemGroups || []).map((group) => [group.id,group]));
  const summaries = verification?.problems || [];
  const byId = new Map(summaries.filter(({id}) => id != null).map((summary) => [summary.id,summary]));
  const expanded = new Set();
  return summaries.flatMap((summary) => {
    if (expanded.has(summary.id)) return [];
    const locations = summary.id != null && summary.kind === 'left' && groups.get(summary.id)?.locations;
    if (!locations) return [summary];
    return locations.map(({problem,...location}) => {
      if (problem != null) expanded.add(problem);
      return {...(byId.get(problem) || summary),...location,id:problem};
    });
  });
}

export function simulationProblems(s) {
  const manifest = displaySetup(s) === s.simSetup ? s.timeline?.problems || [] : [];
  const verified = problemLocations(s.verification);
  const reserved = new Set([...manifest,...verified].filter(({id}) => id != null).map(({id}) => String(id)));
  const anonymous = (source,index,setup) => {
    let id = `finding:${source}:${setup ?? ''}:${index}`;
    while (reserved.has(id)) id += ':';
    return {id,anonymous:true};
  };
  const findings = new Map();
  for (const [index,problem] of manifest.entries()) {
    const setup = problem.setup ?? s.simSetup;
    const item = {...problem,setup,simOnly:true};
    if (problem.id == null) Object.assign(item,anonymous('simulation',index,setup));
    findings.set(String(item.id),item);
  }
  for (const [index,raw] of verified.entries()) {
    const problem = reframeVerificationProblem(s,raw);
    if (problem.id == null) {
      const item = {...problem,...anonymous('verification',index,problem.setup),simOnly:true};
      findings.set(item.id,item);
      continue;
    }
    const key = String(problem.id);
    const match = findings.get(key);
    findings.set(key,{...match,...problem,setup:problem.setup ?? match?.setup,op:problem.op ?? match?.op,
      xyz:match?.xyz ?? problem.xyz,bounds:match?.bounds ?? problem.bounds,regionSize:match?.regionSize ?? problem.regionSize,
      regionRings:match?.regionRings ?? problem.regionRings,
      t:Number.isFinite(match?.t) ? match.t : problem.t,line:match?.line || problem.line,simOnly:false});
  }
  return [...findings.values()];
}

export function simulationProblemSetup(s, problem) {
  const setups = s.job?.setups || [];
  const op = problem.op || problem.nearestOp?.id;
  return setups.find(({id}) => id === problem.setup)?.id ??
    setups.find(({ops}) => op && ops.some(({id}) => id === op))?.id ?? setups[0]?.id;
}

export function selectionProblems(s) {
  if (s.pending || s.planning || !s.verified || s.verification?.rev !== s.job?.rev) return [];
  const op = s.step === 'paths' && s.op;
  return simulationProblems(s).filter((p) => simulationProblemSetup(s,p) === s.simSetup &&
    (!op || (p.op || p.nearestOp?.id) === op));
}

function reframeVerificationProblem(s, problem) {
  const [first] = s.job?.setups || [];
  const setup = simulationProblemSetup(s,problem);
  if (!setup || setup === first?.id) return problem;
  const from = first?.frame;
  const to = s.job?.setups.find(({id}) => id === setup)?.frame;
  if (!from || !to) return {...problem,xyz:undefined,bounds:undefined,regionSize:undefined,regionRings:undefined};
  return reframeLocation(problem,from,to);
}

export function refusalSetupPoint(op) {
  const at = op?.refusal?.at;
  if (at?.frame === 'setup' && Array.isArray(at.xyz) && at.xyz.length === 3 && at.xyz.every(Number.isFinite)) return at.xyz;
}

function reframeLocation(problem, from, to) {
  const axes = [0,1,2];
  const dot = (a,b) => a[0]*b[0]+a[1]*b[1]+a[2]*b[2];
  const rotation = to.rotation.map((row) => from.rotation.map((axis) => dot(row,axis)));
  const offset = from.originModel.map((value,i) => value-to.originModel[i]);
  const point = (xyz) => rotation.map((row,i) => dot(row,xyz)+dot(to.rotation[i],offset));
  const result = {...problem};
  if (problem.xyz) result.xyz = point(problem.xyz);
  if (problem.bounds?.min && problem.bounds?.max) {
    const {min,max} = problem.bounds;
    const center = point(axes.map((i) => (min[i]+max[i])/2));
    const halfSize = axes.map((i) => (max[i]-min[i])/2);
    const extent = rotation.map((row) => dot(row.map(Math.abs),halfSize));
    result.bounds = {min:axes.map((i) => center[i]-extent[i]),max:axes.map((i) => center[i]+extent[i])};
  }
  if (problem.regionSize) result.regionSize = rotation.map((row) => dot(row.map(Math.abs),problem.regionSize));
  if (problem.regionRings) result.regionRings = problem.regionRings.map((ring) => ring.map(point));
  return result;
}

export function stockGroupSummary(group, members = group.locations || []) {
  const count = group.regionCount ?? group.count ?? members.length;
  const noun = group.regionCount != null ? (count === 1 ? 'stock patch' : 'stock patches') :
    (count === 1 ? 'location' : 'locations');
  const maximum = group.maxThickness ?? members.reduce((max, member) =>
    Number.isFinite(member.depth) ? Math.max(max ?? 0,member.depth) : max,null);
  return [`${count} ${noun}`,
    maximum != null && `up to ${displayNumber(maximum,2)} mm thick`].filter(Boolean).join(' · ');
}

export function findingName(p) {
  if (p.title) return p.title;
  if (p.what && p.with) return `${titleCase(p.what)} ${p.contactStatus === 'uncertain' ? 'may hit' : 'hits'} ${p.with}`;
  if (p.kind === 'gouge' && Number.isFinite(p.depth)) return `Gouge ${displayNumber(p.depth,2)} mm`;
  return p.kind === 'left' ? 'Material left' : titleCase(p.kind || 'Finding');
}

function findingCoordinates(p) {
  return p.xyz?.length ? `XYZ ${p.xyz.map((value) => displayNumber(value,2)).join(', ')}` : '';
}

function regionFootprint(p) {
  return `${p.regionSize.slice(0,2).map((value) => displayNumber(value,2)).join(' × ')} mm`;
}

function stockRegionSummary(members) {
  const regions = members.filter((p) => p.regionSize && p.xyz);
  if (!regions.length) return '';
  const area = (p) => p.regionSize[0]*p.regionSize[1];
  const largest = regions.reduce((a,b) => area(b) > area(a) ? b : a);
  const [x,y] = largest.xyz.map((value) => displayNumber(value,2));
  const maximum = Math.max(...regions.map((p) => p.depth ?? 0));
  return `${regions.length} region${regions.length === 1 ? '' : 's'} · ${regions.length === 1 ? 'Footprint' : 'Largest footprint'} ${regionFootprint(largest)}` +
    ` at X ${x}, Y ${y} · up to ${displayNumber(maximum,2)} mm thick`;
}

export function acceptanceScope(s, p) {
  const setup = s.job?.setups?.find(({id,ops}) => id === p.setup || (!p.setup && ops.some(({id}) => id === p.op)));
  const where = setup?.name || p.setup || 'this setup';
  if (p.kind === 'left' && p.regionFingerprint) {
    return {
      title:`Accept remaining stock region for ${where}?`,
      description:[p.text, p.blocksPost && 'This clears the posting blocker for this region.'].filter(Boolean).join(' '),
      action:'Accept region',
    };
  }
  return {
    title:`Accept verification note #${p.id}?`,
    description:[`Accept this one location for ${where}.`,p.text || findingName(p),findingCoordinates(p)].filter(Boolean).join(' '),
    action:`Accept note #${p.id}`,
  };
}

export function problemList(s, scope = 'inspector', problems = problemLocations(s.verification)) {
  const focused = scope === 'focus';
  const start = !focused ? null : s.op ? s.timeline?.ops.find(({id}) => id === s.op)?.t0 : 0;
  const stale = !s.verified;
  const selected = (p) => String(p.id) === String(s.problem);
  const priority = (p) => p.accepted ? 2 : blocksPosting(p) ? 0 : 1;
  const status = (p) => p.accepted ? 'Accepted' : p.stockReviewChanged ? 'Stock changed since acceptance · Blocks posting' :
    blocksPosting(p) ? 'Blocks posting' : p.severity === 'warning' ? 'Warning' : 'Note';
  const jump = (p) => (p.regionSize || p.regionRings) && p.xyz ? 'Zoom to region' : hasProblemMove(s,p) || Number.isFinite(p.t) ?
    'Jump to move' : p.xyz?.length ? 'Show location' : 'View problem';
  const location = (p, grouped) => {
    const op = allOps(s.job).find(({id}) => id === (p.op || p.nearestOp?.id));
    const at = Number.isFinite(start) && Number.isFinite(p.t) ? time(p.t-start) : '';
    const xyz = findingCoordinates(p);
    const region = p.kind === 'left' && p.regionSize;
    const depth = p.depth == null ? '' : p.regionCount > 1 ? stockGroupSummary({...p,maxThickness:p.depth}) :
      region ? `Up to ${displayNumber(p.depth,2)} mm thick` :
      `${p.kind === 'left' ? 'Excess ' : ''}${displayNumber(p.depth,2)} mm`;
    const detail = [!grouped && xyz,region && `${regionFootprint(p)} footprint`,depth,
      !region && p.nearestFeature?.name && `Near ${p.nearestFeature.name}`,(!focused || !s.op) && (op ? `Op ${op.n} ${op.name}` : p.nearestOp?.name),
      p.line > 0 && `Line ${p.line}`,p.detail].filter(Boolean).join(' · ');
    const review = p.kind === 'left' && p.regionFingerprint;
    const caption = region && p.nearestFeature?.name ? `Near ${p.nearestFeature.name}` :
      grouped ? xyz || findingName(p) : findingName(p);
    const text = region ? p.regionDescription : !grouped && p.text;
    return `<li class="finding-location ${selected(p) ? 'sel' : ''}">
      <div class="finding-caption"><strong>${h(caption)}</strong>${at ? `<span>${at}</span>` : p.anonymous ? '' : `<span>#${h(p.id)}</span>`}</div>
      <p class="finding-status">${status(p)}</p>${p.stockReviewChanged ? '<p class="d">Previous acceptance covers different checked stock. Review this result before accepting.</p>' : ''}${detail ? `<p class="d">${h(detail)}</p>` : ''}
      ${text ? `<p class="d">${h(text)}</p>` : ''}
      <div class="acts">${button(at ? `Jump to ${at}` : jump(p),'problem',{value:p.id,disabled:stale && !Number.isFinite(p.t)})}
        ${p.line > 0 ? button('Open in G-code','problem-code',{value:p.id}) : ''}
        ${op && !focused ? button(`Open op ${op.n}`,'op',{value:op.id}) : ''}
        ${p.fix && !p.simOnly ? button(`Fix: ${p.fix.label}`,'fix',{value:p.id,disabled:stale}) : ''}
        ${!p.simOnly && !p.accepted && (p.severity === 'note' || review) ?
          button(p.regionFingerprint ? 'Accept this region…' : 'Accept this note…','accept',{value:p.id,disabled:stale}) : ''}</div>
    </li>`;
  };
  if (focused) return `<ol class="problems focused-findings">${problems.map((p) => location(p,false)).join('')}</ol>`;

  const byId = new Map(problems.map((p) => [p.id,p]));
  const groups = [...(s.verification?.problemGroups || [])];
  const grouped = new Set(groups.flatMap(({locations}) => locations.map(({problem}) => problem)));
  groups.push(...problems.filter(({id}) => !grouped.has(id)).map(({id}) => ({id,locations:[{problem:id}]})));
  // Keep server review groups intact inside each family; acceptance uses individual IDs.
  const families = new Map();
  for (const group of groups) {
    const members = group.locations.map(({problem}) => byId.get(problem)).filter(Boolean).sort((a,b) => priority(a) - priority(b));
    if (!members.length) continue;
    const key = members[0].kind;
    if (!families.has(key)) families.set(key,[]);
    families.get(key).push({group,members});
  }
  const rows = [...families].map(([kind,groups]) => {
    groups.sort((a,b) => priority(a.members[0]) - priority(b.members[0]));
    const members = groups.flatMap(({members}) => members);
    const first = members[0];
    const title = {left:'Material left',gouge:'Gouges',collision:'Collisions',holder:'Holder collisions',limit:'Machine limits'}[kind] || titleCase(kind || 'Other findings');
    const count = (kind === 'left' && stockRegionSummary(members)) || `${members.length} location${members.length === 1 ? '' : 's'}`;
    const locations = groups.map(({group,members}) => {
      const first = members[0];
      const list = `<ol class="problems">${members.map((p) => location(p,members.length > 1)).join('')}</ol>`;
      if (members.length === 1) return list;
      const groupText = first.regionDescription || group.text || first.text;
      const feature = group.nearestFeature?.name || first.nearestFeature?.name;
      const witnessList = `${groupText ? `<p class="hint">${h(groupText)}</p>` : ''}${list}`;
      const summary = kind === 'left' ? stockGroupSummary(group,members) : `${members.length} locations`;
      return `<details class="finding-witnesses" id="${h(scope)}-witnesses-${h(first.id)}" ${members.some(selected) ? 'open' : ''}>
        <summary>${h([feature,summary,status(first)].filter(Boolean).join(' · '))}</summary>${witnessList}</details>`;
    }).join('');
    return {priority:priority(first),html:`<li class="problem-group finding-family">
      <details id="${h(scope)}-problem-group-${h(kind)}" ${members.some(selected) ? 'open' : ''}>
        <summary><strong>${h(title)}</strong><small>${h(count)} · ${status(first)}</small></summary>
        <div class="finding-locations">${locations}</div>
      </details>
      ${button('Jump ↗','problem',{value:first.id,name:`Jump to first ${title.toLowerCase()} location`,disabled:stale && !Number.isFinite(first.t),style:'link family-jump'})}</li>`};
  }).sort((a,b) => a.priority - b.priority);
  return `${s.verification && stale ? note('Showing the previous verification.', 'warn') : ''}
    ${rows.length ? `<ul class="finding-families ${stale ? 'stale' : ''}">${rows.map((r) => r.html).join('')}</ul>` :
      `<p class="hint">${s.verified ? 'No verification problems.' : 'Waiting for verification.'}</p>`}`;
}
