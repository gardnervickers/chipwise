# S5 run 22s2 · Field-guided stepper

The experimental stepper still misses the coverage, wall-skin and fragmentation gates. The existing open-floor retry recovered the scheduled Bracket L5 approach and raised coverage there from zero to 99.666%. Mold L11 reached 88.142%, up from 67.692% in round 1 and below the current planner’s 92.780%. The dispatch remains behind `S5_STEPPER=1`. Comparisons use the current planner at `401b85c8` and the frozen production kernel paths.

## Heading and termination

The first trial enforced a 15° correction bound relative to the local field direction and retained the geometric turn bound from the preceding chord. A legal boundary tangent can redirect a contacting chord during the active pass. The target ray was evaluated before each chord offer, including attempts that ended a pass. Base b used the terminal target on 32 accepted slide chords and on the last accepted chord of 28 passes. The selected geometric candidate recorded 30 and 53, respectively. Active lookahead therefore coexisted with substantial leftover slivers. The counts at pass ends describe the last accepted chord.

Every ordinary emitted chord now requires a previously occupied section cell inside one of the actual stamped cutter disks after the chord starts. Since the finite section stock only loses cells, a positive pass reduces the remaining work and the initial number of cells bounds all accepted passes. Inaccessible or nonremoving components retire through the existing refusal branch. The previous 120-pass cutoff and separate chord limit were removed for this stepper. The local certificate still checks protection, climb direction and engagement over the entire chord. On a schedule it also checks the previously committed posted stock and stamps that stock only on acceptance.

Pass counts and mean pass lengths use the independent replay’s tagged pass ranges. Mold includes additional non-stepper ranges. The evaluator’s count of removing passes can differ where a tagged range moves no stock on the independent raster. The CSVs preserve both counts for all variants.

| Case | Round 1 passes / mean mm | 15° trial passes / mean mm | Selected passes / mean mm |
| --- | ---: | ---: | ---: |
| a base | 51 / 5.46 | 61 / 5.66 | 69 / 5.22 |
| b base | 104 / 8.33 | 135 / 8.06 | 159 / 7.37 |
| n base | 120 / 6.46 | 105 / 10.66 | 122 / 9.75 |
| l base | 65 / 6.25 | 63 / 7.18 | 66 / 7.02 |
| Bracket L3 | 68 / 14.26 | 126 / 9.29 | 126 / 9.58 |
| Bracket L5 | 0 / — | 0 / — | 123 / 9.78 |
| Mold L11 | 122 / 14.53 | 319 / 9.98 | 274 / 11.21 |

The correction cap by itself increased b’s short runs. It let Mold continue past the old cutoff to 88.107% coverage, with many runs still ending before carrying around the boss. The selected construction also failed to turn b into a small set of inward laps. [b](b.png) · [Bracket L3](bracket-l3.png) · [Bracket L5](bracket-l5.png) · [Mold L11](mold-l11.png)

## Follow-up trials

1. Adopted a local construction from the raster bank edge. For contact point `C` and starting centre `P`, the vector `C − P` has components `R cos(aim)` into the bank and `chord + R sin(aim)` along travel. This gives the chord vector and length directly. A solution must fit the field-relative turn, the preceding turn, the centre domain and the removing-cell rule. The construction receives the same certificate as any other chord. It assumes the sampled bank edge is representative at cutter scale. Rasterized corners, competing contact edges and tight curvature can break that assumption. On base b the selected trial accepted 398 constructed chords of 1,556. The earlier circle-intersection variant accepted 312 of 1,518 and left 22 slivers. [Jacso, Matyasi and Szalay, 2019](https://doi.org/10.1007/s00170-019-03834-8) · [Jacso and Szalay, 2020](https://doi.org/10.1007/s00170-020-05452-1)
2. Adopted prediction from the last three turns, a ±45° search bracket intersected with the tighter field and geometric bounds, and bounded interpolation up to 30 attempts. Fallback chord length varies between R/64 and R/8 as turning changes. The geometric construction caps its chord at R/4. A 5% target match can be selected immediately. Strict 5% acceptance increased base b to 346 tagged ranges and 86 slivers and lowered base a coverage to 93.910%. The selected candidate keeps a closest removing climb offer within the existing load ceiling when the target cannot be hit. The chronological certificate can still refuse it. The FreeCAD lead targets cut area per travel, whereas this implementation interpolates the local right-side engagement gauge. [FreeCAD angle prediction and interpolation](https://github.com/FreeCAD/FreeCAD/blob/main/src/Mod/CAM/libarea/Adaptive.cpp#L3138-L3210)
3. Offset re-entry, the R²/20 pass floor and the stock-query optimizations remain behind the sliver gate. The selected candidate preserves removal-free links. A separate scheduled exterior lead trial attempted to open the gap inline, before entering section stock. It timed out at Bracket L2 under the 300 s command limit and was discarded.

The table counts angular endpoint probes, including rejected station offers, and separately shows geometric construction attempts. Certificates are recorded in the CSV. Plan time is the minimum of three runs with four Rayon workers, using exported level times for the same cases in both rounds. [Trial measurements](trials.csv) · [Heading trial and wall measurements](heading.csv) · [Selected pass and wall measurements](wall-and-pass-metrics.csv)

| Case | Round 1 probes/chord | Selected probes/chord | Construction attempts/chord | Round 1 → selected plan s |
| --- | ---: | ---: | ---: | ---: |
| a base | 3.21 | 3.01 | 1.37 | 0.167 → 0.219 |
| b base | 3.10 | 2.52 | 1.30 | 0.424 → 0.682 |
| n base | 3.10 | 2.08 | 1.19 | 0.699 → 0.709 |
| l base | 2.97 | 2.46 | 1.30 | 0.199 → 0.228 |
| Bracket L3 | 2.49 | 2.15 | 1.18 | 0.906 → 1.376 |
| Bracket L5 | — | 2.07 | 1.17 | 0.123 → 1.677 |
| Mold L11 | 2.99 | 1.89 | 1.16 | 4.535 → 6.991 |

## Twin diagnosis

The first eight ranked n clear faces, normals and accepted first heading agreed in the intrinsic chart. The original world-aligned section raster rejected a short access route on the rotated variant and moved the accepted station upstream by R/32. The first path divergence preceded the first steering decision. Replaying the section certificate and section access checks in the intrinsic chart eliminated that rotation dependence. The scheduled stock check remains in world coordinates.

With only that chart change applied to the round-one code in scratch, base and rotated n had 1,591 identical motion kinds and poses within 4.02e−14 mm after inverse rotation. Cut length was 984.396 mm and coverage was 99.405% in both. Shift and double also matched after normalization. The isolated mirror comparison still diverged at a short wall slide. The supplied wall-offset and legal-domain tessellations differ by up to 0.0002 mm after reflection. The selected candidate’s base and rotated n both cut 1,189.814 mm and cleared 99.394% with identical step counters. The twin ledger retains variant coverage and absolute scaling for the mirror and tolerance variants. [Measurement ledger](wall-and-pass-metrics.csv)

## Coverage, slivers and cleanup

The coverage ranges include all eight variants per coupon. The counts are pooled in each variant’s physical units. Each residue column is final sliver count / area in mm² / cleanup pass count. The gate counts raw geometric components and provides no subtraction based only on proximity to a planner refusal.

| Case | Stepper coverage % | Current % | Kernel % | Stepper residue | Current residue | Kernel residue |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| a | 99.452–99.701 | 100.000 | 8.859–10.649 | 8 / 19.547 / 11 | 0 / 0 / 0 | 0 / 0 / 0 |
| b | 99.073–99.700 | 100.000 | 100.000 | 298 / 55.925 / 24 | 0 / 0 / 0 | 0 / 0 / 249 |
| n | 99.089–99.394 | 100.000 | 100.000 | 91 / 116.279 / 19 | 0 / 0 / 0 | 0 / 0 / 125 |
| l | 96.590–99.670 | 100.000 | 100.000 | 484 / 36.606 / 13 | 0 / 0 / 0 | 0 / 0 / 199 |
| Bracket L3 | 99.085 | 100.000 | 100.000 | 9 / 7.198 / 3 | 0 / 0 / 0 | 0 / 0 / 34 |
| Bracket L5 | 99.666 | 100.000 | 100.000 | 1 / 2.276 / 1 | 0 / 0 / 0 | 0 / 0 / 3 |
| Mold L11 | 88.142 | 92.780 | 96.424 | 49 / 60.785 / 5 | 81 / 61.286 / 7 | 28 / 27.668 / 37 |

Before recovery, Bracket L5’s 50 station approaches all failed access checks before a cutting certificate was attempted. The result reproduced after replaying the current planner’s first five levels into the same posted stock model. In both diagnostic trials the evaluator measured the full 681.328 mm² of reachable stock still present.

The frozen floor’s rest target starts inside the blank, while the actual schedule needs a cut from an axially accessible exterior station. The existing open-floor qualification admits the exterior bank when that entry exists. The stepper can now request the same retry if all approaches fail before any cut or entry. The retry starts from the untouched chronological prefix and must emit cutting motion with zero omitted cutting and entry chords. The final Bracket prefix took this recovery at L2 and L5.

The original two-percent gate held on a, b and Bracket L3. The revised coverage gate failed on 22 of 35 cases. Bracket L5 cleared the revised coverage threshold and left one sliver. Its wall-skin gate still failed.

## Wall skin

`eval::wall_skin::measure` runs alongside the sliver gate for each before and after path. It samples classified wall edges at intervals no longer than R/64, chooses the normal into the initial removable side and walks the final stock normal to the wall in half-cell steps. The first empty sample identifies the end of contiguous skin. Samples are weighted by wall length. The initial stock and the legal tool-centre envelope expanded by the cutter radius determine reachability within one raster cell, independent of the submitted path.

The gate counts reachable wall above the programmed stock-to-leave plus the greater of 0.05 mm and one evaluator cell. Coupon nominal allowance is zero. The frozen production dumps contain the allowance contour. The physical thickness columns estimate nominal-wall skin by adding the 0.30 mm programmed radial allowance to the measured excess. Geometry reserve and contour offset approximation limit that estimate. The CSV provides the raw excess percentiles as well as the reported thickness. For a replay carrying no allowance metadata, the raw excess columns still describe the supplied wall surface.

| Base case | Reach / unreachable mm | Stepper p50 / p95 / max mm | Current p50 / p95 / max mm | Kernel p50 / p95 / max mm | Proud wall stepper / current / kernel mm |
| --- | ---: | ---: | ---: | ---: | ---: |
| a | 50.00 / 0.00 | 0.00 / 0.26 / 1.29 | 0.00 / 0.00 / 0.00 | 7.01 / 7.01 / 7.01 | 3.18 / 0.00 / 49.34 |
| b | 106.80 / 0.00 | 0.00 / 0.35 / 0.91 | 0.00 / 0.00 / 0.07 | 0.00 / 0.07 / 0.07 | 14.83 / 0.00 / 0.00 |
| n | 375.27 / 0.00 | 0.00 / 0.07 / 1.52 | 0.00 / 0.00 / 0.00 | 0.00 / 0.00 / 0.07 | 18.76 / 0.00 / 0.00 |
| l | 100.52 / 0.00 | 0.00 / 0.12 / 0.30 | 0.00 / 0.00 / 0.07 | 0.00 / 0.07 / 0.07 | 14.83 / 0.00 / 0.00 |
| Bracket L3 | 375.27 / 0.00 | 0.30 / 0.46 / 1.96 | 0.30 / 0.30 / 0.30 | 0.30 / 0.37 / 0.37 | 21.65 / 0.00 / 0.00 |
| Bracket L5 | 80.00 / 0.00 | 0.30 / 0.37 / 1.87 | 0.30 / 0.30 / 0.30 | 0.30 / 0.37 / 0.37 | 3.37 / 0.00 / 0.00 |
| Mold L11 | 450.63 / 33.97 | 0.37 / 14.29 / 22.07 | 0.30 / 12.70 / 15.51 | 0.30 / 2.39 / 13.26 | 179.88 / 149.27 / 54.04 |

## Replay and checks

Run the preceding round’s [measurement driver](../run22s/measure.py) against a fresh scratch directory for `--stage all` and retain the current and kernel archives as documented in its [measurement method](../run22s/measurement.md). The motion and timing ledger uses production exact-stop replay on the sample prefixes and the synthetic exact-stop model on coupons. It also includes blended times, low-load share, crossings, tiny moves, cut and entry omissions, and posted stock checks. [Motion and timing metrics](metrics.csv) · [Chronological pass checkpoints](passes.csv) · [Refusal ledger](refusals.csv)

For the wall ledger, set `radial_allowance_mm` in the evaluation-only input summary to 0.0 on the coupons and 0.30 on the selected samples. Replay with `S5_SLIVER_GATES=1`. Pass the scratch receipt directory and output CSV to [report.py](report.py) to collect variant results and the stepper counters. This preserves the original planner inputs.

On the three measured sample levels, production replay recorded zero omitted cut or entry chords, wrong-direction contact, engaged fed links and rapid collisions. The whole-operation assertions failed on the suffix levels omitted for the prefix measurements. The posted cut / noncut seconds were 80.20 / 38.67 on Bracket L3, 80.00 / 49.34 on Bracket L5 and 208.40 / 97.04 on Mold L11. Corresponding blended seconds were 26.04 / 31.16, 25.20 / 41.65 and 65.67 / 90.40. [Motion and timing metrics](metrics.csv)

The focused wavefront tests passed 10 and the evaluator tests passed 27, with one existing ignored case in each filter. The three timing repeats agreed on paths, tags, gaps and proof counters across all 54 level exports. With the flag off, the steering build matched the archived current planner on all 32 coupons and the integrated retry build matched the archived Bracket prefix through L5.
