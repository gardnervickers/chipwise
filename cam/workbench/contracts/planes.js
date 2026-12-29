// Operation heights as levels and planes. The kind's schema says which
// heights it takes; the plan's heights readout says where each one is: the
// level a height the user set resolved to, and for a height left automatic,
// the level the toolpath actually used. Levels are along the operation's own
// axis, in the chart the readout describes ({originModel, rotation} with
// rotation rows being the chart axes in the model frame). An operation that
// turns the part while it cuts has a cylinder chart ({surface:'cylinder',
// point, axis, along}) instead: its levels are radii from the rotary axis and
// its heights are cylinders about it. A fixed-axis operation on a rotary also
// says where the part turns to its orientation: a safe cylinder about the
// rotary, or a sphere about the pivot, outside which the tool waits.
import { num, sentence } from '../src/lib/format.ts';
import { toWork } from './items.js';
import { point3, pointFrame, pointText } from '../src/lib/partPoint.ts';

// One colour per height, in the order the schema lists them.
export const HEIGHT_COLORS = ['#8fd6ff', '#b9a7ff', '#f5a524', '#7ee0b5', '#ff9d7a'];

const level = (z) => num(z, 3);

// How a height the user set was defined, in words.
function definition(set, slot) {
  if (set.from === 'disabled') return 'switched off';
  const ref = slot.references?.find((r) => r.value === set.from);
  const name = (ref?.label ?? set.from).toLowerCase();
  const off = Number(set.offset) || 0;
  return off ? `${level(Math.abs(off))} ${off > 0 ? 'above' : 'below'} ${name}` : name;
}

// Whether a chart's levels are radii from a rotary axis.
export const radial = (chart) => chart?.surface === 'cylinder';

// Colour of the surface a fixed-axis operation turns to its orientation inside.
export const BETWEEN_COLOR = '#c7c7c7';

// Both levels are in the toolpath's own chart. A depth or radius difference
// does not establish the thickness or even the presence of remaining stock.
export function cutDepthComparison(readout, drill) {
  // These are distances from the mouths. A stepped pilot's cylindrical
  // length and the Z coordinate of the deepest tip are separate measures.
  if (Number.isFinite(drill?.fullDiameterMm) && Number.isFinite(drill?.tipTravelMm)) {
    return `Max travel · full diameter ${level(drill.fullDiameterMm)} mm · tip ${level(drill.tipTravelMm)} mm`;
  }
  const wanted = readout?.bottom?.z ?? readout?.levels?.bottomLimit;
  const cut = readout?.used?.bottom?.z;
  if (!Number.isFinite(wanted) || !Number.isFinite(cut) || level(wanted) === level(cut)) return '';
  const delta = cut - wanted;
  if (Math.abs(delta) < .0005) return '';
  const around = radial(readout.chart);
  const direction = around ? (delta > 0 ? 'outside' : 'inside') : (delta > 0 ? 'above' : 'below');
  return `Deepest cut ${around ? 'R' : 'Z'} ${level(cut)} · ${level(Math.abs(delta))} mm ${direction} bottom`;
}

// A machining choice can change the live reference for an untouched
// height. Use the same default for the editor, plane labels and dragging,
// without mutating the shared kind or pinning a computed Z to the job.
export function heightSlots(block, readout) {
  return (block?.heights ?? []).map(slot => {
    const from = readout?.[slot.key]?.defaultFrom;
    return from ? {...slot, defaultFrom:from} : slot;
  });
}

// One row per height the kind takes: its level now and where it came from.
// About a rotary axis the plan's other levels show too, read-only. A row
// for the safe surface between orientations follows when there is one.
export function heightLevels(block, value, readout) {
  const around = radial(readout?.chart);
  const rows = heightSlots(block, readout).map((slot, i) => ({slot, color:HEIGHT_COLORS[i % HEIGHT_COLORS.length]}))
    .filter(({slot}) => slot.supported || around && readout?.used?.[slot.key])
    .map(({slot, color}) => {
      const set = value?.[slot.key];
      const now = readout?.[slot.key];
      const used = readout?.used?.[slot.key];
      if (set) {
        const z = now?.z ?? null;
        return {key:slot.key, label:slot.label, color, set:true, z, high:null,
          source:`Set by you · ${definition(set, slot)}`, pending:z == null && !now};
      }
      if (slot.defaultFrom) {
        const z = now?.z ?? used?.z ?? null;
        const source = definition({from:slot.defaultFrom, offset:slot.defaultOffset}, slot);
        return {key:slot.key, label:slot.label, color, set:false, z, high:now?.high ?? (now?.z == null ? used?.high : null),
          source:`Default · ${source}`, pending:z == null};
      }
      if (Number.isFinite(now?.z) && now.how) {
        return {key:slot.key, label:slot.label, color, set:false, z:now.z, high:now.high ?? null,
          source:`Auto · ${now.how}`, pending:false};
      }
      const limit = slot.key === 'bottom' ? readout?.levels?.bottomLimit : null;
      if (Number.isFinite(limit)) {
        return {key:slot.key, label:slot.label, color, set:false, z:limit, high:null,
          source:'Auto · depth limit', pending:false};
      }
      return {key:slot.key, label:slot.label, color, set:false, z:used?.z ?? null, high:used?.high ?? null,
        source:used ? `Auto · ${used.how}` : readout?.chart ? 'Auto · this toolpath makes no such move' : 'Auto · shown once planned', pending:false};
    });
  if (around) for (const row of rows) row.radial = true;
  const between = readout?.used?.between;
  if (between) rows.push({key:'between', label:'Turn clearance', color:BETWEEN_COLOR, set:false, z:between.radius, high:null,
    radial:true, surface:between, source:`Auto · ${between.how}`, pending:false});
  return rows;
}

// The level shown for a row: one number, or the range automatic feed spans.
export function levelText(row) {
  if (row.z == null) return '—';
  const text = row.high != null ? `${level(row.z)} – ${level(row.high)}` : level(row.z);
  return row.radial ? `R ${text}` : text;
}

// A chart point (x, y along the chart axes, z along the tool axis) in the model frame.
export function chartToModel(chart, [x, y, z]) {
  const r = chart.rotation, o = chart.originModel;
  return [0, 1, 2].map((i) => o[i] + r[0][i]*x + r[1][i]*y + r[2][i]*z);
}

// Level of a model-frame point along the chart's tool axis, or its distance
// from the rotary axis for a cylinder chart.
export function levelAt(chart, point) {
  if (radial(chart)) return radiusAt(chart.point, chart.axis, point);
  const r = chart.rotation[2], o = chart.originModel;
  return [0, 1, 2].reduce((sum, i) => sum + (point[i] - o[i])*r[i], 0);
}

const dot = (a, b) => a[0]*b[0] + a[1]*b[1] + a[2]*b[2];
const unit = (v) => { const l = Math.hypot(...v); return v.map((x) => x / l); };
const cross = (a, b) => [a[1]*b[2] - a[2]*b[1], a[2]*b[0] - a[0]*b[2], a[0]*b[1] - a[1]*b[0]];

function radiusAt(point, axis, p) {
  const d = p.map((v, i) => v - point[i]);
  const along = dot(d, axis);
  return Math.hypot(...d.map((v, i) => v - along*axis[i]));
}

// Two unit vectors across an axis.
function across(axis) {
  const seed = Math.abs(axis[0]) < 0.9 ? [1, 0, 0] : [0, 1, 0];
  const u = unit(cross(axis, seed));
  return [u, cross(axis, u)];
}

const SEGMENTS = 48;

// A cylinder of a radius about a line, between two positions along it: its
// rings and the lines along it as outline, triangles for the sheet, and the
// points labels anchor to.
export function cylinderSurface(point, axis, along, radius) {
  const a = unit(axis), [u, v] = across(a);
  const at = (t, k) => {
    const angle = 2*Math.PI*k/SEGMENTS, c = Math.cos(angle)*radius, s = Math.sin(angle)*radius;
    return [0, 1, 2].map((i) => point[i] + a[i]*t + u[i]*c + v[i]*s);
  };
  const [t0, t1] = along;
  const ring = (t) => Array.from({length:SEGMENTS}, (_, k) => at(t, k));
  const near = ring(t0), far = ring(t1);
  const triangles = [];
  for (let k = 0; k < SEGMENTS; k++) {
    const n = (k + 1) % SEGMENTS;
    triangles.push(near[k], far[k], far[n], near[k], far[n], near[n]);
  }
  const lines = [0, SEGMENTS/4, SEGMENTS/2, 3*SEGMENTS/4].map((k) => [near[k], far[k]]);
  return {corners:[...near, ...far], triangles, loops:[near, far], lines};
}

// A sphere of a radius about a centre: three great circles as outline.
export function sphereSurface(center, radius) {
  const rings = [[[1, 0, 0], [0, 1, 0]], [[0, 1, 0], [0, 0, 1]], [[1, 0, 0], [0, 0, 1]]].map(([u, v]) =>
    Array.from({length:SEGMENTS}, (_, k) => {
      const angle = 2*Math.PI*k/SEGMENTS, c = Math.cos(angle)*radius, s = Math.sin(angle)*radius;
      return [0, 1, 2].map((i) => center[i] + u[i]*c + v[i]*s);
    }));
  const triangles = [];
  const LAT = 16, point = (i, k) => {
    const theta = Math.PI*i/LAT, phi = 2*Math.PI*k/SEGMENTS;
    return [center[0] + radius*Math.sin(theta)*Math.cos(phi), center[1] + radius*Math.sin(theta)*Math.sin(phi), center[2] + radius*Math.cos(theta)];
  };
  for (let i = 0; i < LAT; i++) for (let k = 0; k < SEGMENTS; k++) {
    const a = point(i, k), b = point(i + 1, k), c = point(i + 1, k + 1), d = point(i, k + 1);
    triangles.push(a, b, c, a, c, d);
  }
  return {corners:rings.flat(), triangles, loops:rings, lines:[]};
}

// Where a fixed-axis chart's stock reaches along a line: the stock box's
// corners projected onto it, with a little margin.
function reach(chart, levels, point, axis) {
  const [x0, y0] = chart.min, [x1, y1] = chart.max;
  const zs = [levels?.stockBottom ?? 0, levels?.stockTop ?? 0];
  const ts = [x0, x1].flatMap((x) => [y0, y1].flatMap((y) => zs.map((z) => {
    const p = chartToModel(chart, [x, y, z]);
    return dot(p.map((v, i) => v - point[i]), unit(axis));
  })));
  const pad = Math.max(4, 0.08*(Math.max(...ts) - Math.min(...ts)));
  return [Math.min(...ts) - pad, Math.max(...ts) + pad];
}

// The surface a height row draws as, in the model frame: a plane across the
// tool axis, a cylinder about the rotary or a sphere about the pivot.
export function heightSurface(chart, row, z = row.z, levels = null) {
  const between = row.surface;
  if (between?.surface === 'sphere') return sphereSurface(between.center, between.radius);
  if (between?.surface === 'cylinder') {
    const along = radial(chart) ? padded(chart.along) : reach(chart, levels, between.point, between.axis);
    return cylinderSurface(between.point, between.axis, along, between.radius);
  }
  if (radial(chart)) return cylinderSurface(chart.point, chart.axis, padded(chart.along), z);
  const corners = planeCorners(chart, z);
  return {corners, triangles:[corners[0], corners[1], corners[2], corners[0], corners[2], corners[3]], loops:[corners], lines:[]};
}

function padded([t0, t1]) {
  const pad = Math.max(4, 0.08*(t1 - t0));
  return [t0 - pad, t1 + pad];
}

// The four model-frame corners of a plane at a level, a little wider than the stock.
export function planeCorners(chart, z) {
  const [x0, y0] = chart.min, [x1, y1] = chart.max;
  const pad = Math.max(4, 0.08*Math.max(x1 - x0, y1 - y0));
  return [[x0 - pad, y0 - pad], [x1 + pad, y0 - pad], [x1 + pad, y1 + pad], [x0 - pad, y1 + pad]]
    .map(([x, y]) => chartToModel(chart, [x, y, z]));
}

// How deep a toolpath cuts, for its heights step. A cut that turns the part
// goes down to a radius; a cut at a rotary index goes down along its own
// tool axis; anything else down to a Z in the setup.
export function depthLine(op) {
  const heights = op.readouts?.heights;
  const bottom = heights?.used?.bottom?.z;
  if (radial(heights?.chart) && bottom != null) return `Down to R ${num(bottom, 2)}`;
  const a = op.readouts?.rotaryIndex?.A;
  if (a != null && Math.abs(a) > 1e-6 && bottom != null) return `Down to Z ${num(bottom, 2)} at A${num(a, 1)}`;
  return op.zMin != null ? `Down to Z ${num(op.zMin, 2)}` : '';
}

// The angle in radians that turns the part about a rotary line from its
// setup's pose to the pose an index chart cuts it in: the chart's tool axis
// turned onto the setup's. Null when the chart is not at another index.
export function indexTurn(chart, setupRotation, direction) {
  if (!chart?.rotation || radial(chart) || !setupRotation || !direction) return null;
  const d = unit(direction);
  const flat = (v) => { const along = dot(v, d); return v.map((x, i) => x - along*d[i]); };
  const from = flat(chart.rotation[2]), to = flat(setupRotation[2]);
  if (Math.hypot(...from) < 1e-9 || Math.hypot(...to) < 1e-9) return null;
  const angle = Math.atan2(dot(d, cross(from, to)), dot(from, to));
  return Math.abs(angle) < 1e-6 ? null : angle;
}

// The two projected points are one chart millimetre apart along the tool.
// Looking straight down the tool, the drag has no measurable component.
export function dragLevel(z, [a, b], dx, dy) {
  const x = b.x - a.x, y = b.y - a.y;
  const scale = x*x + y*y;
  if (a.behind || b.behind || !(scale > 0.01)) return null;
  return Math.round((z + (dx*x + dy*y)/scale)*1000)/1000;
}

// Moving an existing plane changes only its offset, including a plane
// tied to a picked point. Keep the strategy's datum on the first drag.
export function movedBottom(heights, stockTop, start, end, slot) {
  const bottom = heights?.bottom ?? (slot?.defaultFrom
    ? {from:slot.defaultFrom, offset:slot.defaultOffset ?? 0} : {from:'stockTop'});
  const origin = heights?.bottom || slot?.defaultFrom ? start - (bottom.offset ?? 0) : stockTop;
  return {...heights, bottom:{...bottom, offset:Math.round((end - origin)*1000)/1000}};
}

// Omitted pieces are in the original part frame, including indexed
// operations. The display setup, not the cutting chart, carries them.
const GAP_COLORS = ['#ffac42', '#be75ff', '#fc79b9', '#04c9c3', '#ff795e', '#90bcff'];
// The first refusal carries its own witness. A preview trace may be
// decimated, associated with a later refusal or absent altogether.
export function firstCutGap(omitted, frame) {
  const reason = omitted?.firstReason?.trim();
  const at = pointFrame(frame) && point3(omitted?.xyzPart) ? toWork(frame, omitted.xyzPart) : null;
  const location = point3(at) ? `Setup ${pointText(at)}` : '';
  return reason || location ? {reason, location} : null;
}

// Repeated passes can reject the same edge many times. Show the first
// location for each distinct cause on that edge, in the display setup.
export function chamferGaps(notes, frame) {
  const seen = new Set();
  const gaps = [];
  for (const {edge, reason, message, location} of notes ?? []) {
    const key = JSON.stringify([edge, reason]);
    if (edge && seen.has(key)) continue;
    const gap = firstCutGap({firstReason:message, xyzPart:location}, frame);
    if (!gap) continue;
    seen.add(key);
    gaps.push(gap);
  }
  return gaps;
}

export function cutGaps(omitted, frame) {
  return (omitted?.causes ?? []).map(({code, count, reason}, i) => {
    const traces = pointFrame(frame) ? (omitted.tracesPart ?? []).filter(t =>
      t.code === code && t.tips?.length && t.tips.every(point3)) : [];
    const points = traces.flatMap(trace => trace.tips.map(p => toWork(frame, p)));
    const shown = traces.length < count ? ` · ${traces.length} shown` : '';
    return {code, color:GAP_COLORS[i % GAP_COLORS.length], points,
      label:`${count} · ${sentence(reason)}${shown}`};
  });
}

// Only display published decisions. Neither a residual stock estimate nor
// the change in depth between two unrelated sites describes a skipped cut.
export function pathNotes(readouts) {
  const notes = [];
  const opening = readouts?.roughingStart;
  if (opening?.fallbackReason) {
    const [x,y,z] = opening.site.map(level);
    notes.push({title:'Automatic entry used',
      detail:`Prepared start at operation X${x} Y${y} Z${z} mm unavailable. ${opening.fallbackReason}`});
  }
  const omitted = readouts?.cutOmissions;
  if (omitted?.count > 0) {
    notes.push({title:`${omitted.count} cut ${omitted.count === 1 ? 'section' : 'sections'} omitted`,
      detail:omitted.causes?.map(({count,reason}) => `${count} · ${sentence(reason)}`).join(' · ') || omitted.firstReason || ''});
  }
  const trims = readouts?.avoidance?.filter(span => span.action === 'trimmed') ?? [];
  if (trims.length) {
    const length = trims.reduce((total, span) => total + span.length_mm, 0);
    notes.push({title:`${level(length)} mm of cutting path trimmed`, detail:trims[0].text});
  }
  const limits = readouts?.drillDepths?.pointLimits;
  if (limits?.length) {
    const worst = limits.reduce((a, b) => a.shortfallMm >= b.shortfallMm ? a : b);
    const varying = limits.some(site => level(site.shortfallMm) !== level(worst.shortfallMm));
    const count = limits.length > 1 ? `${limits.length} holes · ${varying ? 'up to ' : ''}` : '';
    notes.push({title:`${count}${level(worst.shortfallMm)} mm short at full diameter`,
      detail:`The drill point limits the cylindrical depth. Full diameter ${level(worst.fullDiameterMm)} mm of ${level(worst.targetMm)} mm requested after allowance. Tip travel ${level(worst.tipTravelMm)} mm.`});
  }
  return notes;
}
