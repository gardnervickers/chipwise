// The job and setup panels: the machine for the job, the bodies of the
// file, and one setup at a time in three tabs (WCS, Stock, Workholding).
// Pure: HTML from the job snapshot and the panel's own state, plus the
// mapping between the setup's axes (what the panel shows) and the model's
// (what the job stores). Buttons carry data-sp="<action>" and main.js acts.
import { h } from '../format.js';
import { originWords } from './snaps.js';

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

// ---------- HTML ----------

const seg = (items, value, act, extra = '') => `<div class="seg sp-seg" role="group"${extra}>${items.map(([v, label, off, tip]) =>
  `<button data-sp="${act}" data-v="${h(v)}" aria-pressed="${v === value}"${off ? ' disabled' : ''}${tip ? ` title="${h(tip)}"` : ''}>${label}</button>`).join('')}</div>`;

const stepper = (label, key, value, {unit = 'mm', step = 0.5, min = null} = {}) =>
  `<div class="sp-step"><button class="ico" data-sp="step" data-key="${h(key)}" data-d="${-step}" aria-label="Less ${h(label)}"${min != null && value - step < min - 1e-9 ? ' disabled' : ''}>−</button>
    <input class="num" data-sp-num="${h(key)}" value="${h(mm(value))}" inputmode="decimal" aria-label="${h(label)}"><span class="u">${unit}</span>
    <button class="ico" data-sp="step" data-key="${h(key)}" data-d="${step}" aria-label="More ${h(label)}">+</button></div>`;

function machineSub(m) {
  const axes = `X Y Z${m.rotaryAxes?.length ? ' + ' + m.rotaryAxes.join(' ') : ''}`;
  const travel = m.travelX ? ` · ${m.travelX} × ${m.travelY} × ${m.travelZ}` : '';
  return `${axes}${travel} · ${Math.round(m.rpmMax)} rpm`;
}

// The machines to pick from. Changing the job's machine asks first: the
// card picked waits under a Switch / Keep row until one is pressed.
export function machineHtml(machines, current, asking = null) {
  const name = (id) => machines.find((m) => m.id === id)?.name ?? id;
  return `<div class="sp-list">${machines.map((m) => `<button class="sp-card${m.id === current ? ' on' : ''}${m.id === asking ? ' ask' : ''}" data-sp="machine" data-v="${h(m.id)}">
    <b>${h(m.name)}</b><small>${h(machineSub(m))}</small></button>
    ${m.id === asking ? `<div class="sp-ask"><button class="btn primary" data-sp="machine-yes" data-v="${h(m.id)}" title="Switch the job to ${h(m.name)}">Switch machine</button>
      <button class="btn quiet" data-sp="machine-no" title="Keep ${h(name(current))}">Keep current</button></div>` : ''}`).join('')}</div>`;
}

// Materials by group, saved ones under their own group.
export function materialHtml(materials, current) {
  const groups = new Map();
  for (const m of materials) {
    const g = m.mine ? 'Saved' : m.group ?? 'Other';
    if (!groups.has(g)) groups.set(g, []);
    groups.get(g).push(m);
  }
  return [...groups].map(([g, list]) => `<div class="sp-sub label">${h(g)}</div><div class="sp-list">${list.map((m) =>
    `<button class="sp-card sm${m.id === current ? ' on' : ''}" data-sp="material" data-v="${h(m.id)}"><b>${h(m.name ?? m.id)}</b>${
      m.recommendedCoolant ? `<small>Coolant ${h(m.recommendedCoolant)}</small>` : ''}</button>`).join('')}</div>`).join('');
}

const ROLES = [['part', 'Part'], ['stock', 'Stock'], ['fixture', 'Fixture']];
export function bodiesHtml(bodies, role) {
  const sel = bodies?.selection ?? {};
  const name = (id) => `Body ${id + 1}`;
  const size = (b) => [0, 1, 2].map((k) => mm(b.bounds.max[k] - b.bounds.min[k])).join(' × ');
  const slots = ROLES.map(([r, label]) => {
    const v = sel[r];
    const value = v != null ? name(v) : r === 'part' ? 'Every other body' : r === 'stock' ? 'Made from the part' : 'Generated';
    return `<div class="sp-slot"><button class="sp-card${role === r ? ' on' : ''}" data-sp="role" data-v="${r}"><small>${label}</small><b>${h(value)}</b></button>
      ${v != null ? `<button class="ico" data-sp="unbody" data-v="${r}" aria-label="Clear the ${label.toLowerCase()} body" title="Clear">✕</button>` : ''}</div>`;
  }).join('');
  const list = (bodies?.bodies ?? []).map((b) => {
    const role = ROLES.find(([r]) => sel[r] === b.id)?.[1];
    return `<button class="sp-card sm" data-sp="body" data-v="${b.id}"><b>${name(b.id)}${role ? ` · ${role}` : ''}</b><small>${size(b)} mm · ${b.faces} faces</small></button>`;
  }).join('');
  return `${slots}<div class="sp-sub label">Bodies in the file</div><div class="sp-list">${list}</div>`;
}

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
  const detached = [...lost.values()].map(({kind, id, picks}) => `${names(kind, id)}: ${plural(picks.size, 'pick')} to make again`);
  return {changed, detached};
}

// The model panel: the file the job is on, and a newer version of it
// compared before the job moves onto it.
export function modelHtml({file, reimport, setups, ops, names, features = []}) {
  const keep = `${plural(setups, 'setup')} and ${plural(ops, 'toolpath')}`;
  const drop = `<label class="sp-drop" data-sp-drop>Drop the new version here, or <button class="link" type="button" data-sp="pickmodel">choose a file</button>
    <input type="file" accept=".step,.stp" hidden data-sp-file></label>`;
  if (!reimport) {
    return `<div class="sp-sec"><p class="sp-note">The job's setups and toolpaths are on <b>${h(file)}</b>. When the part changes, bring in the new version: they move onto it and you see what changed first.</p>${drop}</div>`;
  }
  if (reimport.error) {
    return `<div class="sp-sec"><p class="sp-note warn">${h(reimport.error)}</p>${drop}</div>`;
  }
  if (!reimport.report) {
    return `<div class="sp-sec"><p class="sp-note">Comparing <b>${h(reimport.name)}</b> with the model…</p><div class="sp-busy"><i></i></div></div>`;
  }
  const {changed, detached} = reimportLines(reimport.report, names, features);
  const list = (items) => `<ul class="sp-lines">${items.map((t) => `<li>${h(t)}</li>`).join('')}</ul>`;
  return `<div class="sp-sec"><span class="label">What changed</span>
      ${changed.length ? list(changed) : '<p class="sp-note">Every face and edge is where it was.</p>'}</div>
    <div class="sp-sec"><span class="label">Stays attached</span>
      <p class="sp-note">${detached.length ? `${h(keep)}, except:` : `${h(keep)}. Zeros and toolpaths follow the new shape.`}</p>
      ${detached.length ? list(detached) : ''}</div>
    <div class="sp-foot"><button class="btn quiet" data-sp="notnow" ${reimport.applying ? 'disabled' : ''}>Not now</button>
      <button class="btn primary" data-sp="usemodel" ${reimport.applying ? 'disabled' : ''}>${reimport.applying ? 'Opening…' : 'Use the new version'}</button></div>`;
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
export function rotaryWords(axis) {
  if (!axis) return '';
  const k = [0, 1, 2].find((i) => Math.abs(axis.direction?.[i] ?? 0) > 0.999);
  const along = k != null ? `along Model ${AX[k]}` : 'at an angle';
  if (axis.source === 'set') return `${axis.edge != null ? 'Edge' : axis.face != null ? 'Face' : 'Set'} · ${along}`;
  const from = {bar: 'The bar', cylinder: 'Largest round face', longestAxis: 'Longest side'}[axis.suggestedFrom] ?? 'Suggested';
  return `${from} · ${along}`;
}

// Which way A+ turns, seen from the tailstock: a setting of the machine,
// said plainly while nobody has checked it on the machine.
export function signHtml(sign) {
  if (!sign) return '';
  return `<div class="sp-sec"><span class="label">A+ turns</span>
    ${seg([['1', 'Counter-clockwise'], ['-1', 'Clockwise']], String(sign.value ?? 1), 'asign', ' style="width:100%"')}
    <p class="sp-hint${sign.verified ? '' : ' warn'}">${sign.verified ? `Seen from the tailstock. ${sign.source === 'job' ? 'Set for this job.' : 'Checked on this machine.'}`
      : `Seen from the tailstock. ${sign.source === 'job' ? 'Set for this job' : 'From the machine profile'}, not yet checked: jog A+ to confirm.`}</p></div>`;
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

// The 3-axis / 4th-axis switch and, on the A axis, where the axis and the
// zero along it come from. Y0 and Z0 sit on the axis.
function rotaryHtml(ctx) {
  const {setup, armed, rotary} = ctx;
  const on = rotary.on;
  const modes = seg([['3', '3-axis'],
    ['4', '4th axis (A)', !rotary.machine, rotary.machine ? '' : 'This machine has no rotary axis']], on ? '4' : '3', 'axes', ' style="width:100%"');
  if (!on) return `<div class="sp-sec">${modes}</div>`;
  const picking = armed === 'a';
  const x0 = setup.origin?.x ?? 'min';
  const along = rotary.axis?.source === 'set' && rotary.axis.face == null && rotary.axis.edge == null ? lineAxis(rotary.axis.direction) : null;
  const bars = rotary.axis?.candidates ?? [];
  const reach = (b) => b.holes ? `${b.holesReached} of ${b.holes} ${b.holes === 1 ? 'hole in reach' : 'holes in reach'}` : '';
  const choices = bars.length ? `<div class="sp-bars" role="group" aria-label="Bar along">${bars.map((b) =>
    `<button data-sp="abar" data-v="${b.axis}" aria-pressed="${along === b.axis}" title="A bar along the part's ${b.axis.toUpperCase()}, ${mm(b.length)} mm long${b.holes ? `; indexing about it: ${reach(b)}` : ''}">
      <b>Part ${b.axis.toUpperCase()}</b><small>Ø${mm(Math.ceil(b.barDiameter * 10) / 10)} × ${mm(b.length)}</small>${b.holes ? `<small class="${b.holesReached < b.holes ? 'warn' : ''}">${reach(b)}</small>` : ''}</button>`).join('')}</div>` : '';
  return `<div class="sp-sec">${modes}</div>
  <div class="sp-sec"><span class="label">A axis along</span>
    ${choices}
    <div class="sp-axis"><span class="an a-a">A</span>
      <button class="sp-src${picking ? ' on' : ''}" data-sp="arm" data-v="a" aria-pressed="${picking}">${h(picking ? 'Pick a round face or an edge…' : along ? 'Or pick a round face or an edge' : rotaryWords(rotary.axis))}</button>
      <button class="ico${setup.rotaryReversed ? ' on' : ''}" data-sp="arev" title="Turn the part end for end" aria-label="Turn the part end for end" aria-pressed="${Boolean(setup.rotaryReversed)}">⇄</button></div>
    <p class="sp-hint">Y0 and Z0 sit on the A axis.</p></div>
  ${signHtml(rotary.sign)}
  <div class="sp-sec"><span class="label">X0 at</span>
    ${seg([['min', 'Left end'], ['center', 'Middle'], ['max', 'Right end']], x0, 'ax0')}</div>`;
}

export function wcsHtml(ctx) {
  const {setup, orient, armed, zeroPick, snapBox, pendingX, rotary} = ctx;
  const rows = AXIS_ROWS[orient] ?? [];
  const axisRows = rows.map((axis) => {
    const on = armed === axis;
    const label = on ? (axis === 'y' && pendingX ? 'Now pick Y…' : 'Pick a face or edge…') : axisSource(setup, axis);
    return `<div class="sp-axis"><span class="an a-${axis}">${axis.toUpperCase()}</span>
      <button class="sp-src${on ? ' on' : ''}" data-sp="arm" data-v="${axis}" aria-pressed="${on}">${h(label)}</button>
      <button class="ico" data-sp="flip" data-v="${axis}" title="Flip ${axis.toUpperCase()}" aria-label="Flip ${axis.toUpperCase()}">⇅</button></div>`;
  }).join('');
  const origin = setup.origin ?? {};
  const shift = origin.offset ?? [0, 0, 0];
  const src = zeroPick ? snapBox : Array.isArray(origin.custom) ? 'point' : origin.reference === 'part' ? 'model' : 'stock';
  const wcs = setup.wcs ?? 'G54';
  const offsets = `<div class="sp-sec"><span class="label">Work offset</span>
    ${seg(['G54', 'G55', 'G56', 'G57', 'G58', 'G59'].map((g) => [g, g]), wcs, 'wcs', ' style="width:100%"')}</div>
  <div class="sp-sec"><span class="label">Shift the zero</span>
    <div class="sp-shift">${AX.map((a, i) => `<label><span class="an a-${a.toLowerCase()}">${a}</span>${stepper(`${a} shift`, `shift.${i}`, shift[i] ?? 0)}</label>`).join('')}</div></div>`;
  if (rotary?.on) return `${rotaryHtml(ctx)}${offsets}`;
  return `${rotary?.machine ? rotaryHtml(ctx) : ''}<div class="sp-sec"><div class="sp-head"><span class="label">Orientation</span>
      <span class="sp-tools"><button class="btn quiet small" data-sp="turn">↻ 90°</button><button class="btn quiet small" data-sp="reset">Reset</button></span></div>
    ${seg([['model', 'Model'], ['zx', 'Z + X'], ['zy', 'Z + Y'], ['xy', 'X + Y']], orient, 'orient')}
    ${axisRows ? `<div class="sp-axes">${axisRows}</div>` : ''}</div>
  <div class="sp-sec"><div class="sp-head"><span class="label">Zero</span><span class="sp-now">${h(originWords(origin) || 'Stock top, front-left')}</span></div>
    ${seg([['stock', 'Stock box'], ['model', 'Model box'], ['point', 'Point on part']], zeroPick ? snapBox : src, 'zero')}
    ${zeroPick ? `<p class="sp-hint">Click a ${snapBox === 'point' ? 'point on the part' : 'point on the box'} to put the zero there.</p>` : ''}</div>
  ${offsets}`;
}

// A round bar's size from the box that holds it in the setup's axes.
export function barSize(box, stock, rotation) {
  const along = axisMap(rotation).findIndex(({k}) => k === 'xyz'.indexOf(stock?.axis ?? 'z'));
  return `Ø${mm(box[(along + 1) % 3])} × ${mm(box[along])}`;
}

export function stockHtml(ctx) {
  const {job, setup, index, bodies} = ctx;
  if (index > 0) {
    return `<div class="sp-sec"><p class="sp-note">Setup ${index + 1} starts from what Setup ${index} leaves.</p></div>`;
  }
  const stock = job.settings?.stock ?? {};
  const {kind, mode} = stockKind(stock, bodies);
  const rot = setup.frame?.rotation;
  const locked = kind === 'body';
  const hasBody = bodies?.selection?.stock != null;
  const kinds = [['box', 'Box', locked, locked ? 'The stock comes from the file' : ''], ['round', 'Round', locked, locked ? 'The stock comes from the file' : '']];
  if (hasBody) kinds.push(['body', 'From the file']);
  let body = '';
  if (locked) {
    body = `<p class="sp-note">The stock is Body ${bodies.selection.stock + 1} from the file, so there is nothing to size here.</p>
      <button class="btn" data-sp="unbody" data-v="stock">Stop using the body</button>`;
  } else {
    body += seg([['rel', 'Relative to the part'], ['fixed', 'Fixed size']], mode, 'smode', ' style="width:100%"');
    if (kind === 'round') {
      // On the 4th axis the bar runs along A; otherwise it lies along a setup axis.
      body += ctx.rotary?.on ? ''
        : `<div class="sp-row"><span class="sp-lab">Along setup</span>${seg(AX.map((a) => [a.toLowerCase(), a]), setupAxisOf(stock.axis ?? 'z', rot), 'raxis')}</div>`;
      if (mode === 'rel') body += `<div class="sp-row"><span class="sp-lab">Radial</span>${stepper('Radial', 'radial', stock.grow ?? 2, {min: 0})}</div>
        <div class="sp-row"><span class="sp-lab">Ends</span>${stepper('Ends', 'ends', stock.ends ?? 1, {min: 0})}</div>`;
      else body += `<div class="sp-row"><span class="sp-lab">Diameter</span>${stepper('Diameter', 'diameter', stock.diameter ?? 0, {step: 1, min: 1})}</div>
        <div class="sp-row"><span class="sp-lab">Length</span>${stepper('Length', 'length', stock.height ?? 0, {step: 1, min: 1})}</div>
        ${ctx.shortest != null && (stock.height ?? 0) < ctx.shortest - 1e-6 ? `<p class="sp-note warn">Too short to hold in the chuck: at least ${mm(Math.ceil(ctx.shortest))} mm.</p>` : ''}`;
    } else if (mode === 'fixed') {
      const size = toSetup(stock.size ?? setup.stockSize ?? [0, 0, 0], rot);
      body += ['Width X', 'Depth Y', 'Height Z'].map((label, i) =>
        `<div class="sp-row"><span class="sp-lab">${label}</span>${stepper(label, `size.${i}`, size[i], {step: 1, min: 1})}</div>`).join('');
    } else {
      // Which side of the part gets the allowance, and how much on each.
      body += `<div class="sp-rel"><div class="sp-row sp-relhead"><span class="an"></span><span class="label">Sides</span><span class="label">Allowance</span></div>
        ${relativeRows(stock, rot).map((row, i) => `<div class="sp-row"><span class="an a-${row.axis.toLowerCase()}">${row.axis}</span>
        ${seg([['n', '−', false, `${row.axis}− side only`], ['c', 'Both', false, `Both ${row.axis} sides`], ['p', '+', false, `${row.axis}+ side only`]], row.side, `side.${i}`, ` aria-label="${row.axis} allowance side"`)}
        ${stepper(`${row.axis} allowance`, `rel.${i}`, row.amt, {min: 0})}</div>`).join('')}</div>`;
    }
  }
  const size = setup.stockSize ? kind === 'round' ? barSize(setup.stockSize, stock, rot) : setup.stockSize.map(mm).join(' × ') : '';
  return `<div class="sp-sec">${seg(kinds, kind, 'skind', ' style="width:100%"')}
    ${size ? `<p class="sp-size num">${size} mm</p>` : ''}</div>
    <div class="sp-sec">${body}</div>`;
}

// Workholding: the setup's fixture fields as the manifest describes them,
// or the body from the file that holds the part.
// A turning setup's chuck, and the tailstock when there is one.
export function chuckHtml(chuck) {
  const tail = Boolean(chuck?.tailstock);
  const row = (label, key, value) => `<div class="sp-row"><span class="sp-lab">${label}</span>${stepper(label, `chuck.${key}`, value ?? 0, {step: key === 'grip' || key === 'stickOut' ? 1 : 5, min: 0})}</div>`;
  return `<div class="sp-sec">${seg([['tail', 'Chuck + tailstock'], ['chuck', 'Chuck only']], tail ? 'tail' : 'chuck', 'hold', ' style="width:100%"')}</div>
  <div class="sp-sec"><span class="label">Chuck</span>
    ${row('Diameter', 'diameter', chuck?.diameter)}${row('Length', 'length', chuck?.length)}${row('Grip', 'grip', chuck?.grip)}
    ${row('Stick-out', 'stickOut', chuck?.stickOut)}</div>
  ${tail ? `<div class="sp-sec"><span class="label">Tailstock</span>
    ${row('Diameter', 'tailstockDiameter', chuck?.tailstockDiameter)}${row('Length', 'tailstockLength', chuck?.tailstockLength)}</div>` : ''}`;
}

export function holdHtml(ctx) {
  const {fixtureBody, fields, setup, rotary, holdKinds = []} = ctx;
  if (rotary?.on) return chuckHtml(setup.chuck);
  if (fixtureBody != null) {
    return `<div class="sp-sec"><p class="sp-note">Body ${fixtureBody + 1} from the file holds the part.</p>
      <button class="btn" data-sp="unbody" data-v="fixture">Stop using the body</button></div>`;
  }
  // What holds the part, as buttons: the choices the manifest offers.
  const kinds = holdKinds.length ? `<div class="sp-sec">${seg(holdKinds.map((c) => [c.value, c.label]), setup.workholding?.value ?? setup.fixture, 'hkind', ' style="width:100%"')}</div>` : '';
  return `${kinds}${fields}`;
}

export function panelHtml(ctx) {
  const {tab} = ctx;
  const tabs = [['wcs', 'WCS'], ['stock', 'Stock'], ['hold', 'Workholding']];
  const inner = tab === 'stock' ? stockHtml(ctx) : tab === 'hold' ? holdHtml(ctx) : wcsHtml(ctx);
  return `<div class="sp">
    <div class="sp-tabs" role="tablist">${tabs.map(([id, label]) => `<button role="tab" data-sp="tab" data-v="${id}" aria-selected="${id === tab}">${label}</button>`).join('')}</div>
    <div class="sp-body">${inner}</div>
    <div class="sp-foot"><button class="btn quiet danger" data-sp="delete">Delete setup</button><button class="btn primary" data-sp="done">Done</button></div></div>`;
}

export { modelAxisOf };
