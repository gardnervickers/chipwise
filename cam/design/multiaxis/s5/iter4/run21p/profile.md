# S5 run 21p merged planner profile

Profiled 70148732 in a Nix release build. The three samples use the frozen target/s5 sections and run 15d posted-stock models. Coupons e and o use the frozen base variants without a posted model. The three experimental flags were unset. The timed commands set RAYON_NUM_THREADS=4. The standalone s5 crate reports one plan worker and has no Rayon pool. The profiling and benchmark jobs shared an eight-CPU affinity allowance.

The first table reports exclusive seconds from call-site probes in a scratch build. A child span contributes to its own row. Closed-region calls execute the unchanged arrival, wedge, closed, departure and crossing code. Low-level calls inside closed code without separate probes stay in that row. The clocks include instrumentation and scheduling overhead.

| Wall seconds | Bracket | Manifold | Mold | Coupon e | Coupon o |
| --- | ---: | ---: | ---: | ---: | ---: |
| Field solve | 0.032 | 0.005 | 0.330 | 0.000 | 0.000 |
| Poisson contour extraction and clipping | 0.772 | 0.175 | 9.339 | 0.000 | 0.000 |
| Trial certification and engagement replay | 7.772 | 28.100 | 125.765 | 2.862 | 3.381 |
| Planning stock stamps | 5.979 | 23.724 | 57.964 | 1.926 | 1.860 |
| Observed stock clones and first writes | 0.047 | 0.959 | 0.806 | 0.070 | 0.061 |
| Arrival and travel proofs | 8.076 | 18.115 | 73.516 | 2.266 | 2.411 |
| Posted connection routing | 0.092 | 1.553 | 2.210 | 0.000 | 0.000 |
| Planning and posted departure trials | 7.608 | 8.123 | 72.516 | 0.000 | 0.000 |
| Closed-region searches and finishers | 5.825 | 1065.795 | 16.239 | 166.244 | 250.735 |
| Whole-level retries, exclusive | 19.193 | 3.480 | 45.360 | 0.000 | 0.000 |
| Other, including unbracketed proofs and export | 46.765 | 16.289 | 43.570 | 1.769 | 1.661 |
| Instrumented command wall | 102.161 | 1166.318 | 447.615 | 175.137 | 260.110 |

The next table counts every attempt reached by the instrumented command, including discarded whole-level attempts. Emitted chords and pass tags come from the final output. Repeated chords share the exact directed endpoints within one exported level. This is an upper bound on potentially reusable work because different prefixes can reach the same geometry with different stock.

| Work | Bracket | Manifold | Mold | Coupon e | Coupon o |
| --- | ---: | ---: | ---: | ---: | ---: |
| Converged / failed field solves | 116 / 0 | 149 / 0 | 985 / 0 | 0 / 0 | 0 / 0 |
| Field slots per solve, min / median / max | 7,227 / 7,811 / 7,811 | 231 / 5,695 / 5,829 | 169 / 7,725 / 8,325 | — | — |
| Active field cells per solve, min / median / max | 1 / 286 / 1,609 | 1 / 1 / 520 | 1 / 19 / 2,581 | — | — |
| CG iterations per converged solve, min / median / max | 0 / 69 / 258 | 0 / 1 / 118 | 0 / 4 / 366 | — | — |
| Total converged CG iterations | 9,184 | 988 | 35,086 | 0 | 0 |
| Poisson contour batches | 341 | 434 | 2,686 | 0 | 0 |
| Chain certification trials | 16,575 | 180,499 | 60,551 | 22,514 | 20,547 |
| Final pass tags | 172 | 1,761 | 434 | 321 | 304 |
| Trials per final pass | 96.4 | 102.5 | 139.5 | 70.1 | 67.6 |
| Solves per final pass | 0.67 | 0.08 | 2.27 | 0.00 | 0.00 |
| Trial chords tested | 320,956 | 1,715,230 | 2,862,837 | 120,231 | 184,166 |
| Repeated directed trial chords | 165,608 (51.6%) | 1,377,361 (80.3%) | 2,406,630 (84.1%) | 84,381 (70.2%) | 142,972 (77.6%) |
| Final cut and wall chords | 33,677 | 40,985 | 72,945 | 5,089 | 5,107 |
| Travel capsule queries | 30,205,607 | 39,349,995 | 100,996,712 | 3,825,668 | 3,116,355 |
| Observed planning stamp calls | 1,950,966 | 6,565,935 | 8,762,776 | 448,562 | 372,942 |
| Observed first raster copies on write | 6,172 | 148,793 | 54,897 | 17,704 | 12,966 |
| Whole-level retries started | 2 | 2 | 4 | 0 | 0 |

Existing posted checks record inclusive times on the selected attempts. They overlap the exclusive call-site totals and omit discarded posted attempts.

| Posted stage, s | Bracket | Manifold | Mold |
| --- | ---: | ---: | ---: |
| Whole posted certificate | 29.806 | 9.780 | 21.576 |
| Cut replay | 1.134 | 1.399 | 5.596 |
| Departure | 1.437 | 5.358 | 3.197 |
| Entry | 0.419 | 1.890 | 2.471 |
| Routing | 0.564 | 2.008 | 3.304 |

## Hot functions

- Bracket cycle samples place at least 23% in integer sorting routines used by scheduled axial sweep candidate collection. Axial coverage itself and its interval-selection callback account for at least another 14%. The 116 Poisson solves take 0.032 s in the scoped profile.
- Manifold spent 1,066 of 1,166 instrumented seconds in closed-region work. The recovered cycle sample contains 249,000 complete records from the uninstrumented build. The residue fold specialized to wedge::measure accounts for 22.11% and hypot accounts for 51.17% across callers. The recorder exceeded its original shutdown timeout. The retained sample omits the final portion.
- Mold measured 2.86 million trial chords and roughly 101 million travel-capsule tests. The instrumented cycle sample attributes 18.59% to planner Material::occupied, 10.72% to stock stamping, and at least 14.85% to the capsule test and its loop. Identical exported motion and annotations were checked against the uninstrumented build.
- The e/o scopes attribute 166 and 251 s to closed-region work after subtracting measured nested trials, stamps and travel. Both perform zero Poisson solves. In 55 s CPU sampling windows, hypot takes 33% / 42%, section-mask stamps take 20% / 16%, residue_in_box consumers take 15% / 17%, and the main independent replay loop takes 14% / 12%. The measurements do not attribute every hypot call to one caller.
- The closed-region contour filter tests component points against contour edges. Its extraction and clipping run inside the closed-region span. The arrival planar-load check also replays the accumulated path when testing a corner peel. The closed-region split call site is disabled in this build.

## Receipts

The uninstrumented paths, production gate JSON, perf recordings and per-level probe logs are under /tmp/s5-run21p. The probe patch adds timers at editable call sites in a scratch copy. [Profile probes](probe.patch)
