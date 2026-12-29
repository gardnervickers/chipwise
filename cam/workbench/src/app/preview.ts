// A change to a toolpath is previewed in place. The first one makes a copy
// of the job on the server, and the copy is shown instead of the job: read,
// planned and played like any job, by its own id, keeping the view, the
// selection and the playhead. Every further edit of toolpaths goes to the
// copy. Apply makes all of it one change of the job, undone in one step;
// Discard shows the job again as it was. Until then the job takes no write
// and the copy takes only edits of toolpaths (api.ts).
import { api } from '../api.ts';
import { S, editingOp, redraw, toast } from './state.ts';
import { chain, closePreview, dropPreview, enqueue, holdPreview, refreshSoon, showJob } from './session.ts';
import { applyHold } from './construct.ts';
import { geometryEditor, geometryForApply, saveDraft } from './geometry.ts';
import { openTab, opPickStep } from './inspect.ts';
import { select } from './select.ts';
import type { Preview } from './state.ts';

// Whether `id` is the job open: the one shown, or the other side of its
// preview. A reply for either still belongs on screen.
export const isOpenJob = (id: string | null) => Boolean(id) && (id === S.jobId || id === S.preview?.baseId || id === S.preview?.jobId);

const editedDuringApply = new WeakSet<Preview>();

// As enqueue, but an edit with no preview open makes one first.
export function previewEdit(label: string, run: (id: string) => Promise<any>, active?: () => boolean): Promise<any> {
  if (!S.jobId || !S.job || active && !active()) return Promise.resolve();
  // An edit made while Apply is under way is previewed again on what Apply made.
  if (S.preview?.applying) {
    editedDuringApply.add(S.preview);
    return new Promise((resolve) => { void chain(async () => { resolve(previewEdit(label, run, active)); }); });
  }
  if (!S.preview) startPreview();
  return enqueue(label, run, 'edit', active);
}

function startPreview() {
  const job = S.job!;
  const p: Preview = {baseId:job.jobId, baseRev:job.rev, jobId:'', baseJob:job, baseCut:null, state:'forking', applying:false, rejected:0, steps:0, undone:0, labels:[]};
  S.preview = p;
  if (S.menu === 'post') S.menu = null;
  globalThis.addEventListener?.('beforeunload', holdPreview);
  redraw();
  void chain(() => fork(p));
}

// The copy is made once the edits sent before it are in the job.
async function fork(p: Preview) {
  let made: Awaited<ReturnType<typeof api.preview>> | null = null;
  try {
    for (let attempt = 0; !made; attempt++) {
      const job = await api.job(p.baseId);
      if (p.state !== 'forking') return;
      try {
        made = await api.preview(p.baseId, job.rev);
        Object.assign(p, {baseJob:job, baseRev:job.rev});
      } catch (error: any) {
        // Another tab changed the job between the read and the copy.
        if (error.status !== 409 || attempt) throw error;
      }
    }
    if (p.state !== 'forking') { void api.discardPreview(made.jobId).catch(() => {}); return; }
    api.setRevision(made.jobId, made.rev);
    const copy = made.job;
    // The copy holds the job's plan: what the page has of it stays on
    // screen, and comes back on Discard.
    const loaded = S.jobId === p.baseId && S.planDone === `${p.baseId}:${p.baseRev}`;
    Object.assign(p, {jobId:made.jobId, state:'open', baseCut:loaded ? S.cut : null});
    api.previewOpened(p.jobId, p.baseId);
    showJob(copy, S.job?.jobId === p.baseId && S.job.rev === copy.rev);
  } catch (error: any) {
    if (made) void api.discardPreview(made.jobId).catch(() => {});
    if (p.state !== 'forking') return;
    closePreview(p, 'failed');
    toast(`Could not preview the change: ${error.message}`, true, 9000);
    redraw();
  }
}

// After the edits sent before it. A preview with nothing left changed
// leaves no change in the job. Apply is offered only while nothing holds it
// (applyHold), and asks again once those edits are in: a draft still
// lacking inputs, or geometry still being picked, keeps the preview open on
// what holds it, so nothing is committed unfinished or lost.
export function applyPreview() {
  if (S.preview?.applying) return Promise.resolve();
  const editor = editingOp()?.id;
  const geometry = geometryForApply();
  if (geometry) saveDraft(geometry.op, geometry.edit, geometry.draft);
  const p = S.preview;
  if (!p || p.applying || p.state !== 'open' && p.state !== 'forking') return Promise.resolve();
  // Apply waits behind every pending edit, including ordinary field changes.
  // If one fails, keep its specific refusal visible and let the user retry.
  const rejected = p.rejected;
  const saves = [...S.geometrySaves.values()];
  const picks = [...S.pending.values()];
  editedDuringApply.delete(p);
  p.applying = true;
  redraw();
  return chain(async () => {
    if (p.state !== 'open') return;
    if (p.rejected !== rejected || saves.some((save) => !save.accepted) || picks.some((pick) => !pick.accepted) || held()) {
      p.applying = false;
      redraw();
      return;
    }
    if (!p.steps) { dropPreview(p, true); return; }
    let result, rev;
    try {
      // The copy's newest revision: an edit's answer may not have carried it.
      ({rev} = await api.job(p.jobId));
      result = await api.applyPreview(p.baseId, p.baseRev, {jobId:p.jobId, rev});
    } catch (error: any) {
      if (p.state !== 'open') return;
      p.applying = false;
      toast(error.status === 409 ? 'The job changed since this preview was made, so the preview was not applied.' : error.message, true, 9000);
      redraw();
      return;
    }
    if (p.state !== 'open') return;
    // The plan shown is the job's now if the copy's newest plan was in.
    const same = S.job?.rev === rev && S.published === rev;
    const job = result?.job ?? await api.job(p.baseId).catch(() => null);
    if (p.state !== 'open') return;
    // A new selection or work entered while the request was out still owns the pane.
    const closeEditor = editor && editingOp()?.id === editor && !S.edits.size && !editedDuringApply.has(p) && !applyHold();
    closePreview(p, 'applied');
    if (closeEditor) select(null);
    showJob(job ?? p.baseJob, Boolean(job) && same);
    if (!job) refreshSoon(0);
  });
}

function held() {
  const hold = applyHold();
  if (hold) showHold(hold);
  return Boolean(hold);
}

// What holds Apply, opened and said.
export function showHold(hold: {why: string, op?: string}) {
  if (hold.op && editingOp()?.id !== hold.op && S.doc?.ops.has(hold.op)) select(hold.op);
  const op = hold.op && S.doc?.ops.get(hold.op);
  if (op && geometryEditor(op).draft) {
    const tab = opPickStep();
    if (tab) openTab(tab);
  }
  toast(`Not applied yet. ${hold.why}.`, false, 6000);
}

export function discardPreview() {
  const p = S.preview;
  if (p && !p.applying) dropPreview(p, false);
}
