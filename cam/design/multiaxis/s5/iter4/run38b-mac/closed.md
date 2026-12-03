# Run 38b — hold back fed travel from the posted boundary

The 0.001 mm hold-back passed the strict decoded geometry audit on all 37 levels and 309 chosen fed legs. Production’s six safety and coverage zeros also passed on all samples. Manifold’s exact-stop non-cutting time rose to **892.524 s** against a kernel target of **844.841 s**, so its production check still exits **101**. Neither tested cap extension recovered the shortfall.

## Posting quantum and certificate

The pinned LinuxCNC dialect in `crates/chipwise-post/src/tcp/dialect.rs:148` specifies four decimals for a metric linear axis. The posting quantum is 0.0001 mm. Nearest rounding moves an XY endpoint by at most √2 × 0.00005 mm, or 0.000070711 mm. The largest observed decoded coupon endpoint discrepancy was 0.000071 mm after rounding to six decimals. `FED_AIR_POST_MARGIN_MM` is ten quanta, or 0.001 mm, about 14 times that observed XY rounding. The source tolerance and the independent decoded domain test's 1e-8 mm boundary buffer are separate from the planner hold-back.

Direct fed candidates and every edge in a routed floor candidate require an inset of 0.001 mm from the legal centre-domain boundary, protection clearance of at least R + 0.001 mm, and a continuous prior-stock certificate for R + 0.001 mm. The certificate accepts conservative cleared whole columns or proves the strip and enlarged end caps against earlier sweeps. The analytic proof shrinks the radius of earlier straight sweeps by an additional posting quantum for their independent XY rounding. The section raster is a supplementary check. Exact retrace and exterior-face geometry must still satisfy the enlarged clearance. An exterior rail uses its innermost enlarged end cap. The chooser can instead retain the earlier connection or select an elevated link. Each accepted candidate retains its original coordinates.

The spike evaluator continues to record fed-air lengths as diagnostics. The aggregate 5% fed-air gate is retired. Lightly loaded cutting is reported independently using the roughing-cut distance below one quarter of aim, which excludes wall contours and entry.

## Decoded geometry controls

The independent control replays all 2,062 chosen Run 38 fed legs and reproduces 2 stock witnesses, 11 protected-distance failures and 51 centre-domain failures. The two stock witnesses survive exact rational squared-distance tests using the raw posted decimals. The old planned-path audit found 131 centre-domain and 95 protected-radius excursions within the 1e-6 mm source tolerance. Both stock-making commands are absent from the new decoded programs. The before and after audits use the same decoded chronology and raw NC coordinates.

## Strict decoded geometry

| Sample | Levels | Chosen fed legs, before → after | Stock-making legs | Under R | Outside domain by 1e-8 mm | After min centre inset mm | After min protected minus R mm |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 7 | 87 → 11 | 1 → 0 | 2 → 0 | 26 → 0 | 0.017982 | 0.017878 |
| Mold | 18 | 438 → 275 | 0 → 0 | 2 → 0 | 2 → 0 | 0.049331 | 0.049336 |
| Manifold | 12 | 1537 → 23 | 1 → 0 | 7 → 0 | 23 → 0 | 0.181840 | 0.181840 |

Every chosen fed leg matched its decoded G1 origin. Geometry predicates use exact rational squared distances on raw decimal NC endpoints. The stock test compares the continuous true-radius swept capsule to all prior sweeps that reach that floor. Polygon bounds certify the empty cases or trigger the circle-and-line arrangement. The new replay also found zero exact domain departures without a buffer. The older baseline’s posted exact-domain count is also 51.

[Strict decoded per-level audit and witnesses](/private/tmp/s5-run38b/geometry/final) · [Positive control](/private/tmp/s5-run38b/geometry/old-full/summary.json)

## Production gates and the cost of the margin

| Sample | Default exact s | 9aec734e exact s | Margin exact s | Kernel exact s | Margin cost s | Minimum lifts 9aec → margin | Camcheck off → on |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 142.310 | 123.548 | 133.593 | 622.617 | +10.045 | 93 → 126 | 0 → 0 |
| Mold | 254.243 | 205.862 | 225.051 | 542.651 | +19.188 | 152 → 224 | 0 → 0 |
| Manifold | 895.415 | 472.527 | 892.524 | 844.841 | +419.997 | 111 → 1239 | 101 → 101 |

| Sample | Six pinned zeros | Decoded coverage each mode | Residue wavefront / kernel mm² | Independent wrong / above-normal mm | Rapid s off → on / kernel |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 0 / 0 / 0 / 0 / 0 / 0 | 7/7 | 26.314 / 46.195 | 0.000000 / 0.072682 | 55.681 → 83.086 / 144.295 |
| Mold | 0 / 0 / 0 / 0 / 0 / 0 | 18/18 | 781.102 / 350.271 | 0.000000 / 0.000000 | 100.466 → 110.446 / 118.614 |
| Manifold | 0 / 0 / 0 / 0 / 0 / 0 | 12/12 | 1032.768 / 954.448 | 0.000000 / 0.339329 | 176.546 → 174.848 / 96.754 |

The six zero measures are engaged link length, wrong-direction length, rapid collisions, entry violations, omitted cuts and omitted entries. Independent lengths match bit for bit and occupied residue spans match cell for cell on all 37 levels. Flag off retained byte-identical canonical motion payloads on all 37 levels and all 64 coupon variants. Coupon coverage was 62/64 in both modes, with the same pre-NC t and u rotate omissions. Ordered cutting geometry and the original source cut lists agree on all 64 coupons.

Manifold’s exit 101 is the pinned non-cutting assertion. Its diagnostic rapid comparator is also above the kernel. The margin reduced Manifold non-cutting by 2.891 s from default, while removing 419.997 s of the run 38 gain.

An offline replay of the earlier Manifold selections classified the first necessary-condition failure per connector. Of 1,143 selections, 580 hit the geometric margin and 547 had an endpoint stock witness in the enlarged disc. Sixteen had neither early witness. The counts were identical at one posting quantum and ten quanta. The geometric test checks the entire chosen leg. The endpoint stock screen only rules out the candidates where a sample point is in stock, and the planner’s continuous stock proof still applies to every candidate that gets through.

The elevated-link probe reused the existing inflated endpoint shelf and checked intermediate shelf heights against the frozen chronology. Its best observed saving was 0.804 s across the archived Manifold lifts, including the existing full-retract alternative. The 6 D and 8 D experiments below did not recover the 47.683 s shortfall.

[Production and independent results](/private/tmp/s5-run38b/gates/sample-summary.json) · [Endpoint sensitivity](/private/tmp/s5-run38b/old-margin-sensitivity.py) · [Intermediate shelf probe](/private/tmp/s5-run38b/lift-shelf/manifold.json)

## Length distribution and lightly loaded cutting

| Sample | Chosen connectors | ≤0.25 D | 0.25–0.5 D | 0.5–1 D | 1–2 D | 2–4 D | Max D |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 6 | 0 | 3 | 0 | 3 | 0 | 1.7429 |
| Mold | 114 | 35 | 10 | 33 | 20 | 16 | 3.9851 |
| Manifold | 14 | 4 | 2 | 5 | 3 | 0 | 1.3219 |

The histogram groups the decoded fed length by accepted connector. A routed connector can contain several fed legs and exterior rapid blocks. Only fed length enters the histogram and the 4 D length cap.

Light cutting counts lateral roughing cut length below one quarter of aim. The denominator is lateral roughing cut length. Wall contours and fed travel are excluded.

| Sample | Schedule | Spike light cutting (mm) | Spike share | Kernel light cutting (mm) | Kernel share |
|---|---|---:|---:|---:|---:|
| Bracket | default | 3040.580 | 24.843% | 3610.359 | 27.245% |
| Bracket | run38 | 3040.580 | 24.843% | 3610.359 | 27.245% |
| Bracket | 38b-flag-off | 3040.580 | 24.843% | 3610.359 | 27.245% |
| Bracket | 38b-flag-on | 3040.580 | 24.843% | 3610.359 | 27.245% |
| Mold | default | 11087.288 | 43.704% | 4743.776 | 28.535% |
| Mold | run38 | 11087.288 | 43.704% | 4743.776 | 28.535% |
| Mold | 38b-flag-off | 11087.288 | 43.704% | 4743.776 | 28.535% |
| Mold | 38b-flag-on | 11087.288 | 43.704% | 4743.776 | 28.535% |
| Manifold | default | 5217.056 | 31.984% | 5032.337 | 24.452% |
| Manifold | run38 | 5217.056 | 31.984% | 5032.337 | 24.452% |
| Manifold | 38b-flag-off | 5217.056 | 31.984% | 5032.337 | 24.452% |
| Manifold | 38b-flag-on | 5217.056 | 31.984% | 5032.337 | 24.452% |

## Non-cutting time by link kind

Each count and time triple is flag off → margin on → kernel. Exact-stop timing is the pinned G61 decoder. The blended estimate credits eligible same-floor fed junctions at 0.01 mm deviation using the same jerk and acceleration model as run 38. Native fed entry descent is excluded from the official non-cutting total. Vertical fed and rapid counts, distances and seconds are in the timing ledger.

### Bracket

| Link kind | Count | Exact-stop seconds | Blended estimate seconds |
| --- | ---: | ---: | ---: |
| Direct fed link | 4 → 4 → 316 | 0.300 → 0.300 → 17.478 | 0.300 → 0.300 → 17.478 |
| Stay-down route | 9 → 13 → 825 | 5.249 → 8.360 → 109.299 | 4.185 → 6.901 → 95.160 |
| Exact retrace | 1 → 1 → 1805 | 0.027 → 0.027 → 164.249 | 0.027 → 0.027 → 90.647 |
| Minimum lift | 130 → 126 → 424 | 129.812 → 117.984 → 321.746 | 125.092 → 113.876 → 321.746 |
| Full retract | 2 → 2 → 1 | 0.615 → 0.615 → 0.205 | 0.615 → 0.615 → 0.205 |
| Entry descent | 0 → 0 → 1 | 0.000 → 0.000 → 1.213 | 0.000 → 0.000 → 1.213 |
| Inter-level transfer | 6 → 6 → 6 | 6.307 → 6.307 → 9.640 | 6.307 → 6.307 → 9.640 |
| Non-cutting total | — | 142.310 → 133.593 → 622.617 | 136.527 → 128.027 → 534.876 |

### Mold

| Link kind | Count | Exact-stop seconds | Blended estimate seconds |
| --- | ---: | ---: | ---: |
| Direct fed link | 7 → 27 → 721 | 0.452 → 1.946 → 65.070 | 0.384 → 1.661 → 65.070 |
| Stay-down route | 55 → 149 → 751 | 17.727 → 53.485 → 89.118 | 14.120 → 42.006 → 75.483 |
| Exact retrace | 13 → 13 → 1655 | 0.561 → 0.561 → 130.579 | 0.561 → 0.561 → 71.965 |
| Minimum lift | 338 → 224 → 371 | 227.357 → 160.912 → 245.772 | 224.953 → 160.320 → 245.772 |
| Full retract | 2 → 2 → 6 | 0.667 → 0.667 → 2.390 | 0.667 → 0.667 → 2.390 |
| Entry descent | 16 → 16 → 16 | 84.782 → 84.782 → 255.405 | 84.782 → 84.782 → 255.405 |
| Inter-level transfer | 16 → 16 → 16 | 7.479 → 7.479 → 9.406 | 7.479 → 7.479 → 9.406 |
| Non-cutting total | — | 254.243 → 225.051 → 542.651 | 248.165 → 212.694 → 470.402 |

### Manifold

| Link kind | Count | Exact-stop seconds | Blended estimate seconds |
| --- | ---: | ---: | ---: |
| Direct fed link | 1 → 7 → 2241 | 0.243 → 0.908 → 220.984 | 0.243 → 0.908 → 220.984 |
| Stay-down route | 473 → 481 → 1288 | 106.509 → 110.427 → 184.719 | 77.699 → 81.487 → 152.319 |
| Exact retrace | 354 → 354 → 2868 | 57.474 → 57.474 → 198.276 | 10.914 → 10.914 → 104.019 |
| Minimum lift | 1253 → 1239 → 326 | 720.529 → 713.055 → 223.501 | 720.418 → 712.944 → 223.501 |
| Full retract | 3 → 3 → 15 | 1.236 → 1.236 → 6.818 | 1.236 → 1.236 → 6.818 |
| Entry descent | 16 → 16 → 17 | 143.501 → 143.501 → 418.286 | 143.501 → 143.501 → 418.286 |
| Inter-level transfer | 11 → 11 → 11 | 9.349 → 9.349 → 9.658 | 9.349 → 9.349 → 9.658 |
| Non-cutting total | — | 895.415 → 892.524 → 844.841 | 819.934 → 816.914 → 718.183 |

[Link, axial and entry breakdown with matched decoded origins](/private/tmp/s5-run38b/timing/link-clocks.md)

## Offline 6 D and 8 D cap experiment

The scratch experiment varied only the cap. It used the same inset, stock proof and protected-radius test as margin 4 D. The 4 D production candidate retains its original cap.

| Sample | Minimum lifts, 4 D / 6 D / 8 D | 6 D lifts recovered / seconds saved | 8 D lifts recovered / seconds saved | Original 9aec lifts recovered at 6 D / 8 D |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 126 / 126 / 120 | 0 / 0.000000 | 6 / 1.254229 | 0 / 6 of 93 |
| Mold | 224 / 224 / 224 | 0 / 0.010837 | 0 / 0.074824 | 0 / 0 of 152 |
| Manifold | 1239 / 1239 / 1239 | 0 / 0.000000 | 0 / 0.072219 | 0 / 0 of 111 |

Seconds saved are whole non-cutting differences from margin 4 D. On Bracket, the six recovered lift groups contributed 1.197610 s of the 8 D saving. Stable cut and entry endpoints matched every original lift group across the cap variants. Ordered cut and entry geometry and exact residue cells agree at all caps.

No accepted fed length was at 4 D or exceeded 4 D even when the cap was raised. The closest was Mold at 3.9851 D, or 47.821 mm. The cap also gates whether the router tries off-axis floor portals by straight-line endpoint separation. A higher cap let the router try more portal pairs, including routes whose exterior rapid legs leave the actual fed length below 4 D. The six Bracket recoveries came from that search effect. Manifold remained above the kernel with every cap. All six production zero checks stayed zero at each cap.

[Cap timing and gates](/private/tmp/s5-run38b/caps/report-aligned.md) · [Original lift matches](/private/tmp/s5-run38b/caps/report/prior-9aec-lift-correspondence.csv)

## Source changes

`plan/link/choice.rs` defines the posting quantum and margin and applies the margin to direct and routed links. `plan/link/choice_commit.rs` owns the connection trial, rollback, accepted-choice statistics and receipts. `plan/entry/clearance.rs` proves the enlarged swept envelope using the existing chronological stock representation. `eval/verify.rs` checks the inset legal domain and enlarged protected clearance. `eval/orderliness.rs` removes the aggregate fed-air gate. The pinned production code remains at `4605c8c2`.

These are the remaining changes in `src/plan/motion.rs` versus `12e8b97a`, using current line numbers.

| Lines | Purpose |
| --- | --- |
| 21–22 | Load the link commit adapter from `src/plan/link/`. |
| 1056–1058 | Serialize choice receipts when present. |
| 1382 | Store choice receipts while assembling motion. |
| 1441–1447 | Use the adapter’s checkpoint and restore when a clear-run replacement loses to the original. |
| 1460 | Delegate connection selection to the adapter in one call. |
| 1845 | Initialize motion’s receipt vector. |
| 2707 | Return the receipts with the final link checks. |

The literal scan found zero fixture coordinates, stock dimensions, sample identities or numeric level/depth selectors in the added code. `git diff --check` and targeted Rust formatting passed. The focused stock, evaluator and departure suites passed 5, 27 and 1 tests respectively, with one archive-dependent evaluator test ignored. All planner runs used the Nix shell, `caffeinate`, a single Rayon thread per process, and bites off. No commit was made.
