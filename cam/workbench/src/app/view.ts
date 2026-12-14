// After a change to what is open, the viewport follows: editing hides the
// stock, the open toolpath's heights cross the part, snaps and picking
// switch on or off. `update()` does that and redraws the panes.
import { S, redraw, viewport } from './state.ts';
import { syncPicking, syncPlanes, syncSnaps } from './picking.ts';
import { syncToolStep } from './inspect.ts';
import { syncAxis } from './setup.ts';
import { updating } from './plan.ts';

export function syncView() {
  if (!viewport) return;
  // Choosing or editing a toolpath works on the bare part.
  const op = S.doc?.ops.get(S.selected);
  // A refusal belongs to the current operation in its setup frame. Never
  // project a stale point onto an edit in progress or another setup.
  const at = op?.refusal?.at;
  const setup = S.doc?.opSetup.get(S.selected);
  const show = op && !S.panel && !S.adding && op.enabled !== false && !updating(op.id)
    && at?.frame === 'setup' && (!at.setup || at.setup === setup) && at.xyz;
  viewport.setEditing(Boolean(op && !S.panel || S.adding), show ? {setup, xyz:at.xyz} : null);
  if (!S.adding) S.kindCard = null;
  syncToolStep();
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
