# S5 run 28 closed regions

The baseline is `09d1fdeb`, the run 27 stay-down-first and chronological axial build. The Mold wall-start class (ii) provenance is recorded in the [run 27 report](../run27-mac/closed.md#mold-wall-start-class-ii-provenance).

## B+A differential recount

The scalar planner is at `09d1fdeb`. This repeats the signed R/64 comparison against the same frozen kernel sweeps as run 27. Chronological replay of both schedules agrees with the receipts on every signed-difference cell across 30 levels. Scratch gap tracing reproduces the serialized paths, gaps, annotations and link dispositions for 12/12 Manifold and 18/18 Mold levels. Areas below use matched planner gap footprints.

| Recorded reason group | Manifold mm², before → B+A | Mold mm², before → B+A |
| --- | --- | --- |
| Cleared approach | 0.000 → 0.000 | 255.551 → 253.160 |
| Engagement limits | 202.421 → 109.178 | 48.103 → 48.103 |
| Climb or side engagement | 49.570 → 63.053 | 31.298 → 31.271 |
| Wall clearance or minimum removal | 0.000 → 0.000 | 56.188 → 56.698 |
| No legal contour | 3.296 → 3.296 | 34.796 → 34.796 |
| never attempted (no recorded local stop) | 7.110 → 7.638 | 23.361 → 4.447 |
| Planning raster resolution | 0.053 → 0.018 | 2.241 → 2.048 |
| Scheduled arrival | 0.026 → 0.000 | 0.325 → 0.325 |
| Planner reachability | 0.000 → 0.009 | 0.000 → 0.000 |
| pocket wall finishing reached its iteration limit | 0.000 → 2.953 | 0.000 → 0.000 |
| wall vertex had no certified climb approach from cleared stock | 0.000 → 1.793 | 0.000 → 0.000 |

| Sample | Kernel cleared, wavefront left mm² | Wavefront cleared, kernel left mm² | Net gap mm² |
| --- | --- | --- | --- |
| Manifold | 262.477 → 187.937 | 85.518 → 110.769 | 176.959 → 77.168 |
| Mold | 451.863 → 430.849 | 0.018 → 0.018 | 451.846 → 430.831 |

The Mold cleared-approach row includes four different planner labels. Its largest two are still the open-front approach and whole-lap preparation.

| Mold exact stop label | Before → B+A mm² |
| --- | --- |
| front has no certified approach from cleared stock | 185.309 → 183.305 |
| closed front has no certified full lap with cleared leads | 67.157 → 66.823 |
| wedge wall run has no cleared start on its climb side | 2.101 → 2.101 |
| no certified pocket front from the live bank | 0.984 → 0.932 |

The open-front label is raised by `passes::prepare_open`. Its tangent and roll-off preparation use `Planner::pocket_link_clear`, which checks centre legality and the inflated capsule in the local 2D material raster. The scheduled stay-down and axial checks in `arrival::check` run after a candidate exists. B+A can change the prefix stock indirectly, but this specific approach failure occurs earlier. L11 still accounts for 140.449 mm² of the open-front label (142.453 mm² before) and L12 retains 42.855 mm². Mold L4 has no `closed::next` owned visits, so its full-lap label belongs to the later `passes.rs` call site.

### Arrival refusal classes

Each entry is before → B+A. All final Mold and Manifold refusals have a chronological blockage witness. Fed contact is zero throughout. The table counts repeated trials, including retries with changed stock.

| Sample | Guard | Fed contact | Z mismatch | Blocked endpoint | Proof limit | Other | Total |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Manifold | posted pass | 0 → 0 | 159 → 153 | 103 → 137 | 7333 → 0 | 0 → 0 | 7595 → 290 |
| Manifold | wall run | 0 → 0 | 71 → 90 | 0 → 0 | 1775 → 0 | 0 → 0 | 1846 → 90 |
| Manifold | wall transfer | 0 → 0 | 0 → 0 | 0 → 2 | 3 → 0 | 0 → 0 | 3 → 2 |
| Mold | posted pass | 0 → 0 | 3 → 13 | 162 → 210 | 505 → 0 | 0 → 0 | 670 → 223 |
| Mold | wall run | 0 → 0 | 242 → 251 | 0 → 0 | 87 → 0 | 0 → 0 | 329 → 251 |
| Mold | wall transfer | 0 → 0 | 0 → 0 | 0 → 71 | 37 → 0 | 0 → 0 | 37 → 71 |

The Mold open-front approach area dropped 2.004 mm² while its posted-pass proof-limit count dropped by 505. The 37 previous zero-nominal-intrusion wall transfer keys recur among 71 blocked axial targets after B+A. These tests concern the destination column after a fed-clearance denial.

### Fixed evaluation windows

These windows retain the cells of the original run 27 patches. Counts and engagement use chronological strokes that actually remove a cell in the selected window. The remaining area includes smaller disconnected fragments inside that fixed mask.

| Fixed window | Before residue mm² | B+A residue mm² | Kernel / B+A contributing passes | Kernel p50 / p95 / max | B+A p50 / p95 / max |
| --- | --- | --- | --- | --- | --- |
| Manifold L2 (46.574, 23.036) | 26.183 | 14.001 | 43 / 12 | 26.5° / 44.5° / 49.5° | 24.5° / 48.5° / 54.0° |
| Manifold L2 (45.603, 50.909) | 21.533 | 11.206 | 47 / 29 | 28.0° / 46.5° / 50.0° | 33.5° / 52.5° / 55.0° |
| Mold L11 (51.044, 32.563) | 83.259 | 83.259 | 90 / 0 | 29.0° / 45.5° / 50.0° | — |
| Mold L11 (50.488, 50.052) | 59.133 | 57.155 | 71 / 4 | 30.0° / 46.5° / 48.0° | 20.5° / 53.0° / 56.5° |

The earlier Mold wall-start section/3D mismatch analysis remains in [run 27](../run27-mac/closed.md#mold-wall-start-class-ii-provenance).

## Split window API

```rust
pub(super) fn split<C: Certifier>(
    contour: &Contour,
    window: Range<usize>,
    advance: f64,
    limits: &Limits,
    certifier: &mut C,
)
```

`window` selects directed chord indices. A closed contour's full range includes the implicit closing chord. `Certifier` starts a tentative run, adds one checked chord at a time, commits certified prefixes to live stock, rebuilds a lower scalar contour only within a failed window, and records terminal gaps. It owns travel and load checks, stock state and motion emission. Failed chord attempts preserve an emittable prefix. Failed emission preserves live stock. The splitter retains short spans for refinement and applies the existing 1.25× allowance only at the termination limits. The closed adapter applies the shared 1% finishing budget.

`closed::next` is the first caller. It tries the partition at the leading scalar advance and keeps the existing certified continuation as recovery when the splitter cannot commit. The existing `passes.rs` caller still owns Mold L4 and the main L11 open-front approach stop. Both open and closed contour shapes use the same split function. The closed adapter uses tangent roll-ins and roll-outs at half the tool radius, with nearby radius retries under the same chord certificate. It certifies the stay-down join in chronological stock when posted stock is available. A trailing retract is restored unless a certified floor route replaces it. Shorter prefixes are checked against both the normal arc certificate and independent crossing geometry.

## Development gates

The first 90° half-radius candidate emitted no runs in the 40 coupon replays. Its wider-arc successor emitted Manifold strokes on L0 and L1, but did not reach either L2 bridge window. A matched trace located two blockers before the L2 sample trial. The split trial had been applying the global committed-cut crossing guard where the existing closed path scopes crossing checks to its own pass family. Every e/o transition that reached route search started after a retract. The trace found no search-budget exhaustion in those cases. Under this conservative candidate, Manifold residue held at 1,031.616 mm². Posted non-cutting rose from 986.873 to 988.923 s, and tiny moves rose from 1,682 to 1,691. [Diagnostic trace](/private/tmp/s5-run28/split-rejections.md)

The next candidate scoped crossings to the closed family and considered replacing the previous provisional retract through a certified stay-down route. It produced split runs on the e and o wall-minus coupons. Posted-section tagging exposed three e and six o same-family crossings. The e crossings were all on the roll-out after a chord had been treated as clear by the trial and then emitted as Cut after stricter travel replay. The tested strict departure checks reject prior-family crossings before the arc commits and recheck the final motion classification. No climb, protected-stock, or engagement rule was relaxed.

## Coupon gates

Each metric pair is B+A → the guarded split build (v4). The coverage column compares reachable residue with the corresponding frozen kernel limit. The d variants use the existing rectangle coverage threshold and twin invariance check. Motion columns use independent tagged replay. Non-cutting for isolated coupons is estimated from fed links and rapid moves.

### e-one-boss

| Variant | Residue mm² | Limit mm² | Tiny moves | Est. non-cutting s | Plan s | Split motion gates | Coverage |
| --- | --- | --- | --- | --- | --- | --- | --- |
| base | 93.568 → 93.568 | 116.587 | 301 → 301 | 74.895 → 74.895 | 32.143 → 60.439 | zero | pass → pass |
| rotate | 93.568 → 93.568 | 124.708 | 301 → 301 | 74.895 → 74.895 | 32.179 → 60.104 | zero | pass → pass |
| shift | 93.568 → 93.568 | 94.808 | 301 → 301 | 74.895 → 74.895 | 32.170 → 60.171 | zero | pass → pass |
| mirror | 139.210 → 139.210 | 117.255 | 302 → 302 | 74.122 → 74.122 | 55.107 → 101.717 | zero | fail → fail |
| double | 374.273 → 374.273 | 491.168 | 301 → 301 | 111.187 → 111.187 | 32.279 → 60.116 | zero | pass → pass |
| wall-plus | 133.146 → 133.146 | 104.880 | 309 → 309 | 76.291 → 76.291 | 54.999 → 101.823 | zero | fail → fail |
| wall-minus | 159.073 → 164.145 | 775.969 | 205 → 202 | 60.681 → 60.299 | 10.261 → 20.457 | zero | pass → pass |
| dump | 138.278 → 138.278 | 845.991 | 216 → 216 | 59.108 → 59.108 | 8.282 → 15.519 | zero | pass → pass |

### o-boss-bridge

| Variant | Residue mm² | Limit mm² | Tiny moves | Est. non-cutting s | Plan s | Split motion gates | Coverage |
| --- | --- | --- | --- | --- | --- | --- | --- |
| base | 154.644 → 154.644 | 170.631 | 286 → 286 | 71.001 → 71.001 | 46.964 → 86.372 | zero | pass → pass |
| rotate | 154.644 → 154.644 | 180.633 | 286 → 286 | 71.001 → 71.001 | 47.045 → 86.800 | zero | pass → pass |
| shift | 154.644 → 154.644 | 178.506 | 286 → 286 | 71.001 → 71.001 | 47.353 → 80.827 | zero | pass → pass |
| mirror | 156.489 → 156.489 | 144.483 | 284 → 284 | 70.969 → 70.969 | 49.642 → 82.755 | zero | fail → fail |
| double | 618.574 → 618.574 | 697.148 | 286 → 286 | 104.521 → 104.521 | 50.409 → 80.858 | zero | pass → pass |
| wall-plus | 161.306 → 161.306 | 180.633 | 285 → 285 | 70.262 → 70.262 | 51.582 → 82.466 | zero | pass → pass |
| wall-minus | 194.142 → 198.237 | 170.692 | 274 → 280 | 66.798 → 67.999 | 58.909 → 72.159 | zero | fail → fail |
| dump | 153.378 → 153.378 | 149.695 | 283 → 283 | 72.036 → 72.036 | 50.350 → 62.351 | zero | fail → fail |

### d-off-centre-rectangle

| Variant | Residue mm² | Limit mm² | Tiny moves | Est. non-cutting s | Plan s | Split motion gates | Coverage |
| --- | --- | --- | --- | --- | --- | --- | --- |
| base | 1.230 → 1.230 | 6.553 | 82 → 80 | 27.639 → 27.403 | 2.022 → 3.502 | zero | pass → pass |
| rotate | 1.230 → 1.230 | 6.553 | 82 → 80 | 27.639 → 27.403 | 2.020 → 3.601 | zero | pass → pass |
| shift | 1.230 → 1.230 | 6.553 | 82 → 80 | 27.639 → 27.403 | 2.022 → 3.544 | zero | pass → pass |
| mirror | 1.230 → 1.230 | 6.553 | 84 → 84 | 27.738 → 27.738 | 2.074 → 3.896 | zero | pass → pass |
| double | 4.922 → 4.922 | 26.214 | 82 → 80 | 41.401 → 41.274 | 2.025 → 3.458 | zero | pass → pass |
| wall-plus | 1.266 → 1.266 | 6.553 | 83 → 81 | 27.354 → 27.207 | 2.038 → 3.587 | zero | pass → pass |
| wall-minus | 1.863 → 1.863 | 6.553 | 89 → 90 | 30.270 → 29.515 | 2.634 → 4.791 | zero | pass → pass |
| dump | 1.556 → 1.556 | 6.553 | 83 → 81 | 26.950 → 26.803 | 1.974 → 3.551 | zero | pass → pass |

### f-two-bosses

| Variant | Residue mm² | Limit mm² | Tiny moves | Est. non-cutting s | Plan s | Split motion gates | Coverage |
| --- | --- | --- | --- | --- | --- | --- | --- |
| base | 25.866 → 25.866 | 43.945 | 167 → 168 | 48.581 → 48.696 | 8.336 → 10.394 | zero | pass → pass |
| rotate | 25.866 → 25.866 | 46.397 | 167 → 168 | 48.581 → 48.696 | 8.347 → 10.400 | zero | pass → pass |
| shift | 25.866 → 25.866 | 46.301 | 167 → 168 | 48.581 → 48.696 | 8.348 → 10.363 | zero | pass → pass |
| mirror | 27.396 → 27.396 | 52.330 | 165 → 166 | 48.438 → 48.553 | 8.465 → 10.527 | zero | pass → pass |
| double | 103.465 → 103.465 | 215.262 | 167 → 168 | 72.659 → 72.948 | 8.324 → 10.493 | zero | pass → pass |
| wall-plus | 26.596 → 26.596 | 43.444 | 166 → 167 | 47.957 → 48.201 | 8.912 → 11.092 | zero | pass → pass |
| wall-minus | 33.170 → 33.170 | 42.891 | 171 → 170 | 48.269 → 47.932 | 9.385 → 12.296 | zero | pass → pass |
| dump | 29.461 → 29.461 | 39.243 | 162 → 162 | 45.737 → 45.737 | 7.657 → 9.510 | zero | pass → pass |

### r-boss-wall-corner

| Variant | Residue mm² | Limit mm² | Tiny moves | Est. non-cutting s | Plan s | Split motion gates | Coverage |
| --- | --- | --- | --- | --- | --- | --- | --- |
| base | 53.991 → 53.991 | 54.870 | 106 → 106 | 26.646 → 26.646 | 21.177 → 20.721 | zero | pass → pass |
| rotate | 53.991 → 53.991 | 62.587 | 106 → 106 | 26.646 → 26.646 | 20.172 → 20.616 | zero | pass → pass |
| shift | 53.991 → 53.991 | 71.191 | 106 → 106 | 26.646 → 26.646 | 19.765 → 20.592 | zero | pass → pass |
| mirror | 57.621 → 57.621 | 87.003 | 83 → 83 | 22.041 → 22.041 | 6.828 → 8.291 | zero | pass → pass |
| double | 215.965 → 215.965 | 220.148 | 106 → 106 | 39.302 → 39.302 | 21.348 → 20.612 | zero | pass → pass |
| wall-plus | 47.065 → 47.065 | 75.568 | 144 → 144 | 33.284 → 33.284 | 42.447 → 39.679 | zero | pass → pass |
| wall-minus | 48.059 → 48.059 | 48.401 | 119 → 119 | 28.709 → 28.709 | 28.446 → 26.762 | zero | pass → pass |
| dump | 48.709 → 49.008 | 51.812 | 147 → 140 | 34.373 → 33.055 | 42.312 → 36.839 | zero | pass → pass |

| Coupon | B+A motion zero | Split motion zero | B+A coverage | Split coverage | Split paths and tags unchanged |
| --- | --- | --- | --- | --- | --- |
| e-one-boss | 8/8 | 8/8 | 6/8 | 6/8 | 7/8 |
| o-boss-bridge | 8/8 | 8/8 | 5/8 | 5/8 | 7/8 |
| d-off-centre-rectangle | 8/8 | 8/8 | 8/8 | 8/8 | 1/8 |
| f-two-bosses | 8/8 | 8/8 | 8/8 | 8/8 | 1/8 |
| r-boss-wall-corner | 8/8 | 8/8 | 8/8 | 8/8 | 7/8 |

The guarded build passed all 40 coupon motion gates. Five e/o variants exceed their frozen kernel residue limits in both builds. The e wall-minus and o wall-minus paths emit two split runs each and leave 5.072 and 4.095 mm² more stock respectively. Both remain in their original coverage-gate status. `split-coupons.DONE` records the zero motion gates.

## Manifold L2 prefix gate

The guarded build ran L0–L2 chronologically before the whole schedules. Both L2 patch masks, contributing passes, and engagement percentiles match the B+A rows above. There are zero committed split strokes on L2. Its total residue is 224.578 mm² against the kernel’s 184.535 mm². L2 retains the baseline independent over-normal measurement of 0.158493 mm, with the other independent checks unchanged. Recorded L2 planning rose from 42.270 to 51.201 s. Split strokes on L0 and L1 contributed to changes in the incoming schedule. L0 residue rose from 47.039 to 53.719 mm² and L1 remained zero. The L0 increase is one 6.680 mm² patch near (16.921, 19.492) mm. B+A removed it with one wall offset and six corner peels. The guarded build records an encompassing 7.198 mm² gap at the engagement allowance.

L2 had 11,310 roll-in starts. Across alternative arcs, the chord guard refused 11,908 crossings and 2,303 loads. Other refusals included 13,761 geometry limits, 13,198 stay-down route checks, 163 travel margin checks, 132 stock checks and five posted section chords. A single start can contribute several refusals as the planner tries alternate arcs. The recorded blockers are before a split run is emitted.

In a scratch ordering comparison, trying the splitter after all three legacy scalar candidates failed preserved the B+A wall-minus paths for e and o. Their residue stayed 159.073 and 194.142 mm², with zero split strokes and zero motion gates. The tested worktree build uses the leading-scalar split order. [Scratch ordering receipts](/private/tmp/s5-run28/roll-v5-report.md) · [L2 trace summary](/private/tmp/s5-run28/bench/v4-l2-diagnostics.md)

## Machinist views and fixed patch replay

The views show the frozen kernel, the B+A baseline and the guarded split build on identical bounds. The tables score chronological pass contributions within the original run 27 R/64 patch masks. [Manifold L2 bridge view](manifold-l2-before-after.png) · [Mold L11 pinch view](mold-l11-before-after.png)

### Manifold L2 target patches

| Patch centroid mm | Build | Remaining mm² | Contributing passes | p50 / p95 / max | Split window run counts |
| --- | --- | ---: | ---: | --- | --- |
| (46.574, 23.036) | Kernel | 0.000 | 43 | 26.5° / 44.5° / 49.5° | — |
| (46.574, 23.036) | B+A | 14.001 | 12 | 24.5° / 48.5° / 54.0° | — |
| (46.574, 23.036) | Split | 14.001 | 12 | 24.5° / 48.5° / 54.0° | — |
| (45.603, 50.909) | Kernel | 0.000 | 47 | 28.0° / 46.5° / 50.0° | — |
| (45.603, 50.909) | B+A | 11.206 | 29 | 33.5° / 52.5° / 55.0° | — |
| (45.603, 50.909) | Split | 11.206 | 29 | 33.5° / 52.5° / 55.0° | — |

Entire-level residue (kernel / B+A / split) 184.535 / 224.578 / 224.578 mm².

### Mold L11 target patches

| Patch centroid mm | Build | Remaining mm² | Contributing passes | p50 / p95 / max | Split window run counts |
| --- | --- | ---: | ---: | --- | --- |
| (51.044, 32.563) | Kernel | 0.000 | 90 | 29.0° / 45.5° / 50.0° | — |
| (51.044, 32.563) | B+A | 83.259 | 0 | — | — |
| (51.044, 32.563) | Split | 83.259 | 0 | — | — |
| (50.488, 50.052) | Kernel | 0.000 | 71 | 30.0° / 46.5° / 48.0° | — |
| (50.488, 50.052) | B+A | 57.155 | 4 | 20.5° / 53.0° / 56.5° | — |
| (50.488, 50.052) | Split | 57.155 | 4 | 20.5° / 53.0° / 56.5° | — |

Entire-level residue (kernel / B+A / split) 170.886 / 344.962 / 344.962 mm².

## Whole-schedule gates

Production camcheck supplies the posted non-cutting comparison. The independent lift count counts between-cut lift groups. Tiny moves are the evaluator’s short fed groups, with its existing R-relative threshold. Each planner ran on one Rayon thread. Independent processes may run concurrently.

| Sample | Build | Residue mm² | Passes | Tiny moves | Tiny mm | Lifts | Non-cutting s | Kernel non-cutting s | Level plan s | Plan process s | Levels unchanged |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| bracket | B+A | 26.314 | 142 | 85 | 372.741 | 129 | 141.264 | 622.617 | 35.710 | 51.312 | 7/7 |
| bracket | split | 26.314 | 142 | 85 | 372.741 | 129 | 141.264 | 622.617 | 35.663 | 51.011 | 7/7 |
| mold | B+A | 781.102 | 394 | 256 | 2306.011 | 368 | 260.159 | 542.651 | 45.348 | 71.388 | 18/18 |
| mold | split | 781.102 | 394 | 256 | 2306.011 | 368 | 260.159 | 542.651 | 44.000 | 70.003 | 18/18 |
| manifold | B+A | 1031.616 | 1718 | 1682 | 11435.008 | 1709 | 986.873 | 844.841 | 202.838 | 271.268 | 12/12 |
| manifold | split | 1038.401 | 1717 | 1690 | 11576.363 | 1705 | 984.321 | 844.841 | 269.023 | 362.718 | 7/12 |

Posted columns give engaged link mm, wrong-direction mm, rapid collisions, entry violations, omitted cuts and omitted entries. Independent columns give uncleared links, non-climb mm, protected chords and illegal centres.

| Sample | Build | Posted zero checks | Independent checks | Camcheck exit | Cut crossings | Non-cutting gate | Rapid within kernel | Independent gaps |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| bracket | B+A | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 | 0 | 39 | pass | yes | 0 |
| bracket | split | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 | 0 | 39 | pass | yes | 0 |
| mold | B+A | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 | 0 | 12249 | pass | yes | 0 |
| mold | split | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 | 0 | 12249 | pass | yes | 0 |
| manifold | B+A | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 | 101 | 56 | fail | no | 0 |
| manifold | split | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 | 101 | 56 | fail | no | 0 |

### Reachable residue by level

#### Bracket

| Level | Kernel mm² | B+A mm² | Split mm² | Tiny B+A → split | Plan s B+A → split |
| --- | --- | --- | --- | --- | --- |
| 0 | 17.262 | 8.771 | 8.771 | 22 → 22 | 13.402 → 13.277 |
| 1 | 14.959 | 8.771 | 8.771 | 25 → 25 | 5.966 → 5.937 |
| 2 | 13.975 | 8.771 | 8.771 | 29 → 29 | 2.165 → 2.160 |
| 3 | 0.000 | 0.000 | 0.000 | 3 → 3 | 0.902 → 0.897 |
| 4 | 0.000 | 0.000 | 0.000 | 4 → 4 | 0.903 → 0.898 |
| 5 | 0.000 | 0.000 | 0.000 | 2 → 2 | 12.227 → 12.350 |
| 6 | 0.000 | 0.000 | 0.000 | 0 → 0 | 0.145 → 0.144 |

#### Mold

| Level | Kernel mm² | B+A mm² | Split mm² | Tiny B+A → split | Plan s B+A → split |
| --- | --- | --- | --- | --- | --- |
| 0 | 0.000 | 10.195 | 10.195 | 0 → 0 | 0.132 → 0.092 |
| 1 | 0.000 | 9.088 | 9.088 | 5 → 5 | 0.134 → 0.131 |
| 2 | 0.000 | 0.000 | 0.000 | 0 → 0 | 0.038 → 0.038 |
| 3 | 47.294 | 100.037 | 100.037 | 25 → 25 | 7.674 → 7.698 |
| 4 | 0.000 | 66.823 | 66.823 | 4 → 4 | 0.057 → 0.056 |
| 5 | 0.000 | 13.482 | 13.482 | 5 → 5 | 0.053 → 0.052 |
| 6 | 0.000 | 0.000 | 0.000 | 4 → 4 | 8.289 → 8.219 |
| 7 | 0.000 | 12.639 | 12.639 | 0 → 0 | 0.022 → 0.022 |
| 8 | 0.000 | 0.000 | 0.000 | 0 → 0 | 0.035 → 0.035 |
| 9 | 0.009 | 0.000 | 0.000 | 1 → 1 | 0.021 → 0.021 |
| 10 | 0.009 | 2.707 | 2.707 | 1 → 1 | 0.015 → 0.015 |
| 11 | 170.886 | 344.962 | 344.962 | 97 → 97 | 16.994 → 16.853 |
| 12 | 122.625 | 209.153 | 209.153 | 89 → 89 | 11.318 → 10.232 |
| 13 | 5.335 | 7.436 | 7.436 | 8 → 8 | 0.142 → 0.131 |
| 14 | 3.322 | 3.788 | 3.788 | 8 → 8 | 0.040 → 0.038 |
| 15 | 0.791 | 0.791 | 0.791 | 9 → 9 | 0.024 → 0.023 |
| 16 | 0.000 | 0.000 | 0.000 | 0 → 0 | 0.008 → 0.008 |
| 17 | 0.000 | 0.000 | 0.000 | 0 → 0 | 0.352 → 0.336 |

#### Manifold

| Level | Kernel mm² | B+A mm² | Split mm² | Tiny B+A → split | Plan s B+A → split |
| --- | --- | --- | --- | --- | --- |
| 0 | 40.289 | 47.039 | 53.719 | 114 → 117 | 4.220 → 8.592 |
| 1 | 2.549 | 0.000 | 0.000 | 102 → 107 | 3.734 → 9.136 |
| 2 | 184.535 | 224.578 | 224.578 | 289 → 289 | 42.270 → 51.876 |
| 3 | 190.696 | 231.750 | 231.855 | 281 → 281 | 45.731 → 55.269 |
| 4 | 22.931 | 26.367 | 26.367 | 20 → 20 | 0.069 → 0.069 |
| 5 | 154.793 | 169.541 | 169.541 | 286 → 286 | 33.770 → 44.855 |
| 6 | 188.288 | 168.390 | 168.390 | 281 → 281 | 35.079 → 47.375 |
| 7 | 170.367 | 163.775 | 163.775 | 286 → 286 | 37.403 → 51.304 |
| 8 | 0.000 | 0.044 | 0.044 | 5 → 5 | 0.122 → 0.117 |
| 9 | 0.000 | 0.044 | 0.044 | 6 → 6 | 0.149 → 0.143 |
| 10 | 0.000 | 0.044 | 0.044 | 6 → 6 | 0.145 → 0.144 |
| 11 | 0.000 | 0.044 | 0.044 | 6 → 6 | 0.146 → 0.143 |

### Whole-schedule interpretation

The guarded split build passed all six posted zero checks and all four listed independent checks across the 37 levels. Bracket and Mold reproduced their B+A paths. Only Manifold ran split strokes, one each on L0, L1 and L3. Residue rose by 6.680 mm² on L0 and 0.105 mm² on L3. Posted non-cutting fell by 2.552 s and still exceeds the kernel by 139.480 s. Camcheck exit 101 is the held Manifold timing failure. `split-samples.DONE` records the six posted zero checks.

Manifold evaluated 6,747 split windows and 90,500 roll-in starts for three emitted runs. Posted pass checks rose from 21,717 to 131,787. The no-arrival counter changed from 290 to 294. Recorded planner time rose by 66.185 s, while link certification fell from 2.010 to 1.965 s. Finisher calls fell only on the L0 residue-regression level. All four finishers still fire.

## Finisher invocations

Coupon scope sums all eight variants. Sample scope sums all invocations in the emitted schedule, including benchmarked retries. `wedge::certify` counts its four normal and allowance call paths plus corner shaving and excludes direct calls to the private helper. The B+A coupon counters use the instrumented isolated replay after exact equality of all path and tag arrays.

| Scope | Cases / levels measured | wall_strip | wall_wedge | pocket_wall_round | wedge::certify |
| --- | --- | --- | --- | --- | --- |
| e-one-boss | 8 → 8 | 522 → 512 | 96 → 96 | 14 → 14 | 299385 → 299385 |
| o-boss-bridge | 8 → 8 | 387 → 393 | 80 → 80 | 10 → 10 | 398405 → 401203 |
| d-off-centre-rectangle | 8 → 8 | 214 → 228 | 64 → 64 | 16 → 16 | 1115 → 1115 |
| f-two-bosses | 8 → 8 | 1100 → 1066 | 280 → 280 | 28 → 28 | 13439 → 13439 |
| r-boss-wall-corner | 8 → 8 | 291 → 277 | 80 → 76 | 20 → 19 | 198906 → 191926 |
| bracket | 7 → 7 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 |
| mold | 18 → 18 | 25 → 25 | 20 → 20 | 4 → 4 | 40 → 40 |
| manifold | 12 → 12 | 490 → 479 | 116 → 108 | 14 → 13 | 388248 → 388037 |

### Split candidate activity

| Scope | Windows | Lowers | Roll-ins | Accepted roll-ins | Roll-outs | Accepted roll-outs | Emitted runs | Terminal gaps |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| e-one-boss | 8952 | 7102 | 98645 | 58 | 81 | 2 | 2 | 1851 |
| o-boss-bridge | 7449 | 5956 | 95072 | 37 | 154 | 5 | 2 | 1495 |
| d-off-centre-rectangle | 2779 | 2223 | 69437 | 35 | 170 | 10 | 8 | 564 |
| f-two-bosses | 4181 | 3341 | 53266 | 24 | 225 | 11 | 7 | 847 |
| r-boss-wall-corner | 2292 | 1832 | 26420 | 18 | 55 | 1 | 1 | 460 |
| bracket | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| mold | 27 | 20 | 1342 | 0 | 0 | 0 | 0 | 7 |
| manifold | 6747 | 5398 | 90500 | 18 | 157 | 3 | 3 | 1350 |

### Emitted split windows and engagement

Each row is one emitted window and one split pass. Guide endpoints are in the planner chart. Engagement is from chronological independent replay.

| Sample | Level | Emitted split guide | Split pass tags | Scored length mm | p50 / p95 / max |
| --- | --- | --- | ---: | ---: | --- |
| manifold | 0 | `-1.59999271,-13.46002932,-2.72499271,13.48054240,47` | 1 | 33.519 | 35.50° / 44.00° / 49.00° |
| manifold | 1 | `-1.59999271,-13.46002932,-2.72499271,13.48054240,47` | 1 | 37.382 | 0.00° / 0.00° / 0.00° |
| manifold | 3 | `-11.60125361,-9.84999271,-7.22499271,-13.42749230,10` | 1 | 6.115 | 16.00° / 27.50° / 30.50° |

The L1 trial satisfied the planning raster’s minimum-removal check. The independent replay scored zero engagement over all 37.382 mm in the emitted pass. That stroke did not demonstrate loaded cutting in the independent replay.

### Finisher counts by level

#### Bracket finisher counts by level

| Level | wall_strip | wall_wedge | pocket_wall_round | wedge::certify | Split windows/emitted |
| --- | --- | --- | --- | --- | --- |
| 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 1 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 2 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 3 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 4 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 5 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 6 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |

#### Mold finisher counts by level

| Level | wall_strip | wall_wedge | pocket_wall_round | wedge::certify | Split windows/emitted |
| --- | --- | --- | --- | --- | --- |
| 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 1 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 2 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 3 | 1 → 1 | 4 → 4 | 1 → 1 | 8 → 8 | 17/0 |
| 4 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 5 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 6 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 7 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 8 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 9 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 10 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 11 | 22 → 22 | 12 → 12 | 2 → 2 | 24 → 24 | 10/0 |
| 12 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 13 | 2 → 2 | 4 → 4 | 1 → 1 | 8 → 8 | 0/0 |
| 14 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 15 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 16 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 17 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |

#### Manifold finisher counts by level

| Level | wall_strip | wall_wedge | pocket_wall_round | wedge::certify | Split windows/emitted |
| --- | --- | --- | --- | --- | --- |
| 0 | 43 → 32 | 24 → 16 | 3 → 2 | 957 → 746 | 220/1 |
| 1 | 32 → 32 | 8 → 8 | 2 → 2 | 573 → 573 | 250/1 |
| 2 | 79 → 79 | 24 → 24 | 2 → 2 | 57179 → 57179 | 920/0 |
| 3 | 58 → 58 | 12 → 12 | 1 → 1 | 62335 → 62335 | 917/1 |
| 4 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 5 | 54 → 54 | 8 → 8 | 1 → 1 | 56145 → 56145 | 880/0 |
| 6 | 100 → 100 | 16 → 16 | 2 → 2 | 109316 → 109316 | 1760/0 |
| 7 | 124 → 124 | 24 → 24 | 3 → 3 | 101743 → 101743 | 1800/0 |
| 8 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 9 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 10 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |
| 11 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0/0 |

## Verification

The offline Nix release build and 74 focused tests passed, with two existing ignored tests. Production sources and frozen inputs match the cached camcheck provenance. The Rust diff has zero fixture literals, fixture labels, or numeric level or depth comparisons. Five coordinate-pattern hits are synthetic unit-test points. `git diff --check` passed.

## Split stop diagnosis

The guarded split build is held at `closed::next`. A scratch trace reproduced all three Manifold prefix levels and all four e/o test paths, gap and motion annotations, and link dispositions byte for byte. It logs actual refused probes, including probes on alternate roll-in arcs. It makes no certificate or parameter changes. [Trace receipts and window data](/private/tmp/s5-run28/window-stop)

The Manifold windows are the still-uncut R/64 cells inside the two original fixed masks. Each coupon window is the signed frozen-kernel versus V4 residual within one cutter radius of the boss’s transverse envelope, split into upper and lower mouths at the boss midline. A proposed start belongs to a window when the nominal cutter sweep of its first directed body chord would intersect a window cell. The angles below are from attempted lead chords for those starts, measured before body certification. Geometry and link checks do not measure engagement. Arc alternatives are counted separately from initial start stations.

| Window | Area mm² | Starts reaching body | Roll-in failures | Furthest certified approach prefix or arc |
| --- | ---: | ---: | --- | --- |
| Manifold L2 at (46.574, 23.036) | 14.001 | 0/11 | 32 centre-domain refusals, one load at 51.0° versus 50.13° | 3 approach chords, 1.059 mm, before load refusal |
| Manifold L2 at (45.603, 50.909) | 11.206 | 0/5 | 13 centre-domain refusals, two loads at 51.0° versus 50.13° | 4 approach chords, 1.412 mm, before load refusal |
| e base lower | 1.811 | 0/13 | 39 centre-domain refusals | No cutting chord certified |
| e base upper | 0.782 | 0/15 | 40 centre-domain refusals, six uncleared current endpoints | No cutting chord certified |
| o base lower | 3.217 | 0/20 | 60 centre-domain refusals | No cutting chord certified |
| o base upper | 0.193 | 0/25 | 70 centre-domain refusals, five uncleared current endpoints | No cutting chord certified |
| e wall-minus lower | 17.394 | 0/918 | 2,671 centre-domain refusals, 89 uncleared current endpoints, two stay-down route refusals, two loads at 51.0° versus 50.13° | Full 15-chord, 5.296 mm arc rejected at stay-down join. Longest loaded refusal followed 4 chords, 1.487 mm |
| e wall-minus upper | 12.454 | 0/172 | 461 centre-domain refusals, 61 uncleared current endpoints, six loads at 51.0° versus 50.13° | 8 approach chords, 2.825 mm, before load refusal |
| o wall-minus lower | 19.837 | 0/92 | 257 centre-domain refusals, three protected-stock capsule refusals, 17 uncleared current endpoints | No cutting chord certified |
| o wall-minus upper | 6.908 | 0/92 | 261 centre-domain refusals, one protected-stock capsule refusal, 12 uncleared current endpoints, two stay-down route refusals, two prior-cut crossings | Full 15-chord, 5.296 mm arc rejected at stay-down join. Longest crossing refusal followed 5 chords, 1.765 mm |

`split_roll::cleared_arc` applies `closed::interior_legal` before looking for a swept-clear approach endpoint. Every start aimed at these windows ultimately hit that gate. Its first failed subcheck was the centre domain for every listed geometry refusal apart from four protected-stock capsule failures on o wall-minus. The longest geometry-only arc prefixes before leaving the domain were seven chords on both Manifold windows, 2.603 mm and 2.471 mm respectively. No load was measured on those geometry-refused arc constructs. Alternative arcs sometimes reached load or routing checks while approaching the window. Each of the eleven measured 51.0° right-side loads was on a roll-in chord whose swept capsule lay outside the scored residue mask. All eleven location records show zero left engagement. No listed start certified its first body chord, so there is no failed body engagement or body prefix to report. The four emitted wall-minus coupon split runs came from other windows. Trying the partition only after the existing scalar passes fail also reproduced B+A on the two tested wall-minus bridge variants and emitted no split strokes there.

[First failing geometry subchecks](/private/tmp/s5-run28/window-stop/window-stop-geometry-data.json) · [Coordinates and angles of the eleven load-refused chords](/private/tmp/s5-run28/window-stop/failed-angle-chords.csv)

## Kernel finisher feasibility

The scratch harness generated floor-only adaptive passes for all three windows after an explicit cleared-bank seed was supplied. The B+A scheduled certificate accepted zero cuts. The whole-schedule replays retained the `09d1fdeb` artifacts byte for byte.

### Interfaces

1. **Starting stock and region.** `Adaptive::generate(&PatternCtx)` obtains `RoughingLevel` and `AdaptiveSection` from `LevelFamily::{levels, section, floor_sections}`. `AdaptiveSection` accepts `Region2` stock, approach stock, removable area, centre domain, protected material, wall offset and classified edges. The normal `PlanarLevels::section_with_features` path obtains the region through `PatternCtx.stock`, a `StockView`. `StockView::commit(&Toolpath, &ToolTable, CommitOptions)` can produce the prior-path-stamped stock snapshot before the section is queried. The adaptive entry point itself has no bitmap or sweep-list parameter. It constructs private `Raster` state inside `traversal::clear_level`. `PatternCtx.region` selects intersecting components in traversal. A custom family also needs to clip `centre_domain` and preserve surrounding stock for load checks. [Adaptive entry point](../../../../../../crates/chipwise-ops-prismatic/src/adaptive.rs#L70) · [Level and section types](../../../../../../crates/chipwise-ops-prismatic/src/adaptive/levels.rs#L19) · [Section extraction](../../../../../../crates/chipwise-ops-prismatic/src/adaptive/levels.rs#L531) · [Stock snapshot commit](../../../../../../crates/chipwise-stockview/src/lib.rs#L283)

2. **Entry.** Public `Adaptive` has no supplied floor-pose or skip-entry option. `air_candidates` derives whole-cutter-clear poses from classified open edges. The open branch can start at depth after `Raster::swept_clear`, `next_start` and `admissible` find a valid first chord. The enclosed branch fits and stamps a helix or contour ramp before steering. Those stamps are part of the stock assumed by the subsequent cuts. The scratch copy added one default-absent floor-seed hook to `LevelFamily` and used `ComponentPass::{start, cut}` to start the normal steering loop at a certified local floor pose. It required a cutter-clear seed and an ordinary first chord that touches the target. The production raster and steering implementation were used as copied. [Air candidate search](../../../../../../crates/chipwise-ops-prismatic/src/adaptive/entry.rs#L18) · [Open and enclosed entry](../../../../../../crates/chipwise-ops-prismatic/src/adaptive/traversal.rs#L148)

3. **Certification and linking.** `Pass::Poses` carries ordered `PoseSample`s with destination move kinds. An analytic entry is a separate `Pass::Chart`. The scratch certifier consumed floor cuts, checked the original centre and protected geometry, and ran both the chronological `ClearedColumns` load/climb check and independent `CutReplay::sweep`. It screened removed cells against the target mask and used the existing closed stay-down linker for each proposed connection. Cut, stock and link state could advance only on a complete certificate. In the planner the equivalent hooks are `Planner::{try_chain, advance}` and `wavefront::arrival::check`. An append that changes the departure must also recertify `Planned::incoming_transfer` to the next level. [Pass types](../../../../../../crates/chipwise-camcore/src/pattern.rs#L104) · [Spike chord and stock replay](../../../../../spikes/s5-front/src/plan/motion.rs#L600) · [Scheduled arrival](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L278) · [Incoming transfer](../../../../../spikes/s5-front/src/plan/motion.rs#L1479)

### Experiment

The scratch producer polygonized stock sampled at R/64 after chronological B+A sweeps. The tested windows were selected by area rank above a cutter-relative floor of R²/16. The original registered differential masks fixed the evaluation footprints. The producer intersected each footprint with live cells and kept surrounding physical stock in the input. All three fixed masks agreed with the independent receipt cell for cell. Legal centres were clipped to original geometry within reach of the window and its cleared bank. Seed points came from the cleared bank and emitted floor stations near each target. Production files and the worktree splitter were untouched.

The public local call emitted zero moves in all three windows. A public nonlocal control produced a floor-only pass for Manifold window 1 in 33.627 ms. Of its 176 cutting chords, 128 reached no live target cell, 29 exceeded chronological engagement, one contacted the wrong side, and 18 failed the stay-down join. The other two public nonlocal calls reported no full-cutter approach from air. The empty-base local adapter surfaces a generic `NoMaterialRemaining` result when its local call emits no passes. The input masks contained live stock.

| Seeded target | Kernel time ms | Floor cut chords | Over normal | Wrong side | Stay-down refused | Outside target | No live target | Appended |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 window 1 | 15.963 | 28 | 14 | 1 | 13 | 0 | 0 | 0 |
| Manifold L2 window 2 | 11.420 | 14 | 1 | 0 | 7 | 0 | 6 | 0 |
| Mold L11 pinch | 36.177 | 193 | 93 | 39 | 33 | 22 | 6 | 0 |

Counts use each chord’s first failed check. The first over-normal witnesses were 55.0°, 58.5° and 51.5° against 50.1303°. The kernel’s own local raster predicted reductions of 6.099, 1.264 and 51.545 mm². The certified schedule realized zero of those reductions.

All 53 seeded stay-down refusals across the three windows started from the actual B+A terminal floor pose. On Manifold that pose was (50.539, 48.835) mm. On Mold it was (25.962, 20.863) mm. Both centres were legal and failed both inflated chronological and independent section clearance. Even the first Manifold window 2 seed, 1.185 mm from the floor endpoint, had no certified connection. Seed injection supplied entry proposals. An append also needs a certified departure from the bulk path and patch strokes certified at the actual chronological load.

| Fixed evaluation footprint | Frozen kernel alone mm² | B+A before mm² | After certification mm² |
| --- | ---: | ---: | ---: |
| Manifold L2 window 1 | 0.000 | 14.001 | 14.001 |
| Manifold L2 window 2 | 0.000 | 11.206 | 11.206 |
| **Manifold L2 whole level** | **184.535** | **224.578** | **224.578** |
| Mold L11 pinch | 0.000 | 83.259 | 83.259 |
| **Mold L11 whole level** | **170.886** | **344.962** | **344.962** |

| Whole-schedule replay | Added cutting s | Added non-cutting s | Tiny moves at level / whole | Kernel generation + certificate s | Input geometry + seeds + generation + certificate s | Posted zeros / independent zeros |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Manifold | 0.000 | 0.000 | 289 / 1,682 | 0.113 | 2.409 | 6/6 / 4/4 |
| Mold | 0.000 | 0.000 | 97 / 256 | 0.263 | 1.588 | 6/6 / 4/4 |

The two authoritative cached production camchecks ran in sequence. Manifold retained 986.873 s of non-cutting against the kernel’s 844.841 s and returned 101 on timing. Mold retained 260.159 s against 542.651 s and returned 0. Both independent compares returned 0. Manifold L2 retained its separate baseline unrecorded over-normal measurement of 0.158493 mm. All 12 Manifold and 18 Mold after-path artifacts, including the terminal retracts and incoming transfers, were byte-identical to B+A. [Certificate receipt](/private/tmp/s5-run28/finisher/cert-receipt.json) · [Kernel harness and stage receipts](/private/tmp/s5-run28/finisher)

[Manifold L2 machinist view](finisher/manifold-l2-kernel-finisher.png) · [Mold L11 machinist view](finisher/mold-l11-kernel-finisher.png)

Verification found zero fixture literals, fixture labels, coordinate pairs or numeric level/depth predicates in the added scratch planner code. The cached production camcheck checksum matches the earlier gate receipts. `git diff --check` passed.

## Kernel strokes vs legal boundary

None of the 180 contributing kernel strokes ran from one legal boundary band across the patch to another. Both Manifold bridges have zero in-band cutting length. The sole Mold interval is an oblique endpoint contact, followed by a retrace.

A stroke is the run 27 inferred cut-pass range that first removed at least one R/64 cell of the fixed patch. Chronological replay reproduced the original 43, 47 and 90 counts and cleared every cell in those masks. Every selected range consists of planar `Cut` chords, with separate floor `Link` chords immediately before and after. The length denominator is the full selected cut stroke. Adjacent links are checked separately.

The spike uses the frozen `centre_domain_polylines` for its legal domain. The band is `tolerance::band(section, cutter_radius)`, using the declared protected and wall chord errors plus the largest declared coordinate quantum. Each cut chord was clipped to the union of exact segment capsules of that radius. Merging the intervals before measuring avoids counting overlapping edge capsules twice. An independent check using the analytic domain with arc tessellation at 0.001 µm chord sagitta agreed with the reported band lengths. [Band definition](../../../../../spikes/s5-front/src/tolerance.rs#L5)

Lead-in and lead-out columns show contiguous in-band length at the first and last endpoint of the cut stroke. Any positive-length interval counts as a raw endpoint contact, including the Mold sliver. The p50 includes zero lengths for strokes without contact. Patch occupancy determines the first and last target-removing stations on each stroke. The chronological clearance check uses the whole nominal cutter disc at the floor, before stamping the stroke. Both the full incoming-section stock mask and the removable-stock mask agreed. The final reachable masks matched the frozen receipts cell for cell. [Replay and geometry checks](/private/tmp/s5-run28/boundary)

### Manifold L2 bridge 1 at (46.574, 23.036) mm

26.183 mm² patch. Band 3.340 µm. In-band cutting **0.000000000 / 57.596924 mm** (0.000000000%). Clear cut starts **43/43**. Clear starts of the immediately preceding floor link chains **43/43**.

| Cut endpoint contact | Strokes | Full cut length mm | In-band length mm | Lead-in p50 / max mm | Lead-out p50 / max mm | Clear cut starts |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Both | 0 | 0.000000 | 0.000000000 | — | — | 0/0 |
| Lead-in only | 0 | 0.000000 | 0.000000000 | — | — | 0/0 |
| Lead-out only | 0 | 0.000000 | 0.000000000 | — | — | 0/0 |
| Neither | 43 | 57.596924 | 0.000000000 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 43/43 |
| All strokes | 43 | 57.596924 | 0.000000000 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 43/43 |

Median distance to the boundary was 0.609 mm at the cut start and 0.282 mm at the cut end. [Machinist view](finisher/manifold-l2-1-legal-boundary.png)

### Manifold L2 bridge 2 at (45.603, 50.909) mm

21.533 mm² patch. Band 3.340 µm. In-band cutting **0.000000000 / 59.799273 mm** (0.000000000%). Clear cut starts **47/47**. Clear starts of the immediately preceding floor link chains **47/47**.

| Cut endpoint contact | Strokes | Full cut length mm | In-band length mm | Lead-in p50 / max mm | Lead-out p50 / max mm | Clear cut starts |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Both | 0 | 0.000000 | 0.000000000 | — | — | 0/0 |
| Lead-in only | 0 | 0.000000 | 0.000000000 | — | — | 0/0 |
| Lead-out only | 0 | 0.000000 | 0.000000000 | — | — | 0/0 |
| Neither | 47 | 59.799273 | 0.000000000 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 47/47 |
| All strokes | 47 | 59.799273 | 0.000000000 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 47/47 |

Median distance to the boundary was 0.531 mm at the cut start and 0.274 mm at the cut end. [Machinist view](finisher/manifold-l2-2-legal-boundary.png)

### Mold L11 pinch 1 at (51.044, 32.563) mm

83.259 mm² patch. Band 2.402 µm. In-band cutting **0.000109682 / 127.040727 mm** (0.000086336%). Clear cut starts **90/90**. Clear starts of the immediately preceding floor link chains **90/90**.

| Cut endpoint contact | Strokes | Full cut length mm | In-band length mm | Lead-in p50 / max mm | Lead-out p50 / max mm | Clear cut starts |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Both | 0 | 0.000000 | 0.000000000 | — | — | 0/0 |
| Lead-in only | 0 | 0.000000 | 0.000000000 | — | — | 0/0 |
| Lead-out only | 1 | 0.558545 | 0.000109682 | 0.000000 / 0.000000 | 0.000110 / 0.000110 | 1/1 |
| Neither | 89 | 126.482182 | 0.000000000 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 89/89 |
| All strokes | 90 | 127.040727 | 0.000109682 | 0.000000 / 0.000000 | 0.000000 / 0.000110 | 90/90 |

Median distance to the boundary was 1.055 mm at the cut start and 0.900 mm at the cut end. [Machinist view](finisher/mold-l11-1-legal-boundary.png)

Mold stroke `5010–5012` ends inside the legal domain, 2.344 µm from the boundary. Its final chord approaches 31.99° off the tangent. The last target cell is removed at the endpoint, after the 0.110 µm band entry, so the band hit occurs during the cut. Link `5013` immediately retraces that same chord. Checking the full adjoining floor-link chains found no other band contact. In all three patches, the p50 and maximum in-band lengths strictly before the first or after the last patch-removal station are 0.000000 mm at six decimal places. There is no measured boundary-following run-out after the cross sweep. [Per-stroke measurements](finisher/kernel-stroke-boundary.csv)

## Link refusals at pass ends

### Three 28b terminal-pose cases

The 28b append test requires the inflated capsule and uses stay-down only. `Connections::choose_connection` tests centre/protected geometry, chronological 3D stock and then independent section stock on each proposed direct chord. On failure `Router::search` rechecks the source disk before searching the lattice. The source disk belongs to every outgoing capsule and is enough to refute every departure under these strict checks. The first complete direct chord and the source-disk failure are distinct measurements. [Connection checks](../../../../../spikes/s5-front/src/plan/motion.rs#L1323) · [Router source-disk check](../../../../../spikes/s5-front/src/plan/stock_route.rs#L116)

| 28b case | Refused connections | First full direct chord | First refusal at the departure pose | Section disk at the departure pose | Stay-down route outcome |
| --- | ---: | --- | --- | --- | --- |
| Manifold L2 bridge 1 | 13 | Centre-domain gate on 13/13. First 22.511 mm offer has a centre witness 5.150 mm outside. Its protected capsule also overlaps along the chord. | Inflated chronological 3D stock. Nearest live column centre is 5.849 mm away, or 0.378 mm inside the effective radius. Highest column is 1.600 mm above floor. | 10 inflated hits, zero at nominal radius. Nearest is 6.000075 mm from the centre, or 0.049925 mm inside the section radius. | Blocked at source on 13/13. Zero lattice expansions or first route legs. |
| Manifold L2 bridge 2 | 7 | Inflated chronological 3D stock on 7/7 after centre/protected legality passes. First offer is 1.185 mm. | Same source as bridge 1, hence the same 0.378 mm radial overlap and 1.600 mm height deficit. | Same source as bridge 1. | Blocked at source on 7/7. Zero lattice expansions or first route legs. |
| Mold L11 pinch | 33 | Centre-domain gate on 33/33. First 24.566 mm offer has a centre witness 0.048 mm outside. Its protected capsule also overlaps along the chord. | Inflated chronological 3D stock. Nearest live column centre is 5.834 mm away, or 0.393 mm inside the effective radius. Highest column is 2.600 mm above floor. | Three inflated hits, zero at nominal radius. Nearest is 6.001579 mm from the centre, or 0.048421 mm inside the section radius. | Blocked at source on 33/33. Zero lattice expansions or first route legs. |

The Manifold centre is 0.254590 mm inside the domain and 6.254191 mm from protected stock. The Mold centre is within the geometry tolerance of the domain edge, 0.000000557 mm away, and is 6.000007 mm from protected stock. Both source geometry gates pass. Both nearest blocking 3D column centres lie on the live side outside the protected geometry. Both nominal axial tests return `Clear`.

The chronological proof radius is 6.226877 mm, including the 0.050 mm requested margin, 0.176777 mm cell pad and 0.000100 mm posting pad. At the two source disks it intersects 48 Manifold and 17 Mold live columns respectively. With just the requested 0.050 mm removed, the conservative proof still intersects 38 and 17 columns. The independent section uses a separate 6.050 mm radius over live removable cells on the R/64 plane. Its hits appear only in the extra margin. These are raster-certificate deficits. The chronological column test reserves entire cells.

For each source the preceding cut affords one exact reverse chord, 0.100395 mm on Manifold and 0.714558 mm on Mold. Both are legal and `retraces_cut` recognizes them. They still fail the strict 3D and section checks. The connector has no cut-crossing or engagement gate for a clearance-classified Link. The first strict failure is a stock certificate, with the section predicate independently failing at the same source. The measured route-search budget was unused.

The scratch diagnostics reproduced all 53 refusals, all 30 full level artifacts byte for byte, and the 28b decision receipts apart from elapsed time. [Route and clearance receipts](/private/tmp/s5-run28/diag28d/cases)

### Whole-schedule pass ends and immediate rises

A pass end is the terminal chord of an exported B+A pass tag. The 28b strict diagnostic replays the original `09d1fdeb` paths into the chronological `ClearedColumns` live stock and `SectionTravelStock` removal mask. At each pass end it applies centre legality, protected-stock capsule clearance, the inflated chronological capsule and independent section clearance, in that order. Failure on the degenerate source capsule also fails every capsule leaving that source. The first-refusal counts use that necessary test. A passing endpoint is separately tested for a real nonzero first chord, with no claim that a route to the intended target exists. Neither crossing nor engagement is a guard in this fully clear travel predicate, and route search follows the local gates.

A counted lift begins with the first nonzero emitted chord rising from the end pose. The cost covers the contiguous non-cutting motion to the next cut, lead or entry. In-level and terminal prices use cached production camcheck link-tag times. Inter-level groups can include timed local blocks. Untagged transfer motion uses the posted exact-stop block model from the S5 linker. Transfer prices are charged to the departure level, replacing the terminal retract trimmed by the assembler. Terminal parks are listed separately. All 37 input after-path JSON files retained their SHA-256 hashes. The scratch command reads those files and writes only the diagnostic receipt. [Schedule replay and per-end receipts](/private/tmp/s5-run28/diag28d/schedule)

| Sample | Pass ends | Strict-blocked ends | Centre | Protected | Live margin | Section margin | Same-level lifts / s | Inter-level climbs / s | Terminal parks / s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 172 | 171 | 0 | 11 | 160 | 0 | 104 / 99.621 | 6 / 6.641 | 1 / 0.346 |
| Mold | 445 | 431 | 0 | 4 | 427 | 0 | 324 / 206.784 | 15 / 10.706 | 1 / 0.309 |
| Manifold | 1,761 | 1,740 | 5 | 4 | 1,731 | 0 | 1,684 / 958.331 | 11 / 12.773 | 1 / 0.422 |

The section predicate independently fails at 75 Bracket, 140 Mold and 1,530 Manifold ends. Every section failure coincides with an inflated chronological stock failure, which is tested first.

#### Bracket by level

| Level | Pass ends | Strict-blocked ends | Centre | Protected | Live margin | Section margin | Same-level lifts / s | Inter-level climbs / s | Terminal parks / s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 48 | 48 | 0 | 3 | 45 | 0 | 29 / 19.405 | 1 / 1.052 | 0 / 0.000 |
| 1 | 48 | 48 | 0 | 4 | 44 | 0 | 30 / 30.106 | 1 / 1.309 | 0 / 0.000 |
| 2 | 36 | 35 | 0 | 3 | 32 | 0 | 22 / 21.582 | 1 / 1.080 | 0 / 0.000 |
| 3 | 13 | 13 | 0 | 1 | 12 | 0 | 8 / 9.511 | 1 / 0.971 | 0 / 0.000 |
| 4 | 13 | 13 | 0 | 0 | 13 | 0 | 7 / 9.173 | 1 / 1.088 | 0 / 0.000 |
| 5 | 12 | 12 | 0 | 0 | 12 | 0 | 8 / 9.844 | 1 / 1.141 | 0 / 0.000 |
| 6 | 2 | 2 | 0 | 0 | 2 | 0 | 0 / 0.000 | 0 / 0.000 | 1 / 0.346 |

#### Mold by level

| Level | Pass ends | Strict-blocked ends | Centre | Protected | Live margin | Section margin | Same-level lifts / s | Inter-level climbs / s | Terminal parks / s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 19 | 19 | 0 | 0 | 19 | 0 | 6 / 1.538 | 1 / 0.647 | 0 / 0.000 |
| 1 | 32 | 32 | 0 | 0 | 32 | 0 | 10 / 2.255 | 1 / 0.645 | 0 / 0.000 |
| 2 | 5 | 5 | 0 | 0 | 5 | 0 | 0 / 0.000 | 1 / 0.798 | 0 / 0.000 |
| 3 | 67 | 56 | 0 | 0 | 56 | 0 | 50 / 32.894 | 1 / 0.898 | 0 / 0.000 |
| 4 | 5 | 5 | 0 | 0 | 5 | 0 | 4 / 0.700 | 1 / 0.549 | 0 / 0.000 |
| 5 | 6 | 6 | 0 | 0 | 6 | 0 | 5 / 1.029 | 1 / 0.748 | 0 / 0.000 |
| 6 | 46 | 46 | 0 | 0 | 46 | 0 | 24 / 26.332 | 0 / 0.000 | 0 / 0.000 |
| 7 | 1 | 1 | 0 | 0 | 1 | 0 | 0 / 0.000 | 1 / 0.600 | 0 / 0.000 |
| 8 | 2 | 2 | 0 | 0 | 2 | 0 | 0 / 0.000 | 1 / 0.655 | 0 / 0.000 |
| 9 | 1 | 1 | 0 | 1 | 0 | 0 | 0 / 0.000 | 1 / 0.429 | 0 / 0.000 |
| 10 | 1 | 1 | 0 | 0 | 1 | 0 | 0 / 0.000 | 1 / 0.663 | 0 / 0.000 |
| 11 | 126 | 123 | 0 | 0 | 123 | 0 | 118 / 68.837 | 1 / 1.037 | 0 / 0.000 |
| 12 | 115 | 115 | 0 | 3 | 112 | 0 | 92 / 62.689 | 1 / 0.907 | 0 / 0.000 |
| 13 | 4 | 4 | 0 | 0 | 4 | 0 | 3 / 2.030 | 1 / 0.633 | 0 / 0.000 |
| 14 | 3 | 3 | 0 | 0 | 3 | 0 | 2 / 1.257 | 1 / 0.638 | 0 / 0.000 |
| 15 | 3 | 3 | 0 | 0 | 3 | 0 | 2 / 1.170 | 1 / 0.858 | 0 / 0.000 |
| 16 | 0 | 0 | 0 | 0 | 0 | 0 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 |
| 17 | 9 | 9 | 0 | 0 | 9 | 0 | 8 / 6.053 | 0 / 0.000 | 1 / 0.309 |

#### Manifold by level

| Level | Pass ends | Strict-blocked ends | Centre | Protected | Live margin | Section margin | Same-level lifts / s | Inter-level climbs / s | Terminal parks / s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 140 | 138 | 0 | 0 | 138 | 0 | 125 / 63.695 | 1 / 0.934 | 0 / 0.000 |
| 1 | 126 | 123 | 0 | 0 | 123 | 0 | 110 / 62.863 | 1 / 0.851 | 0 / 0.000 |
| 2 | 290 | 288 | 0 | 0 | 288 | 0 | 283 / 111.083 | 1 / 0.730 | 0 / 0.000 |
| 3 | 283 | 280 | 0 | 0 | 280 | 0 | 275 / 135.276 | 1 / 0.829 | 0 / 0.000 |
| 4 | 9 | 8 | 0 | 0 | 8 | 0 | 7 / 4.637 | 1 / 1.284 | 0 / 0.000 |
| 5 | 292 | 289 | 0 | 1 | 288 | 0 | 284 / 170.212 | 1 / 1.153 | 0 / 0.000 |
| 6 | 286 | 281 | 0 | 1 | 280 | 0 | 276 / 180.787 | 1 / 1.271 | 0 / 0.000 |
| 7 | 292 | 290 | 5 | 2 | 283 | 0 | 285 / 192.177 | 1 / 1.032 | 0 / 0.000 |
| 8 | 10 | 10 | 0 | 0 | 10 | 0 | 9 / 9.384 | 1 / 1.472 | 0 / 0.000 |
| 9 | 11 | 11 | 0 | 0 | 11 | 0 | 10 / 9.528 | 1 / 1.546 | 0 / 0.000 |
| 10 | 11 | 11 | 0 | 0 | 11 | 0 | 10 / 9.753 | 1 / 1.672 | 0 / 0.000 |
| 11 | 11 | 11 | 0 | 0 | 11 | 0 | 10 / 8.936 | 0 / 0.000 | 1 / 0.422 |

Every end that passed the strict endpoint test also had a certified nonzero first chord. The following-move breakdown keeps source blockage separate from what the B+A scheduler actually emitted.

| Sample | Strict-blocked, direct next Cut | Strict-blocked, observed floor travel | Strict-pass, immediate lift | First direct-chord refusal for strict-pass lift |
| --- | ---: | ---: | ---: | --- |
| Bracket | 32 | 28 | 0 | — |
| Mold | 52 | 39 | 1 | inflated live stock 1 |
| Manifold | 44 | 0 | 8 | centre legality 1, inflated live stock 7 |

All 67 floor-travel exceptions after strict-blocked ends are exported `stay_down_fed` chords tagged `committed_swept_strip_exact_retrace_or_exterior_face`. Their first strict refusal is inflated live stock. Those certificates are different from 28b’s requirement to clear the inflated capsule. A direct next cut also does not require a clear-travel departure certificate.

| Sample | All immediate lifts from strict-blocked ends | Total non-cutting s | Posted-tag s | Modeled transfer s |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 111 | 106.607 | 100.454 | 6.153 |
| Mold | 340 | 217.800 | 210.921 | 6.879 |
| Manifold | 1,696 | 971.526 | 962.232 | 9.295 |

## Kernel engagement in the patches

### Allowance on the 28b proposed cuts

The normal ceiling is **50.13029559911373°** and the finishing ceiling is **56.96624499899287°**, from `level.max_engagement_rad.to_degrees()` × 1.10 or × 1.25. The scratch trace preserved the 28b first-refusal order and measured the remaining substeps of each refused chord. Whole-chord qualification requires every substep to clear the cap and have zero wrong-side engagement. These are hypothetical finishing annotations on the B+A stock at the 28b attempt state.

| 28b proposal | Over-normal refusals | First witness ≤ cap | Whole chord ≤ cap and climb | Qualifying chord length mm | Existing level cut mm | Existing finishing mm | Added share of cut | Total share with existing |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 14 | 9 | 8 | 2.565818 | 2,223.470415 | 8.313393 | 0.115397% | 0.489290% |
| Manifold L2 bridge 2 | 1 | 0 | 0 | 0.000000 | 2,223.470415 | 8.313393 | 0.000000% | 0.373893% |
| Mold L11 pinch | 93 | 19 | 11 | 3.285818 | 4,981.884603 | 0.649996 | 0.065955% | 0.079003% |

The verifier charges each complete recorded lateral chord against `lateral_cut_mm`, so the table uses full qualifying chord lengths and the existing level denominator. Including the hypothetical additional cutting in that denominator gives cumulative shares of 0.488726%, 0.373893% and 0.078950%. Manifold bridge 1 offered one 0.436364 mm directed chord twice. Counting it once reduces its added share to 0.095772% and its cumulative share to 0.469664%. None of the qualifying proposals exactly matches an existing finishing stretch. This measurement rechecked engagement and climb. The 28b link and emission decisions stand. The scratch certificate reproduced all 30 level artifacts byte for byte and matched the decision receipts apart from elapsed time. [Verifier budget](../../../../../spikes/s5-front/src/eval/verify.rs#L227) · [Proposal trace and whole-chord weights](/private/tmp/s5-run28/diag28d/allowance/summary.json)

### Frozen kernel on its own stock

The original incoming section and kernel paths were replayed by the B+A evaluator in a scratch copy. Samples use the evaluator's forward arc and the verifier's existing near-limit refinement. The first-removal R/64 replay recovered the same 43, 47 and 90 contributing strokes as run 27 and matched the original masks. Length-weighted percentiles are reported for the full contributing cut strokes and for the sample intervals whose endpoint first removed a live patch cell. The full-stroke rows include all selected cut chords. Level denominators are the frozen kernel’s `lateral_cut_mm`, 2,833.120090 mm on Manifold L2 and 3,669.912945 mm on Mold L11. [Engagement and refinement](../../../../../spikes/s5-front/src/eval.rs#L963) · [Weighted replay and trace](/private/tmp/s5-run28/diag28d/kernel)

| Frozen kernel patch | Strokes | Full stroke mm | Full p95 / max | Patch-removing mm | Patch-removing p95 / max | Over 50.1303° mm (% strokes / % level) | Over 56.9662° mm (% strokes / % level) | Class on engagement and climb |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Manifold L2 bridge 1 | 43 | 57.596924 | 42.5° / 49.500° | 38.989844 | 44.5° / 49.500° | 0 (0% / 0%) | 0 (0% / 0%) | **(a)** |
| Manifold L2 bridge 2 | 47 | 59.799273 | 45.0° / 50.082° | 28.108364 | 46.5° / 50.082° | 0 (0% / 0%) | 0 (0% / 0%) | **(a)** |
| Mold L11 pinch | 90 | 127.040727 | 45.5° / 49.980° | 100.411318 | 45.5° / 49.980° | 0 (0% / 0%) | 0 (0% / 0%) | **(c), wrong-side engagement** |

Neither angular ceiling was exceeded within the measured patch-removing portion either. On angular load and the 1% finishing budget alone, all three qualify as (a) and require zero allowance. The recorded Mold path has a separate climb violation. Five stations on chords `4924`, `4925` and `4931` have **0.318545 mm** of wrong-side cutting length and first remove **107** patch cells (**0.940430 mm²**). Our ordinary certificate rejects those stations regardless of total angle. The two Manifold stroke sets have zero measured wrong-side length. The classification describes these frozen motions under the measured engagement and climb checks. The scoped replay makes no claim about other possible paths or about scheduled link legality. [Verifier climb and angle gates](../../../../../spikes/s5-front/src/eval/verify.rs#L203)

All 30 after-path artifacts and all 30 evaluator residue receipts for these two complete schedules match B+A byte for byte. The near-ceiling trace writes measurements only. The scratch kernel hook remains outside the tree.
