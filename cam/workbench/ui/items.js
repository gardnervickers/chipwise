// Things a setup's toolpaths keep clear of: blocks such as clamps or a
// fixture, in the setup's work coordinates. Items the workholding adds itself
// (vise parallels) are listed but not editable; the operator's own items are.
import { h, num } from '../format.js';

const PARTS = [['x','Centre X'],['y','Centre Y'],['w','Width X'],['d','Depth Y'],['z0','Z from'],['z1','Z to']];
// What the operator can add to a setup, each placed where it usually goes
// and then adjusted.
export const PRESETS = [['toe-clamps','Add toe clamps'],['fixture-plate','Add a fixture plate'],['keep-out','Add a keep-out block']];
// Where a block can be put: beside a side of the stock, or on its middle.
export const PLACES = [['left','Left','Left of the stock'],['right','Right','Right of the stock'],['front','Front','In front of the stock'],
  ['back','Back','Behind the stock'],['centre','On top','On the stock']];

// Items that apply to this setup: no `setup` means every setup.
export function forSetup(item, setupId) {
  const s = item.setup;
  return s == null || s === setupId || (Array.isArray(s) && s.includes(setupId));
}

// Setup frames are {originModel, rotation}, rotation row-wise model→work:
// work = R (model − o), so model = Rᵀ work + o. Boxes stay axis-aligned under
// the quarter-turn rotations setups use, so two corners carry a box across.
export const toWork = (frame, p) => {
  const r = frame?.rotation ?? [[1,0,0],[0,1,0],[0,0,1]], o = frame?.originModel ?? [0,0,0];
  const d = p.map((v, i) => v - o[i]);
  return r.map((row) => row[0]*d[0] + row[1]*d[1] + row[2]*d[2]);
};
export const toModel = (frame, p) => {
  const r = frame?.rotation ?? [[1,0,0],[0,1,0],[0,0,1]], o = frame?.originModel ?? [0,0,0];
  return [0,1,2].map((i) => r[0][i]*p[0] + r[1][i]*p[1] + r[2][i]*p[2] + o[i]);
};
function carry(convert, frame, box) {
  const a = convert(frame, box.min), b = convert(frame, box.max);
  return {min:a.map((v, i) => Math.min(v, b[i])), max:a.map((v, i) => Math.max(v, b[i]))};
}
// Whether the setup only turns the part by quarter turns, so boxes square to
// the setup are square to the part too.
function squareTurn(frame) {
  const r = frame?.rotation ?? [[1,0,0],[0,1,0],[0,0,1]];
  return r.every((row) => row.filter((v) => Math.abs(v) > 1e-9).length === 1 && row.every((v) => Math.abs(v) < 1e-9 || Math.abs(Math.abs(v) - 1) < 1e-9));
}
const boxOf = (item) => ({min:[item.center[0] - item.size[0]/2, item.center[1] - item.size[1]/2, item.zMin],
  max:[item.center[0] + item.size[0]/2, item.center[1] + item.size[1]/2, item.zMax]});
const placed = (box) => ({center:[(box.min[0] + box.max[0])/2, (box.min[1] + box.max[1])/2],
  size:[box.max[0] - box.min[0], box.max[1] - box.min[1]], zMin:box.min[2], zMax:box.max[2]});

// An item as this setup sees it, in its work coordinates. Items placed on the
// part (frame "model") move with the part when the origin changes.
export function inWork(item, setup) {
  if (item.frame !== 'model' || !item.center || !item.size) return item;
  return {...item, ...placed(carry(toWork, setup.frame, boxOf(item)))};
}

const parts = (item) => ({x:item.center?.[0], y:item.center?.[1], w:item.size?.[0], d:item.size?.[1], z0:item.zMin, z1:item.zMax});

// Whether two work-frame boxes share any volume or touch, as a clamp
// resting on the stock top does.
const overlaps = (a, b) => [0, 1, 2].every((i) => a.min[i] <= b.max[i] && b.min[i] <= a.max[i]);

// A block that touches neither the stock nor the workholding: right for a
// clamp beside the part, but a block meant to sit on the part has likely been
// entered in the wrong coordinates (#50).
export function clearOfEverything(item, setup, auto = []) {
  const work = inWork(item, setup);
  if (!work.center || !work.size) return false;
  const box = boxOf(work);
  const stock = setup.stockBounds;
  if (stock && overlaps(box, stock)) return false;
  return !auto.some((other) => other.center && other.size && overlaps(box, boxOf({...other, zMin:other.zMin ?? -Infinity, zMax:other.zMax ?? Infinity})));
}

export function itemsHtml(setup, jobItems, editable) {
  const mine = (jobItems ?? []).filter((item) => forSetup(item, setup.id));
  const ids = new Set(mine.map((item) => item.id));
  const auto = (setup.fixtures?.items ?? []).filter((item) => !ids.has(item.id));
  const wcs = setup.wcs ?? 'work';
  const frame = `<p class="note">${h(wcs)} work coordinates</p>`;
  const rows = mine.map((item) => {
    const p = parts(inWork(item, setup));
    const clear = clearOfEverything(item, setup, auto)
      ? `<p class="note warn">Touches neither the stock nor the workholding.</p>` : '';
    return `<div class="item" data-item="${h(item.id)}">
      <div class="itemhead"><input type="text" data-item-part="name" value="${h(item.name ?? '')}" aria-label="Name" ${editable ? '' : 'disabled'}>
        ${editable ? `<button class="x" data-item-op="remove" aria-label="Remove ${h(item.name)}" title="Remove">×</button>` : ''}</div>
      ${editable ? `<div class="seg itemplace" role="group" aria-label="Place ${h(item.name)}"><span>Place</span>${PLACES.map(([at, short, label]) =>
        `<button data-item-at="${at}" title="${h(label)}">${h(short)}</button>`).join('')}</div>` : ''}
      <div class="fields three">${PARTS.map(([k, l]) => `<div class="fld"><label>${h(l)}</label><div class="box unit"><input type="text" inputmode="decimal"
        data-item-part="${k}" value="${h(p[k] == null ? '' : num(p[k], 3))}" ${editable ? '' : 'disabled'}><span class="u">mm</span></div></div>`).join('')}</div>
      ${clear}${Array.isArray(item.setup) || item.setup ? '' : '<p class="note">Applies to every setup.</p>'}</div>`;
  }).join('');
  const fixed = auto.map((item) => `<div class="item fixed"><b>${h(item.name ?? 'Workholding')}</b>
    <span class="note">${h(num(item.size?.[0] ?? 0, 1))} × ${h(num(item.size?.[1] ?? 0, 1))} mm · from the workholding</span></div>`).join('');
  return `<div class="items">${rows ? frame : ''}${fixed}${rows}${!fixed && !rows ? '<p class="note">Nothing besides the part and the workholding.</p>' : ''}
    ${editable ? `<div class="presets">${PRESETS.map(([preset, label]) =>
      `<button class="btn" data-item-op="add" data-item-preset="${preset}">${h(label)}</button>`).join('')}</div>` : ''}</div>`;
}

// The job's item list after one change in this setup's control, or an error.
export function itemsAfter(jobItems, setup, change) {
  const items = structuredClone(jobItems ?? []);
  const b = setup.stockBounds ?? {min:[0, 0, -20], max:[100, 100, 0]};
  // Placed on the part, so it stays beside the part when the origin moves,
  // unless the setup is tilted: a box square to it is not square to the part.
  const onPart = squareTurn(setup.frame);
  const stored = (work) => ({...placed(onPart ? carry(toModel, setup.frame, work) : work), ...(onPart ? {frame:'model'} : {})});
  if (change.op === 'add') {
    const n = items.filter((item) => forSetup(item, setup.id)).length;
    const stamp = Date.now().toString(36);
    const midY = (b.min[1] + b.max[1])/2;
    const add = (key, name, kind, work, extra = {}) => items.push({id:`${key}-${setup.id}-${stamp}`, name, kind, ...stored(work), ...extra, appliesTo:'all', setup:setup.id});
    if (change.preset === 'toe-clamps') {
      // A toe clamp bears down on each end of the stock, on the stock left
      // outside the part: its nose 3 mm short of the part, 40 mm long, 15 mm
      // tall above the top. The server keeps it on the stock's top.
      const p = setup.partBounds;
      const clamp = (x0, x1) => ({min:[x0, midY - 10, b.max[2]], max:[x1, midY + 10, b.max[2] + 15]});
      const left = p ? Math.min(p.min[0] - 3, b.min[0] + 20) : b.min[0] + 20;
      const right = p ? Math.max(p.max[0] + 3, b.max[0] - 20) : b.max[0] - 20;
      add('clamp-a', `Toe clamp ${n + 1}`, 'clamp', clamp(left - 40, left));
      add('clamp-b', `Toe clamp ${n + 2}`, 'clamp', clamp(right, right + 40));
    } else if (change.preset === 'fixture-plate') {
      // A plate under the stock, 20 mm wider on every side; the server keeps
      // it under the stock's bottom.
      add('fixture-plate', 'Fixture plate', 'box', {min:[b.min[0] - 20, b.min[1] - 20, b.min[2] - 15], max:[b.max[0] + 20, b.max[1] + 20, b.min[2]]}, {seat:'stockBottom'});
    } else {
      // A new block starts clear of the cut: 30 mm off the stock's left side
      // (wider than a face mill's overhang) and below its top. Then size it.
      add('keepout', `Block ${n + 1}`, 'box', {min:[b.min[0] - 50, midY - 15, b.min[2]], max:[b.min[0] - 30, midY + 15, b.max[2] - 3]});
    }
    return {items};
  }
  const index = items.findIndex((item) => item.id === change.id);
  if (index < 0) return {items};
  if (change.op === 'remove') { items.splice(index, 1); return {items}; }
  const item = items[index];
  if (change.op === 'place') {
    const p = parts(inWork(item, setup));
    const [w, d] = [p.w ?? 20, p.d ?? 20];
    const mid = [(b.min[0] + b.max[0])/2, (b.min[1] + b.max[1])/2];
    const gap = 10;
    const centre = {left:[b.min[0] - gap - w/2, mid[1]], right:[b.max[0] + gap + w/2, mid[1]],
      front:[mid[0], b.min[1] - gap - d/2], back:[mid[0], b.max[1] + gap + d/2], centre:mid}[change.at];
    if (!centre) return {error:'Pick where to place it.'};
    const work = {center:centre, size:[w, d], zMin:p.z0, zMax:p.z1};
    Object.assign(item, item.frame === 'model' ? placed(carry(toModel, setup.frame, boxOf(work))) : work);
    return {items};
  }
  if (change.part === 'name') { item.name = change.value.trim() || item.name; return {items}; }
  const n = Number(String(change.value).replace(',', '.'));
  if (!Number.isFinite(n)) return {error:'Enter a number in mm.'};
  const p = {...parts(inWork(item, setup)), [change.part]:n};
  if (!(p.w > 0 && p.d > 0)) return {error:'Width and depth must be more than 0 mm.'};
  if (!(p.z0 < p.z1)) return {error:'Z from must be below Z to.'};
  const work = {center:[p.x, p.y], size:[p.w, p.d], zMin:p.z0, zMax:p.z1};
  Object.assign(item, item.frame === 'model' ? placed(carry(toModel, setup.frame, boxOf(work))) : work);
  return {items};
}
