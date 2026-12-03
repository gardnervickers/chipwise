# Run 36 — posting coverage, certificate frame and bite strokes

All sample cut chords survived the production post. All six zero gates pass on all three opt-in samples. Manifold exits 101 on its non-cutting time gate and adds independent wrong-direction and over-normal length. The opt-in coupon path still has five posted omission cases and a rotated-coupon engagement regression. The fixed Mold L11 pinch remains. `S5_BITES` stays opt-in.

| Sample | Residue off → on / kernel (mm²) | Non-cutting off → on / kernel (s) | Plan off → on (s) | Independent wrong / over off → on (mm) | Camcheck off → on |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 26.314 → 36.483 / 46.195 | 139.840 → 142.241 / 622.617 | 51.367 → 171.961 | 0.000000 / 0.072682 → 0.000000 / 0.072682 | 0 → 0 |
| Mold | 781.102 → 730.626 / 350.271 | 255.232 → 264.517 / 542.651 | 72.932 → 369.522 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 0 → 0 |
| Manifold | 1031.616 → 1028.276 / 954.448 | 891.302 → 911.642 / 844.841 | 276.408 → 963.656 | 0.000000 / 0.339329 → 0.699375 / 2.248905 | 101 → 101 |

The comparison baseline is `1c1ae02e` (Run 34b). The checkout started at `e8f62a79`, which adds the Run 34c measurement files. The two commits have identical planner and production sources. The candidate stays behind `S5_BITES=1`.

## Posting

- Mold L12 source chord 16132 was the last cut of a bordering pass. The very next bite edge reverses it. The posted path had the same forward geometry as a fed link, but the bite could only find earlier posted Cut edges. The inflated disc could not clear the reverse edge. The nominal section capsule and continuous scheduled-stock strip both could. Omitting that bite removed the stock history needed by five subsequent ordinary cuts and the second bite's anchor. Posting now preserves exact support chords named by a bite. If the original proof changed, the dry run also accepts a separately proved true-radius section capsule and scheduled-stock sweep or strip. When the actual tool has moved, it can reconnect to the old anchor only with ordinary certified travel, before committing the dry run.
- The Manifold L6 tool reached its original wall station, then could not follow three wall rail edges marked as air. They passed the section clearance test and failed the scheduled-stock travel test. The selected prefix's continuous-stock cut probes measured 2.5–4.0° of real engagement. Before opt-in planning commits a wall trial's declared air, it now checks that each such destination can connect or has a certified axial arrival, replaying preceding cuts into that trial's chronological stock. This correction refuses the dead-end wall trial before treating its downstream cuts as committed. It leaves the interior and travel guard thresholds intact.
- The isolated before/after reproductions removed the omissions at both sites. Mold L12 retained all seven bite blocks and matched all 18,609 planned cut chords, including 110 explicitly proved removal-free fed replays. Manifold L6 matched all 5,081 source chords in the fixed plan. These are isolated diagnostics. The whole-schedule gates below are the production result.
- The coverage test follows each nondegenerate source chord through the opt-in `S5_TRACE_CUT_COVERAGE` mapping and the decoded production NC. It checks exact covered endpoints, including source subdivisions the post merges. The default allows already certified Cut→Link demotions when the actual exact chord is retained as a removal-free feed. The test keeps those separate from cuts. Zero omission totals alone are insufficient. Dropping an explicit source map or a decoded movement independently fails the test.

The final coupon run still exposes two distinct classes of posting failures. The scheduler can lose ordinary cuts even with unchanged default paths. A bite can then lose its supporting sweep, or its intrinsic recheck can fail on the changed stock. The NC check distinguishes omitted source chords from failures in the reconstructed post.

| Posted e variant | Default omitted cuts | Opt-in omitted ordinary cuts | Opt-in omitted bite cuts | Earliest evidence |
| --- | ---: | ---: | ---: | --- |
| Mirror | 710 | 629 | 82 | 311 ordinary omissions before the first bite. Two bite blocks lose the floor sweep and two fail the intrinsic recheck. |
| Wall-plus | 267 | 440 | 56 | 394 ordinary omissions before the first bite. One bite block loses the floor sweep and one fails the intrinsic recheck. |
| Wall-minus | 627 | 613 | 0 | All opt-in omissions have the same endpoints in the historical default missing set. Its one bite block posts. |

## Certificate frame

Fetched `origin/claude/project-thread-8xhrlm` into a scratch Git mirror. The box's intrinsic change is `f3066368`, present at the fetched tip `8b521935`. The box runs the section gauge and access in `Chart::map_level`, while leaving the physical scheduled-stock query in the emitted chart. Run 36 uses that same stock-centred, geometry-ranked intrinsic chart and quantization for the opt-in `CutReplay` certificate, bites, incremental access raster, and posting. No branch merge or unrelated stepper code was needed. The independent replay remains a separate measurement. The original world material still supplies legacy diagnostics and does not veto the intrinsic travel certificate.

The frame-only diagnostic tested every e and o variant before changing stroke shape. The chart replay reported zero wrong-direction and over-normal length on all 16. The separate world replay still found a rotation difference.

| Diagnostic route | Other seven variants' wrong / over (mm) | Rotate wrong / over, 34b → intrinsic-frame build (mm) | Confirmed bite witness length |
| --- | ---: | ---: | ---: |
| e | 0 / 0 each | 0.650305 / 2.139870 → 0.468750 / 2.235548 | 0.343750 mm with real wrong-side occupancy |
| o | 0 / 0 each | 0.146682 / 1.677217 → 0.302932 / 1.677217 | No new wrong-side occupancy in the continuous probe |

Every identified bite witness occurred on a stroke below `R/2`. Compare this intermediate section-only experiment with the final posted coupon gate below. A shared section chart does not imply agreement with the independent world replay.

## Whole strokes

- The planner seeds connected eligible leftovers at **R²/4** and visits the larger initial patches first. It evaluates at most the existing per-patch heading allotment. It projects each target onto the live section raster at commit.
- The candidate sweep simulates each completed station-heading draft against its own tentative chronological stock. It ranks only complete strokes by target removal per fed millimetre, including the exact backtrack and access distance. It recomputes the choices after accepting a stroke. An exhausted heading sweep supplies no incomplete fallback.
- The minimums are named as **R/2 length** and **R²/20 removal**. The aim is **two thirds of the original engagement angle** with small width corrections from the existing shape guard. It keeps normal certification and leaves sub-minimum, sliver-producing and unresolved follow-ups as stock. The stroke family retains the first direction and advances its stock-side bank coordinate inward. Distinct chained strokes still require exact swept access.
- The previously attempted sweep compaction and pair merge were removed from the opt-in bite driver. Stroke receipts contain the lead source index, measured length and area, peak, continuation stop, and patch position. The shared cleanup count measures passes that remove slivers alone. The short-or-low-removal count is a broader diagnostic. Wall skin is measured against the frozen roughing reference.

The final ordinary `e` and `o` rotate paths emit no bites. Their independent angular lengths match default exactly. The new `p` mirror witness is 0.083833 mm on ordinary wall chord 17936. The default contains the exact same chord at 17624. At its endpoint the independent gauge rises from 41° to 50.408° against a 50.130° ceiling. The exact-capsule proxy changes from 29.5° to 39°, which also shows changed prior stock. Holding the opt-in path fixed and suppressing just the bite stamps leaves the witness unchanged. This points to changes in the preceding ordinary path rather than a load on the bite itself. `p` mirror has zero posted omissions, so this independent regression counts against acceptance.

## Planning cost

Manifold L0 spends 411.794 s in the candidate level planner, up from 12.885 s with 34b opt-in. The scheduled pass check fires 51,187 times against 2,036, while acceptances fall from 1,847 to 1,814. Candidate inventory accounts for 317 no-arrival returns, zero `posted_pass_load_refused` hits, and 49,056 other refusals. The remaining return site is the new provisional wall-air transfer check. That check tests the straight scheduled transfer and axial arrival for every trial, including repeated speculative wall candidates. Engagement replay instrumentation increases from 1.681 s to 90.391 s. Final motion certification takes only 0.483 s. A scratch phase trace also located the initial delay in the scout before any trial bites or posting began. The per-stage timers cover named pieces of the level planner and do not sum to total wall time.

## Coupon twins

The ordinary section runs use the same frozen coupon geometry in both modes. The separate posted test uses the pinned LinuxCNC post and a stock-aware rectangular blank. A world-aligned blank adds stock to a rotated non-square coupon. The coverage gates are omission at scheduling, omitted entry, and exported chord missing in decoded NC. Each triplet below follows that order. The section check column reports nonzero motion checks separately from the independently replayed wrong-direction and over-normal lengths. A published opt-in metric requires zero omissions on its posted counterpart.

| Coupon | Variant | Ordinary default bytes | Historical default missing cuts | Posted off | Posted on | Section motion on | Independent wrong / over off → on (mm) | Section residue off → on / kernel (mm²) | Plan s off → on | Posted strokes (single) · min / p50 / max mm · target mm² |
| --- | --- | --- | ---: | ---: | ---: | --- | ---: | ---: | ---: | ---: |
| e | base | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 93.568 → 93.568 / 116.587 | 38.438 → 91.180 | 2 (0) · 3.187 / 3.187 / 3.188 · 3.762 |
| e | rotate | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.046908 / 1.480337 → 0.046908 / 1.480337 | 93.568 → 93.568 / 124.708 | 38.202 → 91.167 | 1 (0) · 3.375 / 3.375 / 3.375 · 2.575 |
| e | shift | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 93.568 → 93.568 / 94.808 | 38.067 → 91.271 | 2 (0) · 3.187 / 3.187 / 3.188 · 3.762 |
| e | mirror | yes | 710 | 710 / 0 / 0 | 711 / 0 / 0 | withheld | 0.000000 / 0.000000 → withheld | 139.210 → withheld / 117.255 | 68.828 → withheld | withheld |
| e | double | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 374.273 → 374.273 / 491.168 | 43.465 → 81.196 | 1 (0) · 6.750 / 6.750 / 6.750 · 10.301 |
| e | wall-plus | yes | 267 | 267 / 0 / 0 | 496 / 0 / 0 | withheld | 0.000000 / 0.000000 → withheld | 133.146 → withheld / 104.880 | 67.896 → withheld | withheld |
| e | wall-minus | yes | 627 | 627 / 0 / 0 | 613 / 0 / 0 | withheld | 0.000000 / 0.000000 → withheld | 159.073 → withheld / 775.969 | 10.976 → withheld | withheld |
| e | dump | yes | 14 | 14 / 0 / 0 | 0 / 0 / 0 | uncleared_link_chords 49 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 138.278 → 128.540 / 845.991 | 9.109 → 24.535 | 3 (0) · 3.000 / 3.188 / 3.375 · 7.945 |
| o | base | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 154.644 → 154.644 / 170.631 | 50.557 → 117.102 | 1 (0) · 3.000 / 3.000 / 3.000 · 2.057 |
| o | rotate | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.146682 / 1.145967 → 0.146682 / 1.145967 | 154.644 → 154.644 / 180.633 | 50.385 → 116.937 | 1 (0) · 3.000 / 3.000 / 3.000 · 2.057 |
| o | shift | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 154.644 → 154.644 / 178.506 | 50.306 → 116.807 | 1 (0) · 3.000 / 3.000 / 3.000 · 2.057 |
| o | mirror | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 156.489 → 156.489 / 144.483 | 52.832 → 111.529 | 0 |
| o | double | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 618.574 → 618.574 / 697.148 | 51.078 → 108.186 | 1 (0) · 6.000 / 6.000 / 6.000 · 8.227 |
| o | wall-plus | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | uncleared_link_chords 29 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 161.306 → 156.691 / 180.633 | 52.014 → 107.846 | 1 (0) · 3.750 / 3.750 / 3.750 · 2.294 |
| o | wall-minus | yes | 194 | 194 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 194.142 → 194.142 / 170.692 | 58.069 → 116.841 | 3 (0) · 3.750 / 3.937 / 4.688 · 8.552 |
| o | dump | yes | 6 | 6 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 153.378 → 153.378 / 149.695 | 49.107 → 98.126 | 0 |
| t | base | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 269.868 → 269.868 / — | 2.335 → 2.189 | 0 |
| t | rotate | yes | 4960 | 4960 / 0 / 0 | 4960 / 0 / 0 | withheld | 0.000000 / 0.000000 → withheld | 269.868 → withheld / — | 2.312 → withheld | withheld |
| t | shift | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 269.868 → 269.868 / — | 2.290 → 2.161 | 0 |
| t | mirror | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 269.868 → 269.868 / — | 2.327 → 2.175 | 0 |
| t | double | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 1079.473 → 1079.473 / — | 2.362 → 2.173 | 0 |
| t | wall-plus | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 213.486 → 213.486 / — | 2.438 → 7.022 | 0 |
| t | wall-minus | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 210.094 → 210.094 / — | 3.695 → 8.712 | 0 |
| t | dump | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 209.487 → 209.487 / — | 2.325 → 5.604 | 0 |
| u | base | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 70.383 → 70.383 / — | 2.054 → 5.875 | 0 |
| u | rotate | yes | 9529 | 9529 / 0 / 0 | 9529 / 0 / 0 | withheld | 0.000000 / 0.000000 → withheld | 70.383 → withheld / — | 2.065 → withheld | withheld |
| u | shift | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 70.383 → 70.383 / — | 2.056 → 5.891 | 0 |
| u | mirror | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 69.768 → 69.768 / — | 1.769 → 6.955 | 0 |
| u | double | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 281.531 → 281.531 / — | 1.884 → 5.867 | 0 |
| u | wall-plus | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 111.217 → 111.217 / — | 1.969 → 5.112 | 0 |
| u | wall-minus | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 157.447 → 157.447 / — | 1.469 → 4.492 | 0 |
| u | dump | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 66.647 → 66.647 / — | 2.496 → 7.249 | 0 |
| p | base | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | uncleared_link_chords 324 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 373.518 → 310.087 / — | 7.926 → 17.078 | 18 (0) · 4.688 / 6.844 / 11.062 · 75.867 |
| p | rotate | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | uncleared_link_chords 324 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 373.518 → 310.087 / — | 7.944 → 17.106 | 15 (0) · 5.625 / 7.125 / 11.437 · 64.248 |
| p | shift | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | uncleared_link_chords 324 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 373.518 → 310.087 / — | 7.925 → 17.069 | 18 (0) · 4.688 / 6.844 / 11.062 · 75.867 |
| p | mirror | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | uncleared_link_chords 207 | 0.000000 / 0.000000 → 0.000000 / 0.083833 | 350.499 → 350.095 / — | 7.370 → 15.057 | 1 (0) · 14.062 / 14.062 / 14.062 · 3.296 |
| p | double | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | uncleared_link_chords 324 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 1494.070 → 1240.348 / — | 7.978 → 17.221 | 18 (0) · 9.375 / 13.688 / 22.124 · 303.469 |
| p | wall-plus | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | uncleared_link_chords 119 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 372.981 → 355.957 / — | 10.405 → 20.894 | 2 (0) · 9.000 / 11.062 / 13.124 · 15.029 |
| p | wall-minus | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | uncleared_link_chords 201 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 377.517 → 369.712 / — | 7.101 → 15.051 | 0 |
| p | dump | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | uncleared_link_chords 175 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 342.703 → 317.514 / — | 8.912 → 19.128 | 2 (0) · 6.750 / 7.687 / 8.624 · 6.882 |
| r | base | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 53.991 → 53.991 / 54.870 | 20.135 → 41.998 | 0 |
| r | rotate | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.208529 / 0.523604 → 0.208529 / 0.523604 | 53.991 → 53.991 / 62.587 | 20.128 → 42.029 | 0 |
| r | shift | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 53.991 → 53.991 / 71.191 | 20.140 → 41.953 | 0 |
| r | mirror | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | uncleared_link_chords 29 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 57.621 → 55.116 / 87.003 | 7.376 → 17.930 | 1 (0) · 3.188 / 3.188 / 3.188 · 2.109 |
| r | double | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 215.965 → 215.965 / 220.148 | 20.166 → 41.412 | 0 |
| r | wall-plus | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 47.065 → 47.065 / 75.568 | 42.610 → 82.009 | 0 |
| r | wall-minus | yes | 39 | 39 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 48.059 → 48.059 / 48.401 | 27.590 → 54.804 | 3 (0) · 3.000 / 3.188 / 3.375 · 9.026 |
| r | dump | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 48.709 → 48.709 / 51.812 | 43.797 → 83.771 | 0 |
| f | base | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 25.866 → 25.866 / 43.945 | 8.917 → 24.266 | 0 |
| f | rotate | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.378673 → 0.000000 / 0.378673 | 25.866 → 25.866 / 46.397 | 9.008 → 24.390 | 0 |
| f | shift | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 25.866 → 25.866 / 46.301 | 9.054 → 24.260 | 0 |
| f | mirror | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 27.396 → 27.396 / 52.330 | 9.184 → 24.681 | 0 |
| f | double | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 103.465 → 103.465 / 215.262 | 8.972 → 24.327 | 0 |
| f | wall-plus | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 26.596 → 26.596 / 43.444 | 9.565 → 25.471 | 0 |
| f | wall-minus | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 33.170 → 33.170 / 42.891 | 9.943 → 27.088 | 0 |
| f | dump | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 29.461 → 29.461 / 39.243 | 8.084 → 21.974 | 0 |
| d | base | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 1.230 → 1.230 / 6.553 | 2.335 → 2.157 | 0 |
| d | rotate | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.274261 → 0.000000 / 0.274261 | 1.230 → 1.230 / 6.553 | 2.353 → 2.160 | 0 |
| d | shift | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 1.230 → 1.230 / 6.553 | 2.349 → 2.162 | 0 |
| d | mirror | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 1.230 → 1.230 / 6.553 | 2.397 → 2.195 | 0 |
| d | double | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 4.922 → 4.922 / 26.214 | 2.352 → 2.130 | 0 |
| d | wall-plus | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 1.266 → 1.266 / 6.553 | 2.370 → 2.138 | 0 |
| d | wall-minus | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 1.863 → 1.863 / 6.553 | 3.014 → 2.740 | 0 |
| d | dump | yes | 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.000000 / 0.000000 → 0.000000 / 0.000000 | 1.556 → 1.556 / 6.553 | 2.271 → 2.067 | 0 |

Posted coverage passed 55/64 default and 59/64 opt-in. Ordinary default path bytes matched 34b on 64/64 variants. Including the independent angular checks, the ordinary diagnostic zeros were 58/64 default and 45/64 opt-in. The ordinary diagnostic count includes rejected posted cases and does not certify them.
Of 95 posted opt-in strokes on zero-omission coupons, 0 had only one chord. Target area is the sum of the planner receipts on those blocks.

The stock-aware coupon schedules produce a different result from the ordinary section runs. In the 114 zero-omission posted coupon paths, these are the only nonzero independent angular rows. All opt-in witnesses in this table lie on ordinary cuts. The posted `e` and `o` rotate twins each contain one qualifying bite, with no independent witness on either bite. The intrinsic section chart did not eliminate the rotated posted-schedule regression.

| Stock-aware posted twin | Independent wrong / over, default (mm) | Independent wrong / over, opt-in (mm) |
| --- | ---: | ---: |
| d rotate | 0 / 0 | 0 / 0.274261 |
| e rotate | 0 / 0.089145 | 0.143612 / 1.119058 |
| f rotate | 0 / 0 | 0 / 0.155941 |
| o rotate | 0 / 0.446917 | 0.193688 / 1.282836 |
| r rotate | 0 / 0.140834 | 0 / 0.246838 |

All 128 frozen inputs matched. The 64 default stock-aware posted path payloads also match `1c1ae02e` byte for byte. No exported cut was lost in NC decoding. The nine default and five opt-in failures in the table are upstream scheduling omissions. The two rotated wedge coupons inherit the rectangular-blank limitation. They have no bite blocks in either mode.

The exact swept-capsule proxy also sees wrong-side stock at all seven wrong-direction samples on posted `e` and `o` rotate. None of those seven samples falls on an exact cut chord from the default posted path. Of the opt-in over-normal length, 0.540013 mm on `o` and 0.091443 mm on `r` do fall on exact default cut chords. This separates changed ordinary chord selection from measurements of the same chord after different preceding motion.

## Full-schedule posted-cut coverage

The coverage test passes all 74 sample mode-levels, including every explicitly certified removal-free fed alias. All six exact timed-origin traces match 12 authoritative production fields. The default serialized motion payloads match 34b on all 37 sample levels.

| Sample | Mode | Exact source chords matched / planned | Removal-free fed aliases included | Planner omissions | Decoded NC misses |
| --- | --- | ---: | ---: | ---: | ---: |
| Bracket | flag-off | 34,078 / 34,078 | 400 | 0 | 0 |
| Bracket | flag-on | 34,113 / 34,113 | 464 | 0 | 0 |
| Mold | flag-off | 76,470 / 76,470 | 359 | 0 | 0 |
| Mold | flag-on | 76,510 / 76,510 | 359 | 0 | 0 |
| Manifold | flag-off | 41,638 / 41,638 | 0 | 0 | 0 |
| Manifold | flag-on | 41,833 / 41,833 | 0 | 0 | 0 |

Manifold L6 retains 4,553 / 4,553 original planned cut chords with zero omitted cuts. Whole Mold has zero omissions, including L12. Manifold’s independent regression is on ordinary cuts on L2 and L3. L2 changes from 0 / 0.158493 mm to 0.206222 / 1.146724 mm and L3 changes from 0 / 0.180837 mm to 0.493153 / 1.102182 mm. Both candidate levels emit zero bites. The independent Bracket measurements match the default exactly, and Mold remains zero. The pinned production Manifold exit comes from 911.642 s non-cutting time against a kernel limit of 844.841 s. The default already exceeds that limit at 891.302 s.

## Posted schedules and levels

The six checks, in order, are engaged-link length, wrong-direction length, rapid collisions, entry violations, omitted cut chords, and omitted entry chords. Nonzero entry violations lack production per-level attribution. Flag-on metrics are withheld for a schedule whose omitted-cut gate is nonzero.

| Sample | Path | Six checks | Camcheck exit | Posted cut / non-cut s | Kernel cut / non-cut s | Plan wall s | Status |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| Bracket | flag-on | 0/0/0/0/0/0 | 0 | 826.429 / 142.241 | 718.469 / 622.617 | 171.961 | — |
| Bracket | flag-off | 0/0/0/0/0/0 | 0 | 832.810 / 139.840 | 718.469 / 622.617 | 51.367 | — |
| Mold | flag-on | 0/0/0/0/0/0 | 0 | 1813.437 / 264.517 | 922.710 / 542.651 | 369.522 | — |
| Mold | flag-off | 0/0/0/0/0/0 | 0 | 1810.326 / 255.232 | 922.710 / 542.651 | 72.932 | — |
| Manifold | flag-on | 0/0/0/0/0/0 | 101 | 1288.829 / 911.642 | 1339.354 / 844.841 | 963.656 | — |
| Manifold | flag-off | 0/0/0/0/0/0 | 101 | 1285.999 / 891.302 | 1339.354 / 844.841 | 276.408 | — |

Shared cleanup is the sliver-only pass count. Broad cleanup counts short or low-removal passes and is diagnostic. Proud wall is measured against the frozen roughing reference.

| Sample | Path | Level | Six checks | Independent wrong / above normal mm | Kernel independent wrong / above normal mm | Sliver count / mm² | Kernel sliver count / mm² | Shared / broad cleanup | Kernel shared / broad cleanup | Proud wall ours / kernel mm | Residue ours / kernel mm² | Plan s |
| --- | --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | flag-on | 0 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 10.608314 / 0.000000 | 5 / 8.77 | 0 / 0.00 | 6 / 26 | 27 / 468 | 0.00 / 0.29 | 8.77 / 17.26 | 18.263 |
| Bracket | flag-on | 1 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 8.023950 / 0.000000 | 6 / 1.13 | 0 / 0.00 | 7 / 30 | 26 / 482 | 5.47 / 0.19 | 18.94 / 14.96 | 116.285 |
| Bracket | flag-on | 2 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 24.026182 / 0.000000 | 5 / 8.77 | 0 / 0.00 | 6 / 32 | 0 / 350 | 0.00 / 0.19 | 8.77 / 13.97 | 6.135 |
| Bracket | flag-on | 3 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 1.247795 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 0 / 5 | 21 / 371 | 0.00 / 0.00 | 0.00 / 0.00 | 0.982 |
| Bracket | flag-on | 4 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 5.231125 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 0 / 3 | 17 / 414 | 0.00 / 0.00 | 0.00 / 0.00 | 0.979 |
| Bracket | flag-on | 5 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 2.286545 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 0 / 8 | 3 / 225 | 0.00 / 0.00 | 0.00 / 0.00 | 13.284 |
| Bracket | flag-on | 6 | 0/0/0/0/0/0 | 0.000000 / 0.072682 | 0.072834 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 0 / 0 | 43 / 215 | 0.00 / 0.00 | 0.00 / 0.00 | 0.167 |
| Bracket | flag-off | 0 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 10.608314 / 0.000000 | 5 / 8.77 | 0 / 0.00 | 6 / 26 | 27 / 468 | 0.00 / 0.29 | 8.77 / 17.26 | 13.323 |
| Bracket | flag-off | 1 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 8.023950 / 0.000000 | 5 / 8.77 | 0 / 0.00 | 6 / 25 | 26 / 482 | 0.00 / 0.19 | 8.77 / 14.96 | 5.989 |
| Bracket | flag-off | 2 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 24.026182 / 0.000000 | 5 / 8.77 | 0 / 0.00 | 6 / 32 | 0 / 350 | 0.00 / 0.19 | 8.77 / 13.97 | 2.215 |
| Bracket | flag-off | 3 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 1.247795 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 0 / 5 | 21 / 371 | 0.00 / 0.00 | 0.00 / 0.00 | 0.914 |
| Bracket | flag-off | 4 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 5.231125 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 0 / 3 | 17 / 414 | 0.00 / 0.00 | 0.00 / 0.00 | 0.913 |
| Bracket | flag-off | 5 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 2.286545 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 0 / 8 | 3 / 225 | 0.00 / 0.00 | 0.00 / 0.00 | 12.477 |
| Bracket | flag-off | 6 | 0/0/0/0/0/0 | 0.000000 / 0.072682 | 0.072834 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 0 / 0 | 43 / 215 | 0.00 / 0.00 | 0.00 / 0.00 | 0.149 |
| Mold | flag-on | 0 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 157 / 10.20 | 0 / 0.00 | 14 / 18 | 0 / 32 | 65.89 / 0.00 | 10.20 / 0.00 | 0.109 |
| Mold | flag-on | 1 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 105 / 9.09 | 0 / 0.00 | 28 / 32 | 0 / 25 | 62.99 / 0.00 | 9.09 / 0.00 | 0.172 |
| Mold | flag-on | 2 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.429791 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 1 / 4 | 0 / 29 | 0.00 / 0.00 | 0.00 / 0.00 | 0.043 |
| Mold | flag-on | 3 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 3.524719 / 0.000000 | 6 / 4.64 | 0 / 0.00 | 4 / 37 | 10 / 368 | 93.38 / 16.14 | 97.95 / 47.29 | 21.262 |
| Mold | flag-on | 4 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.267820 / 0.000000 | 1 / 66.82 | 0 / 0.00 | 4 / 5 | 0 / 25 | 66.20 / 0.00 | 66.82 / 0.00 | 9.833 |
| Mold | flag-on | 5 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.466074 / 0.000000 | 11 / 13.48 | 0 / 0.00 | 5 / 6 | 10 / 44 | 24.46 / 0.00 | 13.48 / 0.00 | 0.058 |
| Mold | flag-on | 6 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 1 / 52 | 1 / 51 | 0.00 / 0.00 | 0.00 / 0.00 | 8.598 |
| Mold | flag-on | 7 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.384000 / 0.000000 | 41 / 12.64 | 0 / 0.00 | 0 / 1 | 14 / 59 | 45.19 / 0.09 | 12.64 / 0.00 | 0.025 |
| Mold | flag-on | 8 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.894545 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 1 / 2 | 47 / 237 | 0.00 / 0.00 | 0.00 / 0.00 | 0.040 |
| Mold | flag-on | 9 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 0 / 0.00 | 1 / 0.01 | 0 / 1 | 40 / 153 | 0.00 / 0.00 | 0.00 / 0.01 | 0.025 |
| Mold | flag-on | 10 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 78 / 2.71 | 1 / 0.01 | 0 / 1 | 8 / 57 | 20.21 / 0.09 | 2.71 / 0.01 | 0.019 |
| Mold | flag-on | 11 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 17.585264 / 0.000000 | 92 / 62.15 | 28 / 27.67 | 7 / 111 | 37 / 783 | 144.80 / 49.64 | 309.57 / 170.89 | 74.594 |
| Mold | flag-on | 12 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 20.064000 / 0.000000 | 9 / 0.47 | 3 / 0.03 | 8 / 105 | 8 / 555 | 28.10 / 12.93 | 196.15 / 122.62 | 53.890 |
| Mold | flag-on | 13 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.429459 / 0.000000 | 2 / 7.44 | 10 / 5.33 | 0 / 4 | 27 / 319 | 22.14 / 5.20 | 7.44 / 5.33 | 5.805 |
| Mold | flag-on | 14 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.187935 / 0.000000 | 53 / 3.79 | 67 / 3.32 | 3 / 3 | 6 / 40 | 5.76 / 2.70 | 3.79 / 3.32 | 0.043 |
| Mold | flag-on | 15 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 89 / 0.79 | 89 / 0.79 | 0 / 3 | 0 / 0 | 0.00 / 0.00 | 0.79 / 0.79 | 0.027 |
| Mold | flag-on | 16 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 0 / 0 | 0 / 0 | 0.00 / 0.00 | 0.00 / 0.00 | 0.010 |
| Mold | flag-on | 17 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 0 / 4 | 0 / 0 | 0.14 / 0.00 | 0.00 / 0.00 | 0.381 |
| Mold | flag-off | 0 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 157 / 10.20 | 0 / 0.00 | 14 / 18 | 0 / 32 | 65.89 / 0.00 | 10.20 / 0.00 | 0.100 |
| Mold | flag-off | 1 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 105 / 9.09 | 0 / 0.00 | 28 / 32 | 0 / 25 | 62.99 / 0.00 | 9.09 / 0.00 | 0.158 |
| Mold | flag-off | 2 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.429791 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 1 / 4 | 0 / 29 | 0.00 / 0.00 | 0.00 / 0.00 | 0.038 |
| Mold | flag-off | 3 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 3.524719 / 0.000000 | 6 / 4.64 | 0 / 0.00 | 4 / 41 | 10 / 368 | 93.38 / 16.14 | 100.04 / 47.29 | 7.763 |
| Mold | flag-off | 4 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.267820 / 0.000000 | 1 / 66.82 | 0 / 0.00 | 4 / 5 | 0 / 25 | 66.20 / 0.00 | 66.82 / 0.00 | 0.081 |
| Mold | flag-off | 5 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.466074 / 0.000000 | 11 / 13.48 | 0 / 0.00 | 5 / 6 | 10 / 44 | 24.46 / 0.00 | 13.48 / 0.00 | 0.054 |
| Mold | flag-off | 6 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 1 / 52 | 1 / 51 | 0.00 / 0.00 | 0.00 / 0.00 | 8.340 |
| Mold | flag-off | 7 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.384000 / 0.000000 | 41 / 12.64 | 0 / 0.00 | 0 / 1 | 14 / 59 | 45.19 / 0.09 | 12.64 / 0.00 | 0.022 |
| Mold | flag-off | 8 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.894545 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 1 / 2 | 47 / 237 | 0.00 / 0.00 | 0.00 / 0.00 | 0.036 |
| Mold | flag-off | 9 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 0 / 0.00 | 1 / 0.01 | 0 / 1 | 40 / 153 | 0.00 / 0.00 | 0.00 / 0.01 | 0.022 |
| Mold | flag-off | 10 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 78 / 2.71 | 1 / 0.01 | 0 / 1 | 8 / 57 | 20.21 / 0.09 | 2.71 / 0.01 | 0.016 |
| Mold | flag-off | 11 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 17.585264 / 0.000000 | 81 / 61.29 | 28 / 27.67 | 7 / 100 | 37 / 783 | 143.01 / 49.64 | 344.96 / 170.89 | 17.486 |
| Mold | flag-off | 12 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 20.064000 / 0.000000 | 10 / 0.48 | 3 / 0.03 | 8 / 102 | 8 / 555 | 28.20 / 12.93 | 209.15 / 122.62 | 10.925 |
| Mold | flag-off | 13 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.429459 / 0.000000 | 2 / 7.44 | 10 / 5.33 | 0 / 4 | 27 / 319 | 22.14 / 5.20 | 7.44 / 5.33 | 0.137 |
| Mold | flag-off | 14 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.187935 / 0.000000 | 53 / 3.79 | 67 / 3.32 | 3 / 3 | 6 / 40 | 5.76 / 2.70 | 3.79 / 3.32 | 0.040 |
| Mold | flag-off | 15 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 89 / 0.79 | 89 / 0.79 | 0 / 3 | 0 / 0 | 0.00 / 0.00 | 0.79 / 0.79 | 0.023 |
| Mold | flag-off | 16 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 0 / 0 | 0 / 0 | 0.00 / 0.00 | 0.00 / 0.00 | 0.008 |
| Mold | flag-off | 17 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 0 / 0.00 | 0 / 0.00 | 0 / 4 | 0 / 0 | 0.14 / 0.00 | 0.00 / 0.00 | 0.348 |
| Manifold | flag-on | 0 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 2.957609 / 0.000000 | 134 / 62.92 | 29 / 40.29 | 32 / 136 | 119 / 901 | 96.03 / 21.64 | 62.92 / 40.29 | 411.794 |
| Manifold | flag-on | 1 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 2.419577 / 0.000000 | 22 / 5.17 | 45 / 2.55 | 6 / 125 | 45 / 445 | 4.73 / 1.74 | 5.17 / 2.55 | 7.817 |
| Manifold | flag-on | 2 | 0/0/0/0/0/0 | 0.206222 / 1.146724 | 8.556653 / 0.056727 | 70 / 56.52 | 13 / 33.27 | 6 / 295 | 77 / 980 | 78.76 / 47.68 | 214.91 / 184.54 | 101.750 |
| Manifold | flag-on | 3 | 0/0/0/0/0/0 | 0.493153 / 1.102182 | 6.406860 / 0.000000 | 71 / 56.16 | 11 / 37.68 | 6 / 295 | 67 / 913 | 79.17 / 49.01 | 217.28 / 190.70 | 116.044 |
| Manifold | flag-on | 4 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.070909 / 0.000000 | 2 / 26.37 | 2 / 22.93 | 7 / 9 | 17 / 41 | 13.79 / 11.27 | 26.37 / 22.93 | 0.077 |
| Manifold | flag-on | 5 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 5.362304 / 0.000000 | 75 / 5.10 | 10 / 14.10 | 6 / 287 | 55 / 892 | 33.36 / 36.15 | 169.44 / 154.79 | 120.551 |
| Manifold | flag-on | 6 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 5.205584 / 0.000000 | 68 / 5.01 | 8 / 13.77 | 7 / 291 | 56 / 905 | 33.44 / 41.79 | 173.17 / 188.29 | 97.756 |
| Manifold | flag-on | 7 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 6.566182 / 0.000000 | 137 / 1.49 | 7 / 12.13 | 6 / 299 | 25 / 749 | 33.02 / 37.03 | 158.84 / 170.37 | 106.959 |
| Manifold | flag-on | 8 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 3 / 0.04 | 0 / 0.00 | 5 / 5 | 0 / 0 | 0.26 / 0.00 | 0.04 / 0.00 | 0.147 |
| Manifold | flag-on | 9 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 3 / 0.04 | 0 / 0.00 | 6 / 7 | 0 / 0 | 0.26 / 0.00 | 0.04 / 0.00 | 0.191 |
| Manifold | flag-on | 10 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 3 / 0.04 | 0 / 0.00 | 6 / 7 | 0 / 0 | 0.26 / 0.00 | 0.04 / 0.00 | 0.188 |
| Manifold | flag-on | 11 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 3 / 0.04 | 0 / 0.00 | 6 / 7 | 0 / 0 | 0.26 / 0.00 | 0.04 / 0.00 | 0.186 |
| Manifold | flag-off | 0 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 2.957609 / 0.000000 | 119 / 47.04 | 29 / 40.29 | 19 / 123 | 119 / 901 | 44.75 / 21.64 | 47.04 / 40.29 | 4.367 |
| Manifold | flag-off | 1 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 2.419577 / 0.000000 | 0 / 0.00 | 45 / 2.55 | 6 / 127 | 45 / 445 | 0.06 / 1.74 | 0.00 / 2.55 | 3.886 |
| Manifold | flag-off | 2 | 0/0/0/0/0/0 | 0.000000 / 0.158493 | 8.556653 / 0.056727 | 89 / 58.20 | 13 / 33.27 | 6 / 291 | 77 / 980 | 80.59 / 47.68 | 224.58 / 184.54 | 42.833 |
| Manifold | flag-off | 3 | 0/0/0/0/0/0 | 0.000000 / 0.180837 | 6.406860 / 0.000000 | 45 / 60.36 | 11 / 37.68 | 5 / 282 | 67 / 913 | 82.95 / 49.01 | 231.75 / 190.70 | 45.795 |
| Manifold | flag-off | 4 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.070909 / 0.000000 | 2 / 26.37 | 2 / 22.93 | 7 / 9 | 17 / 41 | 13.79 / 11.27 | 26.37 / 22.93 | 0.074 |
| Manifold | flag-off | 5 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 5.362304 / 0.000000 | 70 / 5.03 | 10 / 14.10 | 8 / 298 | 55 / 892 | 32.93 / 36.15 | 169.54 / 154.79 | 34.651 |
| Manifold | flag-off | 6 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 5.205584 / 0.000000 | 71 / 5.04 | 8 / 13.77 | 7 / 286 | 56 / 905 | 33.27 / 41.79 | 168.39 / 188.29 | 35.791 |
| Manifold | flag-off | 7 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 6.566182 / 0.000000 | 126 / 1.35 | 7 / 12.13 | 5 / 293 | 25 / 749 | 31.46 / 37.03 | 163.78 / 170.37 | 38.637 |
| Manifold | flag-off | 8 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 3 / 0.04 | 0 / 0.00 | 5 / 5 | 0 / 0 | 0.26 / 0.00 | 0.04 / 0.00 | 0.129 |
| Manifold | flag-off | 9 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 3 / 0.04 | 0 / 0.00 | 6 / 7 | 0 / 0 | 0.26 / 0.00 | 0.04 / 0.00 | 0.155 |
| Manifold | flag-off | 10 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 3 / 0.04 | 0 / 0.00 | 6 / 7 | 0 / 0 | 0.26 / 0.00 | 0.04 / 0.00 | 0.151 |
| Manifold | flag-off | 11 | 0/0/0/0/0/0 | 0.000000 / 0.000000 | 0.000000 / 0.000000 | 3 / 0.04 | 0 / 0.00 | 6 / 7 | 0 / 0 | 0.26 / 0.00 | 0.04 / 0.00 | 0.146 |

### Cutting and shape diagnostics by level

Crossings list same-family and geometric counts. The cycle slice comes from camcheck and retains its entry-feed accounting.

| Sample | Build | Level | Cut / non-cut s | Kernel cut / non-cut s | Lifts ours / kernel | Tiny moves ours / kernel | Same-family / geometric crossings ours | Same-family / geometric crossings kernel | Allowance % | Fed air % |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | flag-on | 0 | 222.896 / 26.753 | 141.766 / 91.525 | 36 / 107 | 22 / 889 | 9 / 19 | 82 / 214 | 0.14092 | 1.4683 |
| Bracket | flag-on | 1 | 236.982 / 40.959 | 143.109 / 105.898 | 33 / 87 | 31 / 940 | 21 / 32 | 72 / 204 | 0.00568 | 2.2900 |
| Bracket | flag-on | 2 | 87.355 / 24.173 | 150.130 / 97.905 | 23 / 62 | 29 / 701 | 18 / 24 | 24 / 87 | 0.34176 | 5.8042 |
| Bracket | flag-on | 3 | 78.244 / 16.274 | 74.146 / 93.039 | 11 / 58 | 3 / 696 | 1 / 5 | 74 / 144 | 0.00000 | 0.4261 |
| Bracket | flag-on | 4 | 84.883 / 17.573 | 84.349 / 109.606 | 9 / 56 | 4 / 803 | 1 / 5 | 95 / 167 | 0.00000 | 0.3573 |
| Bracket | flag-on | 5 | 79.552 / 15.021 | 78.556 / 81.173 | 9 / 39 | 2 / 430 | 1 / 7 | 21 / 57 | 0.00000 | 72.2111 |
| Bracket | flag-on | 6 | 36.518 / 1.487 | 46.413 / 43.470 | 0 / 15 | 0 / 413 | 0 / 0 | 9 / 45 | 0.23916 | 0.0000 |
| Bracket | flag-off | 0 | 222.896 / 26.753 | 141.766 / 91.525 | 36 / 107 | 22 / 889 | 9 / 19 | 82 / 214 | 0.14092 | 1.4683 |
| Bracket | flag-off | 1 | 243.362 / 38.573 | 143.109 / 105.898 | 35 / 87 | 25 / 940 | 9 / 14 | 72 / 204 | 0.12949 | 1.9324 |
| Bracket | flag-off | 2 | 87.355 / 24.158 | 150.130 / 97.905 | 23 / 62 | 29 / 701 | 18 / 24 | 24 / 87 | 0.34176 | 5.8042 |
| Bracket | flag-off | 3 | 78.244 / 16.274 | 74.146 / 93.039 | 11 / 58 | 3 / 696 | 1 / 5 | 74 / 144 | 0.00000 | 0.4261 |
| Bracket | flag-off | 4 | 84.883 / 17.573 | 84.349 / 109.606 | 9 / 56 | 4 / 803 | 1 / 5 | 95 / 167 | 0.00000 | 0.3573 |
| Bracket | flag-off | 5 | 79.552 / 15.021 | 78.556 / 81.173 | 9 / 39 | 2 / 430 | 1 / 7 | 21 / 57 | 0.00000 | 72.2111 |
| Bracket | flag-off | 6 | 36.518 / 1.487 | 46.413 / 43.470 | 0 / 15 | 0 / 413 | 0 / 0 | 9 / 45 | 0.23916 | 0.0000 |
| Mold | flag-on | 0 | 48.917 / 1.895 | 16.104 / 4.643 | 6 / 2 | 0 / 55 | 2796 / 2796 | 2 / 22 | 0.00000 | 71.4002 |
| Mold | flag-on | 1 | 77.484 / 2.902 | 14.336 / 3.578 | 10 / 0 | 5 / 38 | 9027 / 9027 | 0 / 20 | 0.00000 | 100.0000 |
| Mold | flag-on | 2 | 12.346 / 0.645 | 13.018 / 3.694 | 0 / 0 | 0 / 45 | 0 / 0 | 0 / 19 | 0.00000 | 0.0000 |
| Mold | flag-on | 3 | 470.400 / 42.768 | 210.932 / 102.265 | 47 / 104 | 28 / 714 | 58 / 110 | 43 / 134 | 0.00000 | 0.3012 |
| Mold | flag-on | 4 | 2.027 / 1.601 | 9.468 / 3.382 | 4 / 0 | 4 / 50 | 0 / 0 | 21 / 49 | 0.00000 | 4.2598 |
| Mold | flag-on | 5 | 3.940 / 1.447 | 7.394 / 4.570 | 3 / 0 | 7 / 80 | 0 / 2 | 2 / 17 | 0.00000 | 7.2196 |
| Mold | flag-on | 6 | 433.715 / 41.340 | 135.760 / 28.678 | 35 / 25 | 4 / 73 | 15 / 24 | 0 / 19 | 0.00000 | 100.0000 |
| Mold | flag-on | 7 | 1.883 / 0.879 | 4.650 / 4.584 | 0 / 0 | 0 / 122 | 0 / 0 | 1 / 10 | 0.00000 | 0.0000 |
| Mold | flag-on | 8 | 5.085 / 0.600 | 7.638 / 12.169 | 0 / 0 | 0 / 473 | 0 / 0 | 84 / 90 | 0.00000 | 0.0000 |
| Mold | flag-on | 9 | 2.296 / 0.655 | 5.964 / 7.702 | 0 / 0 | 1 / 305 | 0 / 0 | 83 / 83 | 0.00000 | 0.0000 |
| Mold | flag-on | 10 | 1.096 / 0.429 | 2.704 / 3.134 | 0 / 0 | 1 / 107 | 0 / 0 | 23 / 27 | 0.00000 | 0.0000 |
| Mold | flag-on | 11 | 388.278 / 76.741 | 225.280 / 143.595 | 104 / 109 | 140 / 1563 | 196 / 215 | 90 / 213 | 0.00435 | 5.4028 |
| Mold | flag-on | 12 | 316.591 / 77.117 | 204.782 / 132.432 | 99 / 75 | 106 / 1142 | 160 / 190 | 38 / 158 | 0.06978 | 5.5651 |
| Mold | flag-on | 13 | 12.735 / 3.792 | 51.382 / 78.480 | 4 / 54 | 8 / 600 | 0 / 0 | 85 / 135 | 0.00000 | 0.6048 |
| Mold | flag-on | 14 | 3.565 / 2.601 | 4.479 / 7.960 | 3 / 7 | 8 / 100 | 0 / 0 | 28 / 37 | 0.00000 | 5.5604 |
| Mold | flag-on | 15 | 2.804 / 2.522 | 0.236 / 0.211 | 3 / 0 | 9 / 6 | 0 / 0 | 0 / 0 | 0.00000 | 0.0000 |
| Mold | flag-on | 16 | 0.000 / 0.000 | 0.000 / 0.000 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0.00000 | 0.0000 |
| Mold | flag-on | 17 | 30.274 / 6.581 | 8.584 / 1.575 | 1 / 0 | 1 / 0 | 0 / 1 | 0 / 0 | 0.00000 | 0.6840 |
| Mold | flag-off | 0 | 48.917 / 1.895 | 16.104 / 4.643 | 6 / 2 | 0 / 55 | 2796 / 2796 | 2 / 22 | 0.00000 | 71.4002 |
| Mold | flag-off | 1 | 77.484 / 2.902 | 14.336 / 3.578 | 10 / 0 | 5 / 38 | 9027 / 9027 | 0 / 20 | 0.00000 | 100.0000 |
| Mold | flag-off | 2 | 12.346 / 0.645 | 13.018 / 3.694 | 0 / 0 | 0 / 45 | 0 / 0 | 0 / 19 | 0.00000 | 0.0000 |
| Mold | flag-off | 3 | 471.179 / 43.127 | 210.932 / 102.265 | 52 / 104 | 29 / 714 | 58 / 110 | 43 / 134 | 0.00000 | 0.2609 |
| Mold | flag-off | 4 | 2.027 / 1.599 | 9.468 / 3.382 | 4 / 0 | 4 / 50 | 0 / 0 | 21 / 49 | 0.00000 | 4.2598 |
| Mold | flag-off | 5 | 3.940 / 1.447 | 7.394 / 4.570 | 3 / 0 | 7 / 80 | 0 / 2 | 2 / 17 | 0.00000 | 7.2196 |
| Mold | flag-off | 6 | 433.715 / 41.340 | 135.760 / 28.678 | 35 / 25 | 4 / 73 | 15 / 24 | 0 / 19 | 0.00000 | 100.0000 |
| Mold | flag-off | 7 | 1.883 / 0.879 | 4.650 / 4.584 | 0 / 0 | 0 / 122 | 0 / 0 | 1 / 10 | 0.00000 | 0.0000 |
| Mold | flag-off | 8 | 5.085 / 0.600 | 7.638 / 12.169 | 0 / 0 | 0 / 473 | 0 / 0 | 84 / 90 | 0.00000 | 0.0000 |
| Mold | flag-off | 9 | 2.296 / 0.655 | 5.964 / 7.702 | 0 / 0 | 1 / 305 | 0 / 0 | 83 / 83 | 0.00000 | 0.0000 |
| Mold | flag-off | 10 | 1.096 / 0.429 | 2.704 / 3.134 | 0 / 0 | 1 / 107 | 0 / 0 | 23 / 27 | 0.00000 | 0.0000 |
| Mold | flag-off | 11 | 386.074 / 70.031 | 225.280 / 143.595 | 102 / 109 | 120 / 1563 | 195 / 211 | 90 / 213 | 0.01305 | 5.0492 |
| Mold | flag-off | 12 | 314.906 / 74.186 | 204.782 / 132.432 | 100 / 75 | 95 / 1142 | 158 / 188 | 38 / 158 | 0.07007 | 4.4967 |
| Mold | flag-off | 13 | 12.735 / 3.792 | 51.382 / 78.480 | 4 / 54 | 8 / 600 | 0 / 0 | 85 / 135 | 0.00000 | 0.6048 |
| Mold | flag-off | 14 | 3.565 / 2.601 | 4.479 / 7.960 | 3 / 7 | 8 / 100 | 0 / 0 | 28 / 37 | 0.00000 | 5.5604 |
| Mold | flag-off | 15 | 2.804 / 2.522 | 0.236 / 0.211 | 3 / 0 | 9 / 6 | 0 / 0 | 0 / 0 | 0.00000 | 0.0000 |
| Mold | flag-off | 16 | 0.000 / 0.000 | 0.000 / 0.000 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0.00000 | 0.0000 |
| Mold | flag-off | 17 | 30.274 / 6.581 | 8.584 / 1.575 | 1 / 0 | 1 / 0 | 0 / 1 | 0 / 0 | 0.00000 | 0.6840 |
| Manifold | flag-on | 0 | 235.292 / 71.246 | 206.987 / 134.968 | 109 / 91 | 141 / 1783 | 90 / 164 | 115 / 351 | 0.12309 | 29.3854 |
| Manifold | flag-on | 1 | 191.585 / 64.124 | 126.645 / 82.745 | 92 / 52 | 119 / 864 | 18 / 119 | 66 / 127 | 0.18660 | 77.8857 |
| Manifold | flag-on | 2 | 159.139 / 109.970 | 203.771 / 128.246 | 235 / 58 | 376 / 2009 | 0 / 682 | 89 / 568 | 0.36909 | 23.0845 |
| Manifold | flag-on | 3 | 155.132 / 133.371 | 201.375 / 128.656 | 211 / 46 | 429 / 1898 | 0 / 666 | 128 / 584 | 0.35131 | 26.1612 |
| Manifold | flag-on | 4 | 6.461 / 5.858 | 3.382 / 6.706 | 7 / 0 | 21 / 87 | 3 / 13 | 14 / 18 | 0.00000 | 13.7205 |
| Manifold | flag-on | 5 | 154.002 / 153.096 | 203.031 / 130.832 | 195 / 44 | 422 / 1846 | 0 / 540 | 81 / 533 | 0.39831 | 29.7640 |
| Manifold | flag-on | 6 | 154.570 / 160.531 | 192.774 / 129.089 | 183 / 32 | 446 / 1888 | 0 / 536 | 92 / 408 | 0.35595 | 33.8221 |
| Manifold | flag-on | 7 | 147.763 / 173.272 | 168.759 / 100.669 | 193 / 17 | 456 / 1578 | 0 / 586 | 90 / 514 | 0.36196 | 40.1618 |
| Manifold | flag-on | 8 | 21.239 / 9.377 | 7.974 / 1.153 | 3 / 0 | 5 / 0 | 1 / 14 | 0 / 0 | 0.00000 | 3.0259 |
| Manifold | flag-on | 9 | 21.216 / 9.928 | 8.003 / 0.506 | 3 / 0 | 6 / 0 | 2 / 16 | 0 / 0 | 0.00000 | 3.5348 |
| Manifold | flag-on | 10 | 21.216 / 10.170 | 8.053 / 0.530 | 2 / 0 | 6 / 0 | 2 / 16 | 0 / 0 | 0.00000 | 3.5240 |
| Manifold | flag-on | 11 | 21.216 / 10.700 | 8.601 / 0.740 | 2 / 0 | 6 / 0 | 2 / 16 | 0 / 0 | 0.00000 | 3.5240 |
| Manifold | flag-off | 0 | 223.187 / 64.401 | 206.987 / 134.968 | 111 / 91 | 128 / 1783 | 28 / 100 | 115 / 351 | 0.17141 | 27.7761 |
| Manifold | flag-off | 1 | 195.041 / 63.697 | 126.645 / 82.745 | 95 / 52 | 121 / 864 | 18 / 115 | 66 / 127 | 0.23952 | 77.7543 |
| Manifold | flag-off | 2 | 161.578 / 109.523 | 203.771 / 128.246 | 235 / 58 | 362 / 2009 | 0 / 628 | 89 / 568 | 0.37389 | 21.1953 |
| Manifold | flag-off | 3 | 154.466 / 126.591 | 201.375 / 128.656 | 208 / 46 | 396 / 1898 | 0 / 571 | 128 / 584 | 0.36382 | 22.9081 |
| Manifold | flag-off | 4 | 6.461 / 5.852 | 3.382 / 6.706 | 7 / 0 | 21 / 87 | 3 / 13 | 14 / 18 | 0.00000 | 13.7205 |
| Manifold | flag-off | 5 | 156.558 / 154.148 | 203.031 / 130.832 | 201 / 44 | 426 / 1846 | 0 / 533 | 81 / 533 | 0.40028 | 28.8975 |
| Manifold | flag-off | 6 | 155.363 / 158.596 | 192.774 / 129.089 | 183 / 32 | 437 / 1888 | 0 / 555 | 92 / 408 | 0.35203 | 33.7032 |
| Manifold | flag-off | 7 | 148.460 / 168.430 | 168.759 / 100.669 | 188 / 17 | 448 / 1578 | 0 / 583 | 90 / 514 | 0.38045 | 41.3412 |
| Manifold | flag-off | 8 | 21.239 / 9.265 | 7.974 / 1.153 | 3 / 0 | 5 / 0 | 1 / 14 | 0 / 0 | 0.00000 | 3.0259 |
| Manifold | flag-off | 9 | 21.216 / 9.928 | 8.003 / 0.506 | 3 / 0 | 6 / 0 | 2 / 16 | 0 / 0 | 0.00000 | 3.5348 |
| Manifold | flag-off | 10 | 21.216 / 10.170 | 8.053 / 0.530 | 2 / 0 | 6 / 0 | 2 / 16 | 0 / 0 | 0.00000 | 3.5240 |
| Manifold | flag-off | 11 | 21.216 / 10.700 | 8.601 / 0.740 | 2 / 0 | 6 / 0 | 2 / 16 | 0 / 0 | 0.00000 | 3.5240 |

## Isolated level diagnostics

These scratch plans seed the frozen preceding schedule and replan only the named level. Posted acceptance uses the whole schedules. Local cut coverage is reported for the isolated paths and a nonzero or missing omitted-cut count suppresses flag-on measurements.

| Sample | Build | Level | Planner cut input / omitted cuts / omitted entries | Independent wrong / above normal mm | Sliver count / mm² | Shared / broad cleanup | Proud wall mm | Residue ours / kernel mm² | Bite strokes | Plan s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Mold | flag-on | 4 | 67 / 0 / 0 | 0.000000 / 0.000000 | 1 / 66.82 | 4 / 5 | 66.20 | 66.82 / 0.00 | 0 | 9.795 |
| Mold | flag-off | 4 | 67 / 0 / 0 | 0.000000 / 0.000000 | 1 / 66.82 | 4 / 5 | 66.20 | 66.82 / 0.00 | 0 | 0.079 |
| Mold | flag-on | 11 | 20671 / 0 / 0 | 0.000000 / 0.000000 | 92 / 62.15 | 7 / 111 | 144.80 | 309.57 / 170.89 | 9 | 71.751 |
| Mold | flag-off | 11 | 20615 / 0 / 0 | 0.000000 / 0.000000 | 81 / 61.29 | 7 / 100 | 143.01 | 344.96 / 170.89 | 0 | 17.311 |
| Mold | flag-on | 12 | 18607 / 0 / 0 | 0.000000 / 0.000000 | 9 / 0.47 | 8 / 105 | 28.10 | 196.15 / 122.62 | 3 | 54.448 |
| Mold | flag-off | 12 | 18549 / 0 / 0 | 0.000000 / 0.000000 | 10 / 0.48 | 8 / 102 | 28.20 | 209.15 / 122.62 | 0 | 10.741 |
| Manifold | flag-on | 2 | 4724 / 0 / 0 | 0.206222 / 1.146724 | 70 / 56.52 | 6 / 295 | 78.76 | 214.91 / 184.54 | 0 | 103.318 |
| Manifold | flag-off | 2 | 4821 / 0 / 0 | 0.000000 / 0.158493 | 89 / 58.20 | 6 / 291 | 80.59 | 224.58 / 184.54 | 0 | 42.208 |

## Emitted strokes by target patch

Rows group the same target seed across pass commits. Area is the planner-mask removal attributed to these strokes. Remainder is the planner target left after the last emitted block. The fixed-mask table separately gives the final independent residue. Probe time sums only the trials that produced these emitted blocks.

| Scope | Target seed XY (mm) | Strokes (one chord) | Length min / p50 / max (mm) | Area taken / target remainder (mm²) | Peak (°) | Stroke probe s | Stops and most frequent refused searches |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| manifold isolate L2 | — | 0 | — | 0 | — | — | No qualifying strokes posted |
| mold isolate L4 | — | 0 | — | 0 | — | — | No qualifying strokes posted |
| mold isolate L11 | (50.740, 40.835) | 9 (0) | 3.375 / 5.062 / 6.562 | 34.884 / 249.012 | 50.00 | 6.215 | centre domain × 9 · search stroke leaves the nested family × 20, stroke length below R/2 × 6, no removal × 4 |
| mold isolate L12 | (51.488, 42.005) | 3 (0) | 3.000 / 6.187 / 6.562 | 12.393 / 267.117 | 49.00 | 2.023 | centre domain × 3 · search stroke leaves the nested family × 56, no removal × 9, stroke length below R/2 × 9 |
| bracket L1 | (17.836, 42.003) | 1 (0) | 3.000 / 3.000 / 3.000 | 1.986 / 330.697 | 32.00 | 0.279 | centre domain × 1 · search stroke length below R/2 × 7, stroke leaves the nested family × 3 |
| mold L3 | (87.246, 19.810) | 1 (0) | 5.625 / 5.625 / 5.625 | 2.531 / 115.646 | 50.00 | 2.681 | load × 1 · search stroke removal below R²/20 × 10, bite heading search limit × 1 |
| mold L11 | (50.740, 40.835) | 9 (0) | 3.375 / 5.062 / 6.562 | 34.884 / 249.012 | 50.00 | 6.474 | centre domain × 9 · search stroke leaves the nested family × 20, stroke length below R/2 × 6, no removal × 4 |
| mold L12 | (51.488, 42.005) | 3 (0) | 3.000 / 6.187 / 6.562 | 12.393 / 267.117 | 49.00 | 1.953 | centre domain × 3 · search stroke leaves the nested family × 56, no removal × 9, stroke length below R/2 × 9 |
| manifold L0 | (84.513, 37.199) | 1 (0) | 16.125 / 16.125 / 16.125 | 10.521 / 62.279 | 47.00 | 1.736 | load × 1 · search stroke length below R/2 × 3, load × 2, bite heading search limit × 2 |
| manifold L7 | (42.173, 51.612) | 1 (0) | 3.000 / 3.000 / 3.000 | 2.470 / 90.185 | 48.00 | 0.339 | centre domain × 1 · search stroke length below R/2 × 13, stroke leaves the nested family × 8, centre domain × 4 |

## Fixed patch coverage

Fixed live cells come from the Run 33c replay. Direct post attribution counts cells first removed by tagged posted bite cuts. The final live mask comes from the frozen section residue replay. A change to ordinary cuts can also change the final mask. Nearby recorded reasons can overlap and are given as counts. Isolates use the linker’s local planned-versus-retained cut coverage. Authoritative zero gates apply to whole schedules.

| Patch | Scope | Build | Fixed area / kernel residual mm² | Final residual mm² | Direct bite removal mm² | Bites touching (single) | Stroke min / p50 / max mm | Nearby recorded gap reasons |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| manifold-1 | whole | flag-off | 14.001 / 0.000 | 14.001 | 0.000 | 0 (0) | — | fine replay found residue between occupied planning samples × 2, no legal centre can reach this stock with the cutter footprint × 7, pass exceeds climb or engagement in the posted section chart × 1 |
| manifold-1 | isolation | flag-off | 14.001 / 0.000 | 14.001 | 0.000 | 0 (0) | — | fine replay found residue between occupied planning samples × 2, no legal centre can reach this stock with the cutter footprint × 7, pass exceeds climb or engagement in the posted section chart × 1 |
| manifold-1 | whole | flag-on | 14.001 / 0.000 | 6.987 | 0.000 | 0 (0) | — | bite leftover without a certified removing stroke × 1, fine replay found residue between occupied planning samples × 5, no legal centre can reach this stock with the cutter footprint × 7 |
| manifold-1 | isolation | flag-on | 14.001 / 0.000 | 6.987 | 0.000 | 0 (0) | — | bite leftover without a certified removing stroke × 1, fine replay found residue between occupied planning samples × 5, no legal centre can reach this stock with the cutter footprint × 7 |
| manifold-1 | archived isolation | 34b flag-on | 14.001 / 0.000 | 0.000 | 12.902 | 126 (74) | 0.187 / 0.375 / 2.438 | engagement at allowance × 1, fine replay found residue between occupied planning samples × 1, no legal centre can reach this stock with the cutter footprint × 7 |
| manifold-2 | whole | flag-off | 11.206 / 0.000 | 11.206 | 0.000 | 0 (0) | — | engagement above normal ceiling × 1, fine replay found residue between occupied planning samples × 4, no legal centre can reach this stock with the cutter footprint × 6 |
| manifold-2 | isolation | flag-off | 11.206 / 0.000 | 11.206 | 0.000 | 0 (0) | — | engagement above normal ceiling × 1, fine replay found residue between occupied planning samples × 4, no legal centre can reach this stock with the cutter footprint × 6 |
| manifold-2 | whole | flag-on | 11.206 / 0.000 | 11.206 | 0.000 | 0 (0) | — | bite leftover without a certified removing stroke × 1, bite patch below the R²/4 area floor × 1, fine replay found residue between occupied planning samples × 3, no legal centre can reach this stock with the cutter footprint × 6 |
| manifold-2 | isolation | flag-on | 11.206 / 0.000 | 11.206 | 0.000 | 0 (0) | — | bite leftover without a certified removing stroke × 1, bite patch below the R²/4 area floor × 1, fine replay found residue between occupied planning samples × 3, no legal centre can reach this stock with the cutter footprint × 6 |
| manifold-2 | archived isolation | 34b flag-on | 11.206 / 0.000 | 0.000 | 10.652 | 125 (98) | 0.187 / 0.188 / 1.688 | bite would leave a thin stock strip × 1, fine replay found residue between occupied planning samples × 2, no legal centre can reach this stock with the cutter footprint × 6 |
| mold-1 | whole | flag-off | 83.259 / 0.000 | 83.259 | 0.000 | 0 (0) | — | fine replay found residue between occupied planning samples × 4, front has no certified approach from cleared stock × 1 |
| mold-1 | isolation | flag-off | 83.259 / 0.000 | 83.259 | 0.000 | 0 (0) | — | fine replay found residue between occupied planning samples × 4, front has no certified approach from cleared stock × 1 |
| mold-1 | whole | flag-on | 83.259 / 0.000 | 83.259 | 0.000 | 0 (0) | — | bite leftover without a certified removing stroke × 1, fine replay found residue between occupied planning samples × 12, interior front lacks wall clearance or minimum live stock removal × 3 |
| mold-1 | isolation | flag-on | 83.259 / 0.000 | 83.259 | 0.000 | 0 (0) | — | bite leftover without a certified removing stroke × 1, fine replay found residue between occupied planning samples × 12, interior front lacks wall clearance or minimum live stock removal × 3 |
| mold-1 | archived isolation | 34b flag-on | 83.259 / 0.000 | 11.558 | 52.233 | 86 (45) | 0.187 / 0.375 / 6.938 | bite patch exhausted its heading search allotment × 1, fine replay found residue between occupied planning samples × 4 |

### Nearby refused trials

Counts are from failed searches whose recorded terminal border pose was at most one cutter radius from the fixed footprint. They identify nearby attempts and do not assign all candidate stations to the patch.

| Patch | Scope | Build | Nearby refused searches by last check |
| --- | --- | --- | --- |
| manifold-1 | whole | flag-on | centre domain × 63, stroke length below R/2 × 14, bite heading search limit × 13, direction × 6, load × 1 |
| manifold-1 | isolation | flag-on | centre domain × 63, stroke length below R/2 × 14, bite heading search limit × 13, direction × 6, load × 1 |
| manifold-2 | whole | flag-on | centre domain × 12, direction × 12, stroke length below R/2 × 9, load × 8 |
| manifold-2 | isolation | flag-on | centre domain × 12, direction × 12, stroke length below R/2 × 9, load × 8 |

## Bridge stock reached only by sub-minimum strokes

Intrinsic-chart probe-cell centres were mapped to the fixed world R/64 square containing each centre. This table intersects the candidate probes with still-live fixed cells and removes every cell also covered by a sampled qualifying stroke. A zero records a lack of short-only cells among the sampled offers. The scope is the recorded search and its work limits.

| Manifold L2 patch | Whole-schedule L2 cut parity | Fixed residual mm² | Short probes mm² | Qualifying probes mm² | Both mm² | Short-only residual mm² |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| manifold-1 | match | 6.987 | 2.373 | 0.000 | 0.000 | 2.373 |
| manifold-2 | match | 11.206 | 0.000 | 0.000 | 0.000 | 0.000 |

### Historically removed by a sub-minimum stroke

The 34b chronological replay attributes these cells to the first posted bite that removed them. Its stroke had a length below R/2. This historical attribution measures the observed removal. The candidate-probe table separately measures the bounded search.

| Bridge | Area first removed by old short strokes mm² | Of that area still live in Run 36 mm² | Old short strokes that removed fixed cells |
| --- | ---: | ---: | ---: |
| manifold-1 | 12.902 | 6.688 | 57 |
| manifold-2 | 10.652 | 10.652 | 105 |

The [Manifold L2 bridge view](manifold-l2-bridge.png) shows the retained stock, the historical short-stroke footprint, and the candidate’s sampled short-only cells.

## Slivers, cleanup and wall skin

### Isolated gate levels

| Section | Path | Final slivers count / mm² | Pass ends with slivers | Peak count / mm² | Shared cleanup count / mm / s | All short/low-removal count / mm / s | Wall skin p50 / p95 / max mm | Proud / reachable / unreachable wall mm |
|---|---|---|---|---|---|---|---|---|
| manifold-l2 | kernel | 13 / 33.27 | 924/983 | 20 / 48.78 | 77 / 283.6 / 7.09 | 980 / 2208.1 / 61.76 | 0.300 / 0.792 / 12.042 | 47.68 / 566.16 / 93.75 |
| manifold-l2 | flag-on | 70 / 56.52 | 296/296 | 70 / 72.99 | 6 / 21.6 / 0.53 | 295 / 1809.3 / 40.67 | 0.300 / 0.933 / 12.113 | 78.76 / 566.16 / 93.75 |
| manifold-l2 | flag-off | 89 / 58.20 | 292/292 | 89 / 72.88 | 6 / 29.2 / 0.69 | 291 / 1837.9 / 41.22 | 0.300 / 0.933 / 12.394 | 80.59 / 566.16 / 93.75 |
| mold-l4 | kernel | 0 / 0.00 | 17/26 | 134 / 2.97 | 0 / 0.0 / 0.00 | 25 / 57.0 / 1.51 | 0.300 / 0.370 / 0.394 | 0.00 / 66.20 / 352.62 |
| mold-l4 | flag-on | 1 / 66.82 | 5/5 | 1 / 68.83 | 4 / 3.4 / 0.13 | 5 / 24.5 / 0.56 | 1.378 / 1.683 / 1.777 | 66.20 / 66.20 / 352.62 |
| mold-l4 | flag-off | 1 / 66.82 | 5/5 | 1 / 68.83 | 4 / 3.4 / 0.13 | 5 / 24.5 / 0.56 | 1.378 / 1.683 / 1.777 | 66.20 / 66.20 / 352.62 |
| mold-l11 | kernel | 28 / 27.67 | 810/810 | 21 / 37.08 | 37 / 87.2 / 2.31 | 783 / 1489.0 / 42.83 | 0.300 / 2.480 / 13.284 | 49.64 / 448.50 / 36.10 |
| mold-l11 | flag-on | 92 / 62.15 | 144/144 | 107 / 63.40 | 7 / 18.8 / 0.48 | 111 / 935.8 / 20.51 | 0.300 / 12.628 / 15.534 | 144.80 / 448.50 / 36.10 |
| mold-l11 | flag-off | 81 / 61.29 | 133/133 | 107 / 63.40 | 7 / 18.8 / 0.48 | 100 / 908.1 / 19.78 | 0.300 / 12.722 / 15.534 | 143.01 / 448.50 / 36.10 |
| mold-l12 | kernel | 3 / 0.03 | 563/574 | 5 / 1.65 | 8 / 12.6 / 0.38 | 555 / 1865.1 / 46.77 | 0.300 / 0.300 / 12.066 | 12.93 / 353.96 / 101.35 |
| mold-l12 | flag-on | 9 / 0.47 | 98/132 | 43 / 3.38 | 8 / 60.8 / 1.35 | 105 / 895.6 / 19.43 | 0.300 / 0.816 / 13.941 | 28.10 / 353.96 / 101.35 |
| mold-l12 | flag-off | 10 / 0.48 | 95/129 | 43 / 3.38 | 8 / 60.8 / 1.35 | 102 / 878.9 / 19.02 | 0.300 / 1.191 / 13.941 | 28.20 / 353.96 / 101.35 |

### Whole schedules

| Section | Path | Final slivers count / mm² | Pass ends with slivers | Peak count / mm² | Shared cleanup count / mm / s | All short/low-removal count / mm / s | Wall skin p50 / p95 / max mm | Proud / reachable / unreachable wall mm |
|---|---|---|---|---|---|---|---|---|
| bracket | kernel | 0 / 0.00 | 2159/2600 | 31 / 61.23 | 137 / 645.1 / 15.67 | 2525 / 5854.5 / 151.93 | 0.300 / 0.370 / 0.511 | 0.68 / 2487.82 / 302.31 |
| bracket | flag-on | 16 / 18.68 | 54/195 | 11 / 87.57 | 19 / 87.9 / 2.03 | 104 / 3349.6 / 68.61 | 0.300 / 0.300 / 0.792 | 5.47 / 2487.82 / 302.31 |
| bracket | flag-off | 15 / 26.31 | 41/191 | 5 / 87.57 | 18 / 44.7 / 1.18 | 99 / 3261.0 / 66.79 | 0.300 / 0.300 / 0.370 | 0.00 / 2487.82 / 302.31 |
| mold | kernel | 199 / 37.16 | 2553/2878 | 134 / 59.54 | 208 / 360.1 / 9.92 | 2777 / 7466.4 / 189.49 | 0.300 / 0.370 / 13.284 | 86.78 / 2894.53 / 5275.09 |
| mold | flag-on | 644 / 194.21 | 396/494 | 157 / 214.73 | 76 / 1950.7 / 39.83 | 389 / 12726.8 / 260.02 | 0.300 / 1.355 / 15.534 | 579.26 / 2894.53 / 5275.09 |
| mold | flag-off | 634 / 193.36 | 386/484 | 157 / 214.73 | 76 / 1950.7 / 39.83 | 379 / 12685.4 / 258.99 | 0.300 / 1.378 / 15.534 | 577.57 / 2894.53 / 5275.09 |
| manifold | kernel | 125 / 176.71 | 5612/5862 | 46 / 55.79 | 461 / 1355.8 / 35.73 | 5826 / 14009.2 / 381.86 | 0.300 / 0.417 / 12.206 | 246.31 / 4742.81 / 1558.77 |
| manifold | flag-on | 591 / 218.91 | 1715/1814 | 137 / 177.21 | 99 / 627.6 / 13.77 | 1763 / 13744.4 / 301.04 | 0.300 / 0.769 / 12.417 | 373.34 / 4742.81 / 1558.77 |
| manifold | flag-off | 534 / 203.56 | 1659/1786 | 133 / 177.21 | 86 / 550.1 / 12.07 | 1735 / 13673.7 / 299.51 | 0.300 / 0.863 / 12.675 | 320.85 / 4742.81 / 1558.77 |

### Whole-schedule levels

| Section | Path | Final slivers count / mm² | Pass ends with slivers | Peak count / mm² | Shared cleanup count / mm / s | All short/low-removal count / mm / s | Wall skin p50 / p95 / max mm | Proud / reachable / unreachable wall mm |
|---|---|---|---|---|---|---|---|---|
| bracket L0 | kernel | 0 / 0.00 | 452/488 | 25 / 25.58 | 27 / 108.6 / 2.71 | 468 / 704.6 / 20.53 | 0.300 / 0.370 / 0.511 | 0.29 / 324.54 / 157.41 |
| bracket L0 | flag-on | 5 / 8.77 | 12/51 | 5 / 55.41 | 6 / 14.9 / 0.39 | 26 / 959.0 / 19.54 | 0.300 / 0.300 / 0.347 | 0.00 / 324.54 / 157.41 |
| bracket L1 | kernel | 0 / 0.00 | 416/502 | 25 / 25.58 | 26 / 108.2 / 2.69 | 482 / 718.8 / 21.15 | 0.300 / 0.370 / 0.417 | 0.19 / 324.53 / 72.45 |
| bracket L1 | flag-on | 6 / 1.13 | 23/55 | 11 / 72.69 | 7 / 58.1 / 1.24 | 30 / 1036.9 / 21.06 | 0.300 / 0.370 / 0.792 | 5.47 / 324.53 / 72.45 |
| bracket L2 | kernel | 0 / 0.00 | 138/361 | 2 / 3.30 | 0 / 0.0 / 0.00 | 350 / 1815.2 / 41.80 | 0.300 / 0.300 / 0.417 | 0.19 / 324.53 / 72.45 |
| bracket L2 | flag-on | 5 / 8.77 | 12/45 | 5 / 87.57 | 6 / 14.9 / 0.39 | 32 / 107.9 / 2.54 | 0.300 / 0.300 / 0.300 | 0.00 / 324.53 / 72.45 |
| bracket L3 | kernel | 0 / 0.00 | 378/379 | 19 / 21.67 | 21 / 93.3 / 2.27 | 371 / 543.4 / 15.27 | 0.300 / 0.370 / 0.370 | 0.00 / 375.27 / 0.00 |
| bracket L3 | flag-on | 0 / 0.00 | 3/15 | 3 / 0.04 | 0 / 0.0 / 0.00 | 5 / 36.1 / 0.90 | 0.300 / 0.300 / 0.347 | 0.00 / 375.27 / 0.00 |
| bracket L4 | kernel | 0 / 0.00 | 390/422 | 23 / 48.46 | 17 / 161.2 / 3.55 | 414 / 661.8 / 18.23 | 0.300 / 0.370 / 0.370 | 0.00 / 375.27 / 0.00 |
| bracket L4 | flag-on | 0 / 0.00 | 4/14 | 2 / 33.81 | 0 / 0.0 / 0.00 | 3 / 32.8 / 0.83 | 0.300 / 0.300 / 0.323 | 0.00 / 375.27 / 0.00 |
| bracket L5 | kernel | 0 / 0.00 | 173/231 | 4 / 7.82 | 3 / 23.0 / 0.54 | 225 / 971.1 / 22.53 | 0.300 / 0.370 / 0.370 | 0.00 / 375.27 / 0.00 |
| bracket L5 | flag-on | 0 / 0.00 | 0/13 | 0 / 0.00 | 0 / 0.0 / 0.00 | 8 / 1176.9 / 23.74 | 0.300 / 0.300 / 0.300 | 0.00 / 375.27 / 0.00 |
| bracket L6 | kernel | 0 / 0.00 | 212/217 | 31 / 61.23 | 43 / 150.7 / 3.89 | 215 / 439.5 / 12.41 | 0.370 / 0.370 / 0.394 | 0.00 / 388.40 / 0.00 |
| bracket L6 | flag-on | 0 / 0.00 | 0/2 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.300 / 0.347 | 0.00 / 388.40 / 0.00 |
| bracket L0 | flag-off | 5 / 8.77 | 12/51 | 5 / 55.41 | 6 / 14.9 / 0.39 | 26 / 959.0 / 19.54 | 0.300 / 0.300 / 0.347 | 0.00 / 324.54 / 157.41 |
| bracket L1 | flag-off | 5 / 8.77 | 10/51 | 5 / 11.21 | 6 / 14.9 / 0.39 | 25 / 948.3 / 19.24 | 0.300 / 0.300 / 0.370 | 0.00 / 324.53 / 72.45 |
| bracket L2 | flag-off | 5 / 8.77 | 12/45 | 5 / 87.57 | 6 / 14.9 / 0.39 | 32 / 107.9 / 2.54 | 0.300 / 0.300 / 0.300 | 0.00 / 324.53 / 72.45 |
| bracket L3 | flag-off | 0 / 0.00 | 3/15 | 3 / 0.04 | 0 / 0.0 / 0.00 | 5 / 36.1 / 0.90 | 0.300 / 0.300 / 0.347 | 0.00 / 375.27 / 0.00 |
| bracket L4 | flag-off | 0 / 0.00 | 4/14 | 2 / 33.81 | 0 / 0.0 / 0.00 | 3 / 32.8 / 0.83 | 0.300 / 0.300 / 0.323 | 0.00 / 375.27 / 0.00 |
| bracket L5 | flag-off | 0 / 0.00 | 0/13 | 0 / 0.00 | 0 / 0.0 / 0.00 | 8 / 1176.9 / 23.74 | 0.300 / 0.300 / 0.300 | 0.00 / 375.27 / 0.00 |
| bracket L6 | flag-off | 0 / 0.00 | 0/2 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.300 / 0.347 | 0.00 / 388.40 / 0.00 |
| mold L0 | kernel | 0 / 0.00 | 23/33 | 81 / 1.24 | 0 / 0.0 / 0.00 | 32 / 48.2 / 1.33 | 0.300 / 0.370 / 0.394 | 0.00 / 76.01 / 354.74 |
| mold L0 | flag-on | 157 / 10.20 | 16/19 | 157 / 70.78 | 14 / 521.1 / 10.53 | 18 / 625.4 / 12.61 | 0.464 / 0.628 / 0.698 | 65.89 / 76.01 / 354.74 |
| mold L1 | kernel | 0 / 0.00 | 17/26 | 68 / 2.20 | 0 / 0.0 / 0.00 | 25 / 37.6 / 1.01 | 0.300 / 0.370 / 0.370 | 0.00 / 74.01 / 354.21 |
| mold L1 | flag-on | 105 / 9.09 | 29/32 | 105 / 68.78 | 28 / 975.2 / 19.69 | 32 / 1076.3 / 21.72 | 0.464 / 0.581 / 0.652 | 62.99 / 74.01 / 354.21 |
| mold L2 | kernel | 0 / 0.00 | 20/30 | 68 / 1.79 | 0 / 0.0 / 0.00 | 29 / 37.1 / 1.07 | 0.300 / 0.347 / 0.394 | 0.00 / 71.71 / 353.68 |
| mold L2 | flag-on | 0 / 0.00 | 2/5 | 1 / 64.95 | 1 / 30.3 / 0.61 | 4 / 102.6 / 2.05 | 0.300 / 0.300 / 0.370 | 0.00 / 71.71 / 353.68 |
| mold L3 | kernel | 0 / 0.00 | 329/406 | 73 / 7.53 | 10 / 48.8 / 1.11 | 368 / 887.9 / 22.47 | 0.300 / 0.370 / 1.894 | 16.14 / 386.98 / 35.25 |
| mold L3 | flag-on | 6 / 4.64 | 73/74 | 48 / 100.42 | 4 / 184.5 / 3.75 | 37 / 1299.5 / 26.47 | 0.300 / 1.519 / 1.894 | 93.38 / 386.98 / 35.25 |
| mold L4 | kernel | 0 / 0.00 | 17/26 | 134 / 2.97 | 0 / 0.0 / 0.00 | 25 / 57.0 / 1.51 | 0.300 / 0.370 / 0.394 | 0.00 / 66.20 / 352.62 |
| mold L4 | flag-on | 1 / 66.82 | 5/5 | 1 / 68.83 | 4 / 3.4 / 0.13 | 5 / 24.5 / 0.56 | 1.378 / 1.683 / 1.777 | 66.20 / 66.20 / 352.62 |
| mold L5 | kernel | 0 / 0.00 | 33/45 | 23 / 56.84 | 10 / 8.2 / 0.28 | 44 / 26.3 / 1.04 | 0.300 / 0.370 / 0.394 | 0.00 / 63.01 / 352.09 |
| mold L5 | flag-on | 11 / 13.48 | 6/6 | 12 / 37.61 | 5 / 23.9 / 0.55 | 6 / 41.1 / 1.00 | 0.300 / 1.191 / 1.284 | 24.46 / 63.01 / 352.09 |
| mold L6 | kernel | 0 / 0.00 | 2/59 | 1 / 3.88 | 1 / 56.6 / 1.15 | 51 / 2372.9 / 48.48 | 0.300 / 0.300 / 0.300 | 0.00 / 272.10 / 140.24 |
| mold L6 | flag-on | 0 / 0.00 | 1/52 | 1 / 9.26 | 1 / 97.6 / 1.97 | 52 / 7203.8 / 144.68 | 0.300 / 0.300 / 0.300 | 0.00 / 272.10 / 140.24 |
| mold L7 | kernel | 0 / 0.00 | 56/59 | 60 / 27.14 | 14 / 9.2 / 0.33 | 59 / 47.4 / 1.77 | 0.300 / 0.370 / 0.417 | 0.09 / 59.37 / 419.58 |
| mold L7 | flag-on | 41 / 12.64 | 1/1 | 41 / 12.64 | 0 / 0.0 / 0.00 | 1 / 19.8 / 0.41 | 0.558 / 0.839 / 0.909 | 45.19 / 59.37 / 419.58 |
| mold L8 | kernel | 0 / 0.00 | 149/237 | 32 / 20.38 | 47 / 12.1 / 0.65 | 237 / 53.8 / 3.30 | 0.300 / 0.347 / 0.394 | 0.00 / 55.30 / 434.62 |
| mold L8 | flag-on | 0 / 0.00 | 1/2 | 1 / 13.32 | 1 / 15.7 / 0.31 | 2 / 37.4 / 0.90 | 0.300 / 0.300 / 0.370 | 0.00 / 55.30 / 434.62 |
| mold L9 | kernel | 1 / 0.01 | 153/153 | 52 / 13.66 | 40 / 12.8 / 0.79 | 153 / 41.3 / 2.67 | 0.300 / 0.370 / 0.394 | 0.00 / 50.57 / 440.06 |
| mold L9 | flag-on | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 1 / 15.3 / 0.45 | 0.300 / 0.347 / 0.394 | 0.00 / 50.57 / 440.06 |
| mold L10 | kernel | 1 / 0.01 | 57/57 | 80 / 6.50 | 8 / 3.8 / 0.18 | 57 / 20.9 / 1.01 | 0.300 / 0.370 / 0.417 | 0.09 / 45.18 / 443.55 |
| mold L10 | flag-on | 78 / 2.71 | 1/1 | 78 / 2.71 | 0 / 0.0 / 0.00 | 1 / 6.7 / 0.15 | 0.394 / 0.511 / 0.558 | 20.21 / 45.18 / 443.55 |
| mold L11 | kernel | 28 / 27.67 | 810/810 | 21 / 37.08 | 37 / 87.2 / 2.31 | 783 / 1489.0 / 42.83 | 0.300 / 2.480 / 13.284 | 49.64 / 448.50 / 36.10 |
| mold L11 | flag-on | 92 / 62.15 | 144/144 | 107 / 63.40 | 7 / 18.8 / 0.48 | 111 / 935.8 / 20.51 | 0.300 / 12.628 / 15.534 | 144.80 / 448.50 / 36.10 |
| mold L12 | kernel | 3 / 0.03 | 563/574 | 5 / 1.65 | 8 / 12.6 / 0.38 | 555 / 1865.1 / 46.77 | 0.300 / 0.300 / 12.066 | 12.93 / 353.96 / 101.35 |
| mold L12 | flag-on | 9 / 0.47 | 98/132 | 43 / 3.38 | 8 / 60.8 / 1.35 | 105 / 895.6 / 19.43 | 0.300 / 0.816 / 13.941 | 28.10 / 353.96 / 101.35 |
| mold L13 | kernel | 10 / 5.33 | 284/322 | 11 / 59.54 | 27 / 89.4 / 2.27 | 319 / 413.2 / 12.33 | 0.300 / 0.370 / 0.511 | 5.20 / 418.18 / 37.38 |
| mold L13 | flag-on | 2 / 7.44 | 5/5 | 2 / 8.85 | 0 / 0.0 / 0.00 | 4 / 20.2 / 0.48 | 0.300 / 0.417 / 0.511 | 22.14 / 418.18 / 37.38 |
| mold L14 | kernel | 67 / 3.32 | 40/40 | 67 / 5.11 | 6 / 19.4 / 0.48 | 40 / 68.9 / 1.90 | 0.300 / 0.441 / 0.464 | 2.70 / 35.98 / 419.22 |
| mold L14 | flag-on | 53 / 3.79 | 3/3 | 54 / 4.10 | 3 / 19.4 / 0.44 | 3 / 19.4 / 0.44 | 0.347 / 0.441 / 0.464 | 5.76 / 35.98 / 419.22 |
| mold L15 | kernel | 89 / 0.79 | 0/0 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.347 / 0.394 / 0.394 | 0.00 / 35.37 / 419.40 |
| mold L15 | flag-on | 89 / 0.79 | 3/3 | 89 / 0.79 | 0 / 0.0 / 0.00 | 3 / 13.6 / 0.32 | 0.300 / 0.394 / 0.394 | 0.00 / 35.37 / 419.40 |
| mold L16 | kernel | 0 / 0.00 | 0/0 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | — / — / — | 0.00 / 0.00 / 448.97 |
| mold L16 | flag-on | 0 / 0.00 | 0/0 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | — / — / — | 0.00 / 0.00 / 448.97 |
| mold L17 | kernel | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.370 / 0.370 / 0.370 | 0.00 / 382.11 / 132.03 |
| mold L17 | flag-on | 0 / 0.00 | 8/9 | 1 / 214.73 | 0 / 0.0 / 0.00 | 4 / 389.7 / 7.82 | 0.300 / 0.300 / 0.417 | 0.14 / 382.11 / 132.03 |
| mold L0 | flag-off | 157 / 10.20 | 16/19 | 157 / 70.78 | 14 / 521.1 / 10.53 | 18 / 625.4 / 12.61 | 0.464 / 0.628 / 0.698 | 65.89 / 76.01 / 354.74 |
| mold L1 | flag-off | 105 / 9.09 | 29/32 | 105 / 68.78 | 28 / 975.2 / 19.69 | 32 / 1076.3 / 21.72 | 0.464 / 0.581 / 0.652 | 62.99 / 74.01 / 354.21 |
| mold L2 | flag-off | 0 / 0.00 | 2/5 | 1 / 64.95 | 1 / 30.3 / 0.61 | 4 / 102.6 / 2.05 | 0.300 / 0.300 / 0.370 | 0.00 / 71.71 / 353.68 |
| mold L3 | flag-off | 6 / 4.64 | 77/78 | 48 / 100.42 | 4 / 184.5 / 3.75 | 41 / 1302.6 / 26.59 | 0.300 / 1.519 / 1.894 | 93.38 / 386.98 / 35.25 |
| mold L4 | flag-off | 1 / 66.82 | 5/5 | 1 / 68.83 | 4 / 3.4 / 0.13 | 5 / 24.5 / 0.56 | 1.378 / 1.683 / 1.777 | 66.20 / 66.20 / 352.62 |
| mold L5 | flag-off | 11 / 13.48 | 6/6 | 12 / 37.61 | 5 / 23.9 / 0.55 | 6 / 41.1 / 1.00 | 0.300 / 1.191 / 1.284 | 24.46 / 63.01 / 352.09 |
| mold L6 | flag-off | 0 / 0.00 | 1/52 | 1 / 9.26 | 1 / 97.6 / 1.97 | 52 / 7203.8 / 144.68 | 0.300 / 0.300 / 0.300 | 0.00 / 272.10 / 140.24 |
| mold L7 | flag-off | 41 / 12.64 | 1/1 | 41 / 12.64 | 0 / 0.0 / 0.00 | 1 / 19.8 / 0.41 | 0.558 / 0.839 / 0.909 | 45.19 / 59.37 / 419.58 |
| mold L8 | flag-off | 0 / 0.00 | 1/2 | 1 / 13.32 | 1 / 15.7 / 0.31 | 2 / 37.4 / 0.90 | 0.300 / 0.300 / 0.370 | 0.00 / 55.30 / 434.62 |
| mold L9 | flag-off | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 1 / 15.3 / 0.45 | 0.300 / 0.347 / 0.394 | 0.00 / 50.57 / 440.06 |
| mold L10 | flag-off | 78 / 2.71 | 1/1 | 78 / 2.71 | 0 / 0.0 / 0.00 | 1 / 6.7 / 0.15 | 0.394 / 0.511 / 0.558 | 20.21 / 45.18 / 443.55 |
| mold L11 | flag-off | 81 / 61.29 | 133/133 | 107 / 63.40 | 7 / 18.8 / 0.48 | 100 / 908.1 / 19.78 | 0.300 / 12.722 / 15.534 | 143.01 / 448.50 / 36.10 |
| mold L12 | flag-off | 10 / 0.48 | 95/129 | 43 / 3.38 | 8 / 60.8 / 1.35 | 102 / 878.9 / 19.02 | 0.300 / 1.191 / 13.941 | 28.20 / 353.96 / 101.35 |
| mold L13 | flag-off | 2 / 7.44 | 5/5 | 2 / 8.85 | 0 / 0.0 / 0.00 | 4 / 20.2 / 0.48 | 0.300 / 0.417 / 0.511 | 22.14 / 418.18 / 37.38 |
| mold L14 | flag-off | 53 / 3.79 | 3/3 | 54 / 4.10 | 3 / 19.4 / 0.44 | 3 / 19.4 / 0.44 | 0.347 / 0.441 / 0.464 | 5.76 / 35.98 / 419.22 |
| mold L15 | flag-off | 89 / 0.79 | 3/3 | 89 / 0.79 | 0 / 0.0 / 0.00 | 3 / 13.6 / 0.32 | 0.300 / 0.394 / 0.394 | 0.00 / 35.37 / 419.40 |
| mold L16 | flag-off | 0 / 0.00 | 0/0 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | — / — / — | 0.00 / 0.00 / 448.97 |
| mold L17 | flag-off | 0 / 0.00 | 8/9 | 1 / 214.73 | 0 / 0.0 / 0.00 | 4 / 389.7 / 7.82 | 0.300 / 0.300 / 0.417 | 0.14 / 382.11 / 132.03 |
| manifold L0 | kernel | 29 / 40.29 | 910/910 | 33 / 55.79 | 119 / 208.3 / 6.35 | 901 / 1704.2 / 48.32 | 0.300 / 0.394 / 1.120 | 21.64 / 509.88 / 98.05 |
| manifold L0 | flag-on | 134 / 62.92 | 144/156 | 134 / 108.72 | 32 / 219.6 / 4.81 | 136 / 2140.6 / 44.85 | 0.300 / 0.745 / 1.448 | 96.03 / 509.88 / 98.05 |
| manifold L1 | kernel | 45 / 2.55 | 449/451 | 46 / 9.98 | 45 / 37.0 / 1.63 | 445 / 1964.2 / 45.93 | 0.300 / 0.300 / 0.745 | 1.74 / 465.37 / 142.56 |
| manifold L1 | flag-on | 22 / 5.17 | 63/132 | 37 / 18.64 | 6 / 135.6 / 2.74 | 125 / 2329.4 / 48.34 | 0.300 / 0.300 / 0.956 | 4.73 / 465.37 / 142.56 |
| manifold L2 | kernel | 13 / 33.27 | 924/983 | 20 / 48.78 | 77 / 283.6 / 7.09 | 980 / 2208.1 / 61.76 | 0.300 / 0.792 / 12.042 | 47.68 / 566.16 / 93.75 |
| manifold L2 | flag-on | 70 / 56.52 | 296/296 | 70 / 72.99 | 6 / 21.6 / 0.53 | 295 / 1809.3 / 40.67 | 0.300 / 0.933 / 12.113 | 78.76 / 566.16 / 93.75 |
| manifold L3 | kernel | 11 / 37.68 | 858/917 | 20 / 53.19 | 67 / 279.6 / 6.78 | 913 / 2147.9 / 59.18 | 0.300 / 0.792 / 12.019 | 49.01 / 566.08 / 93.82 |
| manifold L3 | flag-on | 71 / 56.16 | 296/296 | 71 / 72.98 | 6 / 21.6 / 0.53 | 295 / 1779.5 / 40.04 | 0.300 / 0.933 / 12.230 | 79.17 / 566.08 / 93.82 |
| manifold L4 | kernel | 2 / 22.93 | 41/41 | 2 / 38.54 | 17 / 42.2 / 1.09 | 41 / 62.9 / 1.75 | 0.300 / 0.956 / 1.120 | 11.27 / 44.51 / 615.38 |
| manifold L4 | flag-on | 2 / 26.37 | 9/9 | 2 / 36.17 | 7 / 84.7 / 1.86 | 9 / 100.8 / 2.21 | 0.300 / 0.956 / 1.120 | 13.79 / 44.51 / 615.38 |
| manifold L5 | kernel | 10 / 14.10 | 837/896 | 20 / 22.63 | 55 / 240.8 / 5.93 | 892 / 2117.2 / 58.67 | 0.300 / 0.581 / 4.519 | 36.15 / 521.53 / 57.69 |
| manifold L5 | flag-on | 75 / 5.10 | 283/288 | 82 / 21.62 | 6 / 29.0 / 0.67 | 287 / 1782.7 / 39.94 | 0.300 / 0.581 / 12.253 | 33.36 / 521.53 / 57.69 |
| manifold L6 | kernel | 8 / 13.77 | 850/909 | 20 / 22.63 | 56 / 247.6 / 6.08 | 905 / 2021.8 / 56.95 | 0.300 / 0.792 / 12.206 | 41.79 / 521.52 / 57.69 |
| manifold L6 | flag-on | 68 / 5.01 | 287/292 | 68 / 21.61 | 7 / 30.7 / 0.70 | 291 / 1802.9 / 40.27 | 0.300 / 0.605 / 12.417 | 33.44 / 521.52 / 57.69 |
| manifold L7 | kernel | 7 / 12.13 | 743/751 | 15 / 24.70 | 25 / 16.8 / 0.78 | 749 / 1782.9 / 49.31 | 0.300 / 2.105 / 12.042 | 37.03 / 179.38 / 399.83 |
| manifold L7 | flag-on | 137 / 1.49 | 294/299 | 137 / 21.58 | 6 / 17.4 / 0.42 | 299 / 1930.9 / 43.15 | 0.300 / 2.081 / 5.198 | 33.02 / 179.38 / 399.83 |
| manifold L8 | kernel | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.370 / 0.370 | 0.00 / 342.10 / 0.00 |
| manifold L8 | flag-on | 3 / 0.04 | 10/10 | 3 / 144.96 | 5 / 13.8 / 0.31 | 5 / 13.8 / 0.31 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L9 | kernel | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.370 / 0.370 | 0.00 / 342.10 / 0.00 |
| manifold L9 | flag-on | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L10 | kernel | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.370 / 0.370 | 0.00 / 342.10 / 0.00 |
| manifold L10 | flag-on | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L11 | kernel | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.370 / 0.370 | 0.00 / 342.10 / 0.00 |
| manifold L11 | flag-on | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L0 | flag-off | 119 / 47.04 | 131/143 | 133 / 85.02 | 19 / 110.6 / 2.48 | 123 / 1999.3 / 41.96 | 0.300 / 0.886 / 1.120 | 44.75 / 509.88 / 98.05 |
| manifold L1 | flag-off | 0 / 0.00 | 37/134 | 38 / 18.64 | 6 / 135.6 / 2.74 | 127 / 2367.1 / 49.16 | 0.300 / 0.300 / 0.417 | 0.06 / 465.37 / 142.56 |
| manifold L2 | flag-off | 89 / 58.20 | 292/292 | 89 / 72.88 | 6 / 29.2 / 0.69 | 291 / 1837.9 / 41.22 | 0.300 / 0.933 / 12.394 | 80.59 / 566.16 / 93.75 |
| manifold L3 | flag-off | 45 / 60.36 | 283/283 | 45 / 72.88 | 5 / 16.1 / 0.40 | 282 / 1732.9 / 38.93 | 0.300 / 0.956 / 12.675 | 82.95 / 566.08 / 93.82 |
| manifold L4 | flag-off | 2 / 26.37 | 9/9 | 2 / 36.17 | 7 / 84.7 / 1.86 | 9 / 100.8 / 2.21 | 0.300 / 0.956 / 1.120 | 13.79 / 44.51 / 615.38 |
| manifold L5 | flag-off | 70 / 5.03 | 294/299 | 72 / 21.62 | 8 / 57.4 / 1.25 | 298 / 1808.4 / 40.56 | 0.300 / 0.581 / 12.253 | 32.93 / 521.53 / 57.69 |
| manifold L6 | flag-off | 71 / 5.04 | 282/287 | 72 / 21.61 | 7 / 33.0 / 0.75 | 286 / 1813.2 / 40.48 | 0.300 / 0.605 / 12.136 | 33.27 / 521.52 / 57.69 |
| manifold L7 | flag-off | 126 / 1.35 | 288/293 | 127 / 21.58 | 5 / 16.0 / 0.39 | 293 / 1945.8 / 43.42 | 0.300 / 2.128 / 12.136 | 31.46 / 179.38 / 399.83 |
| manifold L8 | flag-off | 3 / 0.04 | 10/10 | 3 / 144.96 | 5 / 13.8 / 0.31 | 5 / 13.8 / 0.31 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L9 | flag-off | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L10 | flag-off | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L11 | flag-off | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |

## Non-cutting time by link kind

Each cell shows event count / total seconds, then pure axial NC blocks as fed Z count / seconds and rapid Z count / seconds. Total seconds includes fed entry where present. A fed axial withdrawal tagged Lead is already charged as cutting in camcheck and appears separately below. Ramp and helix feed have lateral motion and are included in the entry total. Subtype rows count continuous stretches of that subtype within an entry.

### Bracket

| Kind | kernel | flag-on | flag-off |
| --- | ---: | ---: | ---: |
| Direct fed link | 316 / 17.48 · 0 / 0.00 · 0 / 0.00 | 3 / 0.13 · 0 / 0.00 · 0 / 0.00 | 1 / 0.02 · 0 / 0.00 · 0 / 0.00 |
| Stay-down route | 825 / 109.30 · 0 / 0.00 · 0 / 0.00 | 20 / 9.82 · 0 / 0.00 · 0 / 0.00 | 11 / 8.08 · 0 / 0.00 · 0 / 0.00 |
| Exact retrace | 1805 / 164.25 · 0 / 0.00 · 0 / 0.00 | 2 / 0.07 · 0 / 0.00 · 0 / 0.00 | 1 / 0.03 · 0 / 0.00 · 0 / 0.00 |
| Minimum lift | 424 / 321.75 · 848 / 178.87 · 0 / 0.00 | 122 / 125.45 · 248 / 34.80 · 61 / 10.19 | 124 / 124.94 · 250 / 35.66 · 52 / 8.97 |
| Full retract | 1 / 0.20 · 1 / 0.20 · 0 / 0.00 | 2 / 0.61 · 0 / 0.00 · 2 / 0.58 | 2 / 0.61 · 0 / 0.00 · 2 / 0.58 |
| Entry descent | 1 / 1.21 · 1 / 1.21 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Inter-level transfer | 6 / 9.64 · 0 / 0.00 · 6 / 1.42 | 6 / 6.15 · 6 / 0.94 · 6 / 0.93 | 6 / 6.15 · 6 / 0.94 · 6 / 0.93 |
| Entry descent (helix) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (ramp) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (plunge) | 1 / 1.21 · 1 / 1.21 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Posted non-cutting s | 622.617 | 142.241 | 139.840 |
| Posted entry feed s | 1.213 | 0.000 | 0.000 |
| Axial Lead blocks charged as cutting, count / s | 7 / 1.66 | 0 / 0.00 | 0 / 0.00 |

### Mold

| Kind | kernel | flag-on | flag-off |
| --- | ---: | ---: | ---: |
| Direct fed link | 721 / 65.07 · 0 / 0.00 · 0 / 0.00 | 7 / 0.45 · 0 / 0.00 · 0 / 0.00 | 7 / 0.45 · 0 / 0.00 · 0 / 0.00 |
| Stay-down route | 751 / 89.12 · 0 / 0.00 · 0 / 0.00 | 57 / 17.85 · 0 / 0.00 · 0 / 0.00 | 55 / 17.73 · 0 / 0.00 · 0 / 0.00 |
| Exact retrace | 1655 / 130.58 · 0 / 0.00 · 0 / 0.00 | 26 / 7.95 · 0 / 0.00 · 0 / 0.00 | 13 / 0.56 · 0 / 0.00 · 0 / 0.00 |
| Minimum lift | 371 / 245.77 · 742 / 132.68 · 0 / 0.00 | 335 / 230.12 · 651 / 87.44 · 108 / 14.94 | 339 / 228.35 · 659 / 88.78 · 108 / 14.94 |
| Full retract | 6 / 2.39 · 6 / 0.58 · 0 / 0.00 | 2 / 0.67 · 1 / 0.01 · 2 / 0.51 | 2 / 0.67 · 1 / 0.01 · 2 / 0.51 |
| Entry descent | 16 / 255.41 · 1 / 0.83 · 5 / 0.32 | 16 / 84.78 · 0 / 0.00 · 0 / 0.00 | 16 / 84.78 · 0 / 0.00 · 0 / 0.00 |
| Inter-level transfer | 16 / 9.41 · 10 / 0.75 · 16 / 1.77 | 16 / 7.48 · 16 / 2.69 · 11 / 1.12 | 16 / 7.48 · 16 / 2.69 · 11 / 1.12 |
| Entry descent (helix) | 11 / 132.22 · 0 / 0.00 · 2 / 0.13 | 11 / 15.54 · 0 / 0.00 · 0 / 0.00 | 11 / 15.54 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (ramp) | 16 / 122.36 · 0 / 0.00 · 3 / 0.19 | 26 / 69.24 · 0 / 0.00 · 0 / 0.00 | 26 / 69.24 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (plunge) | 1 / 0.83 · 1 / 0.83 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Posted non-cutting s | 542.651 | 264.517 | 255.232 |
| Posted entry feed s | 255.089 | 84.782 | 84.782 |
| Axial Lead blocks charged as cutting, count / s | 22 / 3.79 | 0 / 0.00 | 0 / 0.00 |

### Manifold

| Kind | kernel | flag-on | flag-off |
| --- | ---: | ---: | ---: |
| Direct fed link | 2241 / 220.98 · 0 / 0.00 · 0 / 0.00 | 2 / 0.30 · 0 / 0.00 · 0 / 0.00 | 1 / 0.24 · 0 / 0.00 · 0 / 0.00 |
| Stay-down route | 1288 / 184.72 · 0 / 0.00 · 0 / 0.00 | 511 / 117.15 · 0 / 0.00 · 0 / 0.00 | 472 / 106.20 · 0 / 0.00 · 0 / 0.00 |
| Exact retrace | 2868 / 198.28 · 0 / 0.00 · 0 / 0.00 | 363 / 60.80 · 0 / 0.00 · 0 / 0.00 | 354 / 57.54 · 0 / 0.00 · 0 / 0.00 |
| Minimum lift | 326 / 223.50 · 652 / 136.40 · 0 / 0.00 | 1243 / 722.87 · 2470 / 490.68 · 51 / 8.08 | 1246 / 716.71 · 2480 / 489.98 · 53 / 8.34 |
| Full retract | 15 / 6.82 · 15 / 1.25 · 0 / 0.00 | 3 / 1.24 · 1 / 0.01 · 3 / 1.05 | 3 / 1.24 · 1 / 0.01 · 3 / 1.05 |
| Entry descent | 17 / 418.29 · 1 / 1.21 · 14 / 0.89 | 16 / 143.50 · 0 / 0.00 · 1 / 0.07 | 16 / 143.50 · 0 / 0.00 · 1 / 0.07 |
| Inter-level transfer | 11 / 9.66 · 2 / 0.15 · 11 / 2.65 | 11 / 9.21 · 11 / 3.03 · 11 / 1.44 | 11 / 9.29 · 11 / 3.03 · 11 / 1.44 |
| Entry descent (helix) | 12 / 306.12 · 0 / 0.00 · 11 / 0.70 | 12 / 62.06 · 0 / 0.00 · 0 / 0.00 | 12 / 62.06 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (ramp) | 16 / 110.96 · 0 / 0.00 · 3 / 0.19 | 28 / 81.44 · 0 / 0.00 · 1 / 0.07 | 28 / 81.44 · 0 / 0.00 · 1 / 0.07 |
| Entry descent (plunge) | 1 / 1.21 · 1 / 1.21 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Posted non-cutting s | 844.841 | 911.642 | 891.302 |
| Posted entry feed s | 417.401 | 143.426 | 143.426 |
| Axial Lead blocks charged as cutting, count / s | 26 / 7.05 | 0 / 0.00 | 0 / 0.00 |

### Bracket L3 in the whole schedule

Each cell lists connection count / total seconds, followed by fed Z count / seconds and rapid Z count / seconds.

| Kind | kernel | flag-on | flag-off |
| --- | ---: | ---: | ---: |
| Direct fed link | 51 / 1.88 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Stay-down route | 122 / 16.71 · 0 / 0.00 · 0 / 0.00 | 1 / 0.84 · 0 / 0.00 · 0 / 0.00 | 1 / 0.84 · 0 / 0.00 · 0 / 0.00 |
| Exact retrace | 272 / 26.22 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Minimum lift | 58 / 46.46 · 116 / 27.31 · 0 / 0.00 | 11 / 14.36 · 24 / 3.73 · 8 / 1.56 | 11 / 14.36 · 24 / 3.73 · 8 / 1.56 |
| Full retract | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Inter-level transfer | 1 / 1.77 · 0 / 0.00 · 1 / 0.22 | 1 / 1.08 · 1 / 0.21 · 1 / 0.22 | 1 / 1.08 · 1 / 0.21 · 1 / 0.22 |
| Entry descent (helix) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (ramp) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (plunge) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |

### Bracket L5 in the whole schedule

Each cell lists connection count / total seconds, followed by fed Z count / seconds and rapid Z count / seconds.

| Kind | kernel | flag-on | flag-off |
| --- | ---: | ---: | ---: |
| Direct fed link | 16 / 0.68 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Stay-down route | 108 / 16.98 · 0 / 0.00 · 0 / 0.00 | 2 / 1.77 · 0 / 0.00 · 0 / 0.00 | 2 / 1.77 · 0 / 0.00 · 0 / 0.00 |
| Exact retrace | 175 / 23.10 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Minimum lift | 39 / 39.65 · 78 / 23.23 · 0 / 0.00 | 9 / 12.16 · 18 / 2.36 · 6 / 1.51 | 9 / 12.16 · 18 / 2.36 · 6 / 1.51 |
| Full retract | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Inter-level transfer | 1 / 0.77 · 0 / 0.00 · 1 / 0.27 | 1 / 1.09 · 1 / 0.16 · 1 / 0.17 | 1 / 1.09 · 1 / 0.16 · 1 / 0.17 |
| Entry descent (helix) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (ramp) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (plunge) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |

### Mold L4 in the whole schedule

Each cell lists connection count / total seconds, followed by fed Z count / seconds and rapid Z count / seconds.

| Kind | kernel | flag-on | flag-off |
| --- | ---: | ---: | ---: |
| Direct fed link | 9 / 1.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Stay-down route | 10 / 1.58 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Exact retrace | 9 / 0.31 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Minimum lift | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 5 / 1.03 · 9 / 0.64 · 1 / 0.08 | 5 / 1.03 · 9 / 0.64 · 1 / 0.08 |
| Full retract | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent | 1 / 11.86 · 0 / 0.00 · 0 / 0.00 | 1 / 3.33 · 0 / 0.00 · 0 / 0.00 | 1 / 3.33 · 0 / 0.00 · 0 / 0.00 |
| Inter-level transfer | 1 / 0.49 · 1 / 0.07 · 1 / 0.06 | 1 / 0.57 · 1 / 0.13 · 1 / 0.08 | 1 / 0.57 · 1 / 0.13 · 1 / 0.08 |
| Entry descent (helix) | 1 / 9.80 · 0 / 0.00 · 0 / 0.00 | 1 / 0.82 · 0 / 0.00 · 0 / 0.00 | 1 / 0.82 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (ramp) | 1 / 2.06 · 0 / 0.00 · 0 / 0.00 | 2 / 2.52 · 0 / 0.00 · 0 / 0.00 | 2 / 2.52 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (plunge) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |

### Mold L11 in the whole schedule

Each cell lists connection count / total seconds, followed by fed Z count / seconds and rapid Z count / seconds.

| Kind | kernel | flag-on | flag-off |
| --- | ---: | ---: | ---: |
| Direct fed link | 191 / 16.97 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Stay-down route | 184 / 22.15 · 0 / 0.00 · 0 / 0.00 | 22 / 5.66 · 0 / 0.00 · 0 / 0.00 | 22 / 5.71 · 0 / 0.00 · 0 / 0.00 |
| Exact retrace | 503 / 33.09 · 0 / 0.00 · 0 / 0.00 | 13 / 3.70 · 0 / 0.00 · 0 / 0.00 | 7 / 0.32 · 0 / 0.00 · 0 / 0.00 |
| Minimum lift | 107 / 69.35 · 214 / 39.10 · 0 / 0.00 | 105 / 66.85 · 208 / 26.45 · 32 / 4.68 | 103 / 63.47 · 204 / 26.04 · 32 / 4.68 |
| Full retract | 2 / 0.85 · 2 / 0.15 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent | 2 / 50.31 · 0 / 0.00 · 2 / 0.13 | 2 / 12.32 · 0 / 0.00 · 0 / 0.00 | 2 / 12.32 · 0 / 0.00 · 0 / 0.00 |
| Inter-level transfer | 1 / 1.07 · 0 / 0.00 · 1 / 0.18 | 1 / 0.54 · 1 / 0.18 · 0 / 0.00 | 1 / 0.54 · 1 / 0.18 · 0 / 0.00 |
| Entry descent (helix) | 1 / 32.92 · 0 / 0.00 · 1 / 0.06 | 1 / 2.29 · 0 / 0.00 · 0 / 0.00 | 1 / 2.29 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (ramp) | 2 / 17.39 · 0 / 0.00 · 1 / 0.06 | 3 / 10.03 · 0 / 0.00 · 0 / 0.00 | 3 / 10.03 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (plunge) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |

### Mold L12 in the whole schedule

Each cell lists connection count / total seconds, followed by fed Z count / seconds and rapid Z count / seconds.

| Kind | kernel | flag-on | flag-off |
| --- | ---: | ---: | ---: |
| Direct fed link | 135 / 13.39 · 0 / 0.00 · 0 / 0.00 | 3 / 0.22 · 0 / 0.00 · 0 / 0.00 | 3 / 0.22 · 0 / 0.00 · 0 / 0.00 |
| Stay-down route | 182 / 22.28 · 0 / 0.00 · 0 / 0.00 | 12 / 2.96 · 0 / 0.00 · 0 / 0.00 | 11 / 2.81 · 0 / 0.00 · 0 / 0.00 |
| Exact retrace | 380 / 38.58 · 0 / 0.00 · 0 / 0.00 | 5 / 2.83 · 0 / 0.00 · 0 / 0.00 | 1 / 0.05 · 0 / 0.00 · 0 / 0.00 |
| Minimum lift | 75 / 57.10 · 150 / 31.27 · 0 / 0.00 | 100 / 70.58 · 199 / 33.17 · 21 / 3.31 | 101 / 70.59 · 201 / 33.62 · 21 / 3.31 |
| Full retract | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Inter-level transfer | 1 / 1.09 · 0 / 0.00 · 1 / 0.22 | 1 / 0.53 · 1 / 0.18 · 1 / 0.01 | 1 / 0.53 · 1 / 0.18 · 1 / 0.01 |
| Entry descent (helix) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (ramp) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (plunge) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |

### Manifold L2 in the whole schedule

Each cell lists connection count / total seconds, followed by fed Z count / seconds and rapid Z count / seconds.

| Kind | kernel | flag-on | flag-off |
| --- | ---: | ---: | ---: |
| Direct fed link | 410 / 39.87 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Stay-down route | 183 / 26.41 · 0 / 0.00 · 0 / 0.00 | 59 / 11.32 · 0 / 0.00 · 0 / 0.00 | 52 / 9.23 · 0 / 0.00 · 0 / 0.00 |
| Exact retrace | 436 / 26.26 · 0 / 0.00 · 0 / 0.00 | 38 / 2.35 · 0 / 0.00 · 0 / 0.00 | 39 / 2.63 · 0 / 0.00 · 0 / 0.00 |
| Minimum lift | 55 / 32.77 · 110 / 20.35 · 0 / 0.00 | 235 / 95.46 · 469 / 60.73 · 5 / 0.33 | 235 / 96.83 · 471 / 60.06 · 5 / 0.33 |
| Full retract | 3 / 1.34 · 3 / 0.22 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent | 3 / 53.13 · 0 / 0.00 · 3 / 0.19 | 3 / 29.20 · 0 / 0.00 · 1 / 0.07 | 3 / 29.20 · 0 / 0.00 · 1 / 0.07 |
| Inter-level transfer | 1 / 1.41 · 0 / 0.00 · 1 / 0.18 | 1 / 0.76 · 1 / 0.17 · 1 / 0.08 | 1 / 0.76 · 1 / 0.17 · 1 / 0.08 |
| Entry descent (helix) | 2 / 29.53 · 0 / 0.00 · 2 / 0.13 | 2 / 4.90 · 0 / 0.00 · 0 / 0.00 | 2 / 4.90 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (ramp) | 3 / 23.61 · 0 / 0.00 · 1 / 0.06 | 5 / 24.30 · 0 / 0.00 · 1 / 0.07 | 5 / 24.30 · 0 / 0.00 · 1 / 0.07 |
| Entry descent (plunge) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |

## Files and validation

- `plan/wavefront/bites.rs` owns patch admission, whole-stroke selection, nesting and refusal receipts. `bite_step.rs` still exposes the same typed chord certificate to its caller. `bite_mask.rs` supplies the incremental candidate-mask counts and `bite_shape.rs` keeps the directional strip guard.
- `plan/wavefront/arrival.rs` uses the intrinsic chart for section and planar access, and tests scheduled access across provisional wall-air spans before commitment. `plan/wavefront/chart.rs` exports the existing intrinsic transform as an evaluator frame. `plan/wavefront/mod.rs` adds two exports, `certificate_frame` and `bites_enabled`, for the posting stage.
- `plan/motion.rs` uses the same intrinsic section check, pins bite-support source sweeps, verifies a bite block atomically against actual posted stock, and emits the opt-in source-cut map. `eval/frame.rs`, `eval/angular.rs`, and `eval/travel_stock.rs` accept that frame. `eval/tests.rs` updates the typed rejection match.
- `tests/post_coverage/` contains the runnable coupon and three-sample coverage test. It checks both flag states. Two negative smoke tests independently removed one source-map row and one decoded NC move. The coverage check failed as expected in both cases.
- The focused plan tests passed 4 with 1 existing ignore. The evaluator tests passed 26 with 1 existing ignore. The frozen candidate SHA-256 is `15a7fb47f7f496fc34d1fce4de1b462ca33318558ee3132994d24e1a565a2648`. The cached production camcheck SHA-256 is `c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3`. Production source, build inputs, posts and frozen samples match `4605c8c2`.
- Added planner and evaluator source lines contain no fixture names, matching fixture dimensions or coordinates, or numeric level/depth selectors. `git diff --check` passed. `S5_BITES=1` remains opt-in. `SPLIT_ENABLED` is false.

The raw coupon and sample coverage tables are in `/private/tmp/s5-run36/gates/coverage/`. The stock, wall and per-pass chronological measurements are in `/private/tmp/s5-run36/metrics/`.
