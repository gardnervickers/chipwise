// Controls for compound values: a cutting boundary, a height band, avoid
// zones and a containment rectangle. Each is chosen by the value's own type
// (the field's `native` name), never by the toolpath kind that carries it.
//
// A control draws sub-inputs marked `data-part`. When one changes, the
// inspector gathers every part of that control and asks `read` for the new
// value: {value}, {reset:true} to go back to the calculated value, {same:true}
// when nothing changed, or {draft, error?, part?} while the entry is incomplete.
import { geometryRole } from './geometry.js';
import { heightSlots } from './planes.js';
import { num } from '../src/lib/format.ts';

// A boundary is a limit on top of the toolpath's own picks, stock and
// placement, so its empty choice is no limit, never a scope.
const SOURCES = [['none','None'],['silhouette','Silhouette of the part'],['rectangle','Rectangle'],['edgeLoop','Edge loop'],['parallelLimits','Between limits']];
const CUTTER = [['inside','Tool inside boundary'],['center','Tool center on boundary'],['overhang','Tool outside boundary (overhang)'],['exterior_only','Exterior only'],['on','Trace the boundary']];
export const RECT = [['minX','Min X'],['maxX','Max X'],['minY','Min Y'],['maxY','Max Y']];

const number = (raw) => raw == null || String(raw).trim() === '' ? NaN : Number(String(raw).replace(',', '.'));
const same = (a, b) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
const shown = (v) => v == null || v === '' ? '' : Number.isFinite(Number(v)) ? num(Number(v), 3) : String(v);

function rectangle(parts) {
  const r = Object.fromEntries(RECT.map(([k]) => [k, number(parts[k])]));
  const invalid = Object.keys(r).filter(key => !Number.isFinite(r[key]));
  if (invalid.length) {
    // Keep a malformed coordinate visible even while another is blank.
    const part = invalid.find(key => String(parts[key] ?? '').trim()) ?? invalid[0];
    return {draft:parts, part, error:'Enter all four bounds.'};
  }
  if (!(r.minX < r.maxX && r.minY < r.maxY)) return {draft:parts, error:'Each minimum must be below its maximum.'};
  return {rect:r};
}

const fromBounds = (b) => b ? {minX:b.min[0], maxX:b.max[0], minY:b.min[1], maxY:b.max[1]} : {};

const boundary = {
  editor:true,
  sources:SOURCES,
  cutters:CUTTER,
  parts(state, ctx) {
    const saved = state.value;
    const source = saved?.source ?? {};
    const cutter = saved?.mode === 'outside'
      ? (geometryRole(ctx.kind?.schema?.targets, 'stockOutline') ? 'overhang' : 'exterior_only')
      : saved?.mode ?? 'center';
    return {mode:source.kind ?? 'none', cutter, offset:saved?.offset ?? 0,
      ...(source.kind === 'rectangle' ? source : fromBounds(ctx.bounds))};
  },
  read(changed, state, ctx) {
    if (changed.__op === 'clear') return state.value == null ? {same:true} : {reset:true};
    // Parts the old mode did not show start from the saved value or the part.
    const parts = {...this.parts(state, ctx), ...changed};
    const saved = state.value;
    if (parts.mode === 'none') return saved == null ? {same:true} : {reset:true};
    const offset = number(parts.offset);
    if (!Number.isFinite(offset)) return {draft:parts, part:'offset', error:'Enter an offset, or 0.'};
    let source = {kind:parts.mode};
    if (parts.mode === 'rectangle') {
      const result = rectangle(parts);
      if (!result.rect) return result;
      source = {...source, ...result.rect};
    } else if (parts.mode === 'edgeLoop') {
      if (!saved?.source?.edges?.length) return {draft:parts, error:'Pick the edges of one closed loop.'};
      source = saved.source;
    } else if (parts.mode === 'parallelLimits') {
      if (saved?.source?.kind !== 'parallelLimits') return {same:true};
      source = saved.source;
    }
    const value = {source, mode:parts.cutter, offset};
    return same(value, saved) ? {same:true} : {value};
  },
  // As a pick list: the loop round one picked region keeps the cutter inside.
  title:'Machining boundary',
  pickProblem(feature, geo) {
    return geo?.boundaryLoop(feature) ? null : 'Pick a face with one outer trim or one closed edge loop';
  },
  has(state, feature, geo) {
    const edges = state?.value?.source?.edges;
    const loop = geo?.boundaryLoop(feature);
    return Boolean(edges && loop && same([...edges].sort(), [...loop].sort()));
  },
  toggle(state, feature, name, geo) {
    if (this.has(state, feature, geo)) return null;
    const edges = geo?.boundaryLoop(feature);
    if (!edges) return undefined;
    return {source:{kind:'edgeLoop', edges}, mode:state?.value?.mode ?? 'inside', offset:state?.value?.offset ?? 0};
  },
};

const height = {
  parts(state) { return {bottom:state.value?.bottom ?? '', top:state.value?.top ?? ''}; },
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

const emptyRectangle = parts => RECT.every(([k]) => String(parts[k] ?? '').trim() === '');

const containment = {
  editor:true,
  parts(state) {
    return Object.fromEntries(RECT.map(([k]) => [k, state.value?.[k]]));
  },
  read(parts, state) {
    if (parts.__op === 'clear') return state.value == null ? {same:true} : {reset:true};
    if (emptyRectangle(parts)) return state.value == null ? {same:true} : {reset:true};
    const result = rectangle(parts);
    const {rect} = result;
    if (!rect) return result;
    return RECT.every(([key]) => rect[key] === state.value?.[key]) ? {same:true} : {value:rect};
  },
  // The operation measures the picked edges in its current chart.
  title:'Stay inside',
  pickProblem(feature, geo) {
    return geo?.envelopeEdges(feature)?.length ? null : 'Pick model geometry with edges';
  },
  has(state, feature, geo) {
    const saved = state?.value?.edges;
    const edges = geo?.envelopeEdges(feature);
    return Boolean(saved?.length && edges?.length && same([...saved].sort(), [...edges].sort()));
  },
  toggle(state, feature, name, geo) {
    if (this.has(state, feature, geo)) return null;
    const edges = geo?.envelopeEdges(feature);
    return edges?.length ? {edges} : undefined;
  },
};

// Zones to keep away from. It can be the live field: clicks on the part then
// add a zone around a feature, or take its zone away.
const avoid = {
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

const tabPositions = {
  parts(state) {
    const rows = Array.isArray(state.value) ? state.value : [];
    return {rows:rows.map((row) => Array.isArray(row) ? [row[0] ?? '', row[1] ?? ''] : ['', ''])};
  },
  read(parts, state) {
    const rows = parts.rows.map((row) => row.map(number));
    if (rows.some((row) => !row.every(Number.isFinite))) {
      const invalid = parts.rows.some((row) => row.some((raw) =>
        String(raw ?? '').trim() !== '' && !Number.isFinite(number(raw))));
      return {draft:parts, error:invalid ? 'Enter finite X and Y coordinates.' : undefined};
    }
    return same(rows, this.parts(state).rows) ? {same:true} : {value:rows};
  },
};

// Operation heights (Fusion's clearance, retract, feed, top and bottom).
// Heights inherit the strategy's named datum or rule until the operator
// writes a reference and signed offset. A reset removes only that slot.
export const CHAMFER = new Set(['chamferWidth', 'chamferDiameter']);
export const SELECTION = 'selection';
const RETRACTION = [['', 'Automatic'], ['minimum', 'Stay low between passes'], ['full', 'Up to retract between passes']];

// A set level that is not a single plane (hole-relative, chamfer), in words.
function resolved(r) {
  if (!r) return '';
  if (r.disabled) return 'off';
  if (r.hole) return `hole ${r.hole}${r.offset ? ` ${r.offset > 0 ? '+' : '−'} ${num(Math.abs(r.offset), 2)}` : ''}`;
  const chamfer = Object.keys(r).find((k) => CHAMFER.has(k));
  return chamfer ? `chamfer ${num(r[chamfer], 2)}` : '';
}


const heights = {
  // The editor sends every remaining pin. Clear matching numeric aliases as
  // part of the same request so an old absolute depth cannot survive Reset.
  editBody(key, value) {
    return value == null ? {reset:[key]} : {reset:[key], params:{[key]:value}};
  },
  slots(ctx) { return heightSlots(ctx.kind?.schema?.heights, ctx.readouts?.heights).filter(slot => slot.supported); },
  parts(state, ctx) {
    const v = state.value ?? {};
    const p = {retraction:v.retraction ?? '', tip:v.drillTipThroughBottom == null ? '' : v.drillTipThroughBottom ? 'through' : 'stop', breakThrough:v.breakThroughDepth ?? ''};
    for (const slot of this.slots(ctx)) {
      const one = v[slot.key] ?? {};
      // A reference default remains live. Never copy a resolved Z out of the
      // last plan when another height changes or the operation is duplicated.
      p[`${slot.key}.from`] = one.from ?? slot.defaultFrom ?? '';
      p[`${slot.key}.offset`] = one.offset ?? (one.from ? '' : slot.defaultOffset ?? '');
      p[`${slot.key}.value`] = one.value ?? '';
    }
    return p;
  },
  read(changed, state, ctx) {
    const parts = {...this.parts(state, ctx), ...changed};
    const value = {};
    for (const slot of this.slots(ctx)) {
      const from = parts[`${slot.key}.from`];
      if (!from) continue;
      const one = {from};
      const raw = String(parts[`${slot.key}.offset`] ?? '').trim();
      if (from !== 'disabled' && raw !== '') {
        const offset = number(raw);
        if (!Number.isFinite(offset)) return {draft:parts, error:`Enter the ${slot.label.toLowerCase()} offset in mm, or leave it empty.`};
        if (offset) one.offset = offset;
      }
      if (!state.value?.[slot.key] && ctx.pin !== slot.key &&
          from === slot.defaultFrom && (one.offset ?? 0) === (slot.defaultOffset ?? 0)) continue;
      if (CHAMFER.has(from)) {
        const size = number(parts[`${slot.key}.value`]);
        if (!(size > 0)) return {draft:parts, part:`${slot.key}.value`, error:'Enter the chamfer size in mm.'};
        one.value = size;
      }
      if (from === SELECTION) {
        const point = ctx.picked?.[slot.key] ?? state.value?.[slot.key]?.point;
        if (!point) return {draft:parts, part:`${slot.key}.point`, error:`Pick the point for the ${slot.label.toLowerCase()} on the part.`};
        one.point = point;
      }
      value[slot.key] = one;
    }
    if (parts.retraction) value.retraction = parts.retraction;
    if (parts.tip) {
      if (!ctx.kind?.schema?.heights?.throughBottom) return {draft:parts, error:'This cycle does not support a hole exit setting.'};
      if (CHAMFER.has(value.bottom?.from)) return {draft:parts, error:'Use the cycle default exit for a chamfer depth.'};
      value.drillTipThroughBottom = parts.tip === 'through';
    }
    if (value.drillTipThroughBottom) {
      const raw = String(parts.breakThrough ?? '').trim();
      if (raw !== '') {
        const depth = number(raw);
        if (!Number.isFinite(depth) || depth < 0) return {draft:parts, error:'Break-through depth is 0 mm or more.'};
        // Zero deliberately requests full diameter at the bottom. With no
        // depth the operation uses its configured breakthrough allowance.
        value.breakThroughDepth = depth;
      }
    }
    if (!Object.keys(value).length) return state.value == null ? {same:true} : {reset:true};
    return same(value, state.value) ? {same:true} : {value};
  },
  // A coordinate relative to the origin is not an incremental offset.
  // Selecting another datum keeps a signed offset. Reset alone restores
  // the strategy's datum and its offset.
  referencePatch(parts, ctx, key, from) {
    const patch = {[`${key}.from`]:from};
    if (from === 'origin' || from === 'disabled' ||
        parts[`${key}.from`] === 'disabled' || parts[`${key}.from`] === 'origin') {
      patch[`${key}.offset`] = 0;
    }
    return patch;
  },
  // A point picked on the part (model frame). With a slot, that height now
  // comes from the picked point, keeping its offset; without one, every
  // height set from the selection takes the point.
  pick(parts, state, ctx, point, slot) {
    if (slot) parts = {...parts, ...this.referencePatch(parts, ctx, slot, SELECTION)};
    const keys = slot ? [slot] : this.slots(ctx).filter((s) => parts[`${s.key}.from`] === SELECTION).map((s) => s.key);
    return this.read(parts, state, {...ctx, picked:Object.fromEntries(keys.map((key) => [key, point]))});
  },
  // A height that now comes from a named reference (a snap on the stock or
  // model box), keeping its offset.
  pickFrom(parts, state, ctx, from, slot) {
    return this.read({...parts, ...this.referencePatch(parts, ctx, slot, from)}, state, {...ctx, pin:slot});
  },
};

// The same parts and active references that read() consumes. Empty limits,
// automatic levels and inherited offsets are complete without a number.
export function requiredParts(control, parts, state, ctx) {
  const rows = [];
  const add = (part, label, value = parts[part]) => rows.push({part, label, value});
  if (control === boundary && parts.mode !== 'none') {
    if (parts.mode === 'rectangle') RECT.forEach(([part, label]) => add(part, label));
    add('offset', 'Additional offset');
  } else if (control === containment && !emptyRectangle(parts)) {
    RECT.forEach(([part, label]) => add(part, label));
  } else if (control === heights) {
    for (const {key, label} of heights.slots(ctx)) {
      const from = parts[`${key}.from`];
      if (CHAMFER.has(from)) add(`${key}.value`, `${label} size`);
      if (from === SELECTION) add(`${key}.point`, `${label} point`, state.value?.[key]?.point);
    }
  } else if (control === tabPositions) {
    if (!parts.rows.length) add('add', 'Tab position', null);
    parts.rows.forEach((row, i) => ['X', 'Y'].forEach((axis, j) => add(`${i}.${j}`, `${axis} of tab ${i + 1}`, row[j])));
  }
  return rows;
}

// A height draft carries only edited inputs. Rebase other slots when the
// current geometry or machining choice changes their suggested references.
export function compoundParts(control, state, ctx, draft) {
  if (control === heights) return {...heights.parts(state, ctx), ...draft?.changes};
  return draft?.parts ?? control.parts?.(state, ctx);
}

export const compound = {boundary, height, containment, avoid, heights, tabPositions};
