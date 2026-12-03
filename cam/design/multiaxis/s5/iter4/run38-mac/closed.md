# Run 38 — removal-free link choice

With `S5_LINK_CHOICE=1`, Manifold’s posted non-cutting time fell from **895.415 s to 472.527 s**, against the kernel’s **844.841 s**. All three samples passed the six production zero gates. All 37 levels retained the same ordered cut chords and residual cells. The flag defaults to off.

## Minimum lifts on the default schedule

This is a chronological replay of all decoded minimum-lift groups. Archived paths are from the default build at `12e8b97a`. One diameter is 12 mm on the sample tool. Distance is from the first lift block’s source to the first following cut or native entry start. Native entries and different-plane moves are classified as access failures for a floor link. Actual seconds come from the pinned exact-stop NC decoder. Candidate seconds use the same axis limits and posted feed, before NC rounding.

A direct candidate is tested first. Each routed candidate uses the deterministic stock router, exact swept releases, or off-axis floor portals into the inflated-clear domain. Every retained route edge is rechecked against the legal domain and scheduled stock. Clearance comes from continuously guaranteed swept columns, an exact earlier swept cut, an exterior face proof, or the continuous fed strip certificate. The section mask at nominal radius is a supplementary check on the non-exact edges. Only cuts and entries stamp stock. A route that the bounded search cannot connect is recorded as an access failure. This is a certified lower bound on recoverable time.

| Sample | Distance | Lifts | Lift s, all | Direct / routed | Lift s, found | Stay-down s, found | Positive saving s | Domain / stock / access / budget |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | ≤1 D | 40 | 19.755 | 5 / 25 | 14.883 | 4.717 | 10.166 | 9 / 0 / 1 / 0 |
| Bracket | 1–2 D | 2 | 1.071 | 0 / 0 | 0.000 | 0.000 | 0.000 | 2 / 0 / 0 / 0 |
| Bracket | 2–4 D | 0 | 0.000 | 0 / 0 | 0.000 | 0.000 | 0.000 | 0 / 0 / 0 / 0 |
| Bracket | 4–8 D | 70 | 86.406 | 0 / 63 | 77.851 | 100.666 | 2.327 | 7 / 0 / 0 / 0 |
| Bracket | >8 D | 18 | 22.579 | 0 / 16 | 20.111 | 34.500 | 0.000 | 2 / 0 / 0 / 0 |
| Mold | ≤1 D | 153 | 60.409 | 41 / 82 | 49.832 | 18.724 | 31.109 | 2 / 0 / 28 / 0 |
| Mold | 1–2 D | 37 | 21.196 | 0 / 32 | 17.906 | 11.650 | 6.315 | 0 / 0 / 5 / 0 |
| Mold | 2–4 D | 35 | 25.434 | 0 / 27 | 19.760 | 18.804 | 3.289 | 0 / 0 / 8 / 0 |
| Mold | 4–8 D | 95 | 102.195 | 0 / 92 | 99.572 | 169.287 | 0.484 | 0 / 0 / 3 / 0 |
| Mold | >8 D | 18 | 18.123 | 0 / 18 | 18.123 | 43.306 | 0.000 | 0 / 0 / 0 / 0 |
| Manifold | ≤1 D | 1031 | 547.147 | 901 / 107 | 535.508 | 138.629 | 396.879 | 11 / 0 / 12 / 0 |
| Manifold | 1–2 D | 44 | 27.710 | 3 / 35 | 23.845 | 15.103 | 9.120 | 0 / 0 / 6 / 0 |
| Manifold | 2–4 D | 143 | 108.306 | 0 / 93 | 63.866 | 47.802 | 16.200 | 0 / 0 / 50 / 0 |
| Manifold | 4–8 D | 18 | 14.795 | 0 / 6 | 4.816 | 6.007 | 0.020 | 0 / 0 / 12 / 0 |
| Manifold | >8 D | 17 | 22.571 | 0 / 16 | 21.552 | 36.046 | 0.000 | 0 / 0 / 1 / 0 |

The measured Manifold saving is **422.219 s**, including **422.199 s** from paths at most 4 D long. The second figure includes only independently certified replacements that cost less than the lift they replace. It clears the 100 s measurement threshold.

The three reproduced baseline schedules match the archived default path and source-map bytes on all 37 levels. The exact-stop decoder attributes 129.812 s to 130 Bracket minimum lifts, 227.357 s to 338 Mold minimum lifts, and 720.529 s to 1,253 Manifold minimum lifts. Those figures reconcile to the rows above. Every connector is aligned to its source motion in the decoded NC. The largest coordinate rounding difference at a matched endpoint was 0.000074 mm. The source schedules and the measurement leave `S5_BITES` off.

Bracket has 20 illegal endpoints and 1 native or different-plane transfer. Mold has 2 illegal endpoints, 18 native or different-plane transfers and 26 floor searches without a certified route. Manifold has 11 illegal endpoints, 16 native or different-plane transfers and 65 floor searches without a certified route. Among the unresolved floor searches, the direct chord crosses the domain boundary in 9 Mold and 60 Manifold cases. Stock clearance or its proof blocks the other 17 Mold and 5 Manifold direct chords. A detour can still certify after a direct-chord failure.

A complementary search over two offset floor grids retested the 65 Manifold route refusals and 257 routed links. It found no faster route for a refused event and shortened 55 routes that the first search had already certified, for 0.937 s in additional savings. The revised estimate is 423.156 s overall and 423.136 s within 4 D. No graph reached its expansion or edge cap. The underlying continuous strip proof exhausted its per-edge budget 8,061 times and reached its resolution limit 2,930 times. A failed proof leaves that edge out of the graph. The access counts therefore include failures of the finite route search and of its edge proofs. The measurement establishes the time available from the routes it actually certifies.

[Per-lift provenance and exact timing](/private/tmp/s5-run38/baseline/minimum-lifts.tsv) · [Chronological route results](/private/tmp/s5-run38/probe/results) · [Complementary route results](/private/tmp/s5-run38/refined/manifold-final.json)

## Certified link choice

`plan::link::choice::choose(Request, existing_seconds) -> Option<Choice>` compares certified alternatives for the same two floor poses. The request supplies the start and end positions, cutting depth, radius, chronological cleared columns, section travel stock and legal travel domain. The result carries the travel path, its kind, exact-stop estimate and floor fed distance. `None` leaves the current connection in place. The choice tries direct fed travel, a routed floor connection, minimum lifts with a direct or lower-shelf transit, and a full retract. It uses the existing candidate's cost as an upper bound. The finite route search ranks the alternatives it certifies.

The floor fed cap is `MAX_FED_AIR_DIAMETERS = 4.0`. At true radius the continuous swept-column or capsule proof must clear each edge. The section raster is a supplementary test. Exact reprises of already swept chords have their own continuous proof. The continuous proof uses whole-cell swept columns, exact swept chords or capsules, and the exterior-face proof. Floor poses must equal the certified Z. Outside-blank rapids retain the inflated clearance check and lift descents retain the chronological axial proof. A lift candidate must rise above the floor. The finished connection keeps the original target pose and every original cut after that pose.

`S5_LINK_CHOICE=1` enables the chooser. The integration hook lives in `Connections::connect`, after the legacy linker certifies the same target. It can replace a same-floor connection when the replacement costs less. Native entries, inter-level motion and specialised departure handling continue through their existing paths. New routes are free to move outside the legacy family return lane when the strict centre-domain and stock proofs both hold. `Connections::replace_clear_run` shares the connection checkpoint so a rejected trial also discards receipt and link statistics. `plan/link.rs` exposes the reusable module. The coverage CLI accepts `posted-coupon-twins --link-choice` to run the same decoded-NC check with bites off.

## Gates

The authoritative replay uses the cached production camcheck with SHA-256 `c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3`. Production sources match `4605c8c2`. The six zeros in order are engaged link length, wrong-direction length, rapid collisions, entry violations, omitted cut chords and omitted entry chords. The independent replay checks wrong-direction and unrecorded over-normal cut length on the canonical, unrounded planner path. The residue check compares reachable-cell spans and area totals.

| Sample | Camcheck exit, off → on | Six zero gates, off / on | Exact non-cutting s, off → on | Kernel non-cutting s | Saved s | Posted lifts, off → on |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| Bracket | 0 → 0 | 0/0/0/0/0/0 · 0/0/0/0/0/0 | 142.310 → 123.548 | 622.617 | 18.762 | 132 → 95 |
| Mold | 0 → 0 | 0/0/0/0/0/0 · 0/0/0/0/0/0 | 254.243 → 205.862 | 542.651 | 48.380 | 340 → 154 |
| Manifold | 101 → 0 | 0/0/0/0/0/0 · 0/0/0/0/0/0 | 895.415 → 472.527 | 844.841 | 422.887 | 1256 → 114 |

The posted lift total counts minimum-lift and full-retract groups, including the terminal full retract when present. Native entries and inter-level transfers have separate rows below.

| Sample | Planned cut geometry parity, levels | Exact reachable-cell span parity | Residue total mm², off → on | Kernel mm² | Independent wrong / over-normal mm, off → on | Whole-plan s, off → on |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 7/7 | 7/7 | 26.314 → 26.314 | 46.195 | 0.000000 / 0.072682 → 0.000000 / 0.072682 (7/7 exact) | 42.083 → 41.112 |
| Mold | 18/18 | 18/18 | 781.102 → 781.102 | 350.271 | 0.000000 / 0.000000 → 0.000000 / 0.000000 (18/18 exact) | 57.281 → 57.782 |
| Manifold | 12/12 | 12/12 | 1032.768 → 1032.768 | 954.448 | 0.000000 / 0.339329 → 0.000000 / 0.339329 (12/12 exact) | 214.372 → 214.974 |

Whole-plan time is the sum of logged level times in the gate run. The independent replay compares the floating-point totals as hexadecimal values for every level.

| Sample | Flag off and on decoded NC coverage | Largest XYZ endpoint error, off / on mm | Byte-identical flag-off path levels |
| --- | ---: | ---: | ---: |
| Bracket | 7/7 · 7/7 | 0.000070 / 0.000070 | 7/7 |
| Mold | 18/18 · 18/18 | 0.000071 / 0.000071 | 18/18 |
| Manifold | 12/12 · 12/12 | 0.000070 / 0.000070 | 12/12 |

Coupons cover e, o, t, u, p, r, f and d on base, rotate, shift, mirror, 2×, wall-plus, wall-minus and dump. The 64 flag-off after-path/source receipts match the baseline byte for byte. Flag on preserves ordered cutting chords and original source cuts on all 64. Coverage stays at **62/64** on each side. The two prior planner omissions are t rotate (4,960 planned cuts) and u rotate (9,529 planned cuts), both reproduced before NC. There are zero decoded omissions among the cuts the planner does export. The largest coupon NC endpoint error is 0.000071 mm.

Focused wavefront tests passed 4 with 1 archive-only test ignored. Focused evaluator tests passed 26 with 1 archive-only test ignored.

### Chosen connections and fed air

| Sample | Chosen direct / route / min / stock roof | Fed length bands in D, ≤0.25 / ≤0.5 / ≤1 / ≤2 / ≤4 | Fed p50 / p95 / max mm | Certified new connector feed mm | Evaluator fed-air mm / fed mm, off → on |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 5 / 36 / 0 / 33 | 5 / 19 / 9 / 8 / 0 | 4.279 / 20.649 / 20.914 | 292.193 | 1426.1 / 14998.3 (9.51%) → 1688.3 / 15260.6 (11.06%) |
| Mold | 40 / 146 / 0 / 25 | 62 / 23 / 49 / 32 / 20 | 6.833 / 34.580 / 47.821 | 1835.709 | 9295.2 / 27360.3 (33.97%) → 11112.6 / 29196.0 (38.06%) |
| Manifold | 904 / 239 / 0 / 0 | 275 / 261 / 477 / 35 / 95 | 6.549 / 25.955 / 44.528 | 8747.087 | 7595.7 / 23383.0 (32.48%) → 16401.7 / 32129.3 (51.05%) |

The bands are nonoverlapping. The chooser counts only accepted replacements with positive floor fed distance in its length distribution. The evaluator’s fed-air measure includes all low-engagement in-plane fed runs, including those already in the cut schedule. Its denominator is all in-plane feed measured by the same evaluator. The chooser’s stock-roof option rises 0.05 mm above the blank, enough for a horizontal rapid. The historical decoded split calls a wavefront retract full only when it reaches the posted source-clearance plane. A stock-roof connector can therefore appear in the decoded minimum-lift row.

### Non-cutting seconds by decoded link kind

Each timing cell shows count, then exact-stop seconds / estimated blended seconds. The kernel uses the frozen production path. The hypothetical blend model credits adjacent same-plane fed links within one connector at 0.01 mm junction deviation, with 1,000 mm/s² acceleration and 10,000 mm/s³ jerk. Rapids, axial moves and reversals stop. The estimate is diagnostic. Camcheck and the selector use the exact-stop clock. Native fed entry gets its own row and is excluded from the official non-cutting total. Vertical columns give block count and seconds for fed and rapid pure-Z motion, including the native feed in the entry row.

#### Bracket

| Link kind | Default count, exact / blended s | Flag-on count, exact / blended s | Kernel count, exact / blended s | Pure Z fed count, s / rapid count, s · off → on → kernel |
| --- | ---: | ---: | ---: | ---: |
| Direct fed link | 4, 0.300 / 0.300 | 7, 0.548 / 0.548 | 316, 17.478 / 17.478 | 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 |
| Stay-down route | 9, 5.249 / 4.185 | 43, 17.668 / 15.649 | 825, 109.299 / 95.160 | 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 |
| Exact retrace | 1, 0.027 / 0.027 | 1, 0.027 / 0.027 | 1805, 164.249 / 90.647 | 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 |
| Minimum lift | 130, 129.812 / 125.092 | 93, 98.382 / 94.255 | 424, 321.746 / 321.746 | 262, 37.404 / 55, 9.725 → 184, 26.820 / 89, 15.299 → 848, 178.874 / 0, 0.000 |
| Full retract | 2, 0.615 / 0.615 | 2, 0.615 / 0.615 | 1, 0.205 / 0.205 | 0, 0.000 / 2, 0.585 → 0, 0.000 / 2, 0.585 → 1, 0.205 / 0, 0.000 |
| Entry descent | 0, 0.000 / 0.000 | 0, 0.000 / 0.000 | 1, 1.213 / 1.213 | 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 → 1, 1.213 / 0, 0.000 |
| Inter-level transfer | 6, 6.307 / 6.307 | 6, 6.307 / 6.307 | 6, 9.640 / 9.640 | 6, 0.938 / 6, 0.932 → 6, 0.938 / 6, 0.932 → 0, 0.000 / 6, 1.423 |
| **Non-cutting total** | 142.310 / 136.527 | 123.548 / 117.401 | 622.617 / 534.876 | |

#### Mold

| Link kind | Default count, exact / blended s | Flag-on count, exact / blended s | Kernel count, exact / blended s | Pure Z fed count, s / rapid count, s · off → on → kernel |
| --- | ---: | ---: | ---: | ---: |
| Direct fed link | 7, 0.452 / 0.384 | 46, 4.557 / 3.943 | 721, 65.070 / 65.070 | 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 |
| Stay-down route | 55, 17.727 / 14.120 | 199, 66.793 / 52.470 | 751, 89.118 / 75.483 | 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 |
| Exact retrace | 13, 0.561 / 0.561 | 16, 0.720 / 0.720 | 1655, 130.579 / 71.965 | 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 |
| Minimum lift | 338, 227.357 / 224.953 | 152, 125.647 / 125.080 | 371, 245.772 / 245.772 | 657, 88.470 / 108, 14.937 → 285, 38.295 / 117, 16.545 → 742, 132.682 / 0, 0.000 |
| Full retract | 2, 0.667 / 0.667 | 2, 0.667 / 0.667 | 6, 2.390 / 2.390 | 1, 0.010 / 2, 0.510 → 1, 0.010 / 2, 0.510 → 6, 0.579 / 0, 0.000 |
| Entry descent | 16, 84.782 / 84.782 | 16, 84.782 / 84.782 | 16, 255.405 / 255.405 | 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 → 1, 0.827 / 5, 0.316 |
| Inter-level transfer | 16, 7.479 / 7.479 | 16, 7.479 / 7.479 | 16, 9.406 / 9.406 | 16, 2.688 / 11, 1.123 → 16, 2.688 / 11, 1.123 → 10, 0.748 / 16, 1.775 |
| **Non-cutting total** | 254.243 / 248.165 | 205.862 / 190.359 | 542.651 / 470.402 | |

#### Manifold

| Link kind | Default count, exact / blended s | Flag-on count, exact / blended s | Kernel count, exact / blended s | Pure Z fed count, s / rapid count, s · off → on → kernel |
| --- | ---: | ---: | ---: | ---: |
| Direct fed link | 1, 0.243 / 0.243 | 892, 121.011 / 119.346 | 2241, 220.984 / 220.984 | 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 |
| Stay-down route | 473, 106.509 / 77.699 | 692, 194.962 / 152.874 | 1288, 184.719 / 152.319 | 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 |
| Exact retrace | 354, 57.474 / 10.914 | 386, 58.599 / 12.039 | 2868, 198.276 / 104.019 | 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 → 0, 0.000 / 0, 0.000 |
| Minimum lift | 1253, 720.529 / 720.418 | 111, 87.295 / 87.282 | 326, 223.501 / 223.501 | 2494, 494.638 / 53, 8.339 → 208, 44.104 / 38, 4.824 → 652, 136.403 / 0, 0.000 |
| Full retract | 3, 1.236 / 1.236 | 3, 1.236 / 1.236 | 15, 6.818 / 6.818 | 1, 0.008 / 3, 1.045 → 1, 0.008 / 3, 1.045 → 15, 1.252 / 0, 0.000 |
| Entry descent | 16, 143.501 / 143.501 | 16, 143.501 / 143.501 | 17, 418.286 / 418.286 | 0, 0.000 / 1, 0.075 → 0, 0.000 / 1, 0.075 → 1, 1.213 / 14, 0.885 |
| Inter-level transfer | 11, 9.349 / 9.349 | 11, 9.349 / 9.349 | 11, 9.658 / 9.658 | 11, 3.034 / 11, 1.444 → 11, 3.034 / 11, 1.444 → 2, 0.150 / 11, 2.647 |
| **Non-cutting total** | 895.415 / 819.934 | 472.527 / 382.201 | 844.841 / 718.183 | |

### Floor fed distance and native entry types

| Sample | Fed floor mm, off → on / kernel | Exact retrace mm, off → on / kernel | Helix count, s | Ramp count, s | Plunge count, s |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 89.715 → 351.969 / 7104.121 | 0.218 → 0.218 / 3047.176 | 0, 0.000 → 0, 0.000 → 0, 0.000 | 0, 0.000 → 0, 0.000 → 0, 0.000 | 0, 0.000 → 0, 0.000 → 1, 1.213 |
| Mold | 372.629 → 2208.339 / 6951.672 | 7.869 → 10.465 / 2205.213 | 11, 15.541 → 11, 15.541 → 11, 132.096 | 26, 69.240 → 26, 69.240 → 16, 122.167 | 0, 0.000 → 0, 0.000 → 1, 0.827 |
| Manifold | 2576.342 → 11322.680 / 15821.640 | 610.743 → 624.796 / 3234.703 | 12, 62.063 → 12, 62.063 → 12, 305.422 | 28, 81.363 → 28, 81.363 → 16, 110.765 | 0, 0.000 → 0, 0.000 → 1, 1.213 |

Entry feed cells list off → on → kernel.

### Per-level reachable residue

Each cell shows the unchanged wavefront residue / frozen kernel residue in mm².

| Level | Bracket | Mold | Manifold |
| --- | ---: | ---: | ---: |
| L0 | 8.771 / 17.262 | 10.195 / 0.000 | 47.039 / 40.289 |
| L1 | 8.771 / 14.959 | 9.088 / 0.000 | 0.000 / 2.549 |
| L2 | 8.771 / 13.975 | 0.000 / 0.000 | 224.578 / 184.535 |
| L3 | 0.000 / 0.000 | 100.037 / 47.294 | 231.750 / 190.696 |
| L4 | 0.000 / 0.000 | 66.823 / 0.000 | 26.367 / 22.931 |
| L5 | 0.000 / 0.000 | 13.482 / 0.000 | 169.541 / 154.793 |
| L6 | 0.000 / 0.000 | 0.000 / 0.000 | 171.712 / 188.288 |
| L7 | — | 12.639 / 0.000 | 161.604 / 170.367 |
| L8 | — | 0.000 / 0.000 | 0.044 / 0.000 |
| L9 | — | 0.000 / 0.009 | 0.044 / 0.000 |
| L10 | — | 2.707 / 0.009 | 0.044 / 0.000 |
| L11 | — | 344.962 / 170.886 | 0.044 / 0.000 |
| L12 | — | 209.153 / 122.625 | — |
| L13 | — | 7.436 / 5.335 | — |
| L14 | — | 3.788 / 3.322 | — |
| L15 | — | 0.791 / 0.791 | — |
| L16 | — | 0.000 / 0.000 | — |
| L17 | — | 0.000 / 0.000 | — |

The release floor-Z and lift-height guards preserved the same decoded coupon output and all six authoritative sample camcheck files. The NC origin and source-map audit reconciles each timing bucket to the production receipt. The release binary SHA-256 is `c9d46700b416aed4b235d30d52927f608d49069ac37f54430bbfd6c03d0a02fc`.

[Coupon gate receipts](/private/tmp/s5-run38/gates-release/coupon-summary.json) · [Sample gate receipts](/private/tmp/s5-run38/gates-release/sample-summary.json) · [Decoded cut coverage](/private/tmp/s5-run38/timing/release-coverage/all.json) · [Exact and blended timing ledger](/private/tmp/s5-run38/timing/release-link-clocks.json)

## p mirror engagement measurement

The archived opt-in path contains the ordinary wall chord 17936 of length 0.754501276 mm. Both gauges use nine end stations 0.083833475 mm apart, with at most 7.58 × 10⁻⁹ mm of coordinate difference after undoing the chart transform. Both use the forward semicircle at 0.5° bin centres and the union of probes at R and R−R/64. At the endpoint the inner ring contributes zero occupied bins. The normal ceiling is 50.130296°.

| Fixed-history measurement | Endpoint engagement |
| --- | ---: |
| `Planner::advance`, intrinsic R/64 lattice | 49.500000° raw bin |
| Independent replay, world R/64 lattice | 50.500000° raw bin, 50.408203° refined |
| Independent replay rigidly transformed with the path to the planner axes and stock-min lattice | 49.500000° raw bin, 49.486328° on forced refinement |
| Same chart with the physical lattice aligned to the world grid | 50.408203° refined |
| Continuous polygon minus exact swept capsules, in either frame | 50.653309° |
| Continuous polygon minus the union of sampled cutter discs | 50.656646° |

Rigidly transforming the unchanged path and every preceding stamp reproduces all nine planner bins. Shifting the intrinsic lattice origin by −0.037499994 mm along local X, 0.40 raster cell, reproduces all nine independent readings. The grid phase is responsible for the threshold disagreement. The continuous result is invariant between the two frames within 2 × 10⁻¹² degrees. Continuous sampled discs differ from continuous capsules by only 0.003337° here.

Run 37 showed that replanning after the bite replaces earlier offset sweeps and leaves real additional stock at this chord. Continuous default engagement is 41.436547°. Removing the bite stamps from the fixed opt-in path leaves the witness. The two gauges in this comparison see the same history. The raw planner endpoint bin sits below the refinement trigger. Its forced refinement still remains below the ceiling, so the angular refinement rule does not explain the discrepancy. A midpoint-only variant would peak at 49.115234° after refinement and miss this endpoint witness. No p mirror code changed.

## Files and checks

- `cam/spikes/s5-front/src/plan/link/choice.rs:166` adds the reusable chooser and the 4 D limit.
- `cam/spikes/s5-front/src/plan/link.rs:19` exports `choice` within planning.
- `cam/spikes/s5-front/src/plan/motion.rs:1497` invokes the chooser after a successful legacy connection. `improve_floor_connection` at line 1515 applies an accepted replacement. `replace_clear_run` at line 1479 shares its checkpoint and rollback. `LinkChecks` serializes accepted-choice receipts only when present.
- `cam/spikes/s5-front/run16.py:311` and `tests/post_coverage/audit.py:362` add the optional coverage flag. `tests/post_coverage/README.md:27` documents it.

The literal scan found zero added fixture dimensions, named samples, known fixture coordinates, or numeric level or depth selectors. `git diff --check` and targeted Rust formatting passed. `S5_BITES` was off in every new planner execution. Production, the split gate and the p mirror certificate retain their pinned source. No commit was created.
