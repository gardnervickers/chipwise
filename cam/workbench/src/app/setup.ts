// The job's panels: the machine, material, model, bodies, and one setup at
// a time in its tabs (WCS, Stock, Workholding). Edits made here wait their
// turn behind a plan and show as typed until a snapshot has them.
import { api, PREVIEW_OPEN } from '../api.ts';
import { forSetup, itemsAfter, toWork } from '../../contracts/items.js';
import { axisMap, defaultBarAxis, lineAxis, modelAxisOf, needsPartBody, boxRows, boxStock, minimumExtra, orientPlacement, alignStock, roundDiameter, roundStock, stockFaceRate, stockKind, stockRotation, stockMargins, stockSpan } from '../../contracts/setuppanel.js';
import { S, redraw, toast, viewport } from './state.ts';
import { enqueue, loadBodies, pickProduct } from './session.ts';
import { closePanel, openPanel } from './select.ts';
import { selectionFaces, syncSnaps } from './picking.ts';
import { useRecord, materialRecords, materialSection } from './shop.ts';
import { update } from './view.ts';
import { machineChoice, machineRecords, selectMachine } from './machines.ts';
import type { Job, Setup } from '../types.ts';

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

export interface SetupCreation {
  side: string;
  wcs?: string;
  fixture?: string;
  origin?: {ref: string, x: string, y: string, z: string};
}

interface SetupChoice {value: string, label: string}

export function setupCreationChoices() {
  const entity = S.manifest!.entity('setup');
  const choices = (key: string): SetupChoice[] => entity.fields.find((field: any) => field.key === key)?.choices ?? [];
  return {
    side:entity.create.choices as SetupChoice[],
    wcs:choices('wcs'),
    fixture:(fixtureKindField()?.choices ?? []) as SetupChoice[],
    ref:choices('originRef'),
    x:choices('originX'),
    y:choices('originY'),
    z:choices('originZ'),
  };
}

// A plan may still be publishing. Reserve an earlier setup's authored or
// published offset, then leave one free offset for each setup awaiting one.
export function availableSetupOffsets(job: Job, choices: SetupChoice[]) {
  const assigned = job.setups.map(setup => setup.setupSettings?.wcs || setup.wcs);
  return choices.filter(choice => !assigned.includes(choice.value)).slice(assigned.filter(offset => !offset).length);
}

function setupCreationIssue(job: Job, draft: SetupCreation) {
  if (S.preview) return PREVIEW_OPEN;
  if (!job.settings?.machine?.profileId) return 'Choose a machine for the job.';
  if (needsPartBody(job, S.bodies)) return 'Choose which body to machine.';
  const choices = setupCreationChoices();
  if (!choices.side.some(choice => choice.value === draft.side)) return 'Choose a model side.';
  const offsets = availableSetupOffsets(job, choices.wcs);
  if (!offsets.length) return 'All work offsets are in use.';
  if (draft.wcs && !offsets.some(choice => choice.value === draft.wcs)) {
    return `Work offset ${draft.wcs} is already in use. Choose another offset.`;
  }
}

// A single edit creates the authored setup. The queue rechecks against the
// current job just before writing so a waiting press cannot reuse an offset.
export async function addSetup(jobId: string, draft: SetupCreation): Promise<{id?: string, error?: string}> {
  let error: string | undefined;
  const edits = S.edits;
  const current = () => jobId === S.jobId && edits === S.edits;
  const result = await enqueue('Add setup', async id => {
    if (!S.job!.setups.length && !S.bodies) await loadBodies();
    if (!current()) return;
    error = setupCreationIssue(S.job!, draft);
    if (error) return;
    try {
      return await api.addSetup(id, {threeAxis:true, ...draft});
    } catch (reason: any) {
      error = reason.status === 409 ? 'The job changed. Review the setup and try again.' : reason.message;
      throw reason;
    }
  }, 'edit', current);
  return {id:result?.setup?.id ?? result?.setupId, error};
}

// Convert authored bar settings to total extra and model-relative placement.
export function barFields(setup: Setup, stock: any) {
  const bounds = modelBounds();
  const k = 'xyz'.indexOf(stock.axis ?? 'z');
  const partSize = stockSpan(bounds)[k];
  const reserve = setup.chuck && !setup.threeAxis && setup.chuck.gripOn !== 'existingBar';
  const required = reserve ? (setup.chuck.grip ?? 0) + (setup.chuck.stickOut ?? 0) : 0;
  const dir = setup.rotaryAxis?.direction?.[k] ?? 1;
  const heldHigh = (dir < 0) !== Boolean(setup.rotaryReversed);
  const reserves = heldHigh ? [0, required] : [required, 0];
  const extra = stock.extraLength ?? (stock.height != null ? Math.max(stock.height - partSize, 0) : 2 * (stock.ends ?? 0) + required);
  const place = stock.axialPlacement ?? {anchor:'center', offset:stock.extraLength != null ? 0 : (reserves[0] - reserves[1]) / 2};
  const rot = stockRotation(setup.frame?.rotation);
  const mapped = axisMap(rot).find(({k:axis}) => axis === k)!;
  const measured = S.job?.file?.stockBaseDiameter;
  const diameter = ((measured?.axis === stock.axis ? measured?.diameter : null) ?? setup.rotaryAxis?.candidates?.find((c: any) => c.axis === stock.axis)?.barDiameter
    ?? roundDiameter({axis:stock.axis, grow:0}, bounds)) as number;
  return {partSize, extra, place, sign:mapped.s, reserves, diameter};
}

function placedBar(setup: Setup, stock: any, mode: string, editedPlacement?: {anchor:string, offset:number}) {
  const bar = barFields(setup, stock);
  const diameter = stock.diameter ?? bar.diameter + 2 * (stock.grow ?? 0);
  // Keep automatic centring automatic. A displayed chuck allowance is
  // not an operator-entered placement offset to freeze on a size edit.
  const placement = editedPlacement ?? stock.axialPlacement ?? (stock.extraLength != null ? bar.place : null);
  return {mode:'cylinder', axis:stock.axis ?? 'z', axialPlacement:placement,
    ...(mode === 'rel'
      ? {grow:Math.max(0, (diameter - bar.diameter) / 2), ...(placement
        ? {extraLength:bar.extra}
        : {ends:Math.max(0, bar.extra - bar.reserves[0] - bar.reserves[1]) / 2})}
      : {diameter, height:bar.partSize + bar.extra})};
}

// An edit to the open setup.
export function editSetup(label: string, body: any, stock?: any) {
  const id = S.panel?.id;
  if (!id) return Promise.resolve();
  const stockEdit = stock && pendingStock(stock);
  const entry = {body:{...S.typedSetups.get(id)?.body, ...body}, done:false};
  S.typedSetups.set(id, entry);
  redraw();
  // Turning the setup re-poses the part; the camera stays put (Home fits it).
  return enqueue(label, (job) => api.editSetup(job, id, stockEdit ? {...body, stock:stockEdit.stock} : body)).then((result) => {
    entry.done = true;
    if (!result && S.typedSetups.get(id) === entry) S.typedSetups.delete(id);
    if (stockEdit) {
      stockEdit.done = true;
      if (!result && S.typedStock === stockEdit) S.typedStock = null;
    }
    redraw();
  });
}

// The job's stock: every key written, so one kind's values never linger
// under another's.
const STOCK_KEYS = ['sides', 'perSide', 'top', 'bottom', 'size', 'extra', 'placement', 'min', 'max', 'axis', 'diameter', 'ends', 'height', 'grow', 'extraLength', 'axialPlacement'];
function pendingStock(stock: any) {
  const body = Object.fromEntries(STOCK_KEYS.map((k) => [k, null]));
  const entry = {stock:{...body, ...stock}, done:false};
  S.typedStock = entry;
  return entry;
}

function setStock(label: string, stock: any) {
  const entry = pendingStock(stock);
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

// Mount an already dimensioned blank at its existing ends. Only a bar
// grown by per-end allowances implicitly includes extra chuck material.
function barChuck(setup: Setup, stock: any) {
  const sized = stock.mode === 'cylinder' && (stock.height != null || stock.extraLength != null || stock.axialPlacement);
  return {gripOn:sized ? 'existingBar' : 'extraStock', ...setup.chuck, tailstock:setup.chuck?.tailstock ?? true};
}

// The part held on the rotary as a bar along one of its own axes: the A
// axis through the middle of the part, the setup's X along it, and a chuck
// and tailstock instead of the vise. An existing round blank turns with its
// axis, while box stock and picked stock bodies retain their authored shape.
function turnOnBar(setup: Setup, axis: string, label: string) {
  const candidate = setup.rotaryAxis?.candidates?.find((c: any) => c.axis === axis);
  if (!candidate) return;
  const {point, direction} = candidate;
  const stock = stockNow();
  const chuck = barChuck(setup, stock);
  const reoriented = setup.id === S.job?.setups[0]?.id
    && stockKind(stock, S.bodies).kind === 'round' && (stock.axis ?? 'z') !== axis
    ? {...stock, axis}
    : undefined;
  void editSetup(label, {threeAxis:false, ...barOrigin(setup), ...alongX(setup, direction), rotaryAxis:{point, direction}, fixture:'none', chuck}, reoriented);
}

// The A axis from a picked round face or edge, with the setup's X along
// it (the server lays the part down for a pick along the setup's Z).
export async function aFromPick(setup: Setup, pick: string) {
  const rotaryAxis = pick.startsWith('edge-') ? {edge:pick} : {face:pick};
  const chuck = barChuck(setup, stockNow());
  await editSetup('A axis from the part', {threeAxis:false, ...barOrigin(setup), x:{pick}, rotaryAxis, fixture:'none', chuck});
}

// A setup on the job's rotary: whether the machine has one, whether the
// setup turns on it (a set line, or bar stock about its own axis), and the
// line as the server reads it.
export function rotaryOf(setup: Setup | undefined) {
  const id = S.job?.settings?.machine?.profileId;
  const machine = !!S.manifest!.library('machines').find((m: any) => m.id === id)?.rotaryAxes?.length;
  const axis = setup?.rotaryAxis ?? null;
  return {machine:machine && !!axis, on:!setup?.threeAxis && !!axis?.zeroOnAxis, sign:S.job?.settings?.rotarySignStatus ?? null, bar:axis?.source === 'stock', axis};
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
  } else if (name === 'sleeve') {
    void editSetup('Support sleeve size', {chuck:{...setup.chuck, sleeve:{...setup.chuck.sleeve, [at]:value}}});
  } else if (['extra', 'size', 'place'].includes(name)) {
    const bounds = modelBounds();
    const box = boxStock(stock, bounds);
    const row = boxRows(stock, bounds, rot)[+at];
    if (name === 'place') {
      box.placement[row.k] = orientPlacement({...row.place, offset:value}, row.s);
    } else {
      box[name][row.k] = value;
    }
    setStock(name === 'place' ? 'Stock placement' : 'Stock size', box);
  } else if (['radial', 'ends', 'diameter', 'length', 'axialPlace'].includes(name)) {
    const {mode} = stockKind(stock);
    const round = placedBar(setup, stock, mode);
    if (name === 'axialPlace') {
      const bar = barFields(setup, stock);
      const axialPlacement = {...bar.place, offset:bar.place.anchor === 'center' ? bar.sign * value : value};
      setStock('Bar placement', placedBar(setup, stock, mode, axialPlacement));
    } else {
      const field = {radial:'grow', ends:'extraLength', diameter:'diameter', length:'height'}[name]!;
      if (name === 'ends' && 'ends' in round) {
        const {reserves} = barFields(setup, stock);
        setStock('Bar size', {...round, ends:Math.max(0, value - reserves[0] - reserves[1]) / 2});
      } else {
        setStock('Bar size', {...round, [field]:name === 'radial' ? value / 2 : value});
      }
    }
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
    void enqueue('Corner blending', (id) => api.settings(id, {machine:{cornerBlendMm:v}}));
    return;
  }
  if (act === 'machine' || act === 'machine-yes') {
    const was = machineChoice();
    const first = !was;
    if (v === was) { S.panel = {...panel, asking:null}; redraw(); return; }
    // A job that has a machine changes it only on a second, deliberate press.
    if (!first && act === 'machine') { S.panel = {...panel, asking:v}; redraw(); return; }
    S.panel = {...panel, asking:null};
    const named = (id: string) => machineRecords().find(m => m.id === id)?.name
      ?? (id === was ? S.job?.settings?.machine?.shopName : null) ?? id;
    const previous = named(was);
    void selectMachine(v, first ? 'Pick the machine' : `Machine: ${named(v)}`).then(result => {
      if (!result?.job) return;
      if (!first) toast(`Machine changed from ${previous} to ${named(v)}. Undo puts it back.`);
      if (!first || S.job?.setups.length) return;
      if ((S.bodies?.bodies?.length ?? 0) > 1) openPanel({kind:'bodies', role:'part'});
      else closePanel();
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
    // The remount API names a product. Only occurrence zero can be addressed.
    const product = act === 'body' && role === 'part' ? S.bodies?.bodies?.find((b: any) => b.id === v && b.product != null) : null;
    if (product) {
      if (product.canMachine === false) toast('Only the first occurrence of a product can be machined.');
      else if (product.product !== S.bodies.product) void pickProduct(product.product, product.name);
      return;
    }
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
    // Remove the rotary hardware and zero on the stock's top corner.
    if (v === '3') {
      void editSetup('3-axis setup', {threeAxis:true, chuck:null, origin:{x:'min', y:'min', z:'stockTop', ref:'stock'}});
      return;
    }
    turnOnBar(setup, defaultBarAxis(stock), '4th-axis setup');
    return;
  }
  if (act === 'abar') { disarm(); turnOnBar(setup, v, `A along the part's ${v.toUpperCase()}`); return; }
  if (act === 'arev') { void editSetup('Turn the part end for end', {rotaryReversed:!setup.rotaryReversed}); return; }
  if (act === 'asign') {
    void enqueue(`A+ turns ${v === '1' ? 'counter-clockwise' : 'clockwise'}`, (id) => api.settings(id, {machine:{rotarySign:+v}}));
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
  if (act === 'hold') {
    void editSetup(v === 'tail' ? 'Chuck and tailstock' : 'Chuck only', {fixture:'none', chuck:{...barChuck(setup, stock), tailstock:v === 'tail'}});
    return;
  }
  if (act === 'gripOn') {
    void editSetup('Chuck grip location', {chuck:{...setup.chuck, gripOn:v}});
    return;
  }
  if (act === 'endSupport') {
    if ((v === 'sleeve') === Boolean(setup.chuck.sleeve)) return;
    const sleeve = v === 'sleeve'
      ? {diameter:setup.chuck.diameter, grip:setup.chuck.grip || 10}
      : null;
    void editSetup('End support', {chuck:{...setup.chuck, sleeve}});
    return;
  }
  if (act === 'ax0') { void editSetup(`X0 at the ${v === 'center' ? 'middle' : v === 'min' ? 'left end' : 'right end'}`, {origin:{x:v, y:'center', z:'center', ref:'stock', offset:setup.origin?.offset}}); return; }
  if (act === 'skind' || act === 'smode') {
    const now = stockKind(stock, S.bodies);
    const kind = act === 'skind' ? v : now.kind, mode = act === 'smode' ? v : now.mode || 'rel';
    if (kind === now.kind && mode === now.mode) return;
    if (kind === 'round') {
      const bounds = modelBounds();
      const {machine, on, axis:rotaryAxis} = rotaryOf(setup);
      if (now.kind === 'round') {
        if (mode === 'rel' && stock.diameter < barFields(setup, stock).diameter - 1e-7) {
          toast('The diameter is smaller than the model needs.');
          return;
        }
        setStock('Round stock size mode', placedBar(setup, stock, mode));
      } else {
        const span = stockSpan(bounds);
        const longest = 'xyz'[span.indexOf(Math.max(...span))];
        const axis = on ? lineAxis(rotaryAxis?.direction) : longest;
        if (!axis) { toast('Round stock needs an A axis along a model axis.', true); return; }
        const round = roundStock({axis, mode}, bounds);
        if (machine && !on && !setup.threeAxis) {
          void editSetup('Round stock', {threeAxis:true}, round);
        } else {
          setStock('Round stock', round);
        }
      }
    } else if (kind === 'box') {
      const previous = now.kind === 'box' ? stock : {mode:'offset', sides:2, bottom:1, top:1};
      setStock('Box stock size mode', boxStock(previous, modelBounds(), mode));
    }
    return;
  }
  if (act === 'raxis') {
    const {mode} = stockKind(stock);
    const round = placedBar(setup, stock, mode);
    setStock(`Round stock along ${v.toUpperCase()}`, {...round, axis:modelAxisOf(v, stockRotation(rot))});
    return;
  }
  if (act.startsWith('anchor.')) {
    const bounds = modelBounds();
    const row = boxRows(stock, bounds, rot)[+act.split('.')[1]];
    const box = boxStock(stock, bounds);
    const extra = box.extra ? row.value : row.value - row.partSize;
    box.placement[row.k] = orientPlacement(alignStock(extra, row.place, v), row.s);
    setStock('Stock placement', box);
    return;
  }
  if (act === 'axialAnchor') {
    const {mode} = stockKind(stock);
    const bar = barFields(setup, stock);
    const placed = orientPlacement(bar.place, bar.sign);
    const reserves = bar.sign > 0 ? bar.reserves : [...bar.reserves].reverse();
    const axialPlacement = orientPlacement(alignStock(bar.extra, placed, v, ...reserves as [number, number]), bar.sign);
    setStock('Bar placement', placedBar(setup, stock, mode, axialPlacement));
  }
}

// A stepper's − or + in the panel.
export function panelStep(key: string, now: number, d: number) {
  panelNumber(key, Math.round((now + d) * 100) / 100);
}

// An oblique setup displays the stock's actual model-axis faces, transformed
// into work coordinates with the same frame as the part.
export function stockHandleGeometry(setup: Setup, stock = stockNow()) {
  const rot = stockRotation(setup.frame?.rotation);
  const {kind} = stockKind(stock, S.bodies);
  const k = kind === 'round' ? 'xyz'.indexOf(stock.axis ?? 'z') : null;
  const axis = k == null ? null : axisMap(rot).findIndex(({k:i}: any) => i === k);
  const frame = !rot && setup.frame?.rotation && kind !== 'body' ? setup.frame : null;
  if (S.stockDrag) return {box:S.stockDrag.box, frame, axis};
  if (!frame) return {box:setup.stockBounds, frame, axis};

  const part = modelBounds();
  const sizes = stockSpan(part);
  const bar = kind === 'round' ? barFields(setup, stock) : null;
  const rectangle = kind === 'box' ? boxStock(stock, part) : null;
  const margins = sizes.map((size: number, i: number) => {
    if (bar) {
      if (i === axis) return stockMargins(bar.extra, bar.place);
      const diameter = stock.diameter ?? bar.diameter + 2 * (stock.grow ?? 0);
      return stockMargins(diameter - size, {anchor:'center', offset:0});
    }
    return stockMargins(rectangle!.extra?.[i] ?? rectangle!.size[i] - size, rectangle!.placement[i]);
  });
  return {box:{min:part.min.map((v: number, i: number) => v - margins[i][0]),
    max:part.max.map((v: number, i: number) => v + margins[i][1])}, frame, axis};
}

// Resize via the movable faces of the authored stock axes.
export function stockHandles() {
  const setup = S.panel?.kind === 'setup' && S.panel.tab === 'stock' && S.job!.setups.indexOf(setupOf()!) === 0 ? setupOf() : null;
  if (!setup?.stockBounds || S.zeroPick) return [];
  const stock = stockNow();
  const {kind, mode} = stockKind(stock, S.bodies);
  const rot = stockRotation(setup.frame?.rotation);
  if (kind === 'body') return [];
  const {box, frame, axis} = stockHandleGeometry(setup, stock);
  const mid = [0, 1, 2].map((i) => (box.min[i] + box.max[i]) / 2);
  const out: any[] = [];
  function handles(i: number, key: string, value: number, min: number, place: any, radialAxis?: number) {
    for (const sign of radialAxis == null ? [-1, 1] : [1]) {
      const rate = stockFaceRate(place, sign);
      if (!rate) continue;
      const point = [...mid];
      point[i] = sign > 0 ? box.max[i] : box.min[i];
      const next = point.map((v, k) => v + (k === i ? sign * 10 : 0));
      out.push({key, i, point:toWork(frame, point), next:toWork(frame, next), base:box, value, min, rate,
        lowRate:stockFaceRate(place, -1), highRate:stockFaceRate(place, 1), radialAxis});
    }
  }
  if (kind === 'round') {
    const bar = barFields(setup, stock);
    const along = axis!;
    const side = [0, 1, 2].find((i) => i !== along)!;
    const relative = mode === 'rel';
    handles(side, relative ? 'radial' : 'diameter', relative ? 2 * (stock.grow ?? 0) : stock.diameter,
      relative ? 0 : bar.diameter, {anchor:'center'}, along);
    handles(along, relative ? 'ends' : 'length', bar.extra + (relative ? 0 : bar.partSize),
      minimumExtra(bar.place, ...bar.reserves as [number, number]) + (relative ? 0 : bar.partSize),
      orientPlacement(bar.place, bar.sign));
  } else {
    boxRows(stock, modelBounds(), rot).forEach((row: any, i: number) => {
      const relative = mode === 'rel';
      handles(i, `${relative ? 'extra' : 'size'}.${i}`, row.value,
        minimumExtra(row.place) + (relative ? 0 : row.partSize), row.place);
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
