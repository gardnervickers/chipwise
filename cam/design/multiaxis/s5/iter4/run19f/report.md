# S5 run 19f

## Baseline at `4e553793`

The cutting rows use the finalized run 19e paths. The coupon rows show the base variant. The receipt contains all eight variants at their actual scale. Stroke time uses the independent evaluator’s junction-deviation model. Bracket posted time uses the rounded production blocks and is available for comparison with camcheck. Both zero-removal columns use the evaluator’s chronological raster replay. A sample is zero-removal when its cutter stamp clears no new cell, including the start stamp for the first sample of a chord. The whole-chord column counts only chords whose every sample is zero-removal. The half-aim and zero-removal columns can overlap. [Cutting measurements](baseline-cutting.csv)

| Case | Rule | Cutting mm | Below half aim mm | Zero-removal sample mm | Whole zero-removal chord mm | Replay cutting s | Posted cutting s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket L0 | Interior fronts | 6,088.78 | 4,083.67 | 530.07 | 291.57 | 122.49 | 330.91 |
| Bracket L0 | Direct wall runs | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 |
| Bracket L0 | Split wall-lap recovery | 377.56 | 304.03 | 42.59 | 22.68 | 7.76 | 15.02 |
| Bracket L0 | Open-edge arrival reconstruction | 194.86 | 194.86 | 173.04 | 28.27 | 4.33 | 4.60 |
| Bracket L0 | **Total** | **6,661.20** | **4,582.56** | **745.71** | **342.52** | **134.57** | **350.52** |
| l base | Interior fronts | 275.13 | 49.81 | 15.88 | 15.51 | 5.55 | — |
| l base | Direct wall runs | 143.16 | 23.01 | 4.35 | 1.92 | 2.90 | — |
| l base | Recovery | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | — |
| l base | **Total** | **418.29** | **72.82** | **20.22** | **17.43** | **8.44** | — |
| n base | Interior fronts | 1,473.36 | 933.37 | 34.47 | 22.44 | 29.56 | — |
| n base | Direct wall runs | 409.83 | 15.13 | 2.91 | 1.46 | 8.21 | — |
| n base | Recovery | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | — |
| n base | **Total** | **1,883.19** | **948.50** | **37.39** | **23.90** | **37.77** | — |

Bracket’s front rings alone account for 228.29 posted seconds, including 135.86 s of spiral continuations. On L0, 68.8% of all cutting distance is below half aim and 11.2% clears no new cell at the sample resolution. The replay and posted columns use different timing models. The rounded-block calculation reproduces camcheck’s 350.524689 s and 6,113 posted L0 cutting blocks. Attribution follows the first source chord of each posted block. [Run 19e Bracket gates](../run19e/bracket.csv)

| Case | Cases measured | Same-family pairs | Both chords in pass bodies | At least one approach or exit |
| --- | --- | ---: | ---: | ---: |
| Bracket L0 | Production | 49 | 9 | 40 |
| l | All 8 variants | 3 each | 1 each | 2 each |
| n | Base, rotate, shift, mirror, double, wall-plus, wall-minus | 3 each | 0 | 3 each |
| n | Production dump | 4 | 0 | 4 |

The crossing receipt lists every pair using the independent evaluator’s 1-based pass number, the 0-based destination index in `after_path`, each source rule and chord role, and the chart intersection point. It reproduces the baseline gate counts. Bracket’s crossings are 42 open-front pairs and seven ring pairs. The later chord removes zero cells for 32 of the 42 open-front pairs and six of the seven ring pairs. On l base an earlier open-front body crosses a later tangent approach, a tangent exit, and a short-front continuation body. On n base there is one tangent-approach pair, one tangent-exit pair, and one body-to-tangent-approach pair. The later chord removes zero cells across all three crossings on both base coupons. [Crossing pairs and stock replay](baseline-crossings.csv)

The run 19e receipt shows zero unexcepted tiny moves for l across all eight variants, with normal-ceiling and crossing failures on every variant. The base case also has two short-family passes. Coupon n’s base tiny move is a 0.435 mm wall handoff `Link`. The dump has a similar 0.428 mm `Link` and a 2.357 mm cutting block after it. Bracket L0’s 44 tiny-move events start at 31 `Cut`, 12 `Link`, and one `WallContour` chord. [Run 19e coupon gates](../run19e/coupons.csv)

Planner provenance was captured by rebuilding the frozen baseline in a temporary directory and tracing the chosen rule and the role of each emitted cut chord. The link certificate’s source-to-output map identifies reconstructed arrivals. Every measured final path, pass tag and lead tag matched its archived run 19e receipt. The instrumented evaluator measured removal on the same stock lattice, with the same engagement samples and geometric crossing predicate as the unmodified gate.

## Candidate checks

| Change | Coverage | Motion and timing | Gate result |
| --- | --- | --- | --- |
| Clip the accepted pass at its first same-family intersection | Bracket L0 reachable residue rose from 18.879 to 3,027.902 mm² | Bracket L0 crossings fell from 49 to 0. Production omitted two L3 cuts and one L4 cut. | Failed coverage and camcheck |
| Split certified clear parts of chords at existing raster stations | Every Bracket L0–L6 residue mask matched run 19e cell for cell. All 56 coupon gate results matched. | Production camcheck passed. Posted cutting fell from 1,137.470 to 1,137.260 s. Bracket crossings fell by one each on L0 and L1. Unexcepted tiny moves rose on L0 (44 to 49), L1 (46 to 49) and L4 (4 to 6). | Failed crossing and tiny-move gates |
| Recover normal-limit wall stretches of at least three tool diameters before searching for another field front | Bracket L0 residue rose from 18.879 to 20.654 mm². The candidate added 215 cells and removed 13 old residue cells. One added cell was outside the frozen wedge footprint. | Bracket L0 posted cutting fell from 350.525 to 205.127 s. Crossings fell from 49 to 15 and unexcepted tiny moves fell from 44 to 10. Coupon l base cleared its three crossings with zero residue. Coupon n base retained one crossing and added one tiny move. | Failed coverage and crossing gates |

Clipping the first intersection can leave most of the candidate contour still loaded. Searching alternate leads and re-entering the later spans recovered some of that stock, but the Bracket L0 trial still failed. One traced restart retired a component because it remembered level attempts made before the latest sweep. That sweep changed fine-raster stock without changing membership on the coarser field grid. Resetting attempts when stock changed still left the basic crossing candidate unable to certify the remaining Bracket L0 front. The larger lead search reached the 240-second Bracket replay limit.

In the early wall candidate, n base's remaining crossing was between the body of pass 2 and the approach of pass 8. The intersection was at chart position (123.022, 86.971) mm, 0.07 mm into pass 8. The 0.046875 mm approach chord removed stock. The approach needs a different route that still reaches the loaded part.

Bracket L5 has a separate source of apparent re-cutting. Its posted arrival retry expands the removable mask from the frozen section to the full exterior of the blank. On the original section raster, the retry's first 451.216 mm ring clears zero cells and accounts for 21.494 posted seconds. Overall, 1,616.907 mm of its front chords and 319.664 mm of its wall chords clear zero cells along the whole chord on that raster. The production schedule reaches L5 at −17.8 mm, one millimetre below the previous deepest tip. The 1 mm depth change limits those zero-removal measurements to the original section replay. Defining wall spans with the physical cutter radius left L5's final path identical to run 19e and added 0.650391 mm² of residue and two omitted posted cuts at each of L0 and L1.

Pre-splitting field contours before fitting approaches reached 12 crossings on Bracket L0 with 19.811 mm² of residue, up from 18.879 mm². It added 110 residue cells, cleared four baseline cells and increased unexcepted tiny moves from 44 to 46. The altered contour still requires cleared approaches that remove all live stock.

### Selective early wall recovery

The production camcheck passed with zero gates and posted cutting fell from 1,137.470 to 773.139 s. The independent section replay found one new cell outside the frozen wedge on both L0 and L1. Resetting trial state on this candidate removed the repeated-level refusal on L0 and produced the same motion and residue.

| Level | Reachable residue (mm²) | Outside wedge (mm²) | Same-family crossings | Unexcepted tiny moves | Posted cutting (s) |
| --- | ---: | ---: | ---: | ---: | ---: |
| L0 | 18.879 → 20.654 | 0.000 → 0.009 | 49 → 15 | 44 → 10 | 350.525 → 205.127 |
| L1 | 18.879 → 20.654 | 0.000 → 0.009 | 29 → 13 | 46 → 12 | 377.842 → 213.384 |
| L2 | 20.628 → 20.628 | 0.000 → 0.000 | 18 → 18 | 15 → 15 | 84.387 → 84.387 |
| L3 | 0.000 → 0.000 | 0.000 → 0.000 | 3 → 1 | 8 → 6 | 92.143 → 78.016 |
| L4 | 0.000 → 0.000 | 0.000 → 0.000 | 2 → 1 | 4 → 16 | 86.577 → 77.590 |
| L5 | 0.000 → 0.000 | 0.000 → 0.000 | 10 → 1 | 8 → 12 | 109.479 → 78.117 |
| L6 | 0.000 → 0.000 | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 36.518 → 36.518 |

All 56 coupon variants planned and replayed. The crossing and tiny-move columns sum the eight variants for each coupon. The pass counts include the existing absolute and twin gates.

| Coupon | Passing variants | Same-family crossings | Unexcepted tiny moves | Maximum candidate residue (mm²) |
| --- | ---: | ---: | ---: | ---: |
| a | 8 → 8 | 0 → 0 | 0 → 0 | 0.000 |
| b | 7 → 5 | 0 → 0 | 0 → 1 | 0.000 |
| c | 8 → 8 | 0 → 0 | 0 → 0 | 0.000 |
| k | 6 → 6 | 0 → 0 | 1 → 0 | 0.000 |
| l | 0 → 0 | 24 → 0 | 0 → 0 | 0.070 |
| n | 0 → 0 | 25 → 8 | 9 → 17 | 0.000 |
| q | 7 → 7 | 0 → 0 | 0 → 0 | 0.000 |

The l dump gained 0.070 mm² of residue and 11 uncleared travel chords. Each n variant retained one crossing. The n mirror and dump gained unrecorded over-normal cut length. Bracket L4 gained three independently flagged travel chords.

Raw receipts are under `/tmp/s5-run19f`, `/tmp/s5-run19f-trim`, `/tmp/s5-run19f-wall` and `/tmp/s5-run19f-wall.NfQ3Zp` on the NixOS host. Replays used the frozen Bracket dumps and run 15d posted model, the run 19e residue lattice and pending-wedge footprints, and all eight standard coupon variants.

## Outcome

A stand-alone retry-state correction eliminated the six repeated-level refusals on Bracket L0–L2. Production camcheck passed, all seven residue masks matched run 19e cell for cell, and all 56 coupon paths and their tags matched the baseline. The two focused wavefront tests passed and the existing deep-section test remained ignored. Bracket crossings and unexcepted tiny moves matched the baseline, and posted cutting rose by 0.004 s to 1,137.473 s. The retry-state experiment is in `/tmp/s5-run19f/fresh-only`.

The full acceptance gate failed. The branch keeps the run 19e planner and records the measurements and candidate results.
