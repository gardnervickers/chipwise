// Controls for compound values: a cutting boundary, a height band, avoid
// zones and a containment rectangle. Each is chosen by the value's own type
// (the field's `native` name), never by the toolpath kind that carries it.
//
// A control draws sub-inputs marked `data-part`. When one changes, the
// inspector gathers every part of that control and asks `read` for the new
// value: {value}, {reset:true} to go back to the calculated value, {same:true}
// when nothing changed, or {draft, error?} while the entry is incomplete.
import { h, num } from '../format.js';

const SOURCES = [['whole','Whole part'],['silhouette','Silhouette of the part'],['rectangle','Rectangle'],['edgeLoop','Edge loop']];
const CUTTER = [['center','Centre stays inside'],['inside','Cutter stays inside'],['on','Centre follows the line'],['outside','Cutter stays outside']];
const RECT = [['minX','Min X'],['maxX','Max X'],['minY','Min Y'],['maxY','Max Y']];

const number = (raw) => raw == null || String(raw).trim() === '' ? NaN : Number(String(raw).replace(',', '.'));
const same = (a, b) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
const shown = (v) => v == null || v === '' ? '' : Number.isFinite(Number(v)) ? num(Number(v), 3) : String(v);

function input(part, label, value, {unit = 'mm', disabled, placeholder = ''} = {}) {
  placeholder = placeholder === '' || placeholder == null ? '' : shown(placeholder);
  return `<div class="fld"><label>${h(label)}</label><div class="box${unit ? ' unit' : ''}"><input type="text" inputmode="decimal" data-part="${h(part)}"
    value="${h(shown(value))}" placeholder="${h(placeholder)}" ${disabled ? 'disabled' : ''}>${unit ? `<span class="u">${h(unit)}</span>` : ''}</div></div>`;
}

function select(part, label, value, list, disabled) {
  return `<div class="fld wide"><label>${h(label)}</label><select data-part="${h(part)}" ${disabled ? 'disabled' : ''}>${list.map(([v, l]) =>
    `<option value="${h(v)}" ${v === value ? 'selected' : ''}>${h(l)}</option>`).join('')}</select></div>`;
}

const wrap = (key, body, error) => `<div class="cmp" data-compound="${h(key)}">${body}${error ? `<p class="note bad">${h(error)}</p>` : ''}</div>`;

function rectangle(parts) {
  const r = Object.fromEntries(RECT.map(([k]) => [k, number(parts[k])]));
  if (!Object.values(r).every(Number.isFinite)) return {incomplete:'Enter all four bounds.'};
  if (!(r.minX < r.maxX && r.minY < r.maxY)) return {incomplete:'Each minimum must be below its maximum.'};
  return {rect:r};
}

const fromBounds = (b) => b ? {minX:b.min[0], maxX:b.max[0], minY:b.min[1], maxY:b.max[1]} : {};

const boundary = {
  parts(state, ctx) {
    const saved = state.value;
    const source = saved?.source ?? {};
    return {mode:source.kind ?? 'whole', cutter:saved?.mode ?? 'center', offset:saved?.offset ?? 0,
      ...(source.kind === 'rectangle' ? source : fromBounds(ctx.bounds))};
  },
  render(field, state, {editable, draft, error, ctx}) {
    const p = draft ?? this.parts(state, ctx);
    const saved = state.value?.source;
    const sources = SOURCES.filter(([k]) => k !== 'edgeLoop' || saved?.kind === 'edgeLoop')
      .map(([k, l]) => [k, k === 'edgeLoop' ? `${l} · ${saved.edges?.length ?? 0} edges` : l]);
    let body = select('mode', 'Cut inside', p.mode, sources, !editable);
    if (p.mode === 'rectangle') body += `<div class="fields">${RECT.map(([k, l]) => input(k, l, p[k], {disabled:!editable})).join('')}</div>`;
    if (p.mode === 'silhouette') body += `<p class="note">The outline of the part seen from above, or of the faces this toolpath cuts.</p>`;
    if (p.mode !== 'whole') {
      body += select('cutter', 'At the boundary', p.cutter, CUTTER, !editable);
      body += `<div class="fields">${input('offset', 'Offset, + outward', p.offset, {disabled:!editable})}</div>`;
    }
    return wrap(field.key, body, error);
  },
  read(changed, state, ctx) {
    // Parts the old mode did not show start from the saved value or the part.
    const parts = {...this.parts(state, ctx), ...changed};
    const saved = state.value;
    if (parts.mode === 'whole') return saved == null ? {same:true} : {reset:true};
    const offset = number(parts.offset);
    if (!Number.isFinite(offset)) return {draft:parts, error:'Enter an offset, or 0.'};
    let source = {kind:parts.mode};
    if (parts.mode === 'rectangle') {
      const {rect, incomplete} = rectangle(parts);
      if (!rect) return {draft:parts, error:incomplete};
      source = {...source, ...rect};
    } else if (parts.mode === 'edgeLoop') {
      if (!saved?.source?.edges?.length) return {draft:parts, error:'Pick the edges of one closed loop.'};
      source = saved.source;
    }
    const value = {source, mode:parts.cutter, offset};
    return same(value, saved) ? {same:true} : {value};
  },
};

const height = {
  parts(state) { return {bottom:state.value?.bottom ?? '', top:state.value?.top ?? ''}; },
  render(field, state, {editable, draft, error, ctx}) {
    const p = draft ?? this.parts(state);
    const b = ctx.bounds;
    return wrap(field.key, `<div class="fields">${input('bottom', 'Lowest Z', p.bottom, {disabled:!editable, placeholder:b?.min[2]})}
      ${input('top', 'Highest Z', p.top, {disabled:!editable, placeholder:b?.max[2]})}</div>
      <p class="note">Leave a side empty to cut all the way.</p>`, error);
  },
  read(parts, state) {
    const value = {};
    for (const key of ['bottom','top']) {
      if (String(parts[key] ?? '').trim() === '') continue;
      const z = number(parts[key]);
      if (!Number.isFinite(z)) return {draft:parts, error:'Enter a Z height in mm.'};
      value[key] = z;
    }
    if (value.bottom > value.top) return {draft:parts, error:'The lowest Z must be below the highest.'};
    if (!Object.keys(value).length) return state.value == null ? {same:true} : {reset:true};
    return same(value, state.value) ? {same:true} : {value};
  },
};

const containment = {
  render(field, state, {editable, draft, error, ctx}) {
    const p = draft ?? state.value ?? {};
    const b = fromBounds(ctx.bounds);
    return wrap(field.key, `<div class="fields">${RECT.map(([k, l]) => input(k, l, p[k], {disabled:!editable, placeholder:b[k]})).join('')}</div>
      <p class="note">Leave empty to cut the whole part.</p>`, error);
  },
  read(parts, state) {
    if (RECT.every(([k]) => String(parts[k] ?? '').trim() === '')) return state.value == null ? {same:true} : {reset:true};
    const {rect, incomplete} = rectangle(parts);
    if (!rect) return {draft:parts, error:incomplete};
    return same(rect, state.value) ? {same:true} : {value:rect};
  },
};

const zoneShape = (zone) => {
  const faces = zone.faces ?? zone.geometry?.faces;
  if (Array.isArray(faces)) return `${faces.length} face${faces.length === 1 ? '' : 's'}`;
  return zone.geometry?.volume ? 'a volume' : 'a boundary loop';
};

const avoid = {
  render(field, state, {editable, error}) {
    const zones = Array.isArray(state.value) ? state.value : [];
    const rows = zones.map((z, i) => `<div class="zone"><span><b>${h(z.name || `Zone ${i + 1}`)}</b> <span class="note">${h(zoneShape(z))}</span></span>
      ${input(`clearance.${i}`, 'Clearance', z.clearance ?? 0, {disabled:!editable})}
      ${editable ? `<button class="x" data-cmp-op="remove.${i}" aria-label="Remove ${h(z.name)}" title="Remove this zone">×</button>` : ''}</div>`).join('');
    return wrap(field.key, `${rows || '<p class="note">Nothing to avoid besides the fixtures.</p>'}
      ${editable ? '<p class="note">Pick faces on the part and choose “Keep away from this” to add a zone.</p>' : ''}`, error);
  },
  read(parts, state) {
    const zones = Array.isArray(state.value) ? structuredClone(state.value) : [];
    for (const [key, raw] of Object.entries(parts)) {
      const [name, index] = key.split('.');
      if (name !== 'clearance' || !zones[index]) continue;
      const c = number(raw);
      if (!Number.isFinite(c) || c < 0) return {draft:parts, error:'Clearance is a distance of 0 mm or more.'};
      zones[index].clearance = c;
    }
    const removed = /^remove\.(\d+)$/.exec(parts.__op ?? '')?.[1];
    if (removed != null) zones.splice(Number(removed), 1);
    if (!zones.length) return {reset:true};
    return same(zones, state.value) ? {same:true} : {value:zones};
  },
  // A new zone around a picked feature's faces.
  add(state, feature, name) {
    const zones = Array.isArray(state?.value) ? structuredClone(state.value) : [];
    zones.push({name, faces:[...feature.faces ?? []], clearance:0});
    return zones;
  },
};

export const compound = {boundary, height, containment, avoid};

// Collects the parts of one compound control.
export function partsOf(container) {
  const parts = {};
  for (const el of container.querySelectorAll('[data-part]')) parts[el.dataset.part] = el.type === 'checkbox' ? el.checked : el.value;
  return parts;
}
