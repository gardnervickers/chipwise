# One stock model for adaptive roughing

Status: stage 1 built 2026-12-06 (section 8). Stages 2 and 3 are not. Section 7
lists what I have not verified.

## 1. What exists today

Adaptive roughing (Wavefront and Classic, through the experimental adapter)
plans one level at a time. Between cutting passes it must decide where the
tool may travel and where it may come down. Two different models of the stock
take part.

**The real stock.** `StockView` in `chipwise-stockview`, backed by dexel rays
in `chipwise-sim`. A snapshot is immutable. Cutting produces a new snapshot
(`commit_prepared`). It knows the blank's true shape and everything earlier
operations removed. Every other strategy's linker plans against it.

**The adapter's private stock.** `ClearedColumns` in the adapter: a grid of
top-of-stock heights that starts as a full box to the top of the blank and is
lowered only by this operation's own cuts. A second private model,
`SectionTravelStock`, is a bitmap of the level's material.

After the adapter has decided everything, the app's **prepared audit** checks
the finished program leg by leg against the real stock, rolling it forward as
it goes. The audit is the judge. It runs on its own thread, and the adapter
cannot see its stock or its verdicts while planning.

So the adapter predicts, with a private model, what the audit will accept.
Where the prediction is wrong it either refuses moves that are safe (round
bar, rest roughing, ramps from the top of the blank) or, in principle,
proposes moves the audit then rejects. The private model contains about a
thousand lines whose purpose is to approximate the real one, including
assumptions about where the real model's rays fall.

## 2. Semantics

- **Stock at step k**: the incoming stock minus the swept volume of legs
  0..k-1 of this operation, in program order.
- **Clear**, for a travel leg at step k: the tool's cutting cylinder,
  translating along the leg, meets no stock at step k, within the stated
  tolerance.
- **Model of failure**: the stock is represented by rays at a finite pitch.
  A feature thinner than the pitch can be missed. This limit is the real
  model's, shared by every strategy and by the audit; nothing here makes it
  better or worse.
- **Concurrency**: one operation is planned by one thread, in program order.
  Snapshots are immutable, so reading one from two threads is safe by
  construction. Whether producing successors from the same snapshot on two
  threads is safe is not stated in the code (section 7).

## 3. Requirements

Correctness (what must hold for the output to be safe):

- **C1.** Every travel leg is clear of the stock at its step.
- **C2.** Every decision reads the stock of its own step: not an earlier
  one, and not a model that can disagree with it.
- **C3.** "Could not prove clear" is treated as not clear.

Availability (what must hold for a plan to come out at all):

- **A1.** When a proposed link cannot be proved clear there is a fallback
  that can be: a lift to a height proved clear. When that fails too, the pass
  is skipped and reported, as today.

Operational (cost, not safety):

- **O1.** Plan time must not get worse. Today the audit's cost is dominated
  by the tool-against-part clearance check, not by the stock.

Safeguard (defence against planner bugs, not needed for correctness if C1 to
C3 hold):

- **S1.** The independent audit of the finished program stays.

The single-model requirement is C2. Seeding the private grid from the real
stock (what I did on 2026-12-05) meets C1 but not C2: the two models agree
only at the planes where I sync them.

## 4. Proposal

**The adapter carries the real stock, rolled forward, and asks it.**

1. The adapter holds a snapshot, starting from the operation's incoming
   stock. After each pass it accepts, it commits that pass's legs to get the
   next snapshot. This is the call the audit makes.
2. Every travel decision is one question to the current snapshot: may the
   flat cutter translate from a to b (`audit_flat_cutter`)? This is the
   question the audit asks of a travel leg. The adapter and the audit then
   use the same predicate on the same stock, so they cannot disagree about
   it.
3. Lift heights come from the snapshot's own heights
   (`heightfield`, `excludes_axial_cylinder`), not from the top of the blank.
4. Each level's material and legal region are sectioned from the current
   snapshot, not the incoming one. The kernel then sees this operation's
   earlier cuts directly, and the "carried clearance" bookkeeping goes.

**Who proposes links.** Searching for a route by asking the real stock about
every candidate would be far too many questions. So the split is:

- The kernel proposes: Wavefront already plans stay-down links through
  space it knows is free at the level, and Classic returns its own.
- The real stock decides: each proposed link is checked once. If it fails,
  the fallback is a lift, checked the same way.

The kernel's raster is then a way of generating candidates. It has no
authority: a link it believes in is used only if the real stock agrees.
That is the sense in which there is one stock model.

**What is deleted.** `ClearedColumns`, `SectionTravelStock`, the adapter's
own route search and its retrace, strip and posted-cap proofs, and both of
this week's patches (`open_above`, the helix inset). Roughly 3,000 lines.

## 5. Alternatives

- **Keep the grid, seed it better** (true heights instead of planes). Fixes
  the symptoms seen so far. Still two models, so it fails C2, and the next
  stock shape or operation order finds the next disagreement.
- **Have the audit report back** and let the adapter retry what it rejects.
  One model in the end, but the planner works blind and loops; plan time
  suffers and the code that guesses stays.
- **Give the kernel's passes to the app's standard linker**, the one every
  other strategy uses, which already rolls the real stock in batches. This
  removes the adapter's certificate entirely and is the least new code. I do
  not yet know whether it can take a proposed stay-down link and just check
  it, or what its own links look like on these paths; the old adaptive used
  it and its links were the tangle we are replacing. It needs a spike before
  I can rank it against the proposal.

## 6. Stages

Each stage is judged on the ten reference parts plus the round-bar case,
with pictures, before the next starts.

0. **Measure.** Time one `audit_flat_cutter` call and one `commit_prepared`
   call on Mold. If either costs more than about a millisecond the proposal
   needs batching (commit per pass, not per leg) or the standard-linker
   alternative. Half a day. No behaviour change.
1. **Decide links with the real stock**, behind a switch, for Wavefront and
   Classic. The private grid still exists but is no longer asked. Compare
   lifts, skipped passes and plan time against today.
2. **Section levels from the rolling snapshot.** Remove carried clearance.
3. **Delete** the private models and the two patches.
4. Optional: let the audit reuse the adapter's snapshots instead of
   replaying every leg again. This trades some of the audit's independence
   (S1) for time, so it is your call when we get there.

## 7. Not verified

- The cost of the two calls in stage 0. No figure exists in the code.
- Whether two threads may each roll successors from one incoming snapshot
  (the adapter and the audit would). Snapshots are immutable with internal
  caches; the code does not say.
- That `audit_flat_cutter` covers every travel shape the adapter emits. It
  takes a straight translation of a flat cutter. Ball or bull tools and arcs
  are outside it; the adapter is flat-tool only today.
- How the standard linker behaves on these paths (section 5).
- Whether the old experimental cores (offset, field) should be ported or
  removed. They depend on the private grid. I would remove them.

## 8. Stage 1 as built

The proposal had the adapter hold its own rolling snapshot and ask it. What
is built is simpler: the audit itself is the stock the adapter asks.

- `PreparedJudge` (camcore `pattern.rs`): `offer(axis, legs)` audits the legs
  as the motion after everything accepted so far. Accepted legs advance the
  stock. A refusal changes nothing and names the first refused leg.
- The prepared audit (`pipeline/prepared.rs`) runs on the planning thread
  and implements the judge. Legs the planner had accepted are not audited
  again; anything else in the final stream is audited at the end as before.
- The adapter (`native/drive.rs`) offers each pass with its arrival, in
  order: the planner's floor route when it is not much slower than a
  retract, a hop just above the level, a retract. A pass no arrival reaches
  is skipped and reported, and so is a later pass that would take a skipped
  pass's load.

Consequences for the requirements: C1 and C2 hold by construction for
arrivals, because the predicate and the stock are the audit's own. S1
changes meaning: the audit is no longer a second opinion after the fact, it
is the only opinion. The private grid is still stamped, but only as the
planners' record of earlier cuts (stage 2 removes that use).

Measured on Bracket, Mold and Manifold with Wavefront: no pass skipped for
want of an arrival (before: 44 mm2 on Mold, 241 mm2 on Mold's upper floor
rest). Plan time under load: about 10% more than the private-grid path on
Manifold; not yet measured on a quiet machine.

Diagnostics: `CHIPWISE_CAM_LINK_DEBUG=1` prints each refusal.

Stage 2 and 3 (2026-12-07, #75): each level is limited to the judge's
stock just before it is planned, read one tolerance above the plane where
a level at the same depth has already been cut. The uncut report reads the
same stock. The private grid, its link certificate, the unjudged path with
its `CHIPWISE_CAM_PRIVATE_LINKS` switch and Classic Adaptive are deleted;
the adapter holds no record of removed material.
