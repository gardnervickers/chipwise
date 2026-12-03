# S5 run 22s field-guided stepper

The selected stepper passed the coverage stop rule on both eight-variant coupon families and Bracket L3. Evaluation continued through Bracket L5 and Mold L11. Bracket L5 found no scheduled approach. Mold L11 and several short-side-band twins exhausted the 120-pass budget. The sliver and cleanup target was missed. The flag remains experimental. [Stepper implementation and alternate trials](stepper.md)

## Coverage

Each coupon cell shows the range across eight variants. The gate required each a or b variant and Bracket L3 to retain at least 98% of current-planner coverage.

| Case | Stepper % | Current % | Kernel % |
| --- | ---: | ---: | ---: |
| a | 99.724–99.937 | 100.000 | 8.859–10.649 |
| b | 99.169–99.668 | 100.000 | 100.000 |
| n | 75.273–99.845 | 100.000 | 100.000 |
| l | 98.902–99.762 | 100.000 | 100.000 |
| Bracket L3 | 99.223 | 100.000 | 100.000 |
| Bracket L5 | 0.000 | 100.000 | 100.000 |
| Mold L11 | 67.692 | 92.780 | 96.424 |

Coupon a’s kernel result comes from the unchanged production adaptive pattern on the frozen synthetic section. In the base case it returned 65 poses and 48 cutting steps around its first air start, with reachable residue still present. Its cutter centres reached X 3.44 mm in a legal centre span of −9 to 59 mm. The production kernel’s own raster logged 34.512 mm² removed and reachable residue beyond tolerance. The adapter emitted this single component. The independent evaluator measured 311.704 mm² remaining out of 346.658 mm² initially reachable.

The coverage gate admits different paths across geometric twins. The stepper’s normalized lateral cut lengths on the rotated n and base n were 987.99 and 775.31 mm, with 70 and 120 passes. On mirrored and base b the measured pass counts were 89 and 104. The current planner kept 12 passes across base, rotate, shift, mirror and double on n and nine on b. [Variant metrics](metrics.csv) · [Pass checkpoints](passes.csv)

## Slivers and cleanup

Each sliver cell shows final count and area in mm². Each cleanup cell shows count, cutting length in mm and blended seconds. The coupon totals pool eight variants, with area and length in the variant’s physical units. Final residue can also contain pieces thicker than the sliver threshold. [Every variant and pass](passes.csv)

| Case | Stepper slivers | Current slivers | Kernel slivers | Stepper cleanup | Current cleanup | Kernel cleanup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| a | 8 / 4.852 | 0 / 0.000 | 0 / 0.000 | 6 / 4.271 / 0.225 | 0 / 0.000 / 0.000 | 0 / 0.000 / 0.000 |
| b | 251 / 68.695 | 0 / 0.000 | 0 / 0.000 | 14 / 27.341 / 0.820 | 0 / 0.000 / 0.000 | 249 / 147.470 / 7.845 |
| n | 74 / 102.753 | 0 / 0.000 | 0 / 0.000 | 4 / 5.700 / 0.208 | 0 / 0.000 / 0.000 | 125 / 46.725 / 3.164 |
| l | 248 / 25.849 | 0 / 0.000 | 0 / 0.000 | 11 / 15.196 / 0.554 | 0 / 0.000 / 0.000 | 199 / 117.929 / 6.469 |
| Bracket L3 | 5 / 11.610 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 / 0.000 | 0 / 0.000 / 0.000 | 34 / 106.281 / 2.831 |
| Bracket L5 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 / 0.000 | 0 / 0.000 / 0.000 | 3 / 22.955 / 0.539 |
| Mold L11 | 32 / 54.167 | 81 / 61.286 | 28 / 27.668 | 1 / 1.497 / 0.039 | 7 / 18.768 / 0.469 | 37 / 87.174 / 2.311 |

On base b, the first outer sweeps give way to short fan-shaped advances into the two crescents. The stepper finished with 29 slivers totaling 5.994 mm² and made two cleanup passes. On base n the dominant remaining stock is still broad where the 120-pass limit is reached. Its sliver area is 12.129 mm² of 369.527 mm² total residue. [b view](b.png)

The shared opt-in gate is called by `eval::replay`, implemented in `eval/slivers.rs` by `Gate::end_chord`, `Gate::finish` and `thin_components`, and exported through `compare::run`. It uses connected reachable pieces on the R/64 lattice and tests whether an R/4 diameter disc fits. It scores cleanup when a short or low-removal pass removes stock exclusively from pre-existing slivers. Gap receipts lack exact masks, so these are raw geometric counts. [Measurement method](measurement.md)

## Time and path quality

Timing pairs below are cut and non-cut seconds for the base coupons and each sample level. Sample exact-stop values are from production posting. Coupon exact-stop values use the synthetic block model. Blended values come from the independent evaluator. The final column is the minimum exported plan seconds over three runs at `RAYON_NUM_THREADS=4`. The four-worker real-sample kernel runs reproduced the frozen paths exactly. [Timing receipts and all ratios](metrics.csv) · [Kernel timing receipt](kernel-reference-timings.json)

| Case | Method | Exact-stop cut / non-cut s | Blended cut / non-cut s | Under half aim % | Crossings / tiny moves | Plan s |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| a | Stepper | 19.03 / 15.61 | 10.62 / 8.76 | 28.09 | 0 / 81 | 0.167 |
| a | Current | 16.17 / 4.92 | 5.46 / 2.03 | 9.80 | 0 / 0 | 1.070 |
| a | Kernel | 1.79 / 0.80 | 0.73 / 0.50 | 19.81 | 0 / 23 | 0.011 |
| b | Stepper | 61.24 / 26.66 | 28.58 / 15.88 | 17.74 | 0 / 146 | 0.424 |
| b | Current | 108.92 / 1.23 | 29.06 / 0.80 | 12.97 | 0 / 0 | 3.430 |
| b | Kernel | 63.32 / 45.41 | 28.61 / 22.57 | 21.99 | 4 / 634 | 0.097 |
| n | Stepper | 54.82 / 15.72 | 21.32 / 9.81 | 14.41 | 0 / 213 | 0.699 |
| n | Current | 114.13 / 12.89 | 35.59 / 8.24 | 42.67 | 3 / 2 | 3.010 |
| n | Kernel | 105.01 / 354.12 | 40.54 / 158.60 | 37.14 | 30 / 913 | 0.705 |
| l | Stepper | 28.44 / 16.37 | 15.93 / 9.95 | 28.77 | 3 / 92 | 0.199 |
| l | Current | 34.14 / 1.72 | 8.54 / 1.18 | 12.09 | 1 / 0 | 1.037 |
| l | Kernel | 34.74 / 52.53 | 15.82 / 25.70 | 39.76 | 3 / 517 | 0.117 |
| Bracket L3 | Stepper | 53.68 / 28.55 | 20.27 / 24.85 | 11.11 | 22 / 75 | 0.906 |
| Bracket L3 | Current | 78.24 / 16.50 | 32.41 / 15.95 | 41.31 | 2 / 3 | 2.859 |
| Bracket L3 | Kernel | 74.63 / 92.83 | 33.93 / 83.03 | 28.48 | 64 / 724 | 0.594 |
| Bracket L5 | Stepper | 0.00 / 0.00 | 0.00 / 0.00 | 0.00 | 0 / 0 | 0.123 |
| Bracket L5 | Current | 79.55 / 15.29 | 32.83 / 15.17 | 72.68 | 0 / 2 | 9.680 |
| Bracket L5 | Kernel | 78.56 / 81.17 | 31.31 / 71.81 | 65.14 | 17 / 430 | 0.602 |
| Mold L11 | Stepper | 111.41 / 56.25 | 37.85 / 55.20 | 8.96 | 17 / 115 | 4.535 |
| Mold L11 | Current | 385.61 / 69.71 | 102.42 / 68.73 | 31.05 | 64 / 131 | 51.043 |
| Mold L11 | Kernel | 225.28 / 143.60 | 87.59 / 130.61 | 15.71 | 82 / 1563 | 1.074 |

The selected stepper used 3.21 heading evaluations per locally emitted chord on base a and 3.10 on base b. It used 2.49 on Bracket L3. These counts include failed station probes, so the ratio can exceed three. The current planner recorded 4.62, 5.67 and 10.71 chord checks per exported cut chord on those same cases. These counters measure different work. The kernel exposes neither counter in the available receipts. [Counter definitions](measurement.md)

The target-level posted replay reports zero omitted cut and entry chords, wrong-direction contact, engaged fed-link contact and rapid collisions on all three selected stepper levels. Bracket L5 emitted no cuts or entries. The whole-operation acceptance assertions failed on absent cuts and entries in skipped suffix levels, Bracket L2 and L5, and Mold L6. The timings apply to the measured prefixes.

## Refusals

Coupon rows pool all eight variants. The station column counts attempted removing-step certificates rejected at candidate stations. The component columns count retirements. A missing scheduled approach can prevent a station from reaching the certificate stage.

| Case | Station refusals | Removing pass ends | Components without station | Pass-limit components |
| --- | ---: | ---: | ---: | ---: |
| a | 630 | 427 | 8 | 0 |
| b | 776 | 803 | 59 | 0 |
| n | 688 | 776 | 21 | 29 |
| l | 405 | 475 | 71 | 0 |
| Bracket L3 | 68 | 68 | 7 | 0 |
| Bracket L5 | 0 | 0 | 1 | 0 |
| Mold L11 | 140 | 120 | 4 | 1 |

On Bracket L5, all 50 route or axial arrival offers were inaccessible on the stepper’s own chronological prefix. The section evaluator measured 681.328 mm² of reachable stock left. This measurement cannot isolate start selection at L5 from changed clearing on earlier levels. Mold L11 used all 120 passes and left 1,543.746 mm² of reachable stock. Its ending reasons include six scheduled-load refusals and one scheduled-direction refusal. The stepper emitted no cut for those refusals. [Bracket L3 view](bracket-l3.png) · [Mold L11 view](mold-l11.png) · [Refusal counts and planner gap areas](refusals.csv)

An alternate with a slower field-prior turn improved base n to 8.00 mm² remaining. Coupon b wall-minus fell from 99.169% coverage to 73.465% after 99 geometry refusals at pass ends and two components retired at the pass limit. A strict probe that enforced the R/4 remainder floor at the target decision left 233.112 mm² on base a at its pass cap. [Alternate trials](stepper.md)

## Verification

The final source reproduced all 32 coupon paths from the timed stepper with the flag enabled and from `401b85c8` with the flag disabled. Its sample prefixes through Bracket L3, Bracket L5 and Mold L11 matched the timed stepper on paths, tags, finishing stretches, gaps and experiment counters. The three timed runs matched across all 54 level exports on motion, tags, allowance and gaps. The focused wavefront suite passed 10 tests and the evaluator suite passed 26. Each suite retained one existing ignored case.
