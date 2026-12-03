# Run 30 · Certified departure at pass ends

## Certified departure

The shared scheduled transfer point tries the departure rule after a floor cut in both open and closed wavefront regions. It accepts a complete connection as one operation. Native entries, inter-level transfers and terminal parks follow their existing clearance paths. The planar pass generator still proposes its original local endings. This rule works against the stock from the emitted schedule, after the provisional pass has reached the linker.

1. Continue tangent to the cut and bend toward the previously cleared side. Try a radius of R/2 and then R, using 15° chords through at most a quarter turn. A candidate chord must pass the strict centre and protected geometry, the normal chronological climb and engagement certificate, and the independent section cut check. The peak can fluctuate by one 0.5° measurement bin against its running minimum. The roll-off ends at the first station that clears the inflated cutter in both stock models.
2. If the roll-off fails to make a usable connection, reverse consecutive exact chords of the emitted cut, up to one cutter radius. The committed sweep index proves each nominal capsule was already swept. A flute that covers the previous blank top proves the axial interval for that same floor sweep. The independent section must also clear the nominal capsule. Search for an inflated-clear station or a certified roll-off from a retraced station.
3. For a blocked target, generate the corresponding tangent approach from an inflated-clear station and certify the last chords as ordinary climb cuts. Rapids still require inflated clearance. The normal router runs between the released stations and every route chord is checked again in the section. Rejected trials leave stock and path unchanged. The established linker supplies the lift or any existing certified transfer if this rule returns no connection.

The rule uses the same constants at every sample, level and scale. It stages a copy of stock for a provisional roll-off, and replays retained cut chords into both stock models before the next transfer.

- `wavefront/mod.rs` registers the new `departure` module.
- `motion.rs::Planned::certify_links` calls `departure::connect` once, before handling each transfer. On success it advances the source cursor and records the received time, retrace certificates and receipt. The existing scheduled cut certificate exposes its peak and leaves its original boolean wrapper in place. The file also exposes the existing pose and lift constructors.
- `eval/travel_stock.rs` exposes a nominal-radius query over the same section mask for exact retrace. The normal travel query still includes inflation.
- `wavefront/departure.rs` owns the rule and its per-connection receipts.

## Gates

### Coupon variants

Each pair is the replay of e0541658 and the candidate. Residue is the R/64 reachable area. Non-cutting time is the isolated section estimate. All 40 standard variants use the unposted section planner and have identical paths and tags. The scheduled departure rule runs when a chronological stock model is available.

#### d-off-centre-rectangle

| Variant | Residue mm² | Nonzero motion checks | Est. non-cutting s | Lifts | Plan s | Prior coverage gate |
| --- | --- | --- | --- | --- | --- | --- |
| base | 1.230 → 1.230 | 0 → 0 | 27.639 → 27.639 | 92 → 92 | 2.094 → 3.262 | pass → pass |
| rotate | 1.230 → 1.230 | 0 → 0 | 27.639 → 27.639 | 92 → 92 | 2.100 → 3.322 | pass → pass |
| shift | 1.230 → 1.230 | 0 → 0 | 27.639 → 27.639 | 92 → 92 | 2.092 → 3.386 | pass → pass |
| mirror | 1.230 → 1.230 | 0 → 0 | 27.738 → 27.738 | 94 → 94 | 2.131 → 3.486 | pass → pass |
| double | 4.922 → 4.922 | 0 → 0 | 41.401 → 41.401 | 92 → 92 | 2.100 → 3.337 | pass → pass |
| wall-plus | 1.266 → 1.266 | 0 → 0 | 27.354 → 27.354 | 92 → 92 | 2.111 → 3.306 | pass → pass |
| wall-minus | 1.863 → 1.863 | 0 → 0 | 30.270 → 30.270 | 99 → 99 | 2.726 → 4.363 | pass → pass |
| dump | 1.556 → 1.556 | 0 → 0 | 26.950 → 26.950 | 91 → 91 | 2.048 → 3.133 | pass → pass |

#### e-one-boss

| Variant | Residue mm² | Nonzero motion checks | Est. non-cutting s | Lifts | Plan s | Prior coverage gate |
| --- | --- | --- | --- | --- | --- | --- |
| base | 93.568 → 93.568 | 0 → 0 | 74.895 → 74.895 | 295 → 295 | 63.059 → 74.140 | pass → pass |
| rotate | 93.568 → 93.568 | 0 → 0 | 74.895 → 74.895 | 295 → 295 | 62.348 → 73.468 | pass → pass |
| shift | 93.568 → 93.568 | 0 → 0 | 74.895 → 74.895 | 295 → 295 | 62.607 → 73.922 | pass → pass |
| mirror | 139.210 → 139.210 | 0 → 0 | 74.122 → 74.122 | 300 → 300 | 111.705 → 111.158 | fail → fail |
| double | 374.273 → 374.273 | 0 → 0 | 111.187 → 111.187 | 295 → 295 | 62.701 → 73.421 | pass → pass |
| wall-plus | 133.146 → 133.146 | 0 → 0 | 76.291 → 76.291 | 304 → 304 | 111.604 → 110.153 | fail → fail |
| wall-minus | 159.073 → 159.073 | 0 → 0 | 60.681 → 60.681 | 210 → 210 | 15.292 → 20.102 | pass → pass |
| dump | 138.278 → 138.278 | 0 → 0 | 59.108 → 59.108 | 222 → 222 | 12.294 → 16.344 | pass → pass |

#### o-boss-bridge

| Variant | Residue mm² | Nonzero motion checks | Est. non-cutting s | Lifts | Plan s | Prior coverage gate |
| --- | --- | --- | --- | --- | --- | --- |
| base | 154.644 → 154.644 | 0 → 0 | 71.001 → 71.001 | 287 → 287 | 98.368 → 93.301 | pass → pass |
| rotate | 154.644 → 154.644 | 0 → 0 | 71.001 → 71.001 | 287 → 287 | 97.818 → 91.757 | pass → pass |
| shift | 154.644 → 154.644 | 0 → 0 | 71.001 → 71.001 | 287 → 287 | 79.491 → 64.281 | pass → pass |
| mirror | 156.489 → 156.489 | 0 → 0 | 70.969 → 70.969 | 285 → 285 | 81.080 → 65.640 | fail → fail |
| double | 618.574 → 618.574 | 0 → 0 | 104.521 → 104.521 | 287 → 287 | 79.307 → 63.845 | pass → pass |
| wall-plus | 161.306 → 161.306 | 0 → 0 | 70.262 → 70.262 | 286 → 286 | 80.056 → 64.504 | pass → pass |
| wall-minus | 194.142 → 194.142 | 0 → 0 | 66.798 → 66.798 | 275 → 275 | 58.748 → 55.557 | fail → fail |
| dump | 153.378 → 153.378 | 0 → 0 | 72.036 → 72.036 | 284 → 284 | 50.574 → 47.152 | fail → fail |

#### r-boss-wall-corner

| Variant | Residue mm² | Nonzero motion checks | Est. non-cutting s | Lifts | Plan s | Prior coverage gate |
| --- | --- | --- | --- | --- | --- | --- |
| base | 53.991 → 53.991 | 0 → 0 | 26.646 → 26.646 | 106 → 106 | 26.704 → 22.373 | pass → pass |
| rotate | 53.991 → 53.991 | 0 → 0 | 26.646 → 26.646 | 106 → 106 | 26.385 → 22.366 | pass → pass |
| shift | 53.991 → 53.991 | 0 → 0 | 26.646 → 26.646 | 106 → 106 | 26.572 → 22.433 | pass → pass |
| mirror | 57.621 → 57.621 | 0 → 0 | 22.041 → 22.041 | 83 → 83 | 10.146 → 9.366 | pass → pass |
| double | 215.965 → 215.965 | 0 → 0 | 39.302 → 39.302 | 106 → 106 | 26.565 → 22.230 | pass → pass |
| wall-plus | 47.065 → 47.065 | 0 → 0 | 33.284 → 33.284 | 144 → 144 | 46.730 → 41.473 | pass → pass |
| wall-minus | 48.059 → 48.059 | 0 → 0 | 28.709 → 28.709 | 119 → 119 | 33.359 → 28.504 | pass → pass |
| dump | 48.709 → 48.709 | 0 → 0 | 34.373 → 34.373 | 147 → 147 | 46.842 → 41.597 | pass → pass |

#### f-two-bosses

| Variant | Residue mm² | Nonzero motion checks | Est. non-cutting s | Lifts | Plan s | Prior coverage gate |
| --- | --- | --- | --- | --- | --- | --- |
| base | 25.866 → 25.866 | 0 → 0 | 48.581 → 48.581 | 168 → 168 | 8.562 → 11.945 | pass → pass |
| rotate | 25.866 → 25.866 | 0 → 0 | 48.581 → 48.581 | 168 → 168 | 8.496 → 11.759 | pass → pass |
| shift | 25.866 → 25.866 | 0 → 0 | 48.581 → 48.581 | 168 → 168 | 8.334 → 11.797 | pass → pass |
| mirror | 27.396 → 27.396 | 0 → 0 | 48.438 → 48.438 | 166 → 166 | 8.746 → 12.039 | pass → pass |
| double | 103.465 → 103.465 | 0 → 0 | 72.659 → 72.659 | 168 → 168 | 8.529 → 11.669 | pass → pass |
| wall-plus | 26.596 → 26.596 | 0 → 0 | 47.957 → 47.957 | 167 → 167 | 9.468 → 12.757 | pass → pass |
| wall-minus | 33.170 → 33.170 | 0 → 0 | 48.269 → 48.269 | 172 → 172 | 10.140 → 13.133 | pass → pass |
| dump | 29.461 → 29.461 | 0 → 0 | 45.737 → 45.737 | 164 → 164 | 7.748 → 10.557 | pass → pass |

| Coupon | Motion pass | Prior coverage pass | Identical paths | Residue held |
| --- | --- | --- | --- | --- |
| d-off-centre-rectangle | 8/8 → 8/8 | 8/8 → 8/8 | 8/8 | 8/8 |
| e-one-boss | 8/8 → 8/8 | 6/8 → 6/8 | 8/8 | 8/8 |
| o-boss-bridge | 8/8 → 8/8 | 5/8 → 5/8 | 8/8 | 8/8 |
| r-boss-wall-corner | 8/8 → 8/8 | 8/8 → 8/8 | 8/8 | 8/8 |
| f-two-bosses | 8/8 → 8/8 | 8/8 → 8/8 | 8/8 | 8/8 |

### Whole schedules

The cached production camcheck SHA-256 is `c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3`. The six posted checks are engaged-link value, wrong-direction value, rapid collisions, entry violations, omitted cuts and omitted entries. Fed air is the length-weighted independent section evaluator value. Lifts are the committed scheduled linker records.

| Sample | Lifts | Posted non-cutting s | Kernel s | Fed air | Residue mm² | Plan s | Six production checks | Camcheck exit |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 138 → 114 | 141.264 → 136.403 | 622.617 | 9.349% → 14.286% | 26.314 → 26.314 | 38.450 → 42.949 | 0/0/0/0/0/0 → 0/0/0/0/0/0 | 0 → 0 |
| Mold | 385 → 246 | 260.159 → 243.729 | 542.651 | 33.339% → 39.051% | 781.102 → 781.093 | 48.614 → 74.688 | 0/0/0/0/0/0 → 0/0/0/0/0/0 | 0 → 0 |
| Manifold | 1723 → 1115 | 986.873 → 794.051 | 844.841 | 24.527% → 35.323% | 1031.616 → 1031.616 | 210.746 → 225.082 | 0/0/0/0/0/0 → 0/0/0/0/0/0 | 101 → 0 |

| Sample | New stay-down links | Blocked end roll-off | Blocked end retrace | Blocked start approach | Roll-off mm | Retrace mm | Retrace / fed length | Approach mm | Independent lifts | Plan process s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 28 | 26 | 2 | 22 | 48.556 | 4.687 | 0.030% | 25.844 | 129 → 105 | 55.364 → 60.552 |
| Mold | 139 | 108 | 22 | 121 | 144.101 | 18.231 | 0.061% | 140.968 | 368 → 229 | 77.664 → 127.465 |
| Manifold | 612 | 111 | 481 | 597 | 511.402 | 895.634 | 3.682% | 567.006 | 1709 → 1101 | 278.833 → 299.907 |

### Blocked ends and starts

Tagged floor endpoints are replayed chronologically. A tagged start is measured before its first original pass chord, after any preceding cut approach. The approach count is measured at the proposed landing before that approach. A tagged end is measured after its last original pass chord, before any departure. Immediate lifts include same-level climbs, inter-level transfers and the terminal park. Roll-off and retrace columns count all committed transfers from blocked ends. Some connector endpoints fall outside pass tags.

| Sample | Blocked ends / tagged ends | New roll-off only | New retrace only | New retrace then roll-off | Blocked tagged ends with immediate lift | Blocked starts / tagged starts | Blocked landing with certified cut approach |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 171/172 → 171/172 | 26 | 1 | 1 | 111 → 87 | 161/172 → 158/172 | 22 |
| Mold | 431/445 → 431/445 | 108 | 13 | 9 | 340 → 209 | 419/445 → 416/445 | 121 |
| Manifold | 1740/1761 → 1744/1765 | 111 | 91 | 390 | 1696 → 1108 | 1692/1761 → 1695/1765 | 597 |

Reported blocked-end counts preserve the original pass endpoint, even when the added roll-off or exact retrace gives the router a clear source. The strict test still sees an overlap at that earlier station. [Chronological endpoint receipts](/private/tmp/s5-run30/pass-end-audit)

### Posted cycle accounting

The posted total includes cutting, fed links, rapids, entry and other motion. This shows the cost of the additional cut chords separately from the non-cutting change.

| Sample | Posted cutting s | Posted total s |
| --- | ---: | ---: |
| Bracket | 832.810 → 837.269 | 974.073 → 973.672 |
| Mold | 1810.326 → 1828.530 | 2155.267 → 2157.041 |
| Manifold | 1285.999 → 1355.446 | 2416.298 → 2292.923 |

### Gate outcome

All six production motion checks are zero on all three schedules. The posted Manifold result is 50.790 s below the kernel and 192.822 s below e0541658. The full posted Manifold cycle falls by 123.374 s, including the new approach and roll-off cuts. Mold's full posted cycle rises by 1.774 s despite the reduction in non-cutting time. Bracket and Manifold reachable residue are unchanged at every level. Mold L3 clears one additional R/64 cell.

The independent fed-air share exceeds 5% on all three baselines and rises on all three candidates. Exact retrace accounts for 0.030%, 0.061% and 3.682% of measured fed length on Bracket, Mold and Manifold. The additional floor links account for a larger air burden than retrace alone. This run meets the Manifold posted-time target and leaves the whole-schedule fed-air gate unmet.

The first new independent planar link witness on every affected level is an exact retrace flagged by the inflated section check. Manifold's independent replay also records 2.284 mm of new wrong-side engagement and 0.147 mm of additional above-normal unrecorded load. Its first witness on each affected level is on a cut chord already present in e0541658, after the preceding transfer stock changed. Cached production replay reports zero wrong-direction or engaged-link length. [Independent witness matches](/private/tmp/s5-run30/independent-witnesses.log)

The same single-threaded settings and cached production replay were used for both builds. Independent jobs ran concurrently. Plan seconds sum the planner's reported per-level wall times. The focused wavefront suite passed three tests and left its frozen-dump test ignored. [Run receipts](/private/tmp/s5-run30)

The machinist views show floor cuts, new stays down, certified cut ends and approaches, lift origins and reachable residue on the same axes before and after. [Manifold L2](manifold-l2-before-after.png) · [Manifold L7](manifold-l7-before-after.png)

The literal check found zero fixture dimensions, sample names, hard-coded level labels or patch and end-pose coordinates in the added source. Production files pass the source-diff check against the cached camcheck's verified baseline. [Literal grep](/private/tmp/s5-run30/literal-grep.log)

#### Bracket by level

| Level | Kernel residue mm² | Reachable residue mm² | Linker lifts | Plan s | Changes in independent checks |
| --- | --- | --- | --- | --- | --- |
| 0 | 17.262 | 8.771 → 8.771 | 37 → 35 | 13.508 → 15.041 | — |
| 1 | 14.959 | 8.771 → 8.771 | 36 → 32 | 6.673 → 7.729 | — |
| 2 | 13.975 | 8.771 → 8.771 | 25 → 18 | 2.412 → 3.678 | uncleared_link_chords 0 → 3 |
| 3 | 0.000 | 0.000 → 0.000 | 14 → 10 | 1.006 → 1.041 | — |
| 4 | 0.000 | 0.000 → 0.000 | 13 → 10 | 1.025 → 1.247 | — |
| 5 | 0.000 | 0.000 → 0.000 | 12 → 8 | 13.663 → 14.038 | — |
| 6 | 0.000 | 0.000 → 0.000 | 1 → 1 | 0.164 → 0.175 | — |

#### Mold by level

| Level | Kernel residue mm² | Reachable residue mm² | Linker lifts | Plan s | Changes in independent checks |
| --- | --- | --- | --- | --- | --- |
| 0 | 0.000 | 10.195 → 10.195 | 7 → 7 | 0.093 → 0.098 | — |
| 1 | 0.000 | 9.088 → 9.088 | 11 → 11 | 0.133 → 0.154 | — |
| 2 | 0.000 | 0.000 → 0.000 | 1 → 1 | 0.038 → 0.038 | — |
| 3 | 47.294 | 100.037 → 100.028 | 62 → 41 | 7.671 → 9.766 | uncleared_link_chords 0 → 5 |
| 4 | 0.000 | 66.823 → 66.823 | 5 → 5 | 0.056 → 0.104 | — |
| 5 | 0.000 | 13.482 → 13.482 | 6 → 4 | 0.051 → 0.073 | uncleared_link_chords 0 → 2 |
| 6 | 0.000 | 0.000 → 0.000 | 36 → 32 | 8.987 → 12.345 | — |
| 7 | 0.000 | 12.639 → 12.639 | 1 → 1 | 0.024 → 0.025 | — |
| 8 | 0.000 | 0.000 → 0.000 | 1 → 1 | 0.040 → 0.039 | — |
| 9 | 0.009 | 0.000 → 0.000 | 1 → 1 | 0.024 → 0.023 | — |
| 10 | 0.009 | 2.707 → 2.707 | 1 → 1 | 0.017 → 0.017 | — |
| 11 | 170.886 | 344.962 → 344.962 | 124 → 55 | 19.163 → 28.992 | uncleared_link_chords 0 → 10 |
| 12 | 122.625 | 209.153 → 209.153 | 107 → 71 | 11.716 → 21.246 | uncleared_link_chords 0 → 5 |
| 13 | 5.335 | 7.436 → 7.436 | 5 → 5 | 0.147 → 0.547 | — |
| 14 | 3.322 | 3.788 → 3.788 | 4 → 4 | 0.042 → 0.440 | — |
| 15 | 0.791 | 0.791 → 0.791 | 4 → 4 | 0.026 → 0.380 | — |
| 16 | 0.000 | 0.000 → 0.000 | 0 → 0 | 0.009 → 0.008 | — |
| 17 | 0.000 | 0.000 → 0.000 | 9 → 2 | 0.377 → 0.393 | — |

#### Manifold by level

| Level | Kernel residue mm² | Reachable residue mm² | Linker lifts | Plan s | Changes in independent checks |
| --- | --- | --- | --- | --- | --- |
| 0 | 40.289 | 47.039 → 47.039 | 129 → 106 | 4.143 → 4.863 | uncleared_link_chords 0 → 4 |
| 1 | 2.549 | 0.000 → 0.000 | 115 → 89 | 3.734 → 4.496 | uncleared_link_chords 0 → 9 |
| 2 | 184.535 | 224.578 → 224.578 | 288 → 225 | 46.970 → 49.004 | uncleared_link_chords 0 → 96, non_climb_mm 0 → 0.6422 |
| 3 | 190.696 | 231.750 → 231.750 | 280 → 188 | 49.127 → 50.750 | uncleared_link_chords 0 → 210, non_climb_mm 0 → 0.706599 |
| 4 | 22.931 | 26.367 → 26.367 | 9 → 6 | 0.073 → 0.121 | uncleared_link_chords 0 → 5 |
| 5 | 154.793 | 169.541 → 169.541 | 288 → 162 | 34.176 → 36.755 | uncleared_link_chords 0 → 468, non_climb_mm 0 → 0.310175, over_normal_unrecorded_mm 0 → 0.0490764 |
| 6 | 188.288 | 168.390 → 168.390 | 282 → 156 | 34.801 → 37.491 | uncleared_link_chords 0 → 471, non_climb_mm 0 → 0.31971, over_normal_unrecorded_mm 0 → 0.0489389 |
| 7 | 170.367 | 163.775 → 163.775 | 289 → 169 | 37.163 → 40.901 | uncleared_link_chords 0 → 529, non_climb_mm 0 → 0.305259, over_normal_unrecorded_mm 0 → 0.0489389 |
| 8 | 0.000 | 0.044 → 0.044 | 10 → 4 | 0.119 → 0.164 | — |
| 9 | 0.000 | 0.044 → 0.044 | 11 → 4 | 0.147 → 0.186 | — |
| 10 | 0.000 | 0.044 → 0.044 | 11 → 3 | 0.144 → 0.175 | — |
| 11 | 0.000 | 0.044 → 0.044 | 11 → 3 | 0.149 → 0.175 | — |

## Kernel stroke starts vs our cleared region

The three fixed run 27 patch footprints supply the contributing stroke IDs. Stroke ranges and lengths match the run 28c per-stroke CSV. The B+A floor paths were replayed against the incoming section at R/64 and reproduced the final reachable residue cell for cell. A centre is inside where the B+A sweeps cleared its stock cell. The boundary band extends one cell width on either side of the cleared-cell edges. Percentages weight each start by its full contributing stroke length. [Raw measurements](/private/tmp/s5-run30/kernel-starts/measurements.csv)

### Centre position in the cleared section

| Patch | Strokes | Stroke mm | Inside, count / mm / share | Within one cell, count / mm / share | Uncleared, count / mm / share |
| --- | --- | --- | --- | --- | --- |
| Manifold L2 patch 1 | 43 | 57.597 | 43 / 57.597 / 100.0% | 0 / 0.000 / 0.0% | 0 / 0.000 / 0.0% |
| Manifold L2 patch 2 | 47 | 59.799 | 47 / 59.799 / 100.0% | 0 / 0.000 / 0.0% | 0 / 0.000 / 0.0% |
| Mold L11 patch 1 | 90 | 127.041 | 90 / 127.041 / 100.0% | 0 / 0.000 / 0.0% | 0 / 0.000 / 0.0% |

### Nominal cutter-centre clearance

The second view compares the nominal cutter radius to the nearest remaining removable-stock cell square. It uses the same one-cell band around zero clearance. The section-plane measurement describes the cutter footprint at the centre.

| Patch | Strokes | Stroke mm | Inside, count / mm / share | Within one cell, count / mm / share | Uncleared, count / mm / share |
| --- | --- | --- | --- | --- | --- |
| Manifold L2 patch 1 | 43 | 57.597 | 19 / 38.503 / 66.8% | 5 / 5.743 / 10.0% | 19 / 13.352 / 23.2% |
| Manifold L2 patch 2 | 47 | 59.799 | 24 / 43.309 / 72.4% | 7 / 4.774 / 8.0% | 16 / 11.716 / 19.6% |
| Mold L11 patch 1 | 90 | 127.041 | 4 / 3.351 / 2.6% | 8 / 11.005 / 8.7% | 78 / 112.684 / 88.7% |

### Kernel moves after the selected strokes

Each outgoing chain runs from the selected stroke end to the start of the next cut stroke in the frozen chronology. Retrace length counts the contiguous fed floor prefix that traverses the originating stroke in reverse, including a collinear partial chord. Mixed chains retrace first and then travel along a different segment. Links between two selected strokes are counted once. If the next stroke serves other material, only the immediate outgoing chain is included. Link lengths are 3D path lengths in mm.

| Patch | Outgoing chains | Next stroke in patch | Retrace only | Mixed | Travel only | Retrace mm | Other travel mm | Total mm | Chains above floor |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Manifold L2 patch 1 | 43 | 37 | 21 | 0 | 22 | 2.608 | 119.156 | 121.765 | 3 |
| Manifold L2 patch 2 | 47 | 40 | 27 | 0 | 20 | 2.531 | 82.406 | 84.937 | 1 |
| Mold L11 patch 1 | 90 | 87 | 49 | 5 | 36 | 11.585 | 200.761 | 212.347 | 5 |

The subset below keeps only consecutive kernel strokes that both contributed to the same patch.

| Patch | Chains | Retrace only | Mixed | Travel only | Retrace mm | Other travel mm |
| --- | --- | --- | --- | --- | --- | --- |
| Manifold L2 patch 1 | 37 | 21 | 0 | 16 | 2.608 | 56.669 |
| Manifold L2 patch 2 | 40 | 26 | 0 | 14 | 2.496 | 24.089 |
| Mold L11 patch 1 | 87 | 47 | 5 | 35 | 11.245 | 175.490 |
