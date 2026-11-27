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
export const toolName = (tool) => tool ? `${tool.id} · ${tool.name}${tool.fluteLength != null ? ` · ${tool.fluteLength} mm flute` : ''}` : 'No tool';
export const nameFor = (entries, id) => entries.find((entry) => entry.id === id)?.name || id || '—';
export const coolantModes = choices(['flood','Flood (M8)'],['mist','Mist (M7)'],['air','Air blast (M7)'],['off','Off']);
export const directions = choices(['climb','Climb'],['conventional','Conventional']);

export function opState(op, pending) {
  if (op.enabled === false) return ['Disabled','off',''];
  if (pending || op.status === 'planning') return ['New','info','re-planning…'];
  if (Object.values(op.params || {}).some((param) => param?.valid === false)) return ['Problem','bad','Invalid field'];
  return ({
    generated:['OK','ok','generated'], uncertain:['Note','warn',op.reason || 'uncertain'],
    noTool:['No tool','bad',op.reason || 'No available tool'], refused:['Refused','bad',op.reason || 'Planning refused'],
    blocked:['Problem','bad',op.reason || 'Blocked'],
  })[op.status] || [titleCase(op.status),'off',op.reason || ''];
}

export const filters = choices(
  ['allTopFaces','All top faces'], ['allHoleEdges','All hole edges'], ['allOuterTopEdges','All outer top edges'],
);

export function featureTargets(feature) {
  if (feature.kind === 'face') return 'faces';
  if (feature.kind === 'edge') return 'edges';
  return 'features';
}

export function problemList(s) {
  const problems = [...s.verification?.problems || []].sort((a,b) =>
    Number(b.severity === 'error') - Number(a.severity === 'error') || a.moveIndex - b.moveIndex);
  const stale = s.verification && !s.verified;
  return `${stale ? note('Problems from the previous program.', 'warn') : ''}
    ${problems.length ? `<ol class="problems ${stale ? 'stale' : ''}">${problems.map((p) => {
      const op = allOps(s.job).find(({id}) => id === p.op);
      const depth = p.depth == null ? '' : ` · ${displayNumber(p.depth,2)} mm`;
      const title = p.title || (p.kind === 'left' ? `Material left${depth}` :
        p.what && p.with ? `${titleCase(p.what)} hits ${p.with}` : `${titleCase(p.kind)}${depth}`);
      return `<li class="${String(p.id) === String(s.problem) ? 'sel' : ''}">${tag(p.accepted ? 'Accepted' : titleCase(p.kind),p.accepted ? 'ok' : p.severity === 'error' ? 'bad' : 'warn')}
        <strong>${h(title)}</strong><span class="mono">#${h(p.id)}</span>
        <div class="d">${h([op && `Op ${op.n} ${op.name}`, p.line != null && `line ${p.line}`, p.xyz?.length && `XYZ ${p.xyz.map((value) => displayNumber(value,2)).join(', ')}`,p.detail].filter(Boolean).join(' · '))}</div>
        <div class="acts">
          ${button('Jump to move','problem',{ value:p.id })}
          ${p.op ? button(`Open op ${op?.n ?? p.op}`,'op',{ value:p.op }) : ''}
          ${p.fix ? button(`Fix: ${p.fix.label}`,'fix',{ value:p.id, disabled:stale }) : ''}
          ${p.severity !== 'error' && !p.accepted ? button('Accept (mark OK)','accept',{value:p.id, disabled:stale}) : ''}
        </div></li>`;
    }).join('')}</ol>` : note(s.verified ? 'OK · No verification problems.' : 'Waiting for current verification.',s.verified ? 'ok' : '')}`;
}
