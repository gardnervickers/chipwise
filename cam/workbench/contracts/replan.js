// What a new plan changed, and which news about planning is already old.
//
// Every edit plans the whole job again, so "the toolpath that was
// recalculated" means the one whose path came out different. The sim
// restarts from the first such toolpath, so what plays is the new path.

// A cheap print of a toolpath's path: its segment count and a hash of its
// points to the micron. Two prints match when the path did not change.
export function pathPrint(op) {
  const p = op?.positions;
  if (!p?.length) return '0';
  let h = 0x811c9dc5;
  for (let i = 0; i < p.length; i++) h = Math.imul(h ^ Math.round(p[i]*1000), 0x01000193);
  return `${p.length}:${h >>> 0}`;
}

// The first toolpath on the clock that does not cut as it did in the plan
// before: its path is new or differs, or one before it changed, moved,
// came or went, so it starts from other stock. `order` is the toolpath ids
// on the clock; `before` and `after` are plans, each {order, prints}. Null
// when nothing changed, or when there was no plan before to compare with.
export function firstChange(order, before, after) {
  if (!before?.order?.length || !after?.order) return null;
  const same = unchangedPrefix(before, after);
  return order.find((id) => !same.has(id)) ?? null;
}

// The toolpaths a simulation of an earlier plan still plays truly: the
// longest run from the start of the job, in cutting order, whose toolpaths
// are the same ones in the same places with the same prints. Each cuts the
// same stock as before, so the earlier simulation of them is still right;
// from the first difference on, the stock they start from may not be.
// `before` is the plan that was simulated and `after` what is known of the
// new one, each {order, prints}; a toolpath not made yet has no print.
export function unchangedPrefix(before, after) {
  const same = new Set();
  if (!before?.order || !after?.order) return same;
  for (let i = 0; i < before.order.length; i++) {
    const id = before.order[i];
    const print = after.prints.get(id);
    if (after.order[i] !== id || print == null || print !== before.prints.get(id)) break;
    same.add(id);
  }
  return same;
}

// The setups, of `setups` in cutting order, whose simulation of the
// toolpaths made so far would show something the one on screen does not:
// a made toolpath it does not already play truly. `made` lists the made
// toolpaths, `setupOf(id)` names a toolpath's setup and `played(setup)` is
// the set its simulation on screen plays truly. A toolpath made again just
// as it was, after others made just as they were, plays on from the last
// simulation, which already shows the stock it leaves.
export function setupsToSimulate(setups, made, setupOf, played) {
  const wanted = new Set();
  for (const id of made) {
    const setup = setupOf(id);
    if (setup != null && !wanted.has(setup) && !played(setup).has(id)) wanted.add(setup);
  }
  return setups.filter((id) => wanted.has(id));
}

// Whether a sign of planning for `rev` is news. A plan the page has already
// loaded is done: a late progress event, or a snapshot that was in flight
// while it was published, must not start that revision over.
export function planningIsNews(rev, published) {
  return !(published >= rev);
}

// A simulation plays as soon as its toolpaths are made, before the plan is
// checked. These are the setups whose simulation of plan `rev` still plays
// without what the check found and has not been asked for it: the ones to
// fetch again once that check is done. `sims` maps a setup to {rev,
// timeline, partial, asked}.
export function awaitingChecks(sims, rev) {
  return [...sims].filter(([, sim]) => sim.rev === rev && !sim.partial && !sim.asked && sim.timeline?.verified === false)
    .map(([id]) => id);
}
