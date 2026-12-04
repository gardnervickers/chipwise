// Operation heights as levels and planes. The kind's schema says which
// heights it takes; the plan's heights readout says where each one is: the
// level a height the user set resolved to, and for a height left automatic,
// the level the toolpath actually used. Levels are along the operation's own
// axis, in the chart the readout describes ({originModel, rotation} with
// rotation rows being the chart axes in the model frame).
import { num } from '../format.js';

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

// One row per height the kind takes: its level now and where it came from.
export function heightLevels(block, value, readout) {
  return (block?.heights ?? []).map((slot, i) => ({slot, color:HEIGHT_COLORS[i % HEIGHT_COLORS.length]}))
    .filter(({slot}) => slot.supported)
    .map(({slot, color}) => {
      const set = value?.[slot.key];
      const now = readout?.[slot.key];
      const used = readout?.used?.[slot.key];
      if (set) {
        const z = now?.z ?? null;
        // A bottom the toolpath could not reach says where its cuts stop.
        const short = slot.key === 'bottom' && z != null && used && used.z > z + 0.01;
        return {key:slot.key, label:slot.label, color, set:true, z, high:null,
          source:`Set by you · ${definition(set, slot)}${short ? ` · cuts stop at ${level(used.z)}` : ''}`, pending:z == null && !now};
      }
      return {key:slot.key, label:slot.label, color, set:false, z:used?.z ?? null, high:used?.high ?? null,
        source:used ? `Auto · ${used.how}` : readout?.chart ? 'Auto · this toolpath makes no such move' : 'Auto · shown once planned', pending:false};
    });
}

// The level shown for a row: one number, or the range automatic feed spans.
export function levelText(row) {
  if (row.z == null) return '—';
  return row.high != null ? `${level(row.z)} – ${level(row.high)}` : level(row.z);
}

// A chart point (x, y along the chart axes, z along the tool axis) in the model frame.
export function chartToModel(chart, [x, y, z]) {
  const r = chart.rotation, o = chart.originModel;
  return [0, 1, 2].map((i) => o[i] + r[0][i]*x + r[1][i]*y + r[2][i]*z);
}

// Level of a model-frame point along the chart's tool axis.
export function levelAt(chart, point) {
  const r = chart.rotation[2], o = chart.originModel;
  return [0, 1, 2].reduce((sum, i) => sum + (point[i] - o[i])*r[i], 0);
}

// The four model-frame corners of a plane at a level, a little wider than the stock.
export function planeCorners(chart, z) {
  const [x0, y0] = chart.min, [x1, y1] = chart.max;
  const pad = Math.max(4, 0.08*Math.max(x1 - x0, y1 - y0));
  return [[x0 - pad, y0 - pad], [x1 + pad, y0 - pad], [x1 + pad, y1 + pad], [x0 - pad, y1 + pad]]
    .map(([x, y]) => chartToModel(chart, [x, y, z]));
}
