// Live feedback on an edit (contracts/feedback.js): whose numbers the clock
// reads, what the view shows of the open toolpath while its new result is
// made, and what the edit changed for every toolpath. The job it is compared
// with is the one an edit preview started from (S.preview.baseJob), or the
// job before a reorder until the next change to the job.
import { clockReading, consequences, liveWords, partialJob, plainTargets, summary } from '../../contracts/feedback.js';
import { hasPlan, rechecking } from '../../contracts/status.js';
import { S, redraw, viewport } from './state.ts';
import { keptRow, pathShown, planning } from './plan.ts';
import { facesOf } from './picking.ts';
import type { Job } from '../types.ts';

// ---------- the clock ----------

// The clock is this revision's plan: published and loaded, every setup's
// simulation of it whole, nothing waiting and no edit on its way.
function settledClock(job: Job | null) {
  const tl = S.timeline;
  if (!job || S.gen || S.pending.size || !hasPlan(job) || S.planKey !== `${job.jobId}:${job.rev}`) return false;
  if (tl.spans.some((s: any) => s.pending)) return false;
  return tl.setups.every((s: any) => !s.timeline || (s.rev === job.rev && !s.timeline.partial));
}

// The last settled clock of each job, read while the next plan is made.
const settledTimes = new Map<string, {total: number, setups: Map<string, number>}>();

// The job clock's reading and the word beside it (contracts/feedback.js
// clockReading): this plan's, the settled one before it, or the toolpaths
// made so far. `setup` reads one setup; `t` is the playhead.
export function clockState(setup: string | null = null, t: number | null = null) {
  const job = S.job, current = settledClock(job);
  if (current) settledTimes.set(job!.jobId, {total:S.timeline.total, setups:new Map(S.timeline.setups.map((s: any) => [s.id, s.t1 - s.t0]))});
  // An edit preview reads the job it started from until it has its own.
  const before = current ? null : settledTimes.get(S.jobId!) ?? (S.preview ? settledTimes.get(S.preview.baseId) : null);
  const previous = before ? setup == null ? before.total : before.setups.get(setup) ?? null : null;
  const reading = clockReading(S.timeline, {t, setup, current, previous, making:Boolean(S.gen), partial:partialJob(job, setup)});
  return {...reading, tag:reading.tag ?? (current && rechecking(job) ? 'checking' : null)};
}

// ---------- the open toolpath ----------

export const opName = (op: any) => op ? `${op.n} · ${op.name}` : '';

// Where the open toolpath's new result is, while the view shows another.
function stepOf(op: any) {
  const id = op.id;
  if ([...S.pending.keys()].some((key) => key === id || key.startsWith(`${id}:`))) return 'sending';
  const gen = S.gen;
  if (gen && !gen.paths.has(id)) {
    const state = planning()?.state.get(id);
    return state === 'calc' || state === 'loading' ? state : 'queued';
  }
  // Made again just as it was: what is drawn is its result.
  if (gen && gen.prints.get(id) === S.cut?.prints.get(id)) return null;
  if (gen || S.timeline.span(id)?.pending) return 'simulating';
  if (S.job && !hasPlan(S.job) && !S.job.planError && op.enabled !== false) return 'queued';
  return null;
}

// What the view says of the open toolpath, or null when it plainly shows
// that toolpath's current result.
export function liveStatus() {
  const op = S.doc?.ops.has(S.selected) ? S.doc.ops.get(S.selected) : null;
  if (!op || op.enabled === false) return null;
  const made = S.gen?.paths.get(op.id)?.result;
  // A refusal in the plan being made is its result, ahead of the plan.
  const step = made?.refused ? null : stepOf(op);
  const row = keptRow(op);
  const status = made ? (made.refused ? 'refused' : 'generated') : row.status;
  const at = S.current !== op.id && S.timeline.span(S.current) ? S.doc.ops.get(S.current) : null;
  return liveWords({name:opName(op), step, hasPath:pathShown(op.id), status,
    reason:made?.refused?.title ?? row.refusal?.title ?? row.reason ?? null, shown:at ? opName(at) : null});
}

// ---------- what the edit changed ----------

// A reorder sent outside a preview: the job before it, until the job
// changes again (an edit, undo) or it is put away.
let reorder: {base: Job, jobId: string, rev: number | null} | null = null;

export function noteReorder(sent: Promise<any>) {
  const base = S.job;
  if (!base || S.preview) return;
  const mark = reorder = {base, jobId:base.jobId, rev:null as number | null};
  void sent.then((result) => {
    if (reorder !== mark) return;
    const rev = result?.job?.rev ?? (S.jobId === mark.jobId && S.job!.rev > base.rev ? S.job!.rev : null);
    if (rev == null) reorder = null; else mark.rev = rev;
    redraw();
  });
}

export function dismissConsequences() {
  if (!reorder) return;
  reorder = null;
  redraw();
}

// The job compared with, and what started the comparison.
export function baseline(): {base: Job, kind: 'preview' | 'reorder'} | null {
  const base = S.preview?.baseJob;
  if (S.preview && base) return {base, kind:'preview'};
  if (reorder && (reorder.jobId !== S.jobId || (reorder.rev != null && S.job?.rev !== reorder.rev))) reorder = null;
  return reorder?.rev != null ? {base:reorder.base, kind:'reorder'} : null;
}

let memo: {base: Job, job: Job, cq: any} | null = null;
export function currentConsequences() {
  const b = baseline();
  if (!b || !S.job) return null;
  if (memo?.base !== b.base || memo.job !== S.job) memo = {base:b.base, job:S.job, cq:consequences(b.base, S.job)};
  return memo.cq;
}

export const opConsequence = (id: string) => currentConsequences()?.ops.get(id) ?? null;

// The comparison in a few words, for the view.
export function consequenceWords() {
  const b = baseline(), cq = currentConsequences();
  if (!b || !cq) return null;
  const names = new Map<string, any>([...b.base.setups.flatMap((s) => s.ops), ...S.job!.setups.flatMap((s) => s.ops)].map((op) => [op.id, op]));
  const name = (x: any) => opName(typeof x === 'string' ? names.get(x) : x);
  const open = S.doc?.ops.has(S.selected) ? S.selected : null;
  // The open toolpath's own outcome, when the view already says it, is not
  // said again.
  const words = summary(cq, name, open, 2, new Set(open && liveStatus() ? [open] : []));
  return words.length ? {kind:b.kind, words} : null;
}

// ---------- a toolpath's selection on the part ----------

// Pointing at a toolpath in the tree lights the geometry it was given on
// the part in view, in place of what is lit, until the pointer leaves.
let lit: {id: string, prev: any[], ours: any[]} | null = null;

export function lightOp(id: string | null) {
  if (!viewport) return;
  if (!id || id !== lit?.id) {
    if (lit && viewport.lit === lit.ours) viewport.setHighlight(...lit.prev);
    lit = null;
  }
  const op = id && S.doc?.ops.get(id);
  if (!op || lit) return;
  const setup = S.doc.opSetup.get(id);
  if (setup !== viewport.active) return;
  const faces = facesOf(setup, plainTargets(op.targets));
  if (!faces.length) return;
  const prev = viewport.lit;
  viewport.setHighlight(faces);
  lit = {id, prev, ours:viewport.lit};
}
