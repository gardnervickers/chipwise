# Planning a roughing cut through its next bite

December 15, 2026 · Proposed experiments and architecture

**Decision to test.** Give the planner freedom to choose where it stops cutting, how it leaves, where it returns and how it takes the next bite, together. Keep the current planner as a measured competitor. Start with a straight slot where we can estimate the opportunity cheaply before rewriting production code.

## What are we paying for?

In the [return plate trial](2026-12-15-roughing-front.md), the Ø6 tool has 3.4 mm of lateral room after allowance. On level one, 6.48 m of cuts and 3.04 m of links clear about 3,980 mm². At 0.9 mm of effective width that area represents 4.42 m of productive travel. Even the segments labelled cutting deserve scrutiny. Entry contributes removal and width varies, so 4.42 m is a reference, not a lower bound.

A shortcut cut roughing time from 45:58 to 44:29 while increasing planar turns over 90° from 31 to 1,698. Guarding the turns gave back almost all of the gain. The packed guide search already sped up planning without changing the motion. Increasing depth and width together produced 24:31 with a different cut and a local coverage difference. Keep those three effects separate.

For a fixed job, minimize elapsed time to remove the requested reachable volume within allowance. Count approach, entry, cutting, returns, exits, lifts and cleanup. A pass can remove more now and leave the next pass a worse shape. A longer empty return can be faster if it lets the tool keep moving smoothly. With one-sided climb cutting, some return travel is useful. Neither percentage in cut nor path length is the objective.

## What the literature changes

- [Jacso et al., 2022](https://link.springer.com/article/10.1007/s00170-022-09527-z) optimized one repeating B-spline loop for straight slots with wall tangency, smoothness and engagement constraints. Use that idea to build an expensive reference solution offline. Repeatability ends at a bend or a change in incoming material.
- [Held and Pfeiffer, 2025](https://cad-journal.net/files/vol_22/CAD_22%285%29_2025_731-747.pdf) vary the spacing of machining circles on a pocket skeleton while tracking previously machined area and limiting engagement angle. This gives us an independent geometric competitor for branching pockets. Test their spacing idea against the actual stock front, including pre-cleared regions.
- [Sougavabar et al., January 2026](https://www.sciencedirect.com/science/article/pii/S1526612525013532) couple variable stepover with cutting parameters and use custom code for non-cutting portions. Compare variable advance at fixed programmed feeds first. Check the ordinary posted output so a controller-specific shortcut cannot account for the result.
- [Variable radial-step spirals, December 2026](https://www.sciencedirect.com/science/article/pii/S2213846326002828) adapt the geometry at constant programmed feed in circular pockets. Include uninterrupted spirals as a control wherever the stock permits a continuous cut. Forcing every front into repeated loops would discard this advantage.

The open question for Chipwise is whether a small local search can get close to the best repeating cut while adapting to arbitrary incoming stock, changing width, splits and merges. None of these studies establishes that result.

## First experiment — how much room is there?

1. Freeze the current planner, settings, stock resolution and lowering tolerances. Replay a long straight 10 mm slot with the return plate recipe, including 3 mm maximum depth, 0.30 mm wall and 0.20 mm floor allowance, 0.9 mm width, 600 mm/min cutting feed, 6,000 rpm and climb direction. Retain the trial's entry and travel settings. Record the actual contact intervals and the front left after every bite.
2. Measure the middle of the slot separately. Search a single cycle with a translated endpoint, matching tangent and curvature at the seam. Vary advance, cut shape, departure, return depth into cleared space and re-entry point. Try a circle/arc family and a free spline family. Score seconds per millimeter of net advance. Reject a cycle if translating its successor stock back fails to reproduce the same working front within tolerance or leaves a trail of uncut cusps. Replay multiple repeats independently to expose drift.
3. Compare the existing path, fixed cut with optimized return, joint optimization at fixed advance, then joint optimization with variable advance. Give comparable searches the same evaluation budget and repeat with a larger budget to gauge convergence. Report the best feasible observed result, with no claim of global optimality.
4. Put the start, end and cleanup back in. Run a short blind slot, a wider slot and a partially opened slot. A steady-state win that disappears on short work tells us when to keep the simpler path. If most of the loss comes from entry or level scheduling, move the rewrite there.

**Proposed investment gate.** Seek at least 15% less steady-state time than today at unchanged settings and no quality regression. If two substantially different curve families both stall below 5% after increasing the search budget, stop pursuing loop shape and profile the next source of loss. Between those marks, require evidence that the savings survive startup and termination before expanding scope. These are project decisions, not published performance predictions.

## Production design if the experiment wins

### Represent a complete transition

Keep guide extraction and legal tool-center regions as sources of possible cuts. Replace the decision to finish a cut before considering its successor. One candidate spans a known incoming pose and tangent, the loaded sweep, any roll-off and return, and enough of the next loaded sweep to measure re-engagement. Include a continuous cut through the seam, a cleared return and a checked lift as alternatives. The successor portion is lookahead. Commit a prefix once and carry its exact end state forward.

A candidate records the curve, feed intent, tool axis, allowed contact by interval, resulting local stock changes and the conditions required at the next seam. Stock determines actual contact. A purported empty return that cuts needs to be evaluated as cutting or rejected. Startup, helix, last sliver and exit have explicit boundary conditions. No imaginary next bite at the end.

Start in [chipwise-adaptive](../../crates/chipwise-adaptive/src/lib.rs). Predict alternatives on disposable local scratch derived from the same incoming stock. Share unchanged regions, discard rejected changes and bound candidate count and scratch bytes. The [guided adapter](../../crates/chipwise-roughing-adapter/src/level/plan.rs) must carry the transition intact into shared linking. The chain owns actual motion, clearance, chronological stock and machine constraints. If lowering or linking alters a transition, check the changed sweep and its successor seam again. On failure try another complete candidate or return a typed cause. Never splice in an unchecked connector.

Use StockView for stock queries. Retain source identity, cancellation and deterministic tie-breaking. A cancelled trial publishes no partial evidence. Keep research scoring outside the public API and preserve existing job settings and release policy.

### Search only where it matters

Propose a handful of curves from the current front and available space. Use the best straight-slot solutions as seeds. Test direct continuation first on an uninterrupted front. At bends optimize in the physical cutting plane, since warping a straight loop changes contact and curvature. At splits, compare the next reachable fronts including the cost of leaving one stranded. Use the same rules on mirrored, rotated and indexed cuts. No slot, island or boss classifier is needed. Moving axes require actual pose sweeps and machine-axis costs before those candidates can be admitted.

Compare one-step and two-step decisions at equal compute cost against a denser one-step search. The [earlier horizon study](roughing-horizon/README.md) found that richer depth choices could erase an apparent lookahead advantage. Only keep deeper search if it earns its cost. Always include the existing feasible motion while evaluating replacements.

### Keep the measurements honest

- **Coverage and clearance.** Independently replay the emitted moves against incoming stock. Compare residual maps, worst excess and gouge, protected surfaces, intentional floor and wall skin, and material left for the next tool. Refine near boundaries and compare against exact line/arc sections on coupons. Track unresolved regions separately. An unchanged volume can hide a gouge and a missed patch.
- **Engagement.** Incremental swept area divided by travel gives effective width. Separately measure angular contact bands by axial slice, peaks on re-entry and distance above the reference envelope. Equal width can hide very different contact in corners. Preserve existing recipe constraints, compare peaks at matched removal and refine uncertain intervals. Sampled peaks are diagnostics. Do not infer force, chatter stability or a universal angle limit from a width percentage.
- **Motion.** Measure tangent discontinuities, curvature and changes in curvature over physical distance, continuous loaded runs, empty time, reversals and lifts. Separate smooth tight loops from kinks. Require tangent continuity on intended flowing joins and compare curvature-continuous alternatives. Check after arc fitting, segmentation and post readback.
- **Time.** Report programmed time and a separate acceleration-limited estimate. Use normal acceleration v²|κ| to bound local speed, then propagate acceleration and braking limits along the path with physical machine-axis constraints. Compare a responsive and a slower machine. Neither estimate establishes real controller blending or cycle time.
- **Planning cost.** Record cold and edited wall time, peak scratch, candidate counts, cancellation delay and fallback reasons. Alternate baseline and candidate on the same host with fixed workers. Compare fresh and reused outputs. Keep timing separate from instrumented replay.

## Acceptance and deletion

Freeze thresholds before opening held-out results. Proposed gates for replacing the current generator follow.

| Trial | Decision |
| --- | --- |
| Return plate at the original settings | Aim for at least 10% off 45:58, about 41:22 or better, with a gain under both acceleration models. Inspect all three bends, ports and end conditions. |
| Unseen tapered S-bend, branching pocket with an eccentric island, interrupted stock | Require a repeatable gain across the set. Report each loss. Mirror and rotate one case and cross the minimum feasible width with a tool change. |
| Bracket open shoulder, manifold pockets, mold, round pocket | Retain smooth existing winners. Investigate any per-job slowdown over 3% or new lift, reversal or sharp join. |
| Blocked return, disconnected stock, vanishing clearance, cancellation | Require checked alternatives or explicit unresolved results, deterministic retry and no false clearance. |
| Planning latency | Target at most 20% median cold overhead against the packed-guide baseline. Report tail latency and memory. Move expensive search offline if necessary. |

Reject gains bought with missed material, worse engagement excursions, relaxed settings or invalid travel. These are development comparisons and add no post holds. Have a fresh persona inspect the winning job and a held-out part in the workbench without knowing which planner produced each. Show the jobs in the browser with synchronized stock and motion for review. Remove superseded generators only after the same cases pass through ordinary planning, linking, posting and replay. Keep the small independent reference and regression coupons.
