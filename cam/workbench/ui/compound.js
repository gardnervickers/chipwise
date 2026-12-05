// Controls for compound values: a cutting boundary, a height band, avoid
// zones and a containment rectangle. Each is chosen by the value's own type
// (the field's `native` name), never by the toolpath kind that carries it.
//
// A control draws sub-inputs marked `data-part`. When one changes, the
// inspector gathers every part of that control and asks `read` for the new
// value: {value}, {reset:true} to go back to the calculated value, {same:true}
// when nothing changed, or {draft, error?} while the entry is incomplete.
import { h, num } from '../format.js';
import { heightLevels, levelText, radial } from './planes.js';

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

// Zones to keep away from. It can be the live field: clicks on the part then
// add a zone around a feature, or take its zone away.
const avoid = {
  render(field, state, {editable, error, ctx}) {
    const zones = Array.isArray(state.value) ? state.value : [];
    const rows = zones.map((z, i) => `<div class="zone"><span><b>${h(z.name || `Zone ${i + 1}`)}</b> <span class="note">${h(zoneShape(z))}</span></span>
      ${input(`clearance.${i}`, 'Clearance', z.clearance ?? 0, {disabled:!editable})}
      ${editable ? `<button class="x" data-cmp-op="remove.${i}" aria-label="Remove ${h(z.name)}" title="Remove this zone">×</button>` : ''}</div>`).join('');
    const live = ctx?.live === field.key;
    const pick = !editable ? '' : live
      ? '<p class="note"><b>Click features on the part to keep away from them.</b> Click one again to stop. Esc goes back to what it cuts.</p>'
      : `<div class="acts"><button class="btn" data-action="live-field" data-key="${h(field.key)}">Pick on the part</button></div>`;
    return `<div class="${live ? 'live' : ''}">${wrap(field.key, `${rows || '<p class="note">Nothing to avoid besides the fixtures.</p>'}${pick}`, error)}</div>`;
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
  // Whether a feature already has a zone, by its faces.
  has(state, feature) {
    const key = JSON.stringify([...feature.faces ?? []].sort());
    return (Array.isArray(state?.value) ? state.value : []).some((z) => JSON.stringify([...z.faces ?? []].sort()) === key);
  },
  // A zone around a picked feature's faces, or that zone taken away again.
  toggle(state, feature, name) {
    const zones = Array.isArray(state?.value) ? structuredClone(state.value) : [];
    const key = JSON.stringify([...feature.faces ?? []].sort());
    const at = zones.findIndex((z) => JSON.stringify([...z.faces ?? []].sort()) === key);
    if (at >= 0) zones.splice(at, 1);
    else zones.push({name, faces:[...feature.faces ?? []], clearance:0});
    return zones.length ? zones : null;
  },
};

// Operation heights (Fusion's clearance, retract, feed, top and bottom).
// Each comes from a reference plus an offset along the toolpath's own axis.
// Which heights and references a kind takes comes from its schema's heights
// block. Every row shows a real level: the one a height the user set
// resolved to, or the one the plan used for a height left automatic. A row
// opens to change it, or to pick its level on the part.
const CHAMFER = new Set(['chamferWidth', 'chamferDiameter']);
const SELECTION = 'selection';
const RETRACTION = [['', 'Automatic'], ['minimum', 'Stay low between passes'], ['full', 'Up to retract between passes']];

// A set level that is not a single plane (hole-relative, chamfer), in words.
function resolved(r) {
  if (!r) return '';
  if (r.disabled) return 'off';
  if (r.hole) return `hole ${r.hole}${r.offset ? ` ${r.offset > 0 ? '+' : '−'} ${num(Math.abs(r.offset), 2)}` : ''}`;
  const chamfer = Object.keys(r).find((k) => CHAMFER.has(k));
  return chamfer ? `chamfer ${num(r[chamfer], 2)}` : '';
}

const CROSSHAIR = '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true"><circle cx="8" cy="8" r="5"/><path d="M8 0v4M8 12v4M0 8h4M12 8h4"/></svg>';

const heights = {
  slots(ctx) { return (ctx.kind?.schema?.heights?.heights ?? []).filter((slot) => slot.supported); },
  parts(state, ctx) {
    const v = state.value ?? {};
    const p = {retraction:v.retraction ?? '', tip:Boolean(v.drillTipThroughBottom), breakThrough:v.breakThroughDepth ?? ''};
    for (const slot of this.slots(ctx)) {
      const one = v[slot.key] ?? {};
      p[`${slot.key}.from`] = one.from ?? '';
      p[`${slot.key}.offset`] = one.offset ?? '';
      p[`${slot.key}.value`] = one.value ?? '';
    }
    return p;
  },
  render(field, state, {editable, draft, error, ctx}) {
    const block = ctx.kind?.schema?.heights;
    const slots = this.slots(ctx);
    if (!block || !slots.length) return wrap(field.key, '<p class="note">Heights are automatic for this toolpath.</p>', error);
    const p = draft ?? this.parts(state, ctx);
    const now = ctx.readouts?.heights ?? {};
    const live = ctx.live === field.key;
    const rows = heightLevels(block, state.value, now).map((row) => {
      const slot = slots.find((s) => s.key === row.key);
      // A level the plan used that this toolpath does not let you set, such
      // as the safe cylinder the part turns inside between orientations.
      if (!slot) return `<details class="hrow" data-id="h-${h(row.key)}" data-height="${h(row.key)}" style="--hc:${row.color}">
        <summary><i class="sw"></i><b>${h(row.label)}</b><span class="num">${h(levelText(row))}</span><small>${h(row.source)}</small></summary></details>`;
      const from = p[`${slot.key}.from`];
      const refs = [['', 'Automatic'], ...slot.references.map((r) => [r.value, r.label])];
      const point = state.value?.[slot.key]?.point;
      const picking = live && ctx.liveSlot === slot.key;
      const shown = row.z == null && row.set ? resolved(now[slot.key]) || '—' : levelText(row);
      let extra = '';
      if (CHAMFER.has(from)) extra = input(`${slot.key}.value`, 'Size', p[`${slot.key}.value`], {disabled:!editable});
      if (from === SELECTION) extra = `<div class="fld"><label>Picked point</label><p class="ro">${point ? point.map((c) => num(c, 1)).join(', ') : 'Not picked'}</p></div>`;
      const pick = editable ? `<button class="btn pick${picking ? ' on' : ''}" data-action="live-field" data-key="${h(picking ? '' : field.key)}" data-slot="${h(slot.key)}"
        title="Pick the ${h(slot.label.toLowerCase())} on the part" aria-label="Pick the ${h(slot.label.toLowerCase())} on the part">${CROSSHAIR}</button>` : '';
      return `<details class="hrow${row.set ? ' set' : ''}${picking ? ' live' : ''}" data-id="h-${h(slot.key)}" data-height="${h(slot.key)}" style="--hc:${row.color}"${picking ? ' open' : ''}>
        <summary><i class="sw"></i><b>${h(slot.label)}</b><span class="num">${h(shown)}</span><small>${h(row.source)}</small></summary>
        <div class="fields">${select(`${slot.key}.from`, 'From', from, refs, !editable)}
        ${from ? input(`${slot.key}.offset`, 'Offset', p[`${slot.key}.offset`], {disabled:!editable, placeholder:0}) : ''}${extra}${pick}</div>
        ${picking ? `<p class="note"><b>Click the part where the ${h(slot.label.toLowerCase())} should be</b>, or a corner or centre of the stock or model box. The plane follows the cursor. Esc stops picking.</p>` : ''}</details>`;
    }).join('');
    let body = `<div class="hrows">${rows}</div>`;
    if (block.retraction) body += select('retraction', 'Moves between passes', p.retraction, RETRACTION, !editable);
    if (block.drillTipThroughBottom) {
      body += `<label class="check"><input type="checkbox" data-part="tip" ${p.tip ? 'checked' : ''} ${editable ? '' : 'disabled'}> Drill tip through bottom</label>`;
      if (p.tip) body += `<div class="fields">${input('breakThrough', 'Break-through depth', p.breakThrough, {disabled:!editable, placeholder:0})}</div>`;
    }
    body += radial(now.chart)
      ? '<p class="note">This toolpath turns the part while it cuts, so its levels are radii from the rotary axis. A positive offset moves away from the part.</p>'
      : '<p class="note">Levels are along this toolpath\'s own axis, up from its work zero. A positive offset moves away from the part.</p>';
    if (now.used?.between) body += '<p class="note">Turn clearance is where the tool waits while the part turns to this toolpath\'s orientation.</p>';
    return `<div class="${live ? 'live' : ''}">${wrap(field.key, body, error)}</div>`;
  },
  read(changed, state, ctx) {
    const parts = {...this.parts(state, ctx), ...changed};
    const value = {};
    for (const slot of this.slots(ctx)) {
      const from = parts[`${slot.key}.from`];
      if (!from) continue;
      const one = {from};
      const raw = String(parts[`${slot.key}.offset`] ?? '').trim();
      if (raw !== '') {
        const offset = number(raw);
        if (!Number.isFinite(offset)) return {draft:parts, error:`Enter the ${slot.label.toLowerCase()} offset in mm, or leave it empty.`};
        if (offset) one.offset = offset;
      }
      if (CHAMFER.has(from)) {
        const size = number(parts[`${slot.key}.value`]);
        if (!(size > 0)) return {draft:parts, error:'Enter the chamfer size in mm.'};
        one.value = size;
      }
      if (from === SELECTION) {
        const point = ctx.picked?.[slot.key] ?? state.value?.[slot.key]?.point;
        if (!point) return {draft:parts, error:`Pick the point for the ${slot.label.toLowerCase()} on the part.`};
        one.point = point;
      }
      value[slot.key] = one;
    }
    if (parts.retraction) value.retraction = parts.retraction;
    if (parts.tip) {
      value.drillTipThroughBottom = true;
      const raw = String(parts.breakThrough ?? '').trim();
      if (raw !== '') {
        const depth = number(raw);
        if (!(depth >= 0)) return {draft:parts, error:'Break-through depth is 0 mm or more.'};
        if (depth) value.breakThroughDepth = depth;
      }
    }
    if (!Object.keys(value).length) return state.value == null ? {same:true} : {reset:true};
    return same(value, state.value) ? {same:true} : {value};
  },
  // A point picked on the part (model frame). With a slot, that height now
  // comes from the picked point, keeping its offset; without one, every
  // height set from the selection takes the point.
  pick(parts, state, ctx, point, slot) {
    if (slot) parts = {...parts, [`${slot}.from`]:SELECTION};
    const keys = slot ? [slot] : this.slots(ctx).filter((s) => parts[`${s.key}.from`] === SELECTION).map((s) => s.key);
    return this.read(parts, state, {...ctx, picked:Object.fromEntries(keys.map((key) => [key, point]))});
  },
  // A height that now comes from a named reference (a snap on the stock or
  // model box), keeping its offset.
  pickFrom(parts, state, ctx, from, slot) {
    return this.read({...parts, [`${slot}.from`]:from}, state, ctx);
  },
};

export const compound = {boundary, height, containment, avoid, heights};

// Collects the parts of one compound control.
export function partsOf(container) {
  const parts = {};
  for (const el of container.querySelectorAll('[data-part]')) parts[el.dataset.part] = el.type === 'checkbox' ? el.checked : el.value;
  return parts;
}
