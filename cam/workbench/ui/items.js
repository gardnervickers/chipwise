// Things a setup's toolpaths keep clear of: blocks such as clamps or a
// fixture, in the setup's work coordinates. Items the workholding adds itself
// (vise parallels) are listed but not editable; the operator's own items are.
import { h, num } from '../format.js';

const PARTS = [['x','Centre X'],['y','Centre Y'],['w','Width X'],['d','Depth Y'],['z0','Z from'],['z1','Z to']];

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

// Whether two work-frame boxes share any volume.
const overlaps = (a, b) => [0, 1, 2].every((i) => a.min[i] < b.max[i] && b.min[i] < a.max[i]);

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
  const frame = `<p class="note">Positions are in ${h(wcs)} work coordinates, measured from this setup's origin, not the model's.</p>`;
  const rows = mine.map((item) => {
    const p = parts(inWork(item, setup));
    const clear = clearOfEverything(item, setup, auto)
      ? `<p class="note warn">This block touches neither the stock nor the workholding. That is fine for a clamp beside the part; if it should sit on the part, check its numbers are ${h(wcs)} work coordinates.</p>` : '';
    return `<div class="item" data-item="${h(item.id)}">
      <div class="itemhead"><input type="text" data-item-part="name" value="${h(item.name ?? '')}" aria-label="Name" ${editable ? '' : 'disabled'}>
        ${editable ? `<button class="x" data-item-op="remove" aria-label="Remove ${h(item.name)}" title="Remove">×</button>` : ''}</div>
      <div class="fields three">${PARTS.map(([k, l]) => `<div class="fld"><label>${h(l)}</label><div class="box unit"><input type="text" inputmode="decimal"
        data-item-part="${k}" value="${h(p[k] == null ? '' : num(p[k], 3))}" ${editable ? '' : 'disabled'}><span class="u">mm</span></div></div>`).join('')}</div>
      ${clear}${Array.isArray(item.setup) || item.setup ? '' : '<p class="note">Applies to every setup.</p>'}</div>`;
  }).join('');
  const fixed = auto.map((item) => `<div class="item fixed"><b>${h(item.name ?? 'Workholding')}</b>
    <span class="note">${h(num(item.size?.[0] ?? 0, 1))} × ${h(num(item.size?.[1] ?? 0, 1))} mm · from the workholding</span></div>`).join('');
  return `<div class="items">${rows ? frame : ''}${fixed}${rows}${!fixed && !rows ? '<p class="note">Nothing besides the part and the workholding.</p>' : ''}
    ${editable ? '<button class="btn" data-item-op="add">Add a clamp or keep-out block</button>' : ''}</div>`;
}

// The job's item list after one change in this setup's control, or an error.
export function itemsAfter(jobItems, setup, change) {
  const items = structuredClone(jobItems ?? []);
  if (change.op === 'add') {
    const b = setup.stockBounds ?? {min:[0, 0, -20], max:[100, 100, 0]};
    const n = items.filter((item) => forSetup(item, setup.id)).length + 1;
    // Placed on the part, so it stays beside the part when the origin moves,
    // unless the setup is tilted: a box square to it is not square to the part.
    // A new block starts clear of the cut: 30 mm off the stock's left side
    // (wider than a face mill's overhang) and below its top. Then size it.
    const work = {min:[b.min[0] - 50, (b.min[1] + b.max[1])/2 - 15, b.min[2]], max:[b.min[0] - 30, (b.min[1] + b.max[1])/2 + 15, b.max[2] - 3]};
    const onPart = squareTurn(setup.frame);
    items.push({id:`keepout-${setup.id}-${Date.now().toString(36)}`, name:`Clamp ${n}`, kind:'box',
      ...placed(onPart ? carry(toModel, setup.frame, work) : work), ...(onPart ? {frame:'model'} : {}), appliesTo:'all', setup:setup.id});
    return {items};
  }
  const index = items.findIndex((item) => item.id === change.id);
  if (index < 0) return {items};
  if (change.op === 'remove') { items.splice(index, 1); return {items}; }
  const item = items[index];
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
