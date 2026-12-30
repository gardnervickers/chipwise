import { atTime, jointsAt, poseAt } from '../../sim.js';
import { signal } from '@preact/signals';
import { axes, gridPitch, openingSpan, type Inspection } from '../lib/stockSection.ts';
import { S, lensSig, redraw, viewport } from './state.ts';
import { pauseForEdit } from './plan.ts';

export const stockWitness = signal<number[] | undefined>(undefined);

export function overlayGridPitch() {
  const volume = viewport?.setups.get(viewport.active)?.volume;
  return gridPitch(volume?.pitch?.toArray());
}

// A playhead can be showing a prior job revision or an incomplete setup
// during a replan. Neither has the requested setup's removal clock.
export function sectionSource() {
  const job = S.jobId, rev = S.job?.rev;
  const [setup, time] = viewport?.playhead ?? [];
  if (!job || rev == null || !setup || viewport.active !== setup || S.gen ||
      S.edits.size > 0 || viewport.picking || S.valuePick || S.armed || S.orientPick || S.zeroPick) return null;
  const sim = S.sims.get(setup);
  const scene = viewport.setups.get(setup);
  if (!sim || sim.rev !== rev || sim.partial || !sim.timeline?.count ||
      sim.timeline !== scene?.timeline || !sim.timeline.stockState ||
      sim.timeline.stockState !== S.job?.stockState || !Number.isFinite(time)) return null;
  return {job, rev, setup, time, timeline:sim.timeline, volume:scene.volume};
}

export function inspectionHere() {
  const w = S.inspection;
  if (!w) return null;
  const source = sectionSource();
  return source && w.state === source.timeline.stockState && w.setup === source.setup &&
    w.job === source.job && w.rev === source.rev ? w : null;
}

export function closeInspection() {
  S.inspection = null;
  stockWitness.value = undefined;
  if (viewport) viewport.canvas.style.cursor = 'grab';
  redraw();
}

export function setSection(changes: Partial<Omit<Inspection, 'job' | 'rev' | 'setup' | 'state'>>) {
  const w = inspectionHere();
  if (!w) return;
  pauseForEdit();
  S.inspection = {...w, ...changes};
  redraw();
}

export function inspectAtTool() {
  const source = sectionSource();
  if (!source) return;
  pauseForEdit();
  const {job, rev, setup, time, timeline, volume} = source;
  const at = atTime(timeline, time);
  const {tip} = poseAt(timeline, jointsAt(timeline, at), 'part', at.index);
  // A retract can put the tip well above or beside the blank. Start on
  // the nearest point of its bounds so there is material to look at.
  const center = tip.map((x: number, i: number) => volume ? Math.max(volume.min[i], Math.min(volume.max[i], x)) : x);
  const old = inspectionHere();
  const span = old?.span ?? openingSpan(timeline.tools[timeline.tool[at.index]]?.diameter);
  S.inspection = {job, rev, setup, state:timeline.stockState, center, plane:old?.plane ?? 'XZ', span,
    mode:'section', surface:old?.surface ?? null};
  lensSig.value = null;
  viewport.setModelOnly?.(false);
  viewport.reveal();
  redraw();
}

// Pick the design surface even when it is hidden under the stock overlay.
// Through an opening, fall back to the current section plane.
export function inspectionPoint(x: number, y: number) {
  const w = inspectionHere();
  if (!w) return null;
  const hit = viewport.pick(x,y);
  if (hit) {
    const center = hit.point.toArray();
    if (w.mode === 'section') return {center};
    const face = typeof hit.face === 'string' && /^face-\d+$/.test(hit.face) ? Number(hit.face.slice(5)) : null;
    return {center, surface:{point:center, face, triangle:hit.triangle}};
  }
  if (w.mode === 'surface') return null;
  const ray = viewport.viewRay(x,y);
  const normal = axes[w.plane][2];
  if (!ray || Math.abs(ray.direction[normal]) < 1e-8) return null;
  const t = (w.center[normal] - ray.origin[normal]) / ray.direction[normal];
  return t >= 0 ? {center:ray.origin.map((x: number, i: number) => x + ray.direction[i] * t)} : null;
}
