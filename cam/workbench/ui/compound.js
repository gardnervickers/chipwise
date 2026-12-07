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
    if (p.mode !== 'whole') {
      body += select('cutter', 'At the boundary', p.cutter, CUTTER, !editable);
      body += `<div class="fields">${input('offset', 'Offset, + outward', p.offset, {disabled:!editable})}</div>`;
    }
    return wrap(field.key, body, error);
  },
  read(changed, state, ctx) {
    if (changed.__op === 'clear') return state.value == null ? {same:true} : {reset:true};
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
  // As a pick list: the loop round one picked region keeps the cutter inside.
  title:'Stay inside',
  has(state, feature, geo) {
    const edges = state?.value?.source?.edges;
    const loop = geo?.outline(feature);
    return Boolean(edges && loop && same([...edges].sort(), [...loop].sort()));
  },
  toggle(state, feature, name, geo) {
    if (this.has(state, feature, geo)) return null;
    const edges = geo?.outline(feature);
    if (!edges) return undefined;
    return {source:{kind:'edgeLoop', edges}, mode:'inside', offset:0};
  },
  chips(field, state, {editable, geo}) {
    const source = state.value?.source;
    if (!source) return '';
    const named = source.kind === 'edgeLoop' ? geo?.loopName(source.edges ?? []) : null;
    const label = named ? geo.label(named) : source.kind === 'edgeLoop' ? `Edge loop · ${source.edges?.length ?? 0} edges`
      : source.kind === 'rectangle' ? `Box · ${num(source.maxX - source.minX, 1)} × ${num(source.maxY - source.minY, 1)} mm` : 'Silhouette of the part';
    return pickChip(field, label, 'clear', editable);
  },
};

// One chip in a pick list, with its ✕ when it can change.
const pickChip = (field, label, op, editable) => `<span class="chip"><button tabindex="-1">${h(label)}</button>${editable
  ? `<button class="x" data-cmp-op="${h(op)}" aria-label="Remove ${h(label)}" title="Remove ${h(label)}">×</button>` : ''}</span>`;

const height = {
  parts(state) { return {bottom:state.value?.bottom ?? '', top:state.value?.top ?? ''}; },
  render(field, state, {editable, draft, error, ctx}) {
    const p = draft ?? this.parts(state);
    const b = ctx.bounds;
    return wrap(field.key, `<div class="fields">${input('bottom', 'Lowest Z', p.bottom, {disabled:!editable, placeholder:b?.min[2]})}
      ${input('top', 'Highest Z', p.top, {disabled:!editable, placeholder:b?.max[2]})}</div>`, error);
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

// XY extent of the actual picked geometry, independent of stock size. A
// resolved outer wire and its islands share this envelope. The rectangle
// only clips the picked target; it never replaces its nonrectangular shape.
export function targetRectangle(features, targets, resolved, geo) {
  const chains = targets?.chains?.length ? targets.chains : resolved?.chains;
  if (chains?.length) {
    const byId = new Map((features ?? []).map(f => [f.id,f]));
    let box;
    for (const chain of chains) for (const id of chain.edges) {
      const points = byId.get(id)?.points;
      if (!points?.length) return null;
      for (const [x,y] of points) {
        box ??= {minX:x,maxX:x,minY:y,maxY:y};
        box.minX = Math.min(box.minX,x); box.maxX = Math.max(box.maxX,x);
        box.minY = Math.min(box.minY,y); box.maxY = Math.max(box.maxY,y);
      }
    }
    return box && box.minX < box.maxX && box.minY < box.maxY ? box : null;
  }
  if (!geo || targets?.chainSource || targets?.filter || targets?.edges?.length) return null;
  const ids = [...(targets?.features ?? []), ...(targets?.faces ?? [])];
  if (!ids.length) return null;
  const boxes = ids.map(id => {
    const feature = features?.find(f => f.id === id);
    return feature && geo.box(feature);
  });
  if (boxes.some(b => !b)) return null;
  return {minX:Math.min(...boxes.map(b=>b.minX)), maxX:Math.max(...boxes.map(b=>b.maxX)),
    minY:Math.min(...boxes.map(b=>b.minY)), maxY:Math.max(...boxes.map(b=>b.maxY))};
}

const containment = {
  editor:true,
  render(field, state, {editable, draft, error, ctx}) {
    const p = draft ?? state.value ?? {};
    const b = fromBounds(ctx.bounds);
    const pick = ctx.targetBox;
    const radius = ctx.diameter/2;
    const midpoint = pick && (pick.minX + pick.maxX)/2;
    const canSplit = editable && pick && radius > 0 && midpoint-pick.minX > radius;
    const halves = canSplit ? '<p class="note">Pocket midpoint X '+num(midpoint,3)+' mm. For cutting passes, keep the current cutter on one side by moving its center limit '+num(radius,3)+' mm inside the midpoint.</p>' +
      '<div class="acts"><button class="btn quiet" data-cmp-op="half-left">Keep left half</button><button class="btn quiet" data-cmp-op="half-right">Keep right half</button></div>' : '';
    return wrap(field.key, halves + '<div class="fields">'+RECT.map(([k,l])=>input(k,l,p[k],{disabled:!editable,placeholder:b[k]})).join('')+
      '</div><p class="note">Cutter-center bounds in setup XY (mm). Saved bounds stay fixed when the tool or picks change.</p>', error);
  },
  read(parts, state, ctx = {}) {
    if (parts.__op === 'clear') return state.value == null ? {same:true} : {reset:true};
    if (parts.__op === 'half-left' || parts.__op === 'half-right') {
      const box = ctx.targetBox;
      const radius = ctx.diameter/2;
      if (!box || !(radius > 0 && box.maxX-box.minX > 2*radius)) return {draft:parts,error:'Pick a region wider than the current tool.'};
      const mid = (box.minX + box.maxX)/2;
      const value = parts.__op === 'half-left' ? {...box,maxX:mid-radius} : {...box,minX:mid+radius};
      return same(value,state.value) ? {same:true} : {value};
    }
    if (RECT.every(([k]) => String(parts[k] ?? '').trim() === '')) return state.value == null ? {same:true} : {reset:true};
    const {rect, incomplete} = rectangle(parts);
    if (!rect) return {draft:parts, error:incomplete};
    return same(rect, state.value) ? {same:true} : {value:rect};
  },
  // As a pick list: the plan-view box round one picked region.
  title:'Stay inside',
  has(state, feature, geo) {
    const box = geo?.box(feature);
    return Boolean(box && state?.value && RECT.every(([k]) => Math.abs(box[k] - state.value[k]) < 1e-3));
  },
  toggle(state, feature, name, geo) {
    if (this.has(state, feature, geo)) return null;
    const box = geo?.box(feature);
    return box ? Object.fromEntries(RECT.map(([k]) => [k, Math.round(box[k]*1e4)/1e4])) : undefined;
  },
  chips(field, state, {editable}) {
    const r = state.value;
    return r ? pickChip(field, `Box · ${num(r.maxX - r.minX, 1)} × ${num(r.maxY - r.minY, 1)} mm`, 'clear', editable) : '';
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
      ? '<p class="note">Picking what to keep away from…</p>'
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
  title:'Stay off',
  chips(field, state, {editable}) {
    const zones = Array.isArray(state.value) ? state.value : [];
    return zones.map((z, i) => pickChip(field, z.name || `Zone ${i + 1}`, `remove.${i}`, editable)).join('');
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
      // A saved job may hold a reference no longer offered, such as an
      // absolute Z; it still reads as what it is until changed.
      if (from && !refs.some(([v]) => v === from)) refs.push([from, 'Fixed Z']);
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
        ${from ? input(`${slot.key}.offset`, 'Offset', p[`${slot.key}.offset`], {disabled:!editable, placeholder:0}) : ''}${extra}${pick}</div></details>`;
    }).join('');
    let body = `<div class="hrows">${rows}</div>`;
    if (block.retraction) body += select('retraction', 'Moves between passes', p.retraction, RETRACTION, !editable);
    if (block.drillTipThroughBottom) {
      body += `<label class="check"><input type="checkbox" data-part="tip" ${p.tip ? 'checked' : ''} ${editable ? '' : 'disabled'}> Drill tip through bottom</label>`;
      if (p.tip) body += `<div class="fields">${input('breakThrough', 'Break-through depth', p.breakThrough, {disabled:!editable, placeholder:0})}</div>`;
    }
    // A radial chart's levels are radii from the rotary axis.
    if (radial(now.chart)) body += '<p class="note">Levels are radii from the rotary axis.</p>';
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
