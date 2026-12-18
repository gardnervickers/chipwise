// A rotary drag is a local preview. Only the released angle or a face pick
// enters the same guarded edit queue as a typed direction.
import { signal } from '@preact/signals';
import { hasPlan } from '../../contracts/status.js';
import { api } from '../api.ts';
import { dialAxis, dialGeometry, nearTurn, reachableAt, ringAngle, ringPoint, snapAngle } from '../../contracts/angledial.js';
import { S, toast, viewport } from './state.ts';
import { orient } from './edits.ts';
import { indexes } from './inspect.ts';
import { pauseChain } from './chains.ts';
import { pauseForEdit } from './plan.ts';
import { update } from './view.ts';
import { selectionFaces } from './picking.ts';

interface PhysicalDial {
  direction: number[];
  point: number[];
  sign: number;
  table: boolean;
  travel: [number, number] | null;
}

interface Dial {
  session: symbol;
  job: string;
  op: string;
  setup: string;
  angle: number;
  saved: number;
  turn: boolean;
  physical: PhysicalDial | null;
  pending: symbol | null;
  previewRev: number | null;
  error: string;
}

export const dial = signal<Dial | null>(null);

export function dialAvailable(op: any) {
  return !!op && S.job?.rotaryAxes?.length === 1 && S.job.rotaryAxes[0] === 'A'
    && indexes(S.manifest?.kind(op.kind));
}

// While planning, the operation can carry the previous plan's readouts
// alongside the newly picked face. Only pair an angle with its own revision.
export function directionIndex(op: any) {
  if (hasPlan(S.job) && op.readouts?.rotaryIndex) return op.readouts.rotaryIndex;
  const checked = S.axisAngles.get(op.id);
  return checked?.rev === S.job?.rev ? checked?.angles : undefined;
}

// When converting to explicit angles, keep every untouched rotary. A setup
// can use its last physical index while replanning. A changed face or edge
// needs its own solution before we can fill in the companion axes.
export function angleInputs(op: any): Record<string, number> | null {
  const axes = S.job?.rotaryAxes ?? [];
  const index = directionIndex(op) ?? (!op.orientation ? op.readouts?.rotaryIndex : undefined);
  const values: Record<string, number> = {};
  for (const axis of axes) {
    const key = axis.toLowerCase();
    const value = op.orientation?.kind === 'rotary' ? op.orientation[key] : index?.[axis] ?? index?.[key];
    if (value == null && axes.length > 1 && op.orientation?.kind === 'tool_axis') return null;
    values[key] = Number(value ?? 0);
  }
  return values;
}

export function indexA(op: any) {
  if (!op) return null;
  const read = directionIndex(op)?.A;
  return op.orientation?.kind === 'rotary' ? op.orientation.a ?? 0 : read ?? (op.orientation ? null : 0);
}

export function activeDial() {
  const state = dial.peek();
  return state && state.job === S.jobId && state.op === S.selected && !S.panel && !S.adding && !S.sel && !S.playing
    ? state : null;
}

export function openDial(op: any, physical: PhysicalDial | null = null) {
  const setup = S.doc.opSetup.get(op.id);
  if (!dialAvailable(op) || !setup || !S.jobId) return;
  pauseForEdit();
  pauseChain();
  S.cutLive = S.live = S.valuePick = S.heightGhost = S.orientPick = null;
  S.anglesPending = op.id;
  const angle = indexA(op) ?? 0;
  dial.value = {session:Symbol(), job:S.jobId, op:op.id, setup, angle, saved:angle, turn:false,
    physical, pending:null, previewRev:null, error:''};
  update();
}

export function closeDial() {
  if (!dial.peek()) return false;
  dial.value = null;
  viewport.setHighlight(selectionFaces());
  update();
  return true;
}

async function loadDial(state: Dial, rev: number, orientation: any) {
  dial.value = {...state, previewRev:rev};
  try {
    const result = await api.axisPreview(state.job, state.op, {orientation});
    const latest = activeDial();
    if (!latest || latest.session !== state.session || latest.previewRev !== rev || result.rev !== S.job?.rev) return;
    const saved = orientation?.kind === 'rotary' ? orientation.a ?? 0 : result.angles?.A ?? latest.saved;
    const editing = latest.pending || latest.angle !== latest.saved;
    dial.value = {...latest, physical:result.dial, angle:editing ? latest.angle : saved, saved,
      error:result.dial ? '' : 'This rotary has no A-axis dial.'};
    update();
  } catch (error: any) {
    const latest = activeDial();
    if (!latest || latest.session !== state.session || latest.previewRev !== rev) return;
    if (error.status === 425 && S.job?.rev === rev) {
      // A new copy can be selected before its first plan has published.
      // A response for the same revision may become available on that event.
      dial.value = {...latest, previewRev:null};
    } else if (S.job?.rev === rev) dial.value = {...latest, error:error.message};
  }
}

let shapeCache: {physical: PhysicalDial, bounds: any, faces: any[], shape: ReturnType<typeof dialGeometry>} | null = null;

export function dialShape(state: Dial) {
  const setup = S.job?.setups.find(({id}) => id === state.setup);
  const bounds = setup?.partBounds;
  const physical = state.physical;
  if (!physical || !bounds) return null;
  const faces = S.features.get(state.setup) ?? [];
  if (shapeCache?.physical !== physical || shapeCache.bounds !== bounds || shapeCache.faces !== faces) {
    shapeCache = {physical, bounds, faces, shape:dialGeometry(physical, bounds, faces)};
  }
  return shapeCache.shape;
}

export function syncDial() {
  const state = activeDial();
  if (!state) {
    if (dial.peek()) dial.value = null;
    shapeCache = null;
    if (viewport.angleTool) viewport.setAngleTool(null, null, null);
    return false;
  }
  const job = S.job!;
  const op = S.doc.ops.get(state.op);
  if (!op || viewport.active !== state.setup) return false;
  if (!job.planning && state.previewRev !== job.rev && !state.pending) void loadDial(state, job.rev, op.orientation ?? null);
  const shape = dialShape(state);
  viewport.setTurn(shape?.table && state.turn
    ? {point:shape.point, direction:shape.direction, angle:shape.sign * state.angle * Math.PI / 180} : null);
  if (shape) {
    const tool = S.sims.get(state.setup)?.timeline?.tools?.find((t: any) => t.id === op.toolId)
      ?? job.toolLibrary?.find((t: any) => t.id === op.toolId);
    const tip = ringPoint(shape, state.angle);
    // In the rotating part view the work transform brings this setup-frame
    // direction back to the vertical spindle.
    viewport.setAngleTool(tip, dialAxis(shape, state.angle), tool);
  }
  return true;
}

export function draftAngle(angle: number) {
  const state = activeDial();
  if (!state || state.pending || state.angle === angle) return;
  dial.value = {...state, angle};
  syncDial();
}

export function dragAngle(x: number, y: number, free: boolean) {
  const state = activeDial();
  const shape = state && dialShape(state);
  if (!state || !shape) return;
  const hit = viewport.pickRestingPlane(x, y, shape.center, shape.direction);
  let angle = hit ? nearTurn(ringAngle(shape, hit), state.angle) : state.angle;
  if (!hit) {
    // On an edge-on ring choose the nearer angular branch along the line.
    const rect = viewport.canvas.getBoundingClientRect();
    let best = Infinity;
    for (let delta = -90; delta <= 90; delta += 2) {
      const candidate = state.angle + delta;
      const p = viewport.project(ringPoint(shape, candidate), true);
      const distance = Math.hypot(x - rect.left - p.x, y - rect.top - p.y) + Math.abs(delta) * .02;
      if (distance < best) { best = distance; angle = candidate; }
    }
  }
  const snapped = snapAngle(shape, angle, free);
  const faces = free ? [] : shape.flats.filter((flat: any) => Math.abs(nearTurn(flat.angle, snapped) - snapped) < 1e-6)
    .map((flat: any) => flat.id);
  viewport.setHighlight(selectionFaces(), faces);
  draftAngle(snapped);
}

export function cancelAngle() {
  viewport.setHighlight(selectionFaces());
  const state = activeDial();
  if (state) draftAngle(state.saved);
}

export function commitAngle(angle: number) {
  const state = activeDial();
  if (!state || state.pending) return;
  if (!Number.isFinite(angle)) { update(); return; }
  viewport.setHighlight(selectionFaces());
  if (state.physical && !reachableAt(state.physical.travel, angle)) {
    toast('A is outside rotary travel.', true);
    cancelAngle();
    update();
    return;
  }
  const op = S.doc.ops.get(state.op);
  if (angle === state.saved && op?.orientation?.kind === 'rotary') return;
  void commitDial(state, {kind:'rotary', a:angle}, angle, 'Set A');
}

async function commitDial(state: Dial, request: any, angle: number, label: string) {
  const pending = {...state, angle, pending:Symbol()};
  dial.value = pending;
  syncDial();
  const result = await orient(state.op, request, label);
  const latest = activeDial();
  if (latest?.pending !== pending.pending) return;
  const saved = result?.job ? indexA(S.doc.ops.get(state.op)) ?? angle : state.saved;
  dial.value = {...latest, angle:saved, saved, pending:null};
  update();
}

export function pickDialFace(face: string) {
  const state = activeDial();
  if (!state || state.pending) return;
  void commitDial(state, {face}, state.angle, 'Use the picked direction');
}

export function toggleDialTurn() {
  const state = activeDial();
  if (!state?.physical?.table) return;
  dial.value = {...state, turn:!state.turn};
  syncDial();
}
