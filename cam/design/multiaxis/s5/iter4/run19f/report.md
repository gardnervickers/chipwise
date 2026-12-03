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
