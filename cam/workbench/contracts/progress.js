// What the status pill and the toolpath list say while a plan is being made.
//
// The planner announces each toolpath as it starts it, and the server says
// once when the whole plan is published. Nothing in between measures how far
// a toolpath has got, and one toolpath can take minutes while another takes
// a blink, so progress is never a percentage: it is which toolpath is being
// made, how many came before it, and how long it has been at it. A plan
// that is published but not loaded yet is loading, not planning.

import { clock } from '../src/lib/format.ts';

// Words for the steps before any toolpath is made.
const PHASES = {reading:'Reading the part', features:'Finding features', planning:'Planning toolpaths'};

// After this long on one toolpath, say how long it has taken.
export const SLOW_SECONDS = 5;

// Whether the plan for `rev` has been published: the server said so (its
// last planning step, or the revision is ready), whatever the snapshot in
// hand still says.
export function publishedPlan(phase, ready, rev) {
  return ready >= rev || phase?.rev === rev && phase.phase === 'planning' && phase.pct >= 100;
}

// The pill's words while the plan is busy. `plan` is from planning():
// {current, index, total, since, loading}; `name` names a toolpath by id.
export function planText(plan, phase, name, now = Date.now()) {
  if (plan.loading) return 'Loading toolpaths';
  if (plan.current) {
    const n = Math.min(plan.index + 1, plan.total);
    const took = elapsed(plan, now);
    return `Planning ${n} of ${plan.total} · ${name(plan.current) ?? 'toolpath'}${took ? ` · ${took}` : ''}`;
  }
  return PHASES[phase?.phase] ?? PHASES.planning;
}

// How long the current toolpath has taken, once it is slow enough to say.
export function elapsed(plan, now = Date.now()) {
  if (!plan?.current || plan.since == null) return '';
  const seconds = (now - plan.since) / 1000;
  return seconds >= SLOW_SECONDS ? clock(seconds) : '';
}

// Each toolpath's place in the plan being made, for its row, in `order`:
// 'calc' while the planner makes it, 'built' once made and new or come out
// different, 'loading' or 'queued' when it has nothing to show meanwhile.
// A toolpath made again just as it was is not news and has no place. One
// that has a result to show (`kept`) keeps its row as it was until the
// planner is on it or its new path is in: the planner passing it says
// nothing yet of what it made. `made(id)` says the planner is past it;
// `now` and `before` map toolpaths to their prints in this plan, as far as
// they are in, and in the plan shown.
export function rowStates(order, {current = null, loading = false, made, kept, now, before}) {
  const state = new Map();
  for (const id of order) {
    const known = now.has(id);
    if (known && now.get(id) === before?.get(id)) continue;
    if (kept(id) && !known && id !== current) continue;
    state.set(id, known || made(id) ? 'built' : loading ? 'loading' : id === current ? 'calc' : 'queued');
  }
  return state;
}

// A toolpath row's words for its place in the plan.
export function rowText(state, took = '') {
  if (state === 'calc') return took ? `Calculating… ${took}` : 'Calculating…';
  return {built:'Calculated', queued:'Waiting', loading:'Loading…'}[state] ?? '';
}
