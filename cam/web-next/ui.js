export const h = (value = '') => String(value ?? '').replace(/[&<>"']/g, (character) => ({
  '&':'&amp;', '<':'&lt;', '>':'&gt;', '"':'&quot;', "'":'&#39;',
})[character]);

export const titleCase = (text = '') => text.replace(/([a-z])([A-Z])/g, '$1 $2').replace(/[-_]/g, ' ').replace(/^./, (c) => c.toUpperCase());
export const fmt = (value, suffix = '') => value == null ? '—' : `${value}${suffix}`;
export const displayNumber = (value, digits) => Number.isFinite(value) ? Number(value.toFixed(digits)) : value;
export function time(value) {
  if (typeof value === 'string') return value;
  if (!Number.isFinite(value)) return '—';
  return `${Math.floor(value/60)}:${String(Math.floor(value%60)).padStart(2,'0')}`;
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

export function control(id, label, value, { type = 'text', options, unit = '', bind, min, max, invalid, source, extra = '', disabled } = {}) {
  const attrs = `id="${h(id)}" name="${h(id)}" aria-label="${h(unit ? `${label} (${unit})` : label)}"${bindings(bind)}${invalid ? ' aria-invalid="true"' : ''}${disabled ? ' disabled' : ''} ${extra}`;
  if (options) {
    const option = ([key, name, unavailable]) => `<option value="${h(key)}"${String(key) === String(value) ? ' selected' : ''}${unavailable ? ' disabled' : ''}>${h(name)}</option>`;
    const found = options.some((item) => Array.isArray(item) ? String(item[0]) === String(value) : item.options.some(([id]) => String(id) === String(value)));
    return `<select ${attrs} class="${source === 'override' ? 'ovr' : ''}">
      ${found ? '' : option([value ?? '', value ?? 'Choose…'])}
      ${options.map((item) => Array.isArray(item) ? option(item) : `<optgroup label="${h(item.label)}">${item.options.map(option).join('')}</optgroup>`).join('')}
    </select>`;
  }
  return `<input type="${type}" ${attrs} value="${h(value)}" class="${invalid ? 'err' : source === 'override' ? 'ovr' : ''}"
    ${type === 'number' ? `step="any"${min == null ? '' : ` min="${min}"`}${max == null ? '' : ` max="${max}"`}` : ''}>`;
}

export function field(id, label, value, options = {}) {
  const { unit, source, invalid } = options;
  const color = { calc:'calc', auto:'off', override:'ovr', job:'info' };
  return `<div class="f"><label for="${h(id)}">${h(label)}</label><div class="ctl">${control(id, label, value, options)}
    ${unit ? `<span class="unit">${h(unit)}</span>` : ''}</div>
    ${invalid || source ? `<span class="src">${invalid ? tag('Invalid','bad') : tag(titleCase(source),color[source])}</span>` : ''}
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
export const activeOp = (s) => allOps(s.job).find(({id}) => id === s.op);
export function toolName(tool) {
  if (!tool) return 'No tool';
  const label = tool.description || tool.name || 'Cutter';
  return [tool.number == null ? '' : `T${tool.number}`,label,
    tool.fluteLength == null ? '' : `${tool.fluteLength} mm flute`].filter(Boolean).join(' · ');
}
export function operationTool(s, op) {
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

export function opState(op, pending) {
  if (op.enabled === false) return ['Disabled','off',''];
  if (pending || op.status === 'planning') return ['New','info','re-planning…'];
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

export function hasProblemMove(s, problem) {
  if (!s.verified || !Number.isInteger(problem.moveIndex)) return false;
  const move = s.moves?.[problem.moveIndex];
  return Boolean(move && (!problem.op || move.op === problem.op));
}

export const blocksPosting = (problem) => !problem.accepted && (problem.severity === 'error' || problem.blocksPost === true);

export function problemLocations(verification) {
  const groups = new Map((verification?.problemGroups || []).map((group) => [group.id,group]));
  return (verification?.problems || []).flatMap((summary) => {
    const locations = summary.count > 1 && groups.get(summary.id)?.locations;
    return locations ? locations.map(({problem,...location}) => ({...summary,...location,id:problem})) : [summary];
  });
}

export function problemList(s, scope = 'inspector') {
  const problems = problemLocations(s.verification);
  const byId = new Map(problems.map((problem) => [problem.id,problem]));
  const groups = s.verification?.problemGroups || problems.map(({id,severity}) => ({id,severity,locations:[{problem:id}]}));
  const stale = s.verification && !s.verified;
  const priority = (group) => Number(group.problems.some(blocksPosting));
  const entries = groups
    .map((group) => ({...group,problems:group.locations.map(({problem}) => byId.get(problem)).filter(Boolean)}))
    .filter((group) => group.problems.length)
    .sort((a,b) => priority(b) - priority(a) || a.id - b.id);
  const state = (p) => p.accepted ? 'ok' : blocksPosting(p) ? 'bad' : 'warn';
  const blocksLabel = (p) => !p.accepted && p.blocksPost === true;
  const name = (p) => {
    if (p.title) return p.title;
    if (p.kind === 'left') return 'Material left';
    if (p.what && p.with) return `${titleCase(p.what)} ${p.contactStatus === 'uncertain' ? 'may hit' : 'hits'} ${p.with}`;
    return titleCase(p.kind);
  };
  const selected = (p) => String(p.id) === String(s.problem);
  const location = (p, grouped = false) => {
    const opId = p.op || p.nearestOp?.id;
    const op = allOps(s.job).find(({id}) => id === opId);
    const depth = p.depth != null ? `${p.kind === 'left' ? 'Excess ' : ''}${displayNumber(p.depth,3)} mm` : '';
    const xyz = p.xyz?.length ? `XYZ ${p.xyz.map((value) => displayNumber(value,3)).join(', ')}` : '';
    const feature = p.nearestFeature?.name && `Near ${p.nearestFeature.name}`;
    const opName = op ? `Op ${op.n} ${op.name}` : p.nearestOp?.name;
    const detail = [!grouped && xyz,depth,feature,opName,p.line != null && `line ${p.line}`,p.detail].filter(Boolean).join(' · ');
    return `<li class="${selected(p) ? 'sel' : ''}">
      ${tag(p.accepted ? 'Accepted' : blocksLabel(p) ? 'Blocks posting' : grouped ? 'Location' : titleCase(p.kind),state(p))}
      <strong>${h(grouped ? xyz || 'Location unavailable' : name(p))}</strong><span class="mono">#${h(p.id)}</span>
      <div class="d">${h(detail)}${!grouped && p.text ? `<br>${h(p.text)}` : ''}</div>
      <div class="acts">
        ${button(hasProblemMove(s,p) ? 'Jump to move' : xyz ? 'Show location' : 'View problem','problem',{value:p.id})}
        ${op ? button(`Open op ${op.n}`,'op',{value:op.id}) : ''}
        ${p.fix ? button(`Fix: ${p.fix.label}`,'fix',{value:p.id,disabled:stale}) : ''}
        ${p.severity !== 'error' && !p.accepted ? button(blocksLabel(p) ? 'Accept remaining material' : 'Accept (mark OK)','accept',{value:p.id,disabled:stale}) : ''}
      </div></li>`;
  };
  return `${stale ? note('Problems from the previous program.', 'warn') : ''}
    ${entries.length ? `<ol class="problems ${stale ? 'stale' : ''}">${entries.map((group) => {
      if (group.problems.length === 1) return location(group.problems[0]);
      const first = group.problems[0];
      const accepted = group.problems.every((problem) => problem.accepted);
      const blocker = group.problems.find(blocksPosting);
      const label = accepted ? 'Accepted' : group.problems.some(blocksLabel) ? 'Blocks posting' : titleCase(first.kind);
      return `<li class="problem-group"><details id="${h(scope)}-problem-group-${h(group.id)}" ${group.problems.some(selected) ? 'open' : ''}>
        <summary>${tag(label,accepted ? 'ok' : blocker ? 'bad' : 'warn')} <strong>${h(name(first))} · ${group.problems.length} locations</strong></summary>
        ${first.text ? `<p class="hint">${h(first.text)}</p>` : ''}
        <ol class="problems">${group.problems.map((problem) => location(problem,true)).join('')}</ol>
      </details></li>`;
    }).join('')}</ol>` : note(s.verified ? 'OK · No verification problems.' : 'Waiting for current verification.',s.verified ? 'ok' : '')}`;
}
