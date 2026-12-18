// Feedback on an edit: what the clock and the view show while its result is
// being made, and what it changed for every toolpath once it is made.
//
// Nothing here guesses at feasibility or names geometry. Times, statuses and
// selections are the server's; a time is compared only between two settled
// plans, and a change in which toolpaths cut is said before any time.
import { hasPlan } from './status.js';
import { clock } from '../src/lib/format.ts';

export function combinedTiming(records) {
  const bases = new Set(records.map((record) => record.timing).filter(Boolean));
  return bases.size > 1 ? 'mixed' : bases.values().next().value ?? null;
}

// Only the controller estimate includes the configured path mode. Keep the
// individual path clocks distinct for comparisons even with the same label.
export const timingLabel = (basis) => !basis || basis === 'controller' ? null
  : basis === 'mixed' ? 'mixed estimate' : 'path estimate';

export function timingTitle(basis) {
  if (basis === 'controller') return 'Controller estimate using the configured path mode';
  if (basis === 'mixed') return 'Combines estimates from different timing methods';
  if (timingLabel(basis)) return 'Fallback estimate from planned motion';
  return undefined;
}

// ---------- the job clock while a plan is being made ----------

// The clock keeps a toolpath still being made at a guessed length (its last
// time, or a placeholder for a new one) so the track keeps its shape. That
// layout is one plan's clock only when nothing waits and the plan is the
// current one (`current`). Otherwise neither its total nor the playhead's
// place on it is a time, and the clock reads, in order of preference:
// - `previous`: the settled time of the plan before, which stands, tagged,
//   until the new plan is settled. No playhead time goes over it: the two
//   are of different plans.
// - the toolpaths made before the first one still being made, a real
//   subtotal of this plan, with the playhead while it is within them.
// - nothing, before any toolpath is made.
// `t` is the playhead on the laid-out clock; `setup` reads one setup.
// `making`: a plan for a newer revision is under way. `partial`: the plan
// leaves out a toolpath that has no toolpath (partialJob), so even its
// settled time is not the whole program's. Returns {total, at, tag}: total
// and at in seconds or null, tag the word beside them.
export function clockReading(timeline, {t = null, setup = null, current = true, previous = null, making = false, partial = false} = {}) {
  const spans = setup == null ? timeline.spans : timeline.spans.filter((s) => s.setup === setup);
  const waiting = spans.some((s) => s.pending);
  // A setup's time on the clock, its tool changes included.
  const own = timeline.setups.find((s) => s.id === setup);
  const whole = () => setup == null ? timeline.total : own ? own.t1 - own.t0 : spans.reduce((a, s) => a + (s.t1 - s.t0), 0);
  if (!waiting && current) return {total:whole(), at:setup == null ? t : null, tag:partial ? 'partial' : null};
  if (previous != null) return {total:previous, at:null, tag:'previous'};
  if (waiting) {
    const first = spans.find((s) => s.pending);
    const sub = setup == null ? timeline.fence ?? first.t0 : spans.slice(0, spans.indexOf(first)).reduce((a, s) => a + (s.t1 - s.t0), 0);
    if (!(sub > 0)) return {total:null, at:null, tag:null};
    return {total:sub, at:setup == null && t != null && t <= sub + 1e-6 ? t : null, tag:'so far'};
  }
  // Everything is made but this plan is not settled, and there is none
  // before it: its own times, said to be so.
  return {total:whole(), at:null, tag:making ? 'simulating' : 'previous'};
}

export function clockTiming(timeline, setup = null, subtotal = false) {
  const spans = setup == null ? timeline.spans : timeline.spans.filter((s) => s.setup === setup);
  const end = subtotal ? spans.findIndex((s) => s.pending) : -1;
  return combinedTiming(end < 0 ? spans : spans.slice(0, end));
}

// ---------- the open toolpath ----------

const NO_PATH = new Set(['refused', 'noTool', 'blocked', 'unavailable', 'uncertain']);
const STEP_WORDS = {sending:'waiting', queued:'waiting', calc:'calculating', loading:'loading'};

// What the view says about the open toolpath when what it shows is not its
// current result. `step`: where its new result is (sending, queued, calc,
// loading, simulating) or null; `hasPath` whether a path of it is drawn;
// `status` its outcome; `shown` the toolpath at the playhead when that is
// another. Null when the view plainly shows its result.
export function liveWords({name, step, hasPath, status, reason, shown}) {
  if (step === 'provisional-refusal') return {tone:'warn', name, state:'Provisional · no toolpath', reason, shown};
  if (step === 'provisional') return {tone:'busy', name, state:'Provisional path'};
  if (step === 'provisional-sim') return {tone:'busy', name, state:'Provisional path · simulating'};
  if (step === 'simulating') return {tone:'busy', name, state:'New path · simulating'};
  if (STEP_WORDS[step]) return {tone:'busy', name, state:`${hasPath ? 'Previous path · ' : ''}${STEP_WORDS[step]}`};
  if (NO_PATH.has(status)) return {tone:'warn', name, state:'No toolpath', reason, shown};
  if (status === 'skipped') return {tone:'', name, state:'No cuts', reason, shown};
  return null;
}

// ---------- what an edit changed ----------

// A plan whose every switched-on toolpath has an outcome.
export function settled(job) {
  return Boolean(job && hasPlan(job) && job.setups.every((s) => s.ops.every((op) => op.enabled === false || op.status !== 'planning')));
}

// A toolpath in the program: switched on and made.
export const cuts = (op) => op.enabled !== false && op.status === 'generated';

// A toolpath's own time as the tree and inspector show it: its moves, from
// its first to its last (playbackTime), else the server's time. The tool
// change before it is the job's: a reorder moves it to another toolpath
// without changing what either cuts.
export const opSeconds = (op) => op.playbackTime ?? (op.time > 0 ? op.time : 0);
// The job's and a setup's time keep every tool change (setup.time).
const cycleSeconds = (op) => op.enabled === false ? 0 : Number(op.time) || 0;
export const jobSeconds = (job) => job.setups.reduce((a, s) => a + (Number.isFinite(s.time) ? s.time : s.ops.reduce((b, op) => b + cycleSeconds(op), 0)), 0);

// A switched-on toolpath meant to cut that has no toolpath: the job's time
// leaves it out, so it is a partial time. A skip (nothing left for it to
// cut) is a complete outcome, not a missing one.
export const missing = (op) => op.enabled !== false && NO_PATH.has(op.status);
// `setup` reads one setup's toolpaths.
export const partialJob = (job, setup = null) => Boolean(job?.setups?.some((s) => (setup == null || s.id === setup) && s.ops.some(missing)));

// A selection in one form. Hosts write a face or edge in a list of them
// either as its number or as that number named for the list ("face-46" in
// `faces` is face 46); other entries (feature ids, chains) stay as they are.
export function plainTargets(targets) {
  if (!targets || typeof targets !== 'object') return {};
  const out = {};
  for (const [k, v] of Object.entries(targets)) {
    const named = new RegExp(`^${k.replace(/s$/, '').replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}-(\\d+)$`);
    out[k] = Array.isArray(v) ? v.map((x) => typeof x === 'string' && named.test(x) ? Number(x.match(named)[1]) : x) : v;
  }
  return out;
}

// A selection as a value: the same entries in any order and either form
// read the same, and none reads as an empty list. Each entry (a chain's
// edges in their order) stays as it is.
export function selectionKey(targets) {
  const plain = plainTargets(targets);
  return JSON.stringify(Object.keys(plain).sort().flatMap((k) => {
    const v = plain[k];
    if (Array.isArray(v)) return v.length ? [[k, [...new Set(v.map((x) => JSON.stringify(x)))].sort()]] : [];
    return v == null ? [] : [[k, JSON.stringify(v)]];
  }));
}

function placed(job) {
  const out = new Map();
  for (const setup of job.setups) setup.ops.forEach((op, index) => out.set(op.id, {op, setup:setup.id, index}));
  return out;
}

// The toolpaths that moved, plus any that changed setup. Within a setup a
// toolpath stayed when every longest run of toolpaths kept in order keeps
// it: dragging one far moves that one; swapping two neighbours moves both,
// since either could have been dragged.
function movedOps(was, now) {
  const moved = new Set();
  const setups = new Set([...now.values()].map((p) => p.setup));
  for (const setup of setups) {
    const before = new Map([...was.values()].filter((p) => p.setup === setup).map((p) => [p.op.id, p.index]));
    const ids = [...now.values()].filter((p) => p.setup === setup && before.has(p.op.id)).map((p) => p.op.id);
    const kept = alwaysKept(ids.map((id) => before.get(id)));
    ids.forEach((id, k) => { if (!kept[k]) moved.add(id); });
  }
  for (const [id, p] of now) if (was.has(id) && was.get(id).setup !== p.setup) moved.add(id);
  return moved;
}

// For distinct numbers in a new order: whether each is in every longest
// increasing run. One is in some when the runs ending and starting at it
// make a longest; in every one when it alone is at its step of those runs.
function alwaysKept(xs) {
  const n = xs.length, up = new Array(n).fill(1), on = new Array(n).fill(1);
  for (let i = 0; i < n; i++) for (let j = 0; j < i; j++) if (xs[j] < xs[i]) up[i] = Math.max(up[i], up[j] + 1);
  for (let i = n - 1; i >= 0; i--) for (let j = i + 1; j < n; j++) if (xs[j] > xs[i]) on[i] = Math.max(on[i], on[j] + 1);
  const longest = Math.max(0, ...up), steps = new Map();
  const some = xs.map((_, i) => up[i] + on[i] - 1 === longest);
  some.forEach((s, i) => { if (s) steps.set(up[i], (steps.get(up[i]) ?? 0) + 1); });
  return some.map((s, i) => s && steps.get(up[i]) === 1);
}

// What the job `after` changed from the job `before`, toolpath by toolpath:
// its explicit selection, its place in the order, whether it cuts, and its
// time. Outcomes and times compare only when both plans are settled; a
// change in which toolpaths cut leaves the job's time without a delta, and
// a job time that leaves out a toolpath with no toolpath is partial, never
// compared as a gain. A toolpath's time is its own (opSeconds); tool changes
// stay in the job's. Selections compare in one form (plainTargets).
export function consequences(before, after) {
  if (!before?.setups || !after?.setups) return null;
  const was = placed(before), now = placed(after);
  const known = settled(before) && settled(after);
  const moved = movedOps(was, now);
  const ops = new Map();
  let membership = false;
  let changedTiming = false;
  for (const [id, {op}] of now) {
    const old = was.get(id)?.op;
    if (!old) {
      const c = {added:true};
      if (known && missing(op)) c.missing = true;
      ops.set(id, c);
      if (known && cuts(op)) membership = true;
      continue;
    }
    const c = {};
    if (selectionKey(old.targets) !== selectionKey(op.targets)) c.selection = true;
    if (moved.has(id)) c.moved = true;
    if (known) {
      const a = cuts(old), b = cuts(op);
      if (a !== b) {
        c.cuts = b ? 'started' : 'stopped';
        membership = true;
        if (!b && missing(op)) c.missing = true;
      } else if (a && (op.timing ?? null) !== (old.timing ?? null)) {
        changedTiming = true;
      } else if (a && Math.abs(opSeconds(op) - opSeconds(old)) >= .5) {
        c.time = {before:opSeconds(old), after:opSeconds(op)};
        if (op.timing) c.time.timing = op.timing;
      }
    }
    if (Object.keys(c).length) ops.set(id, c);
  }
  const removed = [...was.values()].filter((p) => !now.has(p.op.id)).map((p) => p.op);
  if (known && removed.some(cuts)) membership = true;
  const total = {before:settled(before) ? jobSeconds(before) : null, after:known ? jobSeconds(after) : null,
    partialBefore:partialJob(before), partialAfter:known && partialJob(after)};
  const timingBefore = combinedTiming(before.setups.filter((s) => s.time > 0));
  const timingAfter = combinedTiming(after.setups.filter((s) => s.time > 0));
  if (timingBefore || timingAfter) Object.assign(total, {timingBefore, timingAfter});
  total.delta = total.before != null && total.after != null && !membership && !total.partialBefore && !total.partialAfter
    && !changedTiming && timingBefore === timingAfter
    ? total.after - total.before : null;
  return {ops, removed, total, membership, known};
}

export function signed(delta) {
  return `${delta < 0 ? '−' : '+'}${clock(Math.abs(delta))}`;
}

// The consequences in a few words, in the order they matter: which
// toolpaths left or joined the program and why (skipped with no cuts, or
// no toolpath), then the job's time (a delta only when the same toolpaths
// cut and neither time is partial), then order and selection.
// `name(id or op)` names a toolpath as the tree does. `open` is the
// toolpath being edited, whose own time leads. `said`: toolpaths whose
// outcome is already said beside this (the open one's "No toolpath"), left
// out here so no name is said twice. Empty when nothing changed.
export function summary(cq, name, open = null, most = 2, said = new Set()) {
  if (!cq) return [];
  const words = [];
  const few = (list, tail) => list.length ? `${list.slice(0, most).join(', ')}${list.length > most ? ` +${list.length - most}` : ''} ${tail}` : null;
  const skipped = [], none = [], started = [], added = [], selection = [];
  let moved = false;
  for (const [id, c] of cq.ops) {
    if (said.has(id)) { if (c.moved) moved = true; continue; }
    if (c.missing) none.push(name(id));
    else if (c.cuts === 'stopped') skipped.push(name(id));
    else if (c.added) added.push(name(id));
    if (c.cuts === 'started') started.push(name(id));
    if (c.selection && id !== open) selection.push(name(id));
    if (c.moved) moved = true;
  }
  const own = open && cq.ops.get(open)?.time;
  if (own) words.push(`${name(open)} ${clock(own.before)} → ${clock(own.after)}${timingLabel(own.timing) ? ` ${timingLabel(own.timing)}` : ''}`);
  for (const w of [few(none, 'no toolpath'), few(skipped, 'no cuts, not in the program'), few(started, 'now cut' + (started.length === 1 ? 's' : '')),
    few(cq.removed.map(name), 'removed'), few(added, 'added')]) if (w) words.push(w);
  // The job's time compares once both plans are settled, never before; a
  // time without a toolpath that has none is partial and gets no delta.
  const {before, after, delta, partialBefore, partialAfter, timingBefore, timingAfter} = cq.total;
  const job = (s, partial, timing) => [clock(s), partial && 'partial', timingLabel(timing)
    ?? (timingBefore !== timingAfter && timing === 'controller' ? 'controller estimate' : null)].filter(Boolean).join(' ');
  if (before != null && after != null && (Math.abs(after - before) >= .5 || cq.membership || partialBefore !== partialAfter || timingBefore !== timingAfter)) {
    words.push(`Job ${job(before, partialBefore, timingBefore)} → ${job(after, partialAfter, timingAfter)}${delta != null ? ` (${signed(delta)})` : ''}`);
  }
  if (moved) words.push('Order changed');
  if (selection.length) words.push(few(selection, 'selection changed'));
  return words;
}
