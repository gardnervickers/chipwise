// Keys over the workbench. Esc steps back one thing at a time: a picking
// mode, a panel, the add pane, a menu, the selection, the open toolpath,
// then working in one setup.
import { S, redraw, viewport } from './state.ts';
import { closeInspection } from './stockInspection.ts';
import { redo, saveJob, undo } from './session.ts';
import { stepSpeed, togglePlay } from './plan.ts';
import { closeMenu, closePanel, deselect, leaveAdding, openActiveAdder, setFocus, setSelection } from './select.ts';
import { openOp, pickBox, removeLastPick, selectionFaces, stepRung } from './picking.ts';
import { disarm } from './setup.ts';
import { opAct } from './edits.ts';
import { openTabAt } from './inspect.ts';
import { closeDrawer, hideShop } from './shop.ts';
import { update } from './view.ts';
import { closeDial } from './angle.ts';
import { cancelGeometry, cancelSurfaceAssignment, geometryHistory, surfaceAssignmentDraft } from './geometry.ts';

export function deletesToolpath(target: Element | null) {
  const op = openOp();
  return Boolean(S.doc?.ops.has(S.selected) && !pickBox(op) && !(op && surfaceAssignmentDraft(op)) && !S.sel && !S.panel && target?.closest?.('.left'));
}

export function onKey(e: KeyboardEvent) {
  if (S.shop.open) { if (e.key === 'Escape') hideShop(); return; }
  if (e.key === 'Escape' && S.drawer?.open) { closeDrawer(); return; }
  if (S.ctxMenu && e.key === 'Escape') { S.ctxMenu = null; redraw(); return; }
  if (e.key === 'Escape' && S.menu === 'display') { e.preventDefault(); closeMenu(); return; }
  if (e.key === 'Escape' && closeDial()) { e.preventDefault(); return; }
  const target = e.target as HTMLElement;
  if (e.key === 'Escape' && S.inspection && !target.closest?.('input,select,textarea')) {
    closeInspection();
    return;
  }
  // Timeline markers live inside the slider. Escape still closes the
  // operation a marker opened, while the slider owns its navigation keys.
  if (target.closest?.('input,select,textarea') || (e.key !== 'Escape' && target.closest?.('[role="slider"]'))) return;
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); void saveJob(); return; }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') {
    e.preventDefault();
    // A face set or chain being drawn steps its own picks instead.
    if (geometryHistory(openOp(), e.shiftKey)) return;
    if (e.shiftKey) void redo(); else void undo();
    return;
  }
  if (e.key === 'Tab' && !e.ctrlKey && !e.metaKey && !e.altKey && S.lastHover && stepRung(e.shiftKey)) { e.preventDefault(); return; }
  if (e.key === ']') { stepSpeed(1); return; }
  if (e.key === '[') { stepSpeed(-1); return; }
  // On an open toolpath, keys 1 to 5 jump to its tabs.
  if (/^[1-9]$/.test(e.key) && !e.ctrlKey && !e.metaKey && !e.altKey && openTabAt(Number(e.key) - 1)) return;
  if (e.key === 'Escape') {
    if (S.armed) { disarm(); update(); return; }
    if (S.orientPick) {
      if (S.orientPick.phase !== 'saving') { S.orientPick = null; update(); }
      return;
    }
    if (S.valuePick) { S.valuePick = null; viewport.setLines(); viewport.setHighlight(selectionFaces()); update(); return; }
    if (S.zeroPick) { S.zeroPick = null; S.snapHot = null; update(); return; }
    if (S.menu) { closeMenu(); return; }
    if (S.panel) { closePanel(); return; }
    if (leaveAdding()) return;
    if (S.chain) { S.chain = null; update(); return; }
    if (S.live) { S.live = null; S.heightGhost = null; viewport.setHighlight(selectionFaces()); update(); return; }
    if (S.cutLive) { S.cutLive = null; update(); return; }
    // The face set or chain being drawn goes; what the toolpath has stays.
    const op = openOp();
    if (op && surfaceAssignmentDraft(op)) { cancelSurfaceAssignment(); return; }
    if (op && S.geometryTab === op.id && cancelGeometry(op)) return;
    if (S.sel) setSelection(null);
    else if (S.doc?.ops.has(S.selected)) deselect();
    else if (S.focus) setFocus(null);
    return;
  }
  // While picking, Backspace takes the last pick off rather than deleting the toolpath.
  if ((e.key === 'Delete' || e.key === 'Backspace') && removeLastPick()) { e.preventDefault(); return; }
  // Delete takes the open toolpath away only with focus in the job browser,
  // where its row is: never from its pane, the view or the page, and never
  // while picking.
  if ((e.key === 'Delete' || e.key === 'Backspace') && deletesToolpath(target)) { e.preventDefault(); opAct('delete'); return; }
  if (e.key === 'a' && !e.ctrlKey && !e.metaKey && S.job) { e.preventDefault(); openActiveAdder(); return; }
  // Selecting a toolpath leaves its row button focused. Space activates
  // that control, but the operator can still frame the selected cuts.
  if (e.key === 'f' && !e.ctrlKey && !e.metaKey && !e.altKey
    && !e.isComposing && !e.defaultPrevented && !target.isContentEditable) {
    viewport.fit();
  }
  if (e.key === ' ' && !target.closest?.('button,summary')) { e.preventDefault(); togglePlay(); }
}
