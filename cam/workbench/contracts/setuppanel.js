// The job and setup panels: the machine for the job, the bodies of the
// file, and one setup at a time in three tabs (WCS, Stock, Workholding).
// Pure: HTML from the job snapshot and the panel's own state, plus the
// mapping between the setup's axes (what the panel shows) and the model's
// (what the job stores). Buttons carry data-sp="<action>" and main.js acts.

const AX = ['X', 'Y', 'Z'];
const MODEL_SIDES = [['minX', 'maxX'], ['minY', 'maxY'], ['bottom', 'top']];
const r1 = (v) => Math.round(v * 10) / 10;
const mm = (v) => `${r1(v)}`;

// For each setup axis, the model axis it runs along and which way.
export function axisMap(rotation) {
  const rows = rotation ?? [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
  return rows.map((row) => {
    const k = [0, 1, 2].reduce((best, i) => Math.abs(row[i]) > Math.abs(row[best]) ? i : best, 0);
    return {k, s: Math.sign(row[k]) || 1};
  });
}

// The model-side allowances of an offset stock: [[min, max] per model axis].
function modelAllowances(stock) {
  const side = stock?.sides ?? 0, per = stock?.perSide ?? {};
  return [[per.minX ?? side, per.maxX ?? side], [per.minY ?? side, per.maxY ?? side], [stock?.bottom ?? 0, stock?.top ?? 0]];
}

// Relative stock as the panel shows it: per setup axis, which side gets the
// allowance (n: minus, c: both, p: plus) and how much.
export function relativeRows(stock, rotation) {
  const model = modelAllowances(stock);
  return axisMap(rotation).map(({k, s}, i) => {
    const [lo, hi] = s > 0 ? model[k] : [model[k][1], model[k][0]];
    const side = Math.abs(lo - hi) < 1e-9 ? 'c' : lo > 0 && hi > 0 ? (lo > hi ? 'n' : 'p') : lo > 0 ? 'n' : 'p';
    return {axis: AX[i], side, amt: Math.max(lo, hi)};
  });
}

// The stock setting for relative rows in setup axes.
export function relativeStock(rows, rotation) {
  const model = [[0, 0], [0, 0], [0, 0]];
  axisMap(rotation).forEach(({k, s}, i) => {
    const {side, amt} = rows[i];
    const lo = side === 'p' ? 0 : amt, hi = side === 'n' ? 0 : amt;
    model[k] = s > 0 ? [lo, hi] : [hi, lo];
  });
  return {mode: 'offset', perSide: {minX: model[0][0], maxX: model[0][1], minY: model[1][0], maxY: model[1][1]},
    bottom: model[2][0], top: model[2][1]};
}

// A model-axis triple shown in setup axes, and back.
export const toSetup = (v, rotation) => axisMap(rotation).map(({k}) => v[k]);
export function toModel(v, rotation) {
  const out = [0, 0, 0];
  axisMap(rotation).forEach(({k}, i) => { out[k] = v[i]; });
  return out;
}
const modelAxisOf = (setupAxis, rotation) => 'xyz'[axisMap(rotation)['xyz'.indexOf(setupAxis)].k];
const setupAxisOf = (modelAxis, rotation) => 'xyz'[axisMap(rotation).findIndex(({k}) => k === 'xyz'.indexOf(modelAxis))];

// What the stock is, in the panel's words.
export function stockKind(stock, bodies) {
  if (bodies?.selection?.stock != null) return {kind: 'body', mode: ''};
  if (stock?.mode === 'cylinder') return {kind: 'round', mode: stock.grow != null ? 'rel' : 'fixed'};
  if (stock?.mode === 'box' || stock?.mode === 'explicit') return {kind: 'box', mode: 'fixed'};
  return {kind: 'box', mode: 'rel'};
}

// The radius that just holds the part's section across a round bar's axis.
function sectionRadius(partBounds, k) {
  const [a, b] = [0, 1, 2].filter((i) => i !== k);
  const w = partBounds.max[a] - partBounds.min[a], d = partBounds.max[b] - partBounds.min[b];
  return Math.hypot(w, d) / 2;
}

// A round stock setting: relative grows the part's section by `radial` (the
// server's `grow`, so the bar follows a changed model), the ends by `ends`;
// fixed has its own diameter and length.
export function roundStock({axis, mode, radial = 2, ends = 1, diameter, length}, modelBounds) {
  const k = 'xyz'.indexOf(axis);
  if (mode === 'rel') return {mode: 'cylinder', axis, grow: radial, ends};
  const extent = modelBounds.max[k] - modelBounds.min[k];
  return {mode: 'cylinder', axis, diameter: diameter ?? Math.ceil(2 * sectionRadius(modelBounds, k) + 4),
    height: Math.max(length ?? extent + 2, extent)};
}

// A round bar's diameter: its own, or the part's section grown all round.
export function roundDiameter(stock, modelBounds) {
  if (stock?.grow == null || !modelBounds) return stock?.diameter;
  return 2 * (sectionRadius(modelBounds, 'xyz'.indexOf(stock.axis ?? 'z')) + stock.grow);
}

// What is wrong with a value for a setup's workholding, with one that
// would do; null when it is fine. A vise grips no deeper than the stock.
export function setupValueProblem(setup, path, value) {
  if (!/^(vise\.|fixtureClearance$)/.test(path)) return null;
  const n = Number(value);
  if (!Number.isFinite(n) || n < 0) return {invalid:'Enter a size in mm, 0 or more.', suggested:null};
  if (path === 'vise.gripDepth') {
    const tall = setup?.stockSize?.[2];
    if (n <= 0) return {invalid:'Grip depth must be more than 0 mm.', suggested:Math.min(6, tall ?? 6)};
    if (tall != null && n > tall + 1e-9) return {invalid:`At most ${mm(tall)} mm: the stock is ${mm(tall)} mm tall.`, suggested:Math.floor(tall)};
  }
  return null;
}

const ROLES = [['part', 'Part'], ['stock', 'Stock'], ['fixture', 'Fixture']];

const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

// What a newer version of the model changes, from the server's report:
// lines for what changed, and what loses a pick it was attached to.
export function reimportLines(report, names, features = []) {
  const changed = [];
  const {faces = {}, edges = {}, size} = report ?? {};
  if (size?.before && size?.after && size.before.some((v, i) => Math.abs(v - size.after[i]) > 0.005)) {
    changed.push(`Size ${size.before.map(mm).join(' × ')} → ${size.after.map(mm).join(' × ')} mm`);
  }
  // Moved faces said by the feature they make, and how far when the
  // server says: "Hole Ø5 · 8 deep moved +6 mm X".
  const moved = new Set(faces.movedIds ?? []);
  const named = new Set();
  // The feature with the most faces first: a hole before its top edge.
  for (const f of [...features].sort((a, b) => (b.faces?.length ?? 0) - (a.faces?.length ?? 0))) {
    const ids = (f.faces ?? []).map((x) => Number(String(x).replace(/^\D+/, '')));
    if (!ids.length || !ids.every((id) => moved.has(id))) continue;
    if (ids.some((id) => named.has(id))) continue;
    ids.forEach((id) => named.add(id));
    const by = faces.movedBy?.[ids[0]];
    const shift = by ? AX.map((a, i) => Math.abs(by[i]) > 0.005 ? `${by[i] > 0 ? '+' : '−'}${mm(Math.abs(by[i]))} mm ${a}` : '').filter(Boolean).join(', ') : '';
    changed.push(`${f.name} moved${shift ? ` ${shift}` : ''}`);
  }
  const loose = (faces.movedIds ? [...moved].filter((id) => !named.has(id)).length : faces.moved) ?? 0;
  if (loose) changed.push(plural(loose, 'face moved', 'faces moved'));
  if (faces.lost) changed.push(plural(faces.lost, 'face changed shape or gone', 'faces changed shape or gone'));
  // Edges follow their faces; they only say something when no face did.
  if (!faces.moved && !faces.lost && (edges.moved || edges.lost)) changed.push(plural(edges.moved + edges.lost, 'edge changed', 'edges changed'));
  // One line per setup or toolpath, however many of its picks were lost.
  const lost = new Map();
  for (const {kind, id, picks} of report?.detached ?? []) {
    const key = `${kind}:${id}`;
    lost.set(key, {kind, id, picks:new Set([...(lost.get(key)?.picks ?? []), ...picks])});
  }
  const detached = [...lost.values()].map(({kind, id, picks}) => kind === 'body'
    ? `${ROLES.find(([role]) => role === id)?.[1] ?? id} body selection will be cleared`
    : `${names(kind, id)}: ${plural(picks.size, 'pick')} to make again`);
  return {changed, detached};
}

const AXIS_ROWS = {zx: ['z', 'x'], zy: ['z', 'y'], xy: ['x', 'y']};

// Where an axis of the setup comes from, in words.
function axisSource(setup, axis) {
  const rows = setup.frame?.rotation ?? [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
  const dir = rows['xyz'.indexOf(axis)];
  const from = setup.axes?.[axis]?.from;
  const k = [0, 1, 2].find((i) => Math.abs(dir[i]) > 0.999);
  const along = k != null ? `Model ${dir[k] > 0 ? '+' : '−'}${AX[k]}` : 'At an angle';
  if (from?.face != null) return `Face · ${along}`;
  if (from?.edge != null) return `Edge · ${along}`;
  return along;
}

// Where the A axis comes from, in words.
// A new job can infer the part from the one remaining solid of its
// product. Other assembly products are offered separately.
export function needsPartBody(job, bodies) {
  const selection = bodies?.selection;
  if (job?.setups?.length || selection?.part != null) return false;
  const consumed = new Set([selection?.stock, selection?.fixture]);
  return (bodies?.bodies ?? []).filter((body) => body.product == null && !consumed.has(body.id)).length > 1;
}

export function rotaryWords(axis) {
  if (!axis) return '';
  const k = [0, 1, 2].find((i) => Math.abs(axis.direction?.[i] ?? 0) > 0.999);
  const along = k != null ? `along Model ${AX[k]}` : 'at an angle';
  if (axis.source === 'set') return `${axis.edge != null ? 'Edge' : axis.face != null ? 'Face' : 'Set'} · ${along}`;
  const from = {bar: 'The bar', cylinder: 'Largest round face', longestAxis: 'Longest side'}[axis.suggestedFrom] ?? 'Suggested';
  return `${from} · ${along}`;
}

// The axis a 4th-axis setup turns the part about by default: round stock's
// own axis, else the server's candidate that reaches the most holes, then
// the longest, as a bar is held.
export function defaultBarAxis(candidates, stock) {
  if (stock?.mode === 'cylinder' && stock.axis) return stock.axis;
  if (!candidates?.length) return 'x';
  return candidates.reduce((a, b) => (b.holesReached > a.holesReached || b.holesReached === a.holesReached && b.length > a.length + 1e-6 ? b : a)).axis;
}

// The model axis a line runs along, or null when it runs at an angle.
export function lineAxis(direction) {
  const k = [0, 1, 2].find((i) => Math.abs(direction?.[i] ?? 0) > 0.999);
  return k == null ? null : 'xyz'[k];
}

// A round bar's size from the box that holds it in the setup's axes.
export function barSize(box, stock, rotation) {
  const along = axisMap(rotation).findIndex(({k}) => k === 'xyz'.indexOf(stock?.axis ?? 'z'));
  return `Ø${mm(box[(along + 1) % 3])} × ${mm(box[along])}`;
}

export { modelAxisOf };
