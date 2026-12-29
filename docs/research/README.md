# Research and design notes

These dated observations and proposals describe the revisions studied. Historical assignments and implementation plans are archival. The [kernel map](../kernel.md) describes current boundaries.

| Note | Informs |
| --- | --- |
| [Which milling jobs need a new capability?](toolpath-capabilities/README.md) (Dec 29 2026) | All 23 offered methods, their limits and options, comparisons with other CAM systems and tests for proposed additions. |
| [Geometric scallop qualification](geometric-scallop/README.md) (Dec 29 2026) | Decoded Parallel and Waterline crest, mesh precision, edge coverage and modeled time for ball finishing. |
| [Chipwise and CAMlib on the same parts](kernel-comparison/README.md) (Dec 29 2026) | Which facing passes add coverage, why pocket cut length can mislead and how a finishing boundary changes edge stock. |
| [Stock between passes](stock-bounds/README.md) and [coverage by several cuts](stock-union/README.md) (Dec 29 2026) | What CAMlib's enclosing intervals can tell us, where several Chipwise strokes prove a region clear and when a thin web must remain unresolved. |
| [What drives long returns and rough-wall stock?](crossings/posted.md) (Dec 20 2026) | Checked approaches, chain ordering, placed STEP projection, circular entry and narrow cuts between engagement samples. |
| [Which part of the cutter meets stock?](2026-12-19-stock-observation.md) (Dec 19 2026) | Blind review of a shared stock query, first contact, interrupted walls and the limits of point witnesses. |
| [Surface contact and continuous Parallel finishing](2026-12-18-parallel-finishing.md) (Dec 18–19 2026) | Machining over holes and pockets, indexed bevels, shared edges, tool reach and entry cost. |
| [Editing a running plan](editor/README.md) (Dec 16 2026) | Switchback input, WebGL waits, planning, incremental playback and saving. |
| [Fusion Adaptive in narrow passages](roughing-breadth/extended.md) (Dec 16 2026) | Entry space, cutting radius and return travel in 240 planar trials. |
| [Roughing across connected features](roughing-breadth/README.md) (Dec 16 2026) | Fusion traces, 35 planar comparisons, eight mixed parts and entry sensitivity. |
| [Cut ordering and return travel](crossings/README.md) (Dec 16 2026) | Directed travel bounds, independent run exchanges and mixed-direction replay. |
| [Cut endpoints and return curves](joint-returns/README.md) (Dec 16 2026) | Joint endpoint selection and stock-screened tangent returns on 14 planar levels. |
| [Retiring removal fronts](fronts/README.md) (Dec 16 2026) | Exact retraces, contact changes, tangent returns and continuity across 14 planar levels. |
| [Cycles and removal fields](roughing-comparison/README.md) (Dec 16 2026) | Two experimental paths on ten unseen levels and a return plate, with timing, contact and coverage checks. |
| [Continuous Roughing and Wavefront](continuous-eval/README.md) (Dec 15 2026) | Comparing contact, coverage, planning latency and modeled roughing time on the same incoming stock. |
| [Straight-slot experiment](roughing-cycle/README.md) (Dec 15 2026) | Measuring continuous cycles, end contact and empty turns on partially cleared stock. |
| [Planning a roughing cut through its next bite](2026-12-15-continuous-roughing.md) (Dec 15 2026) | Proposed experiments for continuous cuts, returns and re-entry under changing engagement. |
| [Return plate roughing](2026-12-15-roughing-front.md) (Dec 15 2026) | Measuring guide extraction, turns, and the cycle cost of narrow channels. |
| [Local preparation of sharp cutter-center turns](2026-12-15-contour-corner.md) (Dec 15 2026) | Comparing flank contact, time and floor skin on a direct turn, an extra lap and a tangent loop. |
| [Preparatory passes in roughing](roughing-horizon/README.md) (Dec 14 2026) | Separating the value of lookahead from the choice of cut depths, with [minimum pass counts for open steps](roughing-horizon/shoulders.md). |
| [Local replay of thin stock](local-refinement/README.md) (Dec 14 2026) | Comparing an inspection window with a full fine grid and an independent analytic section. |
| [Roughing adjacent open shoulders](depth-width/open-shoulders.md) (Dec 14 2026) | Isolating a hidden width limit, sharing depth across shelves and measuring the first return cut. |
| [Replanning from a rectangular blank](depth-width/edit-sections.md) (Dec 14 2026) | Measuring the first linked preview and complete plan across edits, including a control after facing. |
| [Toolpath and option audit](portfolio/README.md) (Dec 13 2026) | Decisions for all 27 picker choices, ineffective controls and posted thread-hand conflicts. |
| [Locating plate and three-axis milling](prismatic/README.md) (Dec 13 2026) | Roughing engagement and stepover, finishing around a boss, independent stock checks. |
| [Mold entry and first-open times](depth-width/mold-depth-first.md) (Dec 13 2026) | Same-tool comparisons across the helix retry and traversal changes. [Interior cut trials](depth-width/mold-seed-trials.md) measure time against local stock coverage. |
| [Adaptive traversal and feature scope](2026-12-13-traversal-and-scope.md) (Dec 13 2026) | How Fusion, PowerMill, Creo and FeatureCAM separate area selection, cutting order and cleanup. |
| [Depth-first roughing in drafted pockets](2026-12-13-taper-depth-order.md) (Dec 13 2026) | Joint depth and width, chronological rollback, and decoded and stock results (#604). |
| [Reusing native plane slices](2026-12-13-plane-slice-reuse.md) (Dec 13 2026) | Trial validation costs, compact vertices, eviction pressure and two-host edit measurements. |
| [Canceling a queued plan](2026-12-13-queued-cancellation.md) (Dec 13 2026) | Canceled return versus preview and release while a different caller owns the planner. |
| [Streaming sparse ray totals](2026-12-13-streaming-ray-totals.md) (Dec 13 2026) | Ordered accounting, temporary storage and a new breakdown of the original reuse check. |
| [Reusing exact target distances](2026-12-13-target-distances.md) (Dec 13 2026) | Verification after stock edits, bounded retention, pressure and two-host measurements. |
| [Interrupting a native stock contour](2026-12-13-interrupted-contour.md) (Dec 13 2026) | Mesh cancellation, retry, contention and replacement timing on the pocket edit. |
| [Counting 64 contour cells together](2026-12-13-packed-contour-count.md) (Dec 13 2026) | Exact native budget, temporary storage and two-host edit timings. |
| [Canceling a stock boundary index build](2026-12-13-interrupted-index.md) (Dec 13 2026) | Supersession through verification, concurrent readers and remaining mesh waits. |
| [Proving interior stock in replay](2026-12-13-interior-stock.md) (Dec 13 2026) | Two-ray votes, crossing parity, exact classification and verification timings on M4 and Ryzen |
| [Changing one planning dependency at a time](2026-12-13-reimport-edits.md) (Dec 13 2026) | Independent STEP imports, equal-checksum mesh changes and isolated edit timings |
| [One-pass BVH binning experiment](2026-12-13-bvh-binning.md) (Dec 13 2026) | M4 Max and x86-64 measurements for a rejected builder variant |
| [Avoiding native contours that exceed the triangle budget](2026-12-13-contour-budget.md) (Dec 13 2026) | Exact contour counts, shared sample columns, index edit latency and peak memory |
| [Checking profile bands before projecting a stock triangle](2026-12-13-clearance-bands.md) (Dec 13 2026) | Shared distance bounds, link clearance costs and verified bottom edits |
| [Combining incremental planning changes](2026-12-13-planning-composition.md) (Dec 13 2026) | Cross-build stock, motion and release checks, and timing with and without an 8 MiB section reservation |
| [How early can a host show the new cuts?](2026-12-13-scheduled-cut-preview.md) (Dec 13 2026) | Timing and proposed boundary for provisional pass geometry |
| [Cost of replaying speculative stock commits](2026-12-13-trial-commits.md) (Dec 13 2026) | Input decoding, cut tile hit costs and a rejected cache experiment |
| [Finishing adjacent rays once in sparse planning](2026-12-13-sparse-ray-groups.md) (Dec 13 2026) | Trial commit costs, exact removal history and edit latency |
| [Repeated endpoints in link clearance](2026-12-13-sweep-endpoints.md) (Dec 13 2026) | Local edit costs, sweep certificates and verified output |
| [Edit latency and the cost of checking a reused path](2026-12-12-edit-latency.md) (Dec 12 2026) | Native section reuse, interleaved edits and verified output (#293, #303) |
| [Building and revising a job from a blank STEP](2026-12-12-operation-construction.md) (Dec 12 2026) | Manual inputs, incremental results, comparing settings and trying another method (#579, #3, #4) |
| [Reusing a planned path's stock for its commit](2026-12-12-commit-reuse.md) (Dec 12 2026) | Where commit time goes on two roughing coupons, a parked reuse of audited rays, and what would pay (#76, #255, #251) |
| [Indexed and continuous lobe roughing and finishing](2026-12-12-saddle-lobe.md) (Dec 12 2026) | Rough and finish time and penetration against the strict zero-penetration screen and an exploratory ±10 µm screen, swept-cutter gate expectations (#378) |
| [Finishing limits found by the saddle and lobe benchmarks](2026-12-12-finishing-solver-limits.md) (Dec 12 2026) | Ramp dips within the Contact share, mesh chord penetration, dexel and lowering caps, held indexed rapids (#378) |
| [Geometry-driven feed proposals](2026-12-11-geometry-search.md) (Dec 11 2026) | Diagonal passes, prior art and unseen surfaces (#413, #412) |
| [Bounded direction search](2026-12-11-direction-search.md) (Dec 11 2026) | Interactive planning latency and exhaustive comparison (#412, #406) |
| [Saddle feed direction](2026-12-11-saddle-direction.md) (Dec 11 2026) | Feed direction and starting corner (#406, #378) |
| [Curvature-adaptive ball finishing](2026-12-11-curvature-finishing.md) (Dec 11 2026) | Matched cusp targets (#403), analytic finishing benchmark (#378) |
| [STEP surface evaluation for finishing guides](2026-12-11-step-face-evaluation.md) (Dec 11 2026) | Open splines (#377), finishing benchmark (#378), periodic trims (#402) |
| [Finishing a two-patch saddle](2026-12-11-saddle.md) (Dec 11 2026) | Downstream patterns and decoded motion measurements (#389, #378, #377, #388) |
| [A composable CAM kernel for desktop multi-axis machines](2026-12-11-kernel-audit.md) (Dec 11 2026) | Strategy composition (#375), arc clearance (#386), host and gate parity (#387), engagement (#388) |
| [A setup's entry stock](2026-12-08-setup-entry-stock.md) (Dec 8 2026) | A later setup's stock box from the stock carried into it (#119), with #45 |
| [Test speed: where the time goes, how other CAM libraries test, and what to adopt](2026-12-07-test-speed.md) (Dec 7 2026) | Tests on small coupons, suite under 5 minutes (#140), check time (#9), plan-time targets (#76) |
| [Stock layer boundary](2026-12-07-stock-layer-boundary.md) (Dec 7 2026) | Stock model crate and query trait (#127), large blanks (#131), one stock model (#75) |
| [Selection and orientation](selection-comparison.md), [CAM comparison](issue-83-cam-comparison.md), [Fusion chain options](issue-83-chain-options.md) and [shop examples](issue-83-fusion-practices.md) | Reference behavior for picks, limits and chains. |
| [General collision avoidance: survey and design](2026-12-03-collision-avoidance.md) (Dec 3 2026) | Machine-aware planning (#22), avoidance ledger (#40), stickout response (#41), response policy (#42), machine-aware links (#43) |
| [Rotary work: wrapped operations, automatic indexing and smooth orientation](2026-12-03-rotary-wrapped-and-auto-indexing.md) (Dec 3 2026) | Wrapped operations (#11), automatic indexing (#37), smooth collision-free orientation (#38) |
| [Picking geometry in Chipwise](2026-12-03-geometry-selection.md) (Dec 3 2026) | Geometry selection model, re-import of revised parts |
| [Faster entries, exits and retracts](2026-12-03-entries-exits-retracts.md) (Dec 3 2026) | Linking, retracts, chip clearing, blending and cycle-time estimates |
| [Architecture review: generality across strategies and axes](2026-12-02-architecture-review.md) (Dec 2 2026) | Axis-general product path, machine-aware planning, rotary adaptive |
