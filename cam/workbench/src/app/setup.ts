// The job's panels: the machine, material, model, bodies, and one setup at
// a time in its tabs (WCS, Stock, Workholding). Edits made here wait their
// turn behind a plan and show as typed until a snapshot has them.
import { api } from '../api.ts';
import { forSetup, itemsAfter, toWork } from '../../contracts/items.js';
import { axisMap, defaultBarAxis, lineAxis, modelAxisOf, needsPartBody, relativeRows, relativeStock, roundDiameter, roundStock, stockKind, toModel as setupToModel, toSetup } from '../../contracts/setuppanel.js';
import { S, redraw, toast, viewport } from './state.ts';
import { enqueue, loadBodies, pickProduct } from './session.ts';
import { closePanel, loadSuggestion, openAdder, openPanel } from './select.ts';
import { selectionFaces, syncSnaps } from './picking.ts';
import { useRecord, materialRecords, materialSection } from './shop.ts';
import { update } from './view.ts';
import type { Setup } from '../types.ts';

export const axisMapOf = axisMap;

export function setupOf(panel = S.panel): Setup | undefined { return S.job?.setups.find((s) => s.id === panel?.id); }
export const modelBounds = () => S.job?.file?.modelBounds ?? S.job?.file?.bounds;

// The workholding type field the manifest describes.
export const fixtureKindField = () => S.manifest!.entity('fixture').fields.find((f: any) => f.write?.path === 'fixture');

export function disarm() {
  S.armed = null;
  S.pendingX = null;
  viewport.setLines();
  viewport.setHighlight(selectionFaces());
}

// The part was picked for an armed axis: the arming ends.
export function pickSetupAxisDone() {
  disarm();
  update();
}

// Open the setup on its WCS tab. The initial machine choice can still make
// the nominal top setup, and the browser can request another model side.
export async function addSetup(side?: string) {
  if (!S.job?.settings?.machine?.profileId) { openPanel({kind:'machine'}); return; }
  const jobId = S.jobId;
  if (!S.job.setups.length && !S.bodies) await loadBodies();
  if (S.jobId !== jobId || !S.job) return;
  if (needsPartBody(S.job, S.bodies)) {
    openPanel({kind:'bodies', role:'part'});
    return;
  }
  const create = S.manifest!.entity('setup').create;
  const body = side ? {[create.field]:side} : {};
  void enqueue('Add a setup', (id) => api.addSetup(id, body)).then((result) => {
    const added = result?.setup?.id ?? result?.setupId;
    if (!added || S.jobId !== jobId) return;
    openPanel({kind:'setup', id:added, tab:'wcs'});
    if (side) return;
    // A turned part on a machine with a rotary starts on the 4th axis: its
    // own round faces give the axis, and its section across that axis is
    // about as wide as it is deep.
    const setup = S.job?.setups.find((x) => x.id === added);
    const line = setup?.rotaryAxis, axis = lineAxis(line?.direction);
    if (setup && axis && rotaryOf(setup).machine && ['cylinder', 'bar'].includes(line.suggestedFrom) && roundSection(modelBounds(), axis)) {
      turnOnBar(setup, axis, '4th-axis setup');
    }
  });
}

// A round bar's diameter as the server sizes it (the box that holds the
// bar in the setup's axes), else as the panel works it out.
function barDiameterNow(setup: Setup, stock: any, bounds: any) {
  const along = axisMap(setup.frame?.rotation).findIndex(({k}: any) => k === 'xyz'.indexOf(stock.axis ?? 'z'));
  return setup.stockSize?.[(along + 1) % 3] ?? roundDiameter(stock, bounds);
}

// A round bar's length as the server sizes it, chuck stick-out included.
function barLengthNow(setup: Setup, stock: any, fallback: number) {
  const along = axisMap(setup.frame?.rotation).findIndex(({k}: any) => k === 'xyz'.indexOf(stock.axis ?? 'z'));
  return setup.stockSize?.[along] ?? fallback;
}

// The shortest bar a turning setup can hold: the part, the jaws' grip and
// the stick-out beyond them.
export function shortestBar(setup: Setup, stock: any) {
  const b = modelBounds();
  if (!rotaryOf(setup).on || !b || stock.mode !== 'cylinder') return null;
  const k = 'xyz'.indexOf(stock.axis ?? 'z');
  return b.max[k] - b.min[k] + (setup.chuck?.grip ?? 0) + (setup.chuck?.stickOut ?? 0);
}

// Whether a part's section across a model axis is near square, as a part
// turned from bar is.
function roundSection(bounds: any, axis: string) {
  if (!bounds) return false;
  const [a, b] = [0, 1, 2].filter((i) => i !== 'xyz'.indexOf(axis)).map((i) => bounds.max[i] - bounds.min[i]);
  return Math.min(a, b) > 0 && Math.max(a, b) / Math.min(a, b) < 1.25;
}

// An edit to the open setup.
export function editSetup(label: string, body: any) {
  const id = S.panel?.id;
  if (!id) return Promise.resolve();
  const entry = {body:{...S.typedSetups.get(id)?.body, ...body}, done:false};
  S.typedSetups.set(id, entry);
  redraw();
  // Turning the setup re-poses the part; the camera stays put (Home fits it).
  return enqueue(label, (job) => api.editSetup(job, id, body)).then(() => { entry.done = true; });
}

// The job's stock: every key written, so one kind's values never linger
// under another's.
const STOCK_KEYS = ['sides', 'perSide', 'top', 'bottom', 'size', 'min', 'max', 'axis', 'diameter', 'ends', 'height', 'grow'];
function setStock(label: string, stock: any) {
  const body = Object.fromEntries(STOCK_KEYS.map((k) => [k, null]));
  const entry = {stock:{...body, ...stock}, done:false};
  S.typedStock = entry;
  redraw();
  void enqueue(label, (id) => api.settings(id, {stock:entry.stock})).then(() => { entry.done = true; });
}

// The job's stock and a setup as the panel shows them: with the panel's
// edits that wait behind a plan, since snapshots taken meanwhile lag.
export const stockNow = () => S.typedStock?.stock ?? S.job?.settings?.stock ?? {};
export function setupNow(setup: Setup | undefined) {
  const body = setup && S.typedSetups.get(setup.id)?.body;
  if (!body) return setup;
  const out = {...setup};
  for (const k of ['wcs', 'chuck', 'rotaryReversed']) if (k in body) out[k] = body[k];
  // The workholding picked shows while the edit waits behind a plan.
  if (body.fixture) out.workholding = {...setup.workholding, value:body.fixture, source:'override'};
  if (body.origin) {
    const {offset, x} = body.origin;
    out.origin = {...setup.origin, ...(offset ? {offset} : {}), ...(x ? {x} : {})};
  }
  return out;
}

// The setup's X laid along a model direction, which the rotary turns
// about. A direction along the setup's Z, such as a bar standing up, lays
// the part down first: the old Y becomes Z.
function alongX(setup: Setup, direction: number[]) {
  const rows = setup.frame?.rotation ?? [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
  const upright = Math.abs(direction.reduce((sum, v, i) => sum + v * rows[2][i], 0)) > 0.999;
  return {...(upright ? {z:{direction:rows[1]}} : {}), x:{direction}};
}

// An explicit X0 survives axis changes. Entering rotary mode from
// a Cartesian setup starts at the stock end opposite the chuck.
function barOrigin(setup: Setup) {
  return rotaryOf(setup).on ? {} : {origin:null};
}

// The part held on the rotary as a bar along one of its own axes: the A
// axis through the middle of the part, the setup's X along it, a chuck and
// tailstock instead of the vise, and stock a round bar along it.
function turnOnBar(setup: Setup, axis: string, label: string) {
  const candidate = setup.rotaryAxis?.candidates?.find((c: any) => c.axis === axis);
  if (!candidate) return;
  const {point, direction} = candidate;
  const chuck = {...setup.chuck, tailstock:setup.chuck?.tailstock ?? true};
  void editSetup(label, {threeAxis:false, ...barOrigin(setup), ...alongX(setup, direction), rotaryAxis:{point, direction}, fixture:'none', chuck});
  barStock(axis);
}

// Round stock along the bar's axis.
function barStock(axis: string) {
  const stock = stockNow();
  if (stockKind(stock, S.bodies).kind === 'body') return;
  const ends = stock.ends ?? 1;
  if (stock.mode === 'cylinder' && stock.axis === axis) return;
  const fixed = stock.mode === 'cylinder' && stock.grow == null;
  setStock('Round bar along the A axis', fixed ? roundStock({axis, mode:'fixed', diameter:stock.diameter}, modelBounds())
    : {mode:'cylinder', axis, grow:stock.mode === 'cylinder' ? stock.grow ?? 2 : 2, ends});
}

// The A axis from a picked round face or edge, with the setup's X along
// it (the server lays the part down for a pick along the setup's Z).
export async function aFromPick(setup: Setup, pick: string) {
  const rotaryAxis = pick.startsWith('edge-') ? {edge:pick} : {face:pick};
  const chuck = {...setup.chuck, tailstock:setup.chuck?.tailstock ?? true};
  await editSetup('A axis from the part', {threeAxis:false, ...barOrigin(setup), x:{pick}, rotaryAxis, fixture:'none', chuck});
  // A bar follows its axis when that runs along one of the part's.
  const axis = lineAxis(setupOf()?.rotaryAxis?.direction);
  if (axis) barStock(axis);
}

// A setup on the job's rotary: whether the machine has one, whether the
// setup turns on it (a set line, or bar stock about its own axis), and the
// line as the server reads it.
export function rotaryOf(setup: Setup | undefined) {
  const id = S.job?.settings?.machine?.profileId;
  const machine = !!S.manifest!.library('machines').find((m: any) => m.id === id)?.rotaryAxes?.length;
  const axis = setup?.rotaryAxis ?? null;
  return {machine:machine && !!axis, on:!setup?.threeAxis && !!axis?.zeroOnAxis, sign:S.job?.settings?.rotarySignStatus ?? null, bar:axis?.suggestedFrom === 'bar' && axis.source !== 'set', axis};
}

// The origin as the setup has it, to edit one part of it.
function originOf(setup: Setup) {
  const o = setup.origin ?? {};
  return Array.isArray(o.custom) ? {custom:o.custom, offset:o.offset} : {x:o.x, y:o.y, z:o.z, ref:o.reference ?? 'stock', offset:o.offset};
}

// A numeric control in the panel moved to `value`.
export function panelNumber(key: string, value: number) {
  const setup = setupNow(setupOf());
  if (!setup || !Number.isFinite(value)) return;
  const stock = stockNow();
  const rot = setup.frame?.rotation;
  const [name, at] = key.split('.');
  if (name === 'shift') {
    const offset = [...(setup.origin?.offset ?? [0, 0, 0])];
    offset[+at] = value;
    const origin = rotaryOf(setup).on
      ? {x:setup.origin?.x, y:'center', z:'center', ref:'stock'}
      : originOf(setup);
    void editSetup('Shift the zero', {origin:{...origin, offset}});
  } else if (name === 'chuck') {
    void editSetup('Chuck size', {chuck:{...setup.chuck, [at]:Math.max(0, value)}});
  } else if (name === 'rel') {
    const rows = relativeRows(stock, rot);
    rows[+at].amt = Math.max(0, value);
    setStock(`Stock ${rows[+at].axis} allowance`, relativeStock(rows, rot));
  } else if (name === 'size') {
    const size = toSetup(stock.size ?? setup.stockSize ?? [0, 0, 0], rot);
    size[+at] = Math.max(1, value);
    setStock('Stock size', {mode:'box', size:setupToModel(size, rot)});
  } else if (['radial', 'ends', 'diameter', 'length'].includes(name)) {
    const mode = stock.grow != null ? 'rel' : 'fixed';
    const round = {axis:stock.axis ?? 'z', mode, radial:stock.grow ?? 2, ends:stock.ends ?? 1, diameter:roundDiameter(stock, modelBounds()), length:stock.height, [name]:Math.max(0, value)};
    setStock(`Stock ${name}`, roundStock(round, modelBounds()));
  }
}

const AXIS_FIRST: Record<string, string> = {zx:'z', zy:'z', xy:'x'};

// Every press in a job panel: the machine, material, bodies, model and the
// setup's tabs. `v` is the value the control carries.
export function panelAction(act: string, v?: any) {
  const panel = S.panel;
  if (!panel) return;
  if (act === 'machine-no') { S.panel = {...panel, asking:null}; redraw(); return; }
  if (act === 'corner-blend') {
    void enqueue('Corner blending', (id) => api.settings(id, {machine:{...S.job!.settings.machine, cornerBlendMm:v}}));
    return;
  }
  if (act === 'machine' || act === 'machine-yes') {
    const was = S.job!.settings?.machine?.profileId;
    const first = !was;
    if (v === was) { S.panel = {...panel, asking:null}; redraw(); return; }
    // A job that has a machine changes it only on a second, deliberate press.
    if (!first && act === 'machine') { S.panel = {...panel, asking:v}; redraw(); return; }
    S.panel = {...panel, asking:null};
    const named = (id: string) => S.manifest!.library('machines').find((m: any) => m.id === id)?.name ?? id;
    void enqueue(first ? 'Pick the machine' : `Machine: ${named(v)}`, (id) => api.settings(id, {machine:{profileId:v}})).then(() => {
      if (!first) toast(`Machine changed from ${named(was)} to ${named(v)}. Undo puts it back.`);
      if (!first || S.job?.setups.length) return;
      if ((S.bodies?.bodies?.length ?? 0) > 1) openPanel({kind:'bodies', role:'part'});
      else addSetup();
    });
    redraw();
    return;
  }
  if (act === 'material') {
    const record = materialRecords().find((r: any) => r.id === v);
    if (record && materialSection()) useRecord(materialSection(), record);
    return;
  }
  if (act === 'notnow') { S.reimport = null; viewport.setHighlight(selectionFaces()); viewport.setModelGhost(null, null); redraw(); return; }
  if (act === 'role') { S.panel = {...panel, role:v}; redraw(); return; }
  if (act === 'body' || act === 'unbody') {
    const role = act === 'body' ? panel.role! : v;
    // Another product of the file as the part is another model; another
    // instance of the part's own is the part already.
    const product = act === 'body' && role === 'part' ? S.bodies?.bodies?.find((b: any) => b.id === v && b.product != null) : null;
    if (product) { if (product.product !== S.bodies.product) void pickProduct(product.product, product.name); return; }
    const selection = {...(S.bodies?.selection ?? {})};
    for (const r of ['part', 'stock', 'fixture']) if (act === 'body' && selection[r] === v) selection[r] = null;
    selection[role] = act === 'body' ? v : null;
    S.bodyHot = act === 'body' ? v : null;
    void enqueue(act === 'body' ? `Pick the ${role} body` : `No ${role} body`, (id) => api.pickBodies(id, selection)).then(loadBodies);
    syncSnaps();
    return;
  }
  const setup = setupNow(setupOf());
  if (!setup) return;
  if (act === 'suggest') {
    openAdder(setup.id);
    void loadSuggestion(setup.id);
    return;
  }
  if (act === 'restore') {
    void enqueue('Restore suggested toolpaths', (id) => api.suggest(id, {setup:setup.id, keepEdited:true}));
    return;
  }
  const rot = setup.frame?.rotation;
  const stock = stockNow();
  if (act === 'tab') { S.panel = {...panel, tab:v}; disarm(); S.zeroPick = null; update(); syncSnaps(); return; }
  if (act === 'done') { closePanel(); return; }
  if (act === 'delete') {
    const n = S.job!.setups.findIndex((x) => x.id === setup.id) + 1;
    void enqueue(`Delete Setup ${n}`, (id) => api.deleteSetup(id, setup.id, {withOps:true})).then(() => closePanel());
    return;
  }
  if (act === 'orient') {
    S.orient.set(setup.id, v);
    disarm();
    if (v === 'model') void editSetup('Orientation as modelled', {faceUp:'top'});
    else { S.armed = AXIS_FIRST[v]; update(); }
    return;
  }
  if (act === 'arm') { const on = S.armed === v; disarm(); S.armed = on ? null : v; S.zeroPick = null; update(); return; }
  if (act === 'flip') { void editSetup(`Flip ${v.toUpperCase()}`, {flip:v}); return; }
  if (act === 'turn') { void editSetup('Turn 90° about Z', {turn:1}); return; }
  if (act === 'reset') { S.orient.set(setup.id, 'model'); disarm(); void editSetup('Orientation as modelled', {faceUp:'top'}); return; }
  if (act === 'zero') {
    disarm();
    const same = S.zeroPick === setup.id && (S.snapBox ?? 'stock') === v;
    S.snapBox = v;
    S.zeroPick = same ? null : setup.id;
    S.snapHot = null;
    update();
    syncSnaps();
    return;
  }
  if (act === 'wcs') { void editSetup(`Work offset ${v}`, {wcs:v}); return; }
  if (act === 'axes') {
    disarm();
    // Back in the first workholding the manifest offers, zeroed on the
    // stock's top front-left corner.
    if (v === '3') {
      const fixture = fixtureKindField()?.choices?.[0]?.value ?? null;
      void editSetup('3-axis setup', {threeAxis:true, chuck:null, fixture, origin:{x:'min', y:'min', z:'stockTop', ref:'stock'}});
      return;
    }
    turnOnBar(setup, defaultBarAxis(setup.rotaryAxis?.candidates, stock), '4th-axis setup');
    return;
  }
  if (act === 'abar') { disarm(); turnOnBar(setup, v, `A along the part's ${v.toUpperCase()}`); return; }
  if (act === 'arev') { void editSetup('Turn the part end for end', {rotaryReversed:!setup.rotaryReversed}); return; }
  if (act === 'asign') {
    void enqueue(`A+ turns ${v === '1' ? 'counter-clockwise' : 'clockwise'}`, (id) => api.settings(id, {machine:{...S.job!.settings.machine, rotarySign:+v}}));
    return;
  }
  if (act === 'hkind') {
    // Clamps or a plate come with blocks to size and place, unless the
    // setup has some already.
    const label = fixtureKindField()?.choices?.find((c: any) => c.value === v)?.label ?? v;
    void editSetup(`Workholding: ${label}`, {fixture:v});
    const preset = ({clamps:'toe-clamps', plate:'fixture-plate'} as Record<string, string>)[v];
    const own = (S.items ?? S.job!.fixtures?.items ?? []).filter((item: any) => forSetup(item, setup.id));
    if (preset && !own.length) changeItems(setup, {op:'add', preset});
    return;
  }
  if (act === 'hold') { void editSetup(v === 'tail' ? 'Chuck and tailstock' : 'Chuck only', {chuck:{...setup.chuck, tailstock:v === 'tail'}}); return; }
  if (act === 'ax0') { void editSetup(`X0 at the ${v === 'center' ? 'middle' : v === 'min' ? 'left end' : 'right end'}`, {origin:{x:v, y:'center', z:'center', ref:'stock', offset:setup.origin?.offset}}); return; }
  if (act === 'skind' || act === 'smode') {
    const now = stockKind(stock, S.bodies);
    const kind = act === 'skind' ? v : now.kind, mode = act === 'smode' ? v : now.mode || 'rel';
    if (kind === now.kind && mode === now.mode) return;
    // A bar on the rotary runs along the setup's X, as the A axis does;
    // otherwise along the part's longest side.
    if (kind === 'round') {
      const b = modelBounds();
      const longest = 'xyz'[[0, 1, 2].reduce((k, i) => b.max[i] - b.min[i] > b.max[k] - b.min[k] ? i : k, 2)];
      const {machine, on} = rotaryOf(setup);
      const axis = stock.mode === 'cylinder' ? stock.axis ?? 'z' : on ? modelAxisOf('x', rot) : longest;
      // Between relative and fixed the bar keeps its size.
      const k = 'xyz'.indexOf(axis), extent = b.max[k] - b.min[k];
      const round = stock.mode !== 'cylinder' ? {axis, mode}
        : mode === 'fixed' ? {axis, mode, diameter:Math.ceil(barDiameterNow(setup, stock, b) * 10) / 10, length:Math.ceil(barLengthNow(setup, stock, extent + 2 * (stock.ends ?? 1)))}
        : {axis, mode, ends:Math.max(1, ((stock.height ?? extent) - extent) / 2), radial:Math.max(0, ((stock.diameter ?? 0) - (roundDiameter({axis, grow:0}, b) ?? 0)) / 2) || 2};
      setStock('Round stock', roundStock(round, b));
      // A 3-axis setup stays 3-axis: the bar is held still, not turned.
      if (machine && !on && !setup.threeAxis) void editSetup('Hold the bar still', {threeAxis:true});
    }
    else if (mode === 'fixed') setStock('Fixed stock size', {mode:'box', size:(setup.stockSize ?? [0, 0, 0]).map((x: number) => Math.ceil(x))});
    else setStock('Stock relative to the part', {mode:'offset', sides:2, top:1, bottom:1});
    return;
  }
  if (act === 'raxis') {
    const mode = stock.grow != null ? 'rel' : 'fixed';
    setStock(`Round stock along ${v.toUpperCase()}`, roundStock({axis:modelAxisOf(v, rot), mode, radial:stock.grow ?? 2, ends:stock.ends ?? 1, diameter:roundDiameter(stock, modelBounds())}, modelBounds()));
    return;
  }
  if (act.startsWith('side.')) {
    const rows = relativeRows(stock, rot);
    const i = +act.split('.')[1];
    rows[i].side = v;
    setStock(`Stock ${rows[i].axis} ${v === 'c' ? 'both sides' : v === 'p' ? 'plus side' : 'minus side'}`, relativeStock(rows, rot));
    return;
  }
}

// A stepper's − or + in the panel.
export function panelStep(key: string, now: number, d: number) {
  panelNumber(key, Math.round((now + d) * 100) / 100);
}

// The handles that size relative stock by dragging, in the setup frame: one
// on each side that has an allowance, or on a round bar its side and ends.
export function stockHandles() {
  const setup = S.panel?.kind === 'setup' && S.panel.tab === 'stock' && S.job!.setups.indexOf(setupOf()!) === 0 ? setupOf() : null;
  if (!setup?.stockBounds || S.zeroPick) return [];
  const stock = stockNow();
  const {kind, mode} = stockKind(stock, S.bodies);
  if (mode !== 'rel') return [];
  const box = S.stockDrag?.box ?? setup.stockBounds, rot = setup.frame?.rotation;
  const mid = [0, 1, 2].map((i) => (box.min[i] + box.max[i]) / 2);
  const at = (i: number, end: number) => { const p = [...mid]; p[i] = end; return p; };
  const out: any[] = [];
  if (kind === 'round') {
    const axis = axisMap(rot).findIndex(({k}: any) => k === 'xyz'.indexOf(stock.axis ?? 'z'));
    const side = [0, 1, 2].find((i) => i !== axis)!;
    out.push({key:'radial', i:side, sign:1, axis, point:at(side, box.max[side]), value:stock.grow ?? 2});
    for (const sign of [-1, 1]) out.push({key:'ends', i:axis, sign, point:at(axis, sign > 0 ? box.max[axis] : box.min[axis]), value:stock.ends ?? 1});
  } else {
    relativeRows(stock, rot).forEach((row: any, i: number) => {
      for (const sign of [-1, 1]) {
        if (row.side === (sign > 0 ? 'n' : 'p')) continue;
        out.push({key:`rel.${i}`, i, sign, side:row.side, point:at(i, sign > 0 ? box.max[i] : box.min[i]), value:row.amt});
      }
    });
  }
  return out.map((hnd) => ({...hnd, kind:'corner', ref:'stock', label:'Drag to size the stock'}));
}

// In a setup panel on a rotary, the line its part turns about, long enough
// to run through the whole part.
export function syncAxis() {
  const record = S.panel?.kind === 'setup' && rotaryOf(setupOf()).on ? setupOf() : null;
  const axis = record?.rotaryAxis;
  const bounds = S.job?.file?.modelBounds;
  if (!axis?.point || !axis?.direction || !bounds || viewport.active !== record!.id) { viewport.setAxis(null); return; }
  const reach = Math.hypot(...bounds.max.map((v: number, i: number) => v - bounds.min[i])) * 0.65;
  const end = (sign: number) => toWork(record!.frame, axis.point.map((v: number, i: number) => v + sign * reach * axis.direction[i]));
  viewport.setAxis([end(-1), end(1)]);
}

// A setup's keep-out items: each change rewrites the job's fixture items.
export function changeItems(setup: Setup | undefined, change: any) {
  if (!setup) return;
  // Quick edits build on the ones still on their way, not on the last
  // snapshot, so a second edit never puts the first one back (#50).
  const {items, error} = itemsAfter(S.items ?? S.job!.fixtures?.items, setup, change);
  if (error) { toast(error, true); return; }
  const body = {...structuredClone(S.job!.fixtures ?? {}), items};
  S.items = items;
  redraw();
  const label = ({add:({'toe-clamps':'Add toe clamps', 'fixture-plate':'Add a fixture plate'} as Record<string, string>)[change.preset] ?? 'Add a keep-out block',
    remove:'Remove a fixture block', place:'Place a fixture block'} as Record<string, string>)[change.op] ?? 'Change a fixture block';
  void enqueue(label, (id) => api.fixtures(id, body)).then(() => { if (S.items === items) S.items = null; });
}

// The body under the pointer in the Bodies panel is outlined in the view.
export function hoverBody(id: string | null) {
  if (S.panel?.kind !== 'bodies' || id === (S.bodyHot ?? null)) return;
  S.bodyHot = id;
  syncSnaps();
}

// The setup a pane's keep-out items belong to.
export function itemsSetup() {
  if (S.panel?.kind === 'setup') return setupOf();
  const id = S.selected?.match(/^(?:setup|fixture):(.+)$/)?.[1];
  return S.job?.setups.find((x) => x.id === id);
}
