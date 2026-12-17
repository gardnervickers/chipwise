// The job and setup panels: the machine for the job, the bodies of the
// file, and one setup at a time in three tabs (WCS, Stock, Workholding).
// Pure: HTML from the job snapshot and the panel's own state, plus the
// mapping between the setup's axes (what the panel shows) and the model's
// (what the job stores). Buttons carry data-sp="<action>" and main.js acts.

const AX = ['X', 'Y', 'Z'];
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

// Stock dimensions are expressed on model axes. A work frame can label them
// only when it is a signed permutation of those axes.
export function stockRotation(rotation) {
  if (!rotation) return null;
  const axes = axisMap(rotation);
  return new Set(axes.map(({k}) => k)).size === 3 &&
    axes.every(({k}, i) => Math.abs(rotation[i][k]) > 1 - 1e-9 &&
      rotation[i].every((v, j) => j === k || Math.abs(v) < 1e-9)) ? rotation : null;
}

const centered = () => ({anchor:'center', offset:0});

export function orientPlacement(place, sign) {
  if (sign > 0) return place;
  if (place.anchor === 'center') return {anchor:'center', offset:-place.offset || 0};
  return {anchor:place.anchor === 'minus' ? 'plus' : 'minus', offset:place.offset};
}

export function stockSpan(bounds) {
  return bounds.max.map((v, i) => v - bounds.min[i]);
}

// The excess outside the two model faces for a given total and placement.
export function stockMargins(extra, {anchor, offset}) {
  const low = anchor === 'minus' ? offset : anchor === 'plus' ? extra - offset : extra / 2 + offset;
  return [low, extra - low];
}

export function alignStock(extra, place, anchor, low = 0, high = 0) {
  if (anchor === place.anchor) return place;
  const offset = anchor === 'minus' ? low : anchor === 'plus' ? high
    : Math.max(low - extra / 2, Math.min(0, extra / 2 - high));
  return {anchor, offset};
}

export function minimumExtra(place, low = 0, high = 0) {
  if (place.anchor === 'center') return Math.max(2 * (low - place.offset), 2 * (high + place.offset));
  return place.offset + (place.anchor === 'minus' ? high : low);
}

export function stockFaceRate(place, sign) {
  if (place.anchor === 'center') return 0.5;
  return place.anchor === (sign > 0 ? 'plus' : 'minus') ? 0 : 1;
}

export function resizeStockPreview(grab, travel) {
  const delta = Math.round(travel * 2 / grab.rate) / 2;
  const value = Math.max(Math.min(grab.min, grab.value), grab.value + delta);
  const grow = value - grab.value;
  const box = {min:[...grab.base.min], max:[...grab.base.max]};
  if (grab.radialAxis != null) {
    for (const i of [0, 1, 2].filter((i) => i !== grab.radialAxis)) {
      box.min[i] -= grow / 2;
      box.max[i] += grow / 2;
    }
  } else {
    box.min[grab.i] -= grow * grab.lowRate;
    box.max[grab.i] += grow * grab.highRate;
  }
  return {box, value};
}

// Decode older offset and coordinate-box jobs without dropping any allowance.
export function boxStock(stock, bounds, mode = stockKind(stock).mode) {
  const span = stockSpan(bounds);
  let extra, placement;
  if (stock.mode === 'box') {
    extra = stock.extra ?? stock.size.map((v, i) => v - span[i]);
    placement = stock.placement ?? span.map(centered);
  } else {
    const sides = stock.mode === 'explicit' ? span.map((_, i) => [bounds.min[i] - stock.min[i], stock.max[i] - bounds.max[i]])
      : modelAllowances(stock);
    extra = sides.map(([lo, hi]) => lo + hi);
    placement = sides.map(([lo, hi]) =>
      lo > 0 && hi === 0 ? {anchor:'plus', offset:0}
      : hi > 0 && lo === 0 ? {anchor:'minus', offset:0}
      : {anchor:'center', offset:(lo - hi) / 2});
  }
  const dimension = mode === 'rel' ? {extra} : {size:stock.size ?? extra.map((v, i) => span[i] + v)};
  return {mode:'box', ...dimension, placement};
}

export function boxRows(stock, bounds, rotation) {
  const rot = stockRotation(rotation);
  const box = boxStock(stock, bounds);
  const span = stockSpan(bounds);
  return axisMap(rot).map(({k, s}, i) => ({
    axis:AX[i], k, s, place:orientPlacement(box.placement[k], s), partSize:span[k],
    value:(box.extra ?? box.size)[k],
  }));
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
  if (stock?.mode === 'box' && stock.extra != null) return {kind: 'box', mode: 'rel'};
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
  if (faces.resizedIds?.length) changed.push(plural(faces.resizedIds.length, 'face resized', 'faces resized'));
  if (edges.resizedIds?.length) changed.push(plural(edges.resizedIds.length, 'edge resized', 'edges resized'));
  if (faces.lost) changed.push(plural(faces.lost, 'face changed shape or gone', 'faces changed shape or gone'));
  // Edges follow their faces; they only say something when no face did.
  if (!faces.moved && !faces.lost && (edges.moved || edges.lost)) changed.push(plural(edges.moved + edges.lost, 'edge changed', 'edges changed'));
  // One line per setup or toolpath, however many of its picks were lost.
  const lost = new Map();
  for (const {kind, id, picks} of report?.detached ?? []) {
    const key = `${kind}:${id}`;
    lost.set(key, {kind, id, picks:new Set([...(lost.get(key)?.picks ?? []), ...picks])});
  }
  const detached = [...lost.values()].map(({kind, id, picks}) => {
    if (kind === 'job') return `The original STEP product for ${id} does not match this job`;
    if (kind === 'body') return `${ROLES.find(([role]) => role === id)?.[1] ?? id} body selection will be cleared`;
    return `${names(kind, id)} · Reselect ${[...picks].join(', ')}`;
  });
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
  return axis.source === 'stock' ? `The bar · ${along}` : '';
}

// Round stock already has an axis. Otherwise the explicit 4th-axis
// command starts along X, independent of faces, holes and proportions.
export function defaultBarAxis(stock) {
  return stock?.mode === 'cylinder' && stock.axis ? stock.axis : 'x';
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
