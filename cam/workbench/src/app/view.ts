// After a change to what is open, the viewport follows: editing hides the
// stock, the open toolpath's heights cross the part, snaps and picking
// switch on or off. `update()` does that and redraws the panes.
import { S, redraw, viewport } from './state.ts';
import { syncPicking, syncPlanes, syncSnaps } from './picking.ts';
import { syncToolStep } from './inspect.ts';
import { syncAxis } from './setup.ts';
import { syncDial } from './dial.ts';

export function syncView() {
  if (!viewport) return;
  // Choosing or editing a toolpath works on the bare part.
  viewport.setEditing(Boolean(S.doc?.ops.get(S.selected) && !S.panel || S.adding));
  if (!S.adding) S.kindCard = null;
  syncToolStep();
  syncPlanes();
  syncSnaps();
  syncPicking();
  syncAxis();
  syncDial();
}

export function update() {
  syncView();
  redraw();
}

// The busy bar under the open toolpath's name is drawn from updating();
// nothing to do here, but seek() calls it as the old page did.
export function syncBusy() {}
