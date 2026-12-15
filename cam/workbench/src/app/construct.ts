// Making toolpaths from explicit choices (contracts/construct.js). A kind
// picked in the add pane becomes a draft in the preview: switched off, so
// nothing is planned, open on its Tool and Geometry. The edit that gives it
// its last input (a tool, geometry, or its kind's scope where it offers
// one) also switches it on, and one that takes an input away switches
// it off again (draftEdit, applied to every toolpath edit on its way to the
// preview), so undo and redo step through inputs and planning together. A
// kind picked for an existing toolpath opens the change card: Replace or
// Add after, carrying only what is ticked. All of it goes through
// previewEdit, and Apply waits for every draft to have its inputs.
import { ApiError, api, shapeOpWrites } from '../api.ts';
import { changeCommands, changeOffer, draftEdit, draftNeeds, explicitTargets, incomplete, needsLine, newToolpath, pickedTargets, scopeOf } from '../../contracts/construct.js';
import { kindChoice } from '../../contracts/features.js';
import { previewEdit } from './preview.ts';
import { S, redraw } from './state.ts';
import type { Preview } from './state.ts';
import { select } from './select.ts';
import { update } from './view.ts';

// The toolpaths made as drafts in a preview, by id, for as long as the
// preview lasts: a draft whose add is undone and redone is a draft again,
// and none outlives Apply, Discard or another job. `whole` is its kind's
// scope chosen while it still lacked a tool; once it is switched on with no
// picks, that is the choice, and an undo of it asks again.
interface Draft {whole: boolean}
const byPreview = new WeakMap<Preview, Map<string, Draft>>();
const draftsHere = (create = false) => {
  const p = S.preview;
  if (!p) return null;
  if (create && !byPreview.has(p)) byPreview.set(p, new Map());
  return byPreview.get(p) ?? null;
};
const madeHere = (op: any) => (op && draftsHere()?.get(op.id)) || null;

// Whether a toolpath made here runs over its kind's scope by choice.
const wholeOf = (op: any, d: Draft) => d.whole || (op.enabled !== false && !explicitTargets(op.targets));

// What a toolpath made here still needs. Nothing once it has its inputs.
export function draftNeedsOf(op: any): {tool: boolean, geometry: boolean} {
  const d = madeHere(op);
  return d ? draftNeeds(S.manifest, op, wholeOf(op, d)) : {tool:false, geometry:false};
}

// A draft: made here and still missing an input, or with its scope
// chosen and its switch-on not yet in.
export function draftOf(op: any): Draft | null {
  const d = madeHere(op);
  if (!d) return null;
  if (op.enabled !== false) d.whole = false;
  return incomplete(draftNeedsOf(op)) || op.enabled === false && d.whole ? d : null;
}

// The drafts of the job shown, in its order.
function unfinished(): any[] {
  if (!draftsHere()?.size) return [];
  return [...(S.doc?.ops.values() ?? [])].filter((op) => draftOf(op));
}

const needsWords = (op: any) => needsLine(draftNeedsOf(op)) || 'Not planned yet';

// What the pill says while drafts lack inputs: the first, by name.
export function draftStatus(): {op: string, text: string} | null {
  const open = unfinished();
  if (!open.length) return null;
  const first = `${open[0].name}: ${needsWords(open[0]).toLowerCase()}`;
  return {op:open[0].id, text:open.length > 1 ? `${first} (+${open.length - 1} more)` : first};
}

// Why Apply must wait, and the toolpath to open for it, or null: a draft
// lacking inputs, picks not yet in the preview, or geometry being picked
// or saved. Asked when Apply is offered and again once every edit sent
// before it is in, so nothing on its way is left out or lost.
export function applyHold(): {why: string, op?: string} | null {
  if (S.geoSave && S.doc?.ops.has(S.geoSave.op)) return {why:'Saving geometry', op:S.geoSave.op};
  const picking = S.geo?.editor?.draft && S.doc?.ops.get(S.geo.op);
  if (picking) return {why:`${picking.name}: add or cancel the geometry being picked`, op:picking.id};
  if (S.pending.size) return {why:'Sending picks'};
  const status = draftStatus();
  return status && {why:status.text, op:status.op};
}

// An edit of a toolpath on its way to the preview: a draft's planning
// follows its inputs in that same edit; a draft lacking inputs is neither
// switched on nor copied.
function shapeWrite(jobId: string, opId: string, body: any, action: 'edit' | 'duplicate') {
  // A feature allowance is a standalone patch to a resolved feature group.
  if (Object.hasOwn(body, 'groupOverrides')) return body;
  const p = S.preview;
  const d = p?.jobId === jobId ? madeHere({id:opId}) : null;
  const op = S.doc?.ops.get(opId);
  if (!op) return body;
  if (body.targets) body = {...body, targets:pickedTargets(S.manifest, op, body.targets)};
  if (!d) return body;
  if (action === 'duplicate') {
    if (draftOf(op)) throw new ApiError(`${op.name}: ${needsWords(op).toLowerCase()} before it can be copied`, 422);
    return body;
  }
  const shaped = draftEdit(S.manifest, op, body, d.whole);
  if (shaped.refused) throw new ApiError(`${op.name}: ${shaped.refused.toLowerCase()} before it is switched on`, 422);
  return shaped.body;
}
shapeOpWrites(shapeWrite);

// The latest request to open what it made takes over the pane; what it made
// is a draft whatever the operator opened since.
let latest = 0;
export function openMade(label: string, run: (id: string) => Promise<any>, made?: (id: string) => void) {
  const request = ++latest, was = S.selected;
  return previewEdit(label, run).then((result) => {
    const added = result?.op?.id ?? result?.opId;
    if (!added) return result;
    made?.(added);
    if (request === latest && (S.selected === was || S.selected == null) && S.doc?.ops.get(added)) { select(added); S.fresh = added; }
    else redraw();
    return result;
  });
}

// A kind picked to add: the draft, at its place in the setup, aimed at the
// features of a fit chip if one was clicked. A kind that needs nothing more
// is added switched on.
export function draftToolpath(setup: string, kind: string, features: any[] = [], after: string | null = null) {
  // One click is one toolpath, however long the queue ahead of it.
  const key = `${setup}|${kind}`;
  S.pendingAdds ??= new Set();
  if (S.pendingAdds.has(key)) return;
  S.pendingAdds.add(key);
  S.adding = null;
  const {body, needs} = newToolpath(S.manifest, S.job, setup, kind, features, after);
  update();
  void openMade(`Add ${S.manifest!.kindLabel(kind)}`, (id) => api.commands(id, [{action:'add', body}]), (added) => {
    if (incomplete(needs)) draftsHere(true)?.set(added, {whole:false});
  }).finally(() => S.pendingAdds.delete(key));
}

// Its kind's scope chosen, or unchosen, for a draft whose kind offers one.
// With a tool already picked, choosing it is the last input: it switches
// the draft on, one edit that one undo takes back.
export function chooseWhole(op: any, on: boolean) {
  const {label, filter} = scopeOf(S.manifest, op.kind);
  if (filter) {
    // Save the choice even if another input is still pending. Choosing
    // Select alone leaves the previous cut intact until the first pick.
    if (on && op.targets?.filter !== filter && !explicitTargets(op.targets)) {
      void previewEdit(`${label} for ${op.name}`, (id) => api.editOp(id, op.id, {targets:{filter}}));
    }
    return;
  }
  const d = draftOf(op);
  if (!d || d.whole === on) return;
  d.whole = on;
  redraw();
  if (on && !incomplete(draftNeedsOf(op))) void previewEdit(`${label} for ${op.name}`, (id) => api.editOp(id, op.id, {enabled:true}));
}

// ---------- another kind for a toolpath ----------

// The change card's state: the toolpath, the kind picked for it, what is
// ticked to carry, and the host's answer to the last try.
export interface Carry {tool?: boolean, geometry?: boolean, direction?: boolean, settings?: boolean}
export interface Change {op: string, kind: string, carry: Carry, error: string, busy: boolean}

export function openChange(kind: string) {
  const op = S.switching && S.doc?.ops.get(S.switching);
  if (!op || kind === kindChoice(S.manifest, op)) return;
  S.kindCard = null;
  S.change = {op:op.id, kind, carry:{}, error:'', busy:false} as Change;
  redraw();
}
export function closeChange() { S.change = null; redraw(); }

// What could carry, from the toolpath as it is now. A draft with no picks
// and its scope not chosen has no scope to carry.
export function offerFor(change: Change) {
  const op = S.doc?.ops.get(change.op);
  if (!op) return null;
  const d = draftOf(op);
  return {op, offer:changeOffer(S.manifest, op, change.kind, S.features.get(S.doc.opSetup.get(op.id)) ?? [], !d || d.whole)};
}

export function setCarry(patch: Carry) {
  const c = S.change as Change | null;
  if (!c) return;
  c.carry = {...c.carry, ...patch};
  c.error = '';
  redraw();
}

// Replace puts the new toolpath in the old one's place; Add after keeps both.
// A refusal stays on the card with the host's reason, nothing retried.
export function applyChange(mode: 'replace' | 'after') {
  const c = S.change as Change | null;
  const found = c && !c.busy && offerFor(c);
  if (!found) return;
  const {op, offer} = found;
  const {commands, needs, whole} = changeCommands(S.manifest, S.doc.opSetup.get(op.id), op, c.kind, offer, {mode, carry:c.carry});
  c.busy = true;
  c.error = '';
  redraw();
  const to = S.manifest!.kindLabel(c.kind);
  void openMade(mode === 'after' ? `Add ${to} after ${op.name}` : `Change ${op.name} to ${to}`, async (id) => {
    try { return await api.commands(id, commands); } catch (error: any) {
      if (S.change === c) c.error = error.message || 'The change was refused.';
      throw error;
    }
  }, (added) => { if (incomplete(needs)) draftsHere(true)?.set(added, {whole}); }).finally(() => {
    c.busy = false;
    if (S.change === c && !c.error) S.change = null;
    redraw();
  });
}
