// After a change to what is open, the viewport follows: editing hides the
// stock, the open toolpath's heights cross the part, snaps and picking
// switch on or off. `update()` does that and redraws the panes.
import { S, redraw, viewport } from './state.ts';
import { syncPicking, syncPlanes, syncSnaps } from './picking.ts';
import { syncToolStep } from './inspect.ts';
import { syncAxis } from './setup.ts';
import { updating } from './plan.ts';
import { refusalLocation, withPending } from './edits.ts';
import { activeDial } from './angle.ts';
import { toWork } from '../../contracts/items.js';

function pickedDirection(op: any) {
  const saved = op?.orientation;
  const preview = op && S.axisAngles.get(op.id);
  const setup = S.job?.setups.find(({id}) => id === S.doc?.opSetup.get(op?.id));
  if (!saved?.from || !setup?.frame || preview?.rev !== S.job?.rev || !preview?.pickPoint) return null;
  return {
    tip:toWork(setup.frame, preview.pickPoint),
    axis:toWork({rotation:setup.frame.rotation}, saved.axis),
  };
}

export function syncView() {
  if (!viewport) return;
  // Choosing or editing a toolpath works on the bare part.
  const op = S.doc?.ops.get(S.selected);
  // A refusal belongs to the current operation in its setup frame. Never
  // project a stale point onto an edit in progress or another setup.
  const refusal = op && withPending(op).refusal;
  const setup = S.doc?.opSetup.get(S.selected);
  const witness = refusalLocation(refusal, setup);
  const show = op && !S.panel && !S.adding && !S.orientPick && op.enabled !== false && !updating(op.id) && witness.xyz;
  viewport.setEditing(Boolean(op && !S.panel || S.adding), show ? witness : null);
  if (!S.adding) S.kindCard = null;
  const toolTab = syncToolStep();
  const direction = op && toolTab && setup === viewport.active && !S.panel
    && !S.adding && !S.orientPick && !activeDial() && !S.playing && !S.inspection
    && !witness.attempt && op.enabled !== false && pickedDirection(op);
  viewport.setPickedDirection?.(direction || null);
  syncPlanes();
  syncSnaps();
  syncPicking();
  syncAxis();
}

export function update() {
  syncView();
  redraw();
}

// The busy bar under the open toolpath's name is drawn from updating();
// nothing to do here, but seek() calls it as the old page did.
export function syncBusy() {}
