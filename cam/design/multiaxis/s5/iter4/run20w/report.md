# S5 run 20w · Wall leads

**Dropped.** The experiment left all 9,473 cells of the Mold L11 pinch, or 83.259 mm². The required maximum was 41.629 mm². The enabled L11 path used ten wall exits and zero wall starts. Production camcheck also found eight reconstructed Mold L12 lead chords missing from the post. The code is retained behind `S5_WALL_LEADS=1`. [Mold L11 machinist view](mold-l11-machinist.png)

The run starts from regated merge `7de15d45`. The stock-identical run 20u tessellation remains the default. The relaxed tessellation, which took Bracket’s posted exact-stop cutting from 839.457 to 493.492 s and blended lateral cutting from 308.051 to 300.328 s, is pending for after the approach work. [Run 20u](../run20u/report.md)

## Regated baseline

| Sample | Run 20u residue (mm²) | Verified arrival residue (mm²) | Merged residue (mm²) | Merged posted exact-stop non-cut (s) | Merged replay blended link and rapid (s) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 26.314 | 26.314 | 26.314 | 141.264 | 143.216 |
| Manifold | 1129.544 | 1031.616 | 1033.189 | 984.667 | 1020.136 |
| Mold | 803.338 | 781.102 | 782.323 | 258.706 | 256.499 |

The merged production zero-count gates held on all three samples. Manifold retained its posted non-cutting assertion, 984.667 s against the kernel’s 844.841 s. The stock-identical regate recorded all 152 existing coupon variants with no regression against the earlier run. [Verified arrival comparison](../run27-mac/closed.md#whole-schedules)

## Geometry and certification

`S5_WALL_LEADS=1` enables the fallback after ordinary approach preparation fails, or before a lift when the usual exit fails. The code uses the same inset legal boundary as the field clip. An endpoint within the declared band projects to that boundary. When an ordinary lead leaves the domain, the outgoing tangent supplies the contact if it meets the inset and the connector is legal. Each direction walks the contour at half the planning pitch to its first inflated-clear station. The shorter arc-length walk owns the lead. The join uses a fillet bounded by the adjacent chord room and sampled to the same band.

The approach is checked against committed live stock. Exit geometry sees the chronological sweep of the certified approach and body. Each emitted chord is subject to the normal climb and engagement certificate, followed by the existing travel and scheduled-arrival checks. When an incoming wall chord refuses, the planner can rejoin only at a contact the accepted prefix already reached, and it recertifies the trimmed pass. With no reachable contact it refuses the candidate. A failed exit can retain a certified prefix that reaches a cleared centre. The fallback can split a failed closed field lap at inset contacts once clearance has reached a contact.

For a committed wall-lead pass the certificate retains the accepted contour stations. The evaluator already excludes collinear overlap from proper crossings. The receipt script counts later tagged fed lead chords with positive overlap against an earlier lead tag at the same depth. Cutting chords on the earlier tag can establish the swept route. Clearance itself comes from the chronological replay. Existing evaluator shape diagnostics still score tagged leads and fed air.

## Targeted levels

| Mold level | Path | Residue (mm²) | Strokes | Engagement p50 / p95 / max (°) | Tiny unexcepted / all | Posted exact-stop total (s) | Replay blended total (s) | Posted exact-stop non-cut (s) | Replay blended link and rapid (s) | Wall starts / exits |
| --- | --- | ---: | ---: | --- | --- | ---: | ---: | ---: | ---: | --- |
| 11 | Kernel | 170.886 | 810 | 38.5 / 45.0 / 50.0 | 1563 / 1563 | 419.056 | 218.196 | 143.595 | 130.606 | 0 / 0 |
| 11 | Regated | 344.962 | 133 | 29.5 / 43.5 / 56.5 | 97 / 97 | 470.207 | 173.988 | 72.275 | 71.394 | 0 / 0 |
| 11 | Wall leads | 344.663 | 133 | 29.5 / 43.5 / 56.5 | 97 / 97 | 473.505 | 174.447 | 72.450 | 71.489 | 0 / 10 |
| 12 | Kernel | 122.625 | 575 | 38.5 / 44.5 / 49.0 | 1143 / 1143 | 337.281 | 180.461 | 132.434 | 103.806 | 0 / 0 |
| 12 | Regated | 209.153 | 130 | 28.5 / 43.0 / 54.0 | 91 / 91 | 387.056 | 159.581 | 74.963 | 77.400 | 0 / 0 |
| 12 | Wall leads | 201.700 | 126 | 28.5 / 43.0 / 50.5 | 91 / 91 | 396.501 | 161.586 | 76.111 | 78.086 | 1 / 18 |
| 4 | Kernel | 0.000 | 26 | 25.0 / 42.0 / 48.0 | 50 / 50 | 24.712 | 8.904 | 3.382 | 4.825 | 0 / 0 |
| 4 | Regated | 66.823 | 5 | 36.0 / 44.0 / 50.0 | 4 / 4 | 6.958 | 1.979 | 1.599 | 1.042 | 0 / 0 |
| 4 | Wall leads | 66.823 | 5 | 36.0 / 44.0 / 50.0 | 4 / 4 | 6.958 | 1.979 | 1.599 | 1.042 | 0 / 0 |

## Whole schedules

| Sample | Path | Residue (mm²) | Posted exact-stop total (s) | Replay blended total (s) | Posted exact-stop non-cut (s) | Replay blended link and rapid (s) | Tiny unexcepted / all | Wall starts / exits | Coincident fed lead chords |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | --- | ---: |
| Bracket | Kernel | 46.195 | 1342.537 | 828.349 | 622.367 | 526.470 | 4900 / 4900 | 0 / 0 | 0 |
| Bracket | Regated | 26.314 | 974.073 | 443.921 | 141.264 | 143.216 | 85 / 85 | 0 / 0 | 0 |
| Bracket | Wall leads | 26.314 | 977.065 | 444.312 | 142.958 | 143.307 | 88 / 88 | 0 / 3 | 0 |
| Manifold | Kernel | 954.448 | 2601.596 | 1287.692 | 844.841 | 765.271 | 11953 / 11953 | 0 / 0 | 0 |
| Manifold | Regated | 1033.189 | 2412.178 | 1465.039 | 984.667 | 1020.136 | 1682 / 1682 | 0 / 0 | 0 |
| Manifold | Wall leads | 1033.189 | 2412.917 | 1465.222 | 984.679 | 1020.147 | 1682 / 1682 | 0 / 1 | 0 |
| Mold | Kernel | 350.271 | 1712.605 | 872.584 | 537.110 | 492.492 | 5326 / 5326 | 0 / 0 | 0 |
| Mold | Regated | 782.323 | 2120.238 | 795.855 | 258.706 | 256.499 | 263 / 263 | 0 / 0 | 0 |
| Mold | Wall leads | 773.745 | 2171.995 | 797.995 | 257.544 | 255.472 | 256 / 256 | 1 / 31 | 0 |

The pinch measure freezes the largest four-connected L11 kernel-only clearance patch in the regate receipt at R/64 raster pitch. Its centroid at (51.044, 32.563) mm matches the published 83.259 mm² patch. The enabled result retains every original patch cell. Its small reduction in total L11 residue, 0.299 mm², comes from elsewhere. The frozen kernel reached the pinch with 90 contributing strokes at 29.0° / 45.5° / 50.0° engagement p50 / p95 / max. The enabled planner did not remove a cell from that footprint. [Published patch and kernel engagement](../run27-mac/closed.md#differential-residue)

Posted seconds use production CycleSplit on decoded output. The whole-operation posted figures include between-level transfers. Replay blended seconds sum the independent level paths. The replay link and rapid column includes upper ramp portions assigned to the link bucket and excludes transfers outside those paths. Residue comes from the independent replay of the scheduled export. Tiny moves use the tagged evaluator’s unexcepted and total counts. Stroke counts come from the independent residue receipt. [All per-level results](levels.csv)

The eight reconstructed Mold L12 cuts missing from the post were all in tagged leads. Their source lengths ranged from 0.0000050 to 0.0000602 mm. Mold’s posted timing comes from the rejected receipt.

### Production checks

| Sample | Regated camcheck | Wall-lead camcheck | Nonzero wall-lead zero-count checks |
| --- | --- | --- | --- |
| Bracket | Pass | Pass | 0 |
| Manifold | posted non-cutting time 984.667 s exceeded kernel 844.841 s | posted non-cutting time 984.679 s exceeded kernel 844.841 s | 0 |
| Mold | Pass | L12 omitted 8 exported cut chords from posted motion | unposted reconstructed cuts = 8 |

The production and independent zero-count checks cover wrong-direction cuts, live-stock travel, entry violations, rapid collisions, omitted cuts and entries, unposted reconstructed cuts, centre legality and protected overlap.

Independent replay measured 0.073 mm of unrecorded normal load in each Bracket build. Each Manifold build measured 0.339 mm of unrecorded normal load and 0.088 mm beyond the finishing limit. Unmatched finishing stretches totalled zero.

## Front-start refusals on the regated default

| Scope | Approach refusals | Domain witness | Inflated start witness | Inflated witness with no ordinary clear start |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 27 | 27 | 1 | 0 |
| Manifold | 30 | 26 | 9 | 0 |
| Mold | 871 | 853 | 174 | 22 |
| Mold L11 | 481 | 467 | 94 | 22 |
| Mold L12 | 390 | 386 | 80 | 0 |

A trace event is a non-wall open preparation refusal with the exact reason “front has no certified approach from cleared stock.” It includes distinct shortened attempts and scheduled retries. The start observation tests legal stations on attempted tangent, curved tangent or roll-off routes, plus endpoints and eventual rejected trial starts. A margin witness clears the true-radius disc and fails the nominal planning start disc at R + R/120 in the normalized wavefront chart (0.050 mm of margin for a 6 mm radius). A domain witness means an attempted route reached a centre-domain or protected-stock chord limit. An event can have both.

The narrower last column shows cases where the margin witness coincided with the absence of any ordinary clear start from the attempt. It measures the local symptom seen on the closed-region departures. The witness concerns only the start disc. A certified approach also requires a valid swept path and scheduled arrival. Most Mold L11 refusals carried a domain witness.

The traced default plans matched the regate’s serialized paths, outgoing annotations and incoming transfers across all 37 levels.

## Coupon matrix

The new fixtures are exterior notches with legal centre faces converging at 30° and 60°. Each fixture has a base, rotate, shift, mirror, double, wall-plus, wall-minus and dump run. The frozen synthetic input paths provide no production kernel post for these new sections. The table compares the enabled path with the same fixture under the flag-off planner.

| Base fixture | Flag-off residue (mm²) | Wall-lead residue (mm²) | Wall starts / exits | Independent clearance and climb counts |
| --- | ---: | ---: | --- | --- |
| 30° | 266.959 | 266.933 | 0 / 16 | 0 |
| 60° | 66.858 | 64.011 | 0 / 7 | 0 |

The extra exits did not solve the approach problem. Both wedge bases gained fed-air and lead-radius diagnostics. On the existing island-funnel coupon, all eight variants regressed at least one baseline-relative measure with the flag enabled. Four had a direction difference of from 0.00000003 to 0.00000006 mm in replay. Shape and residue differences are recorded separately in the matrix.

All 168 variants produced a plan and valid tagged replay, including eight expected exact-fit refusals. Of the 152 existing variants, eight regressed with the flag enabled. The 16 new variants added at least one baseline-relative diagnostic each. The normalized twin comparison added five failures.

| Fixture | Compared | Path or tag changes | Variants with regressions | New normalized twin failures |
| --- | ---: | ---: | ---: | ---: |
| a-straight-band | 8/8 | 0 | 0 | 0 |
| b-convex-band | 8/8 | 0 | 0 | 0 |
| c-round-pocket | 8/8 | 0 | 0 | 0 |
| d-off-centre-rectangle | 8/8 | 0 | 0 | 0 |
| e-one-boss | 8/8 | 0 | 0 | 0 |
| f-two-bosses | 8/8 | 0 | 0 | 0 |
| g-narrow-channel | 8/8 | 0 | 0 | 0 |
| h-bottleneck | 8/8 | 5 | 0 | 0 |
| i-funnel | 8/8 | 0 | 0 | 0 |
| j-reserved-bore | 8/8 | 0 | 0 | 0 |
| k-one-pass-skin | 8/8 | 3 | 0 | 0 |
| l-asymmetric-skin | 8/8 | 3 | 0 | 0 |
| m-tool-diameter | 8/8 | 0 | 0 | 0 |
| n-short-side-band | 8/8 | 0 | 0 | 0 |
| o-boss-bridge | 8/8 | 5 | 0 | 0 |
| p-island-funnel | 8/8 | 8 | 8 | 4 |
| q-exterior-thin-skin | 8/8 | 0 | 0 | 0 |
| r-boss-wall-corner | 8/8 | 0 | 0 | 0 |
| s-thin-floor-pocket | 8/8 | 0 | 0 | 0 |
| t-wall-wedge-30 | 8/8 | 8 | 8 | 0 |
| u-wall-wedge-60 | 8/8 | 8 | 8 | 1 |

The 30° wedge added residue on wall-minus and dump. The 60° wedge added residue on dump, and its mirror acquired a relative residue failure. The island-funnel mirror acquired a relative reversal failure, wall-plus and wall-minus acquired relative residue failures, and dump acquired a relative cut-length failure.

## Reproduction

Build and run the focused wavefront tests with `nix develop ~/src/github.com/gardnervickers/chipwise -c` and `CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1`. The focused test run passed seven tests with one frozen-dump test ignored. Production exercised all 37 frozen levels. For each schedule, set `S5_POST_MODEL` to the sample’s run 15d `after-camcheck.json`, then run the production `s5_after_camcheck` test on the exported plan.

Use `s5 coupons generate <corpus>` and run `run16.py coupon-twins --fronts wavefront --coupon-dir <corpus>` with `S5_WALL_LEADS=1` to reproduce the enabled coupon paths. The default run leaves that flag unset. For the start trace, run the whole production schedules with the flag unset and `S5_TRACE_WALL_LEAD_STARTS=1`. Run `s5 compare --residue-data` on each complete plan and pass the receipt roots to [measure.py](measure.py).

Raw receipts are under `/tmp/s5-run20w/regate`, `/tmp/s5-run20w/final` and `/tmp/s5-run20w/trace`. The unpushed local commits retain the disabled experiment, the two coupon fixtures and this writeup.
