# Run 34 · Chained bites at pass commit

## Candidate and motion contract

The feature is behind S5_BITES=1. The default retains the existing planner and posting path. The flagged planner first uses an ordinary scout pass to identify connected fine-raster residue with a recorded approach, lap, or engagement stop. It replans from the initial stock. Only a committed floor cut bordering one of those patches can start a bite. This allows the earlier bordering commit to act on a gap discovered later by the scout. The second plan stamps each accepted sweep before planning any later cut. It returns to the scout schedule if a separate world-section evaluator finds increased wrong-direction, unrecorded above-normal, over-allowance, geometry, or finish-budget failures.

First headings are sampled at five-degree increments relative to the source cut and the live bank. The continuation uses R/16 and R/32 steps, up to 15° of steering within the R/4 turn bound, and tangent offers at a boundary. Both the section and the available scheduled-stock certificate must accept the chord. Posted runs also check candidate cuts and retrace edges against the emitted world-space nominal domain before committing. The wedge and bank paths share the same floor-section certificate. Legacy directed wall recovery remains available. Chained stations retain exact source edges, use shortest swept-edge distance, and return to the source pose. The posting block is atomic. It independently checks that each link is an exact edge already emitted and that each cut passes the section and scheduled-stock checks. A rejected block produces recorded omitted cuts.

Cleanup tries three certified starting offers and ranks complete bites by removed cells per unit of fed length, including access and reversal. It can re-certify aligned adjacent cut chords and consecutive strokes, preserving exact retrace and requiring the cleaned mask to cover the trial mask. The cleanup is kept only when its fed length does not increase. The receipt records trial and selected short cutting runs, accepted area, timing, allowance, and cache counts.

The station sweep starts from a single fine-raster residue extraction. Sparse row spans and a precomputed radius stencil count intersecting cells, live words accumulate removal and a fingerprint, and squared distances order geometric offers. Chord candidates and station refusals are cached against the actual stamped stock history and the remaining mask. A deterministic limit of 65,536 heading probes per commit target and 262,144 per level also counts unloaded and geometrically rejected offers. The first sweep gets three quarters of the commit budget. The remainder is available for the cleanup. The runtime profile includes the scout and independent recheck.

## Hooks

- plan/mod.rs carries empty-by-default bite state and receipts and calls the wedge commit hook after the original contiguous cut tags are closed.
- wavefront/mod.rs calls the scout/replan wrapper under the flag and drains committed bite sweeps into the wavefront field at the start of the next iteration.
- wavefront/wedge.rs provides the common section certificate and the commit hook. wavefront/arrival.rs supplies synchronized chronological stock and calls that certificate for directed wall chords.
- plan/motion.rs exposes the original section and scheduled measurements for ranking, preserves bite blocks as separate atomic posting transactions, and reports their posted ranges or refusal reasons. The presence of bites preserves source chronological order through posting.
- eval/verify.rs exposes the existing centre-domain and protected-stock checks individually so the stepper can offer a nominal wall tangent only when appropriate.

The independently verified Run 33c scratch result is the starting evidence. [Independent verification](/private/tmp/s5-verify33c-out/verification.md)

## Coupon replay and work bound

The exact 0f6506d6 baseline and the final flag-off binary matched on the serialized paths, tags, finish stretches and incoming transfers for all 48 available variants. The t and u input fixtures could not be found. Their 16 variants are unrun, so the original coupon gate is incomplete. The isolation and whole-schedule tables that follow are diagnostic measurements after the 48 available variants.

The first candidate allowed excessive empty sweeps after each stock change on p. At 12,751 station attempts in the first useful pass, it still had 17,167 of 41,131 target cells. Six p processes were stopped at 219–329 s without producing a path. The first bounded build completed all eight p variants in 16.53–27.34 s against 6.44–9.36 s baseline. The independent guard vetoed all eight new p schedules, preserving the baseline paths and the existing p-mirror 0.181815 mm finishing-cap overage.

The posted-world and seam-attached section rasters disagreed on first-candidate cuts. Independent continuous sweep checks found wrong-side occupancy and peaks up to 58.5° on o rotate, so the discrepancy included actual stock engagement. The independent schedule veto reproduced the baseline path on 24 final coupon variants. One additional unchanged variant had no accepted bite. Native and separate C++ replay found **zero new wrong-direction and unrecorded above-normal length** across the final 48 cases.

The final coupon checker reported 5,520 inflated-link warnings. Every warning is on an exact earlier floor-cut edge, and both native sampled and separate continuous-capsule checks found zero nominal-radius occupied cells for those warnings. All 7,191 inserted fed links had that same exact-edge proof. The raw zero-motion column retains the inflated margin warnings. Its result was 47/48 baseline and 24/48 flag-on. Reference residue was 35/40 baseline and 36/40 flag-on, with 48/48 flag-on no worse than their own baseline. A p kernel reference is unavailable.
[Coupon witness diagnosis](/private/tmp/s5-run34/witness/diagnosis.md) · [Final coupon witnesses](/private/tmp/s5-run34/witness/v2-summary.md)

## Production decision

All six posted zero gates are zero on all three schedules. Bracket and Mold exit 0. Manifold exits 101 because posted non-cutting time increased from 891.302 to 943.173 s, against 844.841 s for the kernel. Its fed links increased from 714.178 to 768.512 s and its rapids decreased from 177.125 to 174.660 s. The posted bite blocks account for about 63.592 s of fed retrace and return at the posted block timing, before crediting ordinary routing changes. Bracket and Mold bite retraces account for about 14.611 and 35.556 s respectively. [Posted bite timing](/private/tmp/s5-run34/metrics/posted-bites.json)

The earlier bounded build passed three single-chord Bracket bites in the planning chart which the nominal posted geometry refused, one on each of L0–L2. The final build applies the same world-space geometry to bite candidates and prior-cut retrace edges before commit. It removes all three omissions, with the accepted posted motion and measured residue unchanged from that earlier build.

The separate Run 31 planar replay evaluated all 37 final floors. Wrong-direction length is zero throughout. Unrecorded above-normal length is exact on 36 floors. Manifold L2 improves from 0.15849267635685094 to 0.08826030020902832 mm. The untouched Bracket and Mold kernel non-cutting thresholds are 622.616992 and 542.650560 s. None of the 37 levels gained residue against its default.

Default-off path, tag, allowance, and incoming-transfer bytes match the exact 0f6506d6 baseline on all 37 production levels. Four focused wavefront tests passed and one section-dump test was ignored by its declared fixture requirement. The cached production camcheck SHA-256 is c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3. Its production source scopes matched the pinned cached-build revision. The final tested planner is 677cbae2c51f2476bdc5d42fc824d98b49acc276ef3786b11ad7177b3578c3e1. [Gate receipts](/private/tmp/s5-run34/v3-gates)

## Fixed Run 33c targets

| Patch | Isolation residue before → after | Whole-schedule residue before → after | Added coverage |
| --- | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 14.001 → 14.001 mm² | 14.001 → 14.001 mm² | 0.000 mm² |
| Manifold L2 bridge 2 | 11.206 → 11.206 mm² | 11.206 → 11.206 mm² | 0.000 mm² |
| Mold L11 pinch | 83.259 → 83.259 mm² | 83.259 → 83.259 mm² | 0.000 mm² |

The Manifold L2 level gains 6.768 mm² in other stock. Its two posted bite blocks were far enough from the bridges that neither cutter sweep touched a fixed target cell. The level exhausted its heading budget before the later bordering passes that had worked in Run 33c. The trace of the bounded build records 139 late calls with zero station attempts after integer division left one unspendable probe. On Mold L11 the independent guard restored the scout path after two proposals added about 0.0625 mm of unrecorded above-normal engagement. [Fixed patch audit](/private/tmp/s5-run34/metrics/final-patches.json)

The final cleanup kept the original count of short cut runs in every accepted patch and selected zero consecutive merges. This is separate from the full evaluator tiny-move totals in the tables. The per-patch planner section reports the measured search time for each committed block; it excludes unsuccessful patches and scout/replan time. Individual receipts preserve their own plan time, heading probes, memo hits and stop counts. [Accepted whole-schedule block ledger](/private/tmp/s5-run34/metrics/posted-bites.json)

## Machinist views

- [Mold L11, whole level](mold-l11-before-after.png)
- [Manifold L2, both bridges](manifold-l2-bridges-before-after.png)

## Source audit

The new search, mask and swept-route implementations are in bites.rs, bite_step.rs, bite_mask.rs and bite_routes.rs. The changed planner and evaluator hooks are listed above. The source diff passed the fixture-literal and coordinate scan. Production and split.rs have no diff, and SPLIT_ENABLED remains false.

## Coupon gates

All rows use the same coupon transform inputs before and after. Cutting and non-cutting seconds use independent section timing on these unposted coupons. Crossings are telemetry. Gate changes show every nonzero independent motion check.

### e-one-boss

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | 116.587 | 93.568 → 62.692 | 115.915 → 118.190 | 74.895 → 79.603 | 301 → 570 | 0 → 21 | 0.2731 → 0.2663 | 31.633 → 89.149 | zero → uncleared_link_chords=298 | match |
| rotate | 124.708 | 93.568 → 93.568 | 115.915 → 115.915 | 74.895 → 74.895 | 301 → 301 | 0 → 0 | 0.2731 → 0.2731 | 31.630 → 60.711 | zero → zero | match |
| shift | 94.808 | 93.568 → 62.692 | 115.915 → 118.190 | 74.895 → 79.603 | 301 → 570 | 0 → 21 | 0.2731 → 0.2663 | 31.608 → 89.208 | zero → uncleared_link_chords=298 | match |
| mirror | 117.255 | 139.210 → 139.210 | 114.366 → 114.366 | 74.122 → 74.122 | 302 → 302 | 0 → 0 | 0.4320 → 0.4320 | 57.942 → 88.619 | zero → zero | match |
| double | 491.168 | 374.273 → 250.770 | 219.419 → 222.869 | 111.187 → 118.062 | 301 → 570 | 0 → 21 | 0.2731 → 0.2663 | 31.637 → 88.332 | zero → uncleared_link_chords=298 | match |
| wall-plus | 104.880 | 133.146 → 133.146 | 117.009 → 117.009 | 76.291 → 76.291 | 309 → 309 | 0 → 0 | 0.2386 → 0.2386 | 57.659 → 88.421 | zero → zero | match |
| wall-minus | 775.969 | 159.073 → 113.062 | 94.725 → 96.313 | 60.681 → 66.321 | 205 → 571 | 0 → 34 | 0.0574 → 0.2339 | 9.740 → 30.520 | zero → uncleared_link_chords=444 | match |
| dump | 845.991 | 138.278 → 138.278 | 97.446 → 97.446 | 59.108 → 59.108 | 216 → 216 | 0 → 0 | 0.2824 → 0.2824 | 7.886 → 23.270 | zero → zero | match |

### o-boss-bridge

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | 170.631 | 154.644 → 154.644 | 114.103 → 114.103 | 71.001 → 71.001 | 286 → 286 | 0 → 0 | 0.4944 → 0.4944 | 49.331 → 71.757 | zero → zero | match |
| rotate | 180.633 | 154.644 → 154.644 | 114.103 → 114.103 | 71.001 → 71.001 | 286 → 286 | 0 → 0 | 0.4944 → 0.4944 | 49.401 → 71.100 | zero → zero | match |
| shift | 178.506 | 154.644 → 154.644 | 114.103 → 114.103 | 71.001 → 71.001 | 286 → 286 | 0 → 0 | 0.4944 → 0.4944 | 50.190 → 72.085 | zero → zero | match |
| mirror | 144.483 | 156.489 → 122.062 | 113.789 → 114.362 | 70.969 → 74.458 | 284 → 528 | 0 → 31 | 0.5425 → 0.5064 | 51.840 → 122.622 | zero → uncleared_link_chords=339 | match |
| double | 697.148 | 618.574 → 618.574 | 216.431 → 216.431 | 104.521 → 104.521 | 286 → 286 | 0 → 0 | 0.4944 → 0.4944 | 50.466 → 71.847 | zero → zero | match |
| wall-plus | 180.633 | 161.306 → 93.973 | 112.323 → 113.012 | 70.262 → 80.435 | 285 → 921 | 0 → 79 | 0.5228 → 0.6506 | 51.250 → 118.803 | zero → uncleared_link_chords=754 | match |
| wall-minus | 170.692 | 194.142 → 194.142 | 108.429 → 108.429 | 66.798 → 66.798 | 274 → 274 | 0 → 0 | 0.2814 → 0.2814 | 51.631 → 78.251 | zero → zero | match |
| dump | 149.695 | 153.378 → 153.378 | 114.851 → 114.851 | 72.036 → 72.036 | 283 → 283 | 0 → 0 | 0.6868 → 0.6868 | 43.507 → 68.262 | zero → zero | match |

**Coupon t** has no fixture or receipt.

**Coupon u** has no fixture or receipt.

### p-island-funnel

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | — | 373.518 → 373.518 | 109.600 → 109.600 | 33.999 → 33.999 | 47 → 47 | 55 → 55 | 0.0000 → 0.0000 | 7.147 → 29.783 | zero → zero | match |
| rotate | — | 373.518 → 373.518 | 109.600 → 109.600 | 33.999 → 33.999 | 47 → 47 | 55 → 55 | 0.0000 → 0.0000 | 7.118 → 25.532 | zero → zero | match |
| shift | — | 373.518 → 373.518 | 109.600 → 109.600 | 33.999 → 33.999 | 47 → 47 | 55 → 55 | 0.0000 → 0.0000 | 7.062 → 25.546 | zero → zero | match |
| mirror | — | 350.499 → 350.499 | 114.092 → 114.092 | 36.990 → 36.990 | 56 → 56 | 70 → 70 | 0.0224 → 0.0224 | 6.526 → 21.143 | over_finishing_limit_mm=0.181815 → over_finishing_limit_mm=0.181815 | match |
| double | — | 1494.070 → 1494.070 | 216.533 → 216.533 | 54.859 → 54.859 | 47 → 47 | 55 → 55 | 0.0000 → 0.0000 | 7.093 → 25.684 | zero → zero | match |
| wall-plus | — | 372.981 → 372.981 | 110.558 → 110.558 | 33.709 → 33.709 | 44 → 44 | 62 → 62 | 0.0000 → 0.0000 | 9.352 → 25.038 | zero → zero | match |
| wall-minus | — | 377.517 → 377.517 | 112.590 → 112.590 | 35.135 → 35.135 | 51 → 51 | 72 → 72 | 0.0224 → 0.0224 | 6.429 → 18.595 | zero → zero | match |
| dump | — | 342.703 → 342.703 | 115.169 → 115.169 | 37.513 → 37.513 | 62 → 62 | 90 → 90 | 0.0128 → 0.0128 | 7.989 → 23.941 | zero → zero | match |

### r-boss-wall-corner

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | 54.870 | 53.991 → 53.991 | 41.731 → 41.731 | 26.646 → 26.646 | 106 → 106 | 0 → 0 | 0.1186 → 0.1186 | 17.957 → 28.252 | zero → zero | match |
| rotate | 62.587 | 53.991 → 53.991 | 41.731 → 41.731 | 26.646 → 26.646 | 106 → 106 | 0 → 0 | 0.1186 → 0.1186 | 17.904 → 28.614 | zero → zero | match |
| shift | 71.191 | 53.991 → 53.991 | 41.731 → 41.731 | 26.646 → 26.646 | 106 → 106 | 0 → 0 | 0.1186 → 0.1186 | 17.890 → 28.422 | zero → zero | match |
| mirror | 87.003 | 57.621 → 13.720 | 35.215 → 38.006 | 22.041 → 32.523 | 83 → 733 | 0 → 292 | 0.6952 → 0.6889 | 6.559 → 14.863 | zero → uncleared_link_chords=730 | match |
| double | 220.148 | 215.965 → 215.965 | 79.040 → 79.040 | 39.302 → 39.302 | 106 → 106 | 0 → 0 | 0.1186 → 0.1186 | 17.861 → 28.136 | zero → zero | match |
| wall-plus | 75.568 | 47.065 → 20.786 | 51.442 → 47.227 | 33.284 → 35.379 | 144 → 536 | 0 → 99 | 0.1711 → 0.4702 | 37.528 → 81.508 | zero → uncleared_link_chords=421 | match |
| wall-minus | 48.401 | 48.059 → 28.942 | 46.161 → 41.586 | 28.709 → 29.257 | 119 → 406 | 0 → 38 | 0.6487 → 0.6373 | 24.574 → 52.975 | zero → uncleared_link_chords=335 | match |
| dump | 51.812 | 48.709 → 46.397 | 52.614 → 49.772 | 34.373 → 34.478 | 147 → 290 | 0 → 103 | 0.3579 → 0.2819 | 37.721 → 86.344 | zero → uncleared_link_chords=141 | match |

### f-two-bosses

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | 43.945 | 25.866 → 17.394 | 81.115 → 80.233 | 48.581 → 50.380 | 167 → 323 | 0 → 65 | 0.2994 → 0.2747 | 7.966 → 25.040 | zero → uncleared_link_chords=223 | match |
| rotate | 46.397 | 25.866 → 25.866 | 81.115 → 81.115 | 48.581 → 48.581 | 167 → 167 | 0 → 0 | 0.2994 → 0.2994 | 7.965 → 20.023 | zero → zero | match |
| shift | 46.301 | 25.866 → 17.394 | 81.115 → 80.233 | 48.581 → 50.380 | 167 → 323 | 0 → 65 | 0.2994 → 0.2747 | 7.966 → 24.859 | zero → uncleared_link_chords=223 | match |
| mirror | 52.330 | 27.396 → 18.923 | 80.601 → 79.752 | 48.438 → 50.242 | 165 → 321 | 0 → 72 | 0.2849 → 0.2461 | 8.149 → 24.963 | zero → uncleared_link_chords=214 | match |
| double | 215.262 | 103.465 → 69.574 | 154.938 → 152.879 | 72.659 → 75.480 | 167 → 323 | 0 → 65 | 0.2994 → 0.2747 | 8.016 → 24.881 | zero → uncleared_link_chords=223 | match |
| wall-plus | 43.444 | 26.596 → 18.193 | 81.940 → 80.770 | 47.957 → 49.874 | 166 → 341 | 0 → 50 | 0.3121 → 0.2854 | 8.583 → 25.611 | zero → uncleared_link_chords=202 | match |
| wall-minus | 42.891 | 33.170 → 33.170 | 83.802 → 83.802 | 48.269 → 48.269 | 171 → 171 | 0 → 0 | 0.1809 → 0.1809 | 8.980 → 20.787 | zero → zero | match |
| dump | 39.243 | 29.461 → 21.226 | 80.187 → 77.878 | 45.737 → 46.689 | 162 → 321 | 0 → 55 | 0.3392 → 0.3115 | 7.299 → 20.900 | zero → uncleared_link_chords=212 | match |

### d-off-centre-rectangle

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | 6.553 | 1.230 → 0.598 | 54.265 → 55.469 | 27.639 → 29.534 | 82 → 92 | 0 → 2 | 0.3908 → 0.3864 | 2.078 → 6.716 | zero → uncleared_link_chords=22 | match |
| rotate | 6.553 | 1.230 → 0.598 | 54.265 → 55.469 | 27.639 → 29.536 | 82 → 92 | 0 → 2 | 0.3908 → 0.3829 | 2.080 → 6.770 | zero → uncleared_link_chords=22 | match |
| shift | 6.553 | 1.230 → 0.598 | 54.265 → 55.469 | 27.639 → 29.534 | 82 → 92 | 0 → 2 | 0.3908 → 0.3864 | 2.102 → 6.659 | zero → uncleared_link_chords=22 | match |
| mirror | 6.553 | 1.230 → 0.598 | 54.610 → 55.814 | 27.738 → 29.633 | 84 → 94 | 0 → 2 | 0.3456 → 0.3421 | 2.152 → 6.959 | zero → uncleared_link_chords=22 | match |
| double | 26.214 | 4.922 → 2.391 | 104.467 → 106.731 | 41.401 → 44.722 | 82 → 92 | 0 → 2 | 0.3908 → 0.3864 | 2.104 → 6.740 | zero → uncleared_link_chords=22 | match |
| wall-plus | 6.553 | 1.266 → 0.668 | 53.229 → 54.433 | 27.354 → 29.249 | 83 → 93 | 0 → 2 | 0.4290 → 0.4236 | 2.125 → 6.397 | zero → uncleared_link_chords=22 | match |
| wall-minus | 6.553 | 1.863 → 1.863 | 58.601 → 58.601 | 30.270 → 30.270 | 89 → 89 | 0 → 0 | 0.0356 → 0.0356 | 2.691 → 7.341 | zero → zero | match |
| dump | 6.553 | 1.556 → 0.598 | 52.240 → 54.446 | 26.950 → 30.695 | 83 → 97 | 0 → 3 | 0.3156 → 0.3052 | 2.012 → 5.876 | zero → uncleared_link_chords=33 | match |

| Coupon | Candidate measured | Motion held | Residue no worse | Flag-off canonical parity | Flag-on canonical parity |
| --- | --- | --- | --- | --- | --- |
| e-one-boss | 8/8 | 4/8 | 8/8 | 8/8 | 4/8 |
| o-boss-bridge | 8/8 | 6/8 | 8/8 | 8/8 | 6/8 |
| t | 0/8 | — | — | — | — |
| u | 0/8 | — | — | — | — |
| p-island-funnel | 8/8 | 8/8 | 8/8 | 8/8 | 8/8 |
| r-boss-wall-corner | 8/8 | 4/8 | 8/8 | 8/8 | 4/8 |
| f-two-bosses | 8/8 | 2/8 | 8/8 | 8/8 | 2/8 |
| d-off-centre-rectangle | 8/8 | 1/8 | 8/8 | 8/8 | 1/8 |

## Isolated floors

Posted zero checks are engaged link, wrong-direction, rapid collisions, entry violations, omitted cuts, and omitted entries. Posted schedule timing comes from production camcheck. For isolation without a posted result, timing uses the receipt’s per-level evaluation. The independent residue values come from the R/64 comparison receipts. Allowance share sums recorded length over lateral cut length.

| Case | Residue mm² | Cut s | Kernel cut s | Non-cut s | Kernel non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Posted gates | Camcheck exit | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| manifold-l2 | 224.578 → 217.811 | 50.396 → 50.272 | — | 95.363 → 93.035 | — | 362 → 466 | 0 → 32 | 0.3739 → 0.3870 | 44.326 → 91.527 | — → — | — → — | 1/1 |
| mold-l11 | 344.962 → 344.962 | 102.502 → 102.502 | — | 69.183 → 69.183 | — | 120 → 120 | 195 → 195 | 0.0130 → 0.0130 | 17.953 → 42.963 | — → — | — → — | 1/1 |
| mold-l12 | 209.153 → 143.016 | 82.208 → 84.446 | — | 76.546 → 78.629 | — | 95 → 308 | 158 → 180 | 0.0701 → 0.0212 | 11.040 → 36.803 | — → — | — → — | 1/1 |
| mold-l4 | 66.823 → 0.000 | 0.937 → 2.158 | — | 1.042 → 2.079 | — | 4 → 1 | 0 → 0 | 0.0000 → 0.0000 | 0.082 → 0.497 | — → — | — → — | 1/1 |

### manifold-l2

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 2 | 184.535 | 224.578 → 217.811 | 50.396 → 50.272 | 95.363 → 93.035 | 362 → 466 | 0 → 32 | 0.3739 → 0.3870 | 44.326 → 91.527 | 0.000000000 → 0.000000000 | 0.158492676 → 0.088260300 | changed | uncleared_link_chords=81, over_normal_unrecorded_mm=0.158493 → uncleared_link_chords=202, over_normal_unrecorded_mm=0.0882603 |

### mold-l11

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 11 | 170.886 | 344.962 → 344.962 | 102.502 → 102.502 | 69.183 → 69.183 | 120 → 120 | 195 → 195 | 0.0130 → 0.0130 | 17.953 → 42.963 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=6 → uncleared_link_chords=6 |

### mold-l12

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 12 | 122.625 | 209.153 → 143.016 | 82.208 → 84.446 | 76.546 → 78.629 | 95 → 308 | 158 → 180 | 0.0701 → 0.0212 | 11.040 → 36.803 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → uncleared_link_chords=421 |

### mold-l4

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 4 | 0.000 | 66.823 → 0.000 | 0.937 → 2.158 | 1.042 → 2.079 | 4 → 1 | 0 → 0 | 0.0000 → 0.0000 | 0.082 → 0.497 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → uncleared_link_chords=35 |

## Whole schedules

Posted zero checks are engaged link, wrong-direction, rapid collisions, entry violations, omitted cuts, and omitted entries. Posted schedule timing comes from production camcheck. For isolation without a posted result, timing uses the receipt’s per-level evaluation. The independent residue values come from the R/64 comparison receipts. Allowance share sums recorded length over lateral cut length.

| Case | Residue mm² | Cut s | Kernel cut s | Non-cut s | Kernel non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Posted gates | Camcheck exit | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| bracket | 26.314 → 11.127 | 832.810 → 836.114 | 718.469 | 139.840 → 154.424 | 622.617 | 85 → 601 | 39 → 237 | 0.1153 → 0.1151 | 38.146 → 52.107 | zero → zero | 0 → 0 | 7/7 |
| mold | 781.102 → 645.829 | 1810.326 → 1820.692 | 922.710 | 255.232 → 286.795 | 542.651 | 292 → 594 | 12249 → 12279 | 0.0130 → 0.0057 | 48.082 → 107.088 | zero → zero | 0 → 0 | 18/18 |
| manifold | 1031.616 → 904.447 | 1285.999 → 1302.943 | 1339.354 | 891.302 → 943.173 | 844.841 | 2362 → 3817 | 56 → 228 | 0.2610 → 0.2656 | 212.303 → 432.793 | zero → zero | 101 → 101 | 12/12 |

### bracket

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 17.262 | 8.771 → 3.709 | 222.896 → 223.998 | 26.753 → 31.829 | 22 → 194 | 9 → 75 | 0.1409 → 0.1406 | 14.094 → 18.394 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → uncleared_link_chords=152 |
| 1 | 14.959 | 8.771 → 3.709 | 243.362 → 244.464 | 38.573 → 43.208 | 25 → 197 | 9 → 75 | 0.1295 → 0.1292 | 6.351 → 12.681 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → uncleared_link_chords=152 |
| 2 | 13.975 | 8.771 → 3.709 | 87.355 → 88.456 | 24.158 → 29.033 | 29 → 201 | 18 → 84 | 0.3418 → 0.3396 | 2.317 → 5.216 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=1 → uncleared_link_chords=153 |
| 3 | 0.000 | 0.000 → 0.000 | 78.244 → 78.244 | 16.274 → 16.272 | 3 → 3 | 1 → 1 | 0.0000 → 0.0000 | 0.962 → 0.932 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 4 | 0.000 | 0.000 → 0.000 | 84.883 → 84.883 | 17.573 → 17.573 | 4 → 4 | 1 → 1 | 0.0000 → 0.0000 | 0.958 → 0.932 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 5 | 0.000 | 0.000 → 0.000 | 79.552 → 79.552 | 15.021 → 15.021 | 2 → 2 | 1 → 1 | 0.0000 → 0.0000 | 13.303 → 13.801 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 6 | 0.000 | 0.000 → 0.000 | 36.518 → 36.518 | 1.487 → 1.487 | 0 → 0 | 0 → 0 | 0.2392 → 0.2392 | 0.161 → 0.150 | 0.000000000 → 0.000000000 | 0.072682341 → 0.072682341 | match | over_normal_unrecorded_mm=0.0726823 → over_normal_unrecorded_mm=0.0726823 |

### mold

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 0.000 | 10.195 → 10.195 | 48.917 → 48.917 | 1.895 → 1.895 | 0 → 0 | 2796 → 2796 | 0.0000 → 0.0000 | 0.100 → 0.101 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 1 | 0.000 | 9.088 → 9.088 | 77.484 → 77.484 | 2.902 → 2.902 | 5 → 5 | 9027 → 9027 | 0.0000 → 0.0000 | 0.157 → 0.157 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 2 | 0.000 | 0.000 → 0.000 | 12.346 → 12.346 | 0.645 → 0.645 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0.038 → 0.038 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 3 | 47.294 | 100.037 → 100.037 | 471.179 → 471.179 | 43.127 → 43.127 | 29 → 29 | 58 → 58 | 0.0000 → 0.0000 | 8.065 → 16.489 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=4 → uncleared_link_chords=4 |
| 4 | 0.000 | 66.823 → 0.000 | 2.027 → 6.815 | 1.599 → 6.555 | 4 → 1 | 0 → 0 | 0.0000 → 0.0000 | 0.083 → 0.496 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → uncleared_link_chords=35 |
| 5 | 0.000 | 13.482 → 13.482 | 3.940 → 3.940 | 1.447 → 1.590 | 7 → 7 | 0 → 0 | 0.0000 → 0.0000 | 0.056 → 0.055 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=2 → uncleared_link_chords=2 |
| 6 | 0.000 | 0.000 → 0.000 | 433.715 → 433.715 | 41.340 → 41.340 | 4 → 4 | 15 → 15 | 0.0000 → 0.0000 | 8.899 → 9.489 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 7 | 0.000 | 12.639 → 12.639 | 1.883 → 1.883 | 0.879 → 0.879 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0.023 → 0.024 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 8 | 0.000 | 0.000 → 0.000 | 5.085 → 5.085 | 0.600 → 0.600 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0.037 → 0.036 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 9 | 0.009 | 0.000 → 0.000 | 2.296 → 2.296 | 0.655 → 0.655 | 1 → 1 | 0 → 0 | 0.0000 → 0.0000 | 0.023 → 0.022 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 10 | 0.009 | 2.707 → 2.707 | 1.096 → 1.096 | 0.429 → 0.429 | 1 → 1 | 0 → 0 | 0.0000 → 0.0000 | 0.016 → 0.017 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 11 | 170.886 | 344.962 → 344.962 | 386.074 → 386.074 | 70.031 → 70.031 | 120 → 120 | 195 → 195 | 0.0130 → 0.0130 | 18.320 → 42.319 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=6 → uncleared_link_chords=6 |
| 12 | 122.625 | 209.153 → 143.016 | 314.906 → 319.675 | 74.186 → 86.942 | 95 → 308 | 158 → 180 | 0.0701 → 0.0212 | 11.679 → 35.505 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → uncleared_link_chords=421 |
| 13 | 5.335 | 7.436 → 5.124 | 12.735 → 13.543 | 3.792 → 17.672 | 8 → 100 | 0 → 8 | 0.0000 → 0.0000 | 0.148 → 1.904 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → uncleared_link_chords=212 |
| 14 | 3.322 | 3.788 → 3.788 | 3.565 → 3.565 | 2.601 → 2.428 | 8 → 8 | 0 → 0 | 0.0000 → 0.0000 | 0.042 → 0.044 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 15 | 0.791 | 0.791 → 0.791 | 2.804 → 2.804 | 2.522 → 2.522 | 9 → 9 | 0 → 0 | 0.0000 → 0.0000 | 0.025 → 0.025 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 16 | 0.000 | 0.000 → 0.000 | 0.000 → 0.000 | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0.008 → 0.010 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 17 | 0.000 | 0.000 → 0.000 | 30.274 → 30.274 | 6.581 → 6.581 | 1 → 1 | 0 → 0 | 0.0000 → 0.0000 | 0.363 → 0.356 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=1 → uncleared_link_chords=1 |

### manifold

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 40.289 | 47.039 → 24.469 | 223.187 → 228.796 | 64.401 → 78.982 | 128 → 615 | 28 → 38 | 0.1714 → 0.1727 | 4.422 → 10.839 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=4 → uncleared_link_chords=216 |
| 1 | 2.549 | 0.000 → 0.000 | 195.041 → 195.041 | 63.697 → 63.698 | 121 → 121 | 18 → 18 | 0.2395 → 0.2395 | 4.112 → 9.637 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=1 → uncleared_link_chords=1 |
| 2 | 184.535 | 224.578 → 217.811 | 161.578 → 160.829 | 109.523 → 110.839 | 362 → 466 | 0 → 32 | 0.3739 → 0.3870 | 44.828 → 92.921 | 0.000000000 → 0.000000000 | 0.158492676 → 0.088260300 | changed | uncleared_link_chords=81, over_normal_unrecorded_mm=0.158493 → uncleared_link_chords=202, over_normal_unrecorded_mm=0.0882603 |
| 3 | 190.696 | 231.750 → 204.662 | 154.466 → 156.981 | 126.591 → 135.777 | 396 → 618 | 0 → 41 | 0.3638 → 0.3848 | 47.855 → 91.130 | 0.000000000 → 0.000000000 | 0.180836744 → 0.180836744 | match | uncleared_link_chords=168, over_normal_unrecorded_mm=0.180837, over_finishing_limit_mm=0.0878086 → uncleared_link_chords=418, over_normal_unrecorded_mm=0.180837, over_finishing_limit_mm=0.0878086 |
| 4 | 22.931 | 26.367 → 26.367 | 6.461 → 6.461 | 5.852 → 5.999 | 21 → 21 | 3 → 3 | 0.0000 → 0.0000 | 0.076 → 0.075 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=1 → uncleared_link_chords=1 |
| 5 | 154.793 | 169.541 → 98.798 | 156.558 → 166.127 | 154.148 → 181.704 | 426 → 1069 | 0 → 89 | 0.4003 → 0.4048 | 35.461 → 66.032 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=336 → uncleared_link_chords=1110 |
| 6 | 188.288 | 168.390 → 168.390 | 155.363 → 155.363 | 158.596 → 158.363 | 437 → 436 | 0 → 0 | 0.3520 → 0.3520 | 36.070 → 80.232 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=372 → uncleared_link_chords=364 |
| 7 | 170.367 | 163.775 → 163.775 | 148.460 → 148.460 | 168.430 → 167.745 | 448 → 448 | 0 → 0 | 0.3805 → 0.3805 | 38.892 → 81.341 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=453 → uncleared_link_chords=453 |
| 8 | 0.000 | 0.044 → 0.044 | 21.239 → 21.239 | 9.265 → 9.265 | 5 → 5 | 1 → 1 | 0.0000 → 0.0000 | 0.125 → 0.125 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=2 → uncleared_link_chords=2 |
| 9 | 0.000 | 0.044 → 0.044 | 21.216 → 21.216 | 9.928 → 9.928 | 6 → 6 | 2 → 2 | 0.0000 → 0.0000 | 0.153 → 0.154 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=2 → uncleared_link_chords=2 |
| 10 | 0.000 | 0.044 → 0.044 | 21.216 → 21.216 | 10.170 → 10.170 | 6 → 6 | 2 → 2 | 0.0000 → 0.0000 | 0.153 → 0.154 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=3 → uncleared_link_chords=3 |
| 11 | 0.000 | 0.044 → 0.044 | 21.216 → 21.216 | 10.700 → 10.700 | 6 → 6 | 2 → 2 | 0.0000 → 0.0000 | 0.156 → 0.153 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=3 → uncleared_link_chords=3 |

## Bite receipts

| Scope | Case | Level | Committed patches | Bites | Posted blocks | Removed cells | Short cut runs | Merged pairs | Patch planning s | Posting refusals |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| isolation | manifold-l2 | 2 | 2 | 38 | 2 | 942 | 38 → 38 | 0 | 0.974 | — |
| isolation | mold-l12 | 12 | 2 | 77 | 2 | 8446 | 77 → 77 | 0 | 3.540 | — |
| isolation | mold-l4 | 4 | 1 | 1 | 1 | 7971 | 0 → 0 | 0 | 0.401 | — |
| samples | bracket | 0 | 1 | 52 | 1 | 572 | 52 → 52 | 0 | 0.665 | — |
| samples | bracket | 1 | 1 | 52 | 1 | 572 | 52 → 52 | 0 | 0.727 | — |
| samples | bracket | 2 | 1 | 52 | 1 | 572 | 52 → 52 | 0 | 0.798 | — |
| samples | mold | 4 | 1 | 1 | 1 | 7971 | 0 → 0 | 0 | 0.398 | — |
| samples | mold | 12 | 2 | 77 | 2 | 8446 | 77 → 77 | 0 | 3.208 | — |
| samples | mold | 13 | 2 | 33 | 2 | 356 | 33 → 33 | 0 | 1.602 | — |
| samples | manifold | 0 | 1 | 161 | 1 | 2751 | 161 → 161 | 0 | 0.584 | — |
| samples | manifold | 2 | 2 | 38 | 2 | 942 | 38 → 38 | 0 | 0.981 | — |
| samples | manifold | 3 | 3 | 89 | 3 | 2897 | 89 → 89 | 0 | 1.396 | — |
| samples | manifold | 5 | 3 | 254 | 3 | 7664 | 254 → 254 | 0 | 2.598 | — |
