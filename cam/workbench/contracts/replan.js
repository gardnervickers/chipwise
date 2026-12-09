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

// The first toolpath, in cutting order, whose path is new or differs from
// the plan before. `order` is the toolpath ids in cutting order; `before`
// and `after` map ids to prints. Null when nothing changed, or when there
// was no plan before to compare with.
export function firstChanged(order, before, after) {
  if (!before?.size) return null;
  for (const id of order) {
    if (!after.has(id)) continue;
    if (before.get(id) !== after.get(id)) return id;
  }
  return null;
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
