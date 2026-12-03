# S5 run 25 · closed wavefront regions

Run 25 starts from the `11cfb587` merge. The stock-band changes, wall-contour cleanup and split wall laps are present in all run 25 measurements. The chart builds the scheduled arrival replay from the world section and cleans the mapped wall before constructing the planning field. The evaluator independently recognizes the same cleaned wall while replaying the original section.

The merge restored all eight historical d patches and caused scheduled wall omissions. The box's split-lap recovery accepted locally checked geometry whose arrival or loaded prefix failed on the chronological stock. The shared wedge hook applies the scheduled check to enclosed recovery before the pass can commit. Rounded peels retry mixed wall and arc chords just inside the declared band, and a successful peel can continue along its incident straight wall.

See the frozen run 24 baseline and the box's run 19d and 19e evidence. [Run 24](../run24-mac/closed.md) · [Run 19d](../run19d/diagnosis.md) · [Run 19e](../run19e/report.md)

## Run 19d patch audit

The four-neighbor R/64 reach replay reproduced the run 19d masks and intersected them with each subsequent residue raster. “Gone” means the largest connected remnant inside that historical mask is below the original 1 mm² reporting threshold. Isolated cells and thin strips remain in the total residue.

| Patch and reported centroid, mm | Run 19d area, mm² | Largest remnant run 24 → merge → run 25, mm² | Run 25 |
| --- | ---: | ---: | --- |
| D.1 southwest (14.26, 12.20) | 4.131 | 0.009 → 2.707 → 0.009 | gone |
| D.2 southeast (58.13, 12.46) | 2.900 | 0.018 → 1.696 → 0.018 | gone |
| D.3 northeast (57.64, 36.06) | 2.804 | 0.009 → 1.661 → 0.009 | gone |
| D.4 northwest (14.01, 35.69) | 1.986 | 0.018 → 1.670 → 0.018 | gone |
| M.1 northeast and east flank (−13.55, 33.15) | 7.198 | 0.009 → 5.994 → 0.009 | gone |
| M.2 southwest (−57.91, 12.32) | 3.964 | 0.009 → 1.679 → 0.009 | gone |
| M.3 southeast (−13.87, 12.46) | 2.892 | 0.018 → 1.696 → 0.018 | gone |
| M.4 northwest (−57.96, 35.75) | 1.951 | 0.018 → 1.635 → 0.018 | gone |

The rounded restart addresses the mixed wall-to-arc rejection under the new band. The straight extension uses the already-cleared arrival and the outgoing heading of the peel, stopping before the next corner or at the first refusal. It resolved the mirror's east flank and the wall-minus strips.

## Bracket left fillet

The run 19d B0.2 footprint contains 24.539 mm². The merge left 18.879 mm² on L0, with the other run 19d L0 strips cleared by split laps. The wedge begins at or near the last wall station and tests small inboard shifts for a climb continuation. It records only checked finishing chords and uses a swept-clear roll-off or retrace where one certifies, with an axial lift when withdrawal lacks a swept capsule.

| L0 replay in frozen B0.2 | Cleared / left, mm² | Deepest loaded centre X, mm | Depth from first possible contact, mm | Engagement at that station |
| --- | ---: | ---: | ---: | ---: |
| Frozen Mac kernel | 7.277 / 17.262 | −2.118 | 2.147 | 48.0° |
| Merged wavefront | 5.660 / 18.879 | −2.250 | 2.015 | 54.5° |
| Run 25 | 15.768 / 8.771 | −1.063 | 3.203 | 47.5° |

The common depth datum is the westernmost cell of the frozen B0.2 mask minus cutter radius, X = −4.266 mm. The coordinator supplied −1.61 mm at 46.5° for the box kernel. The frozen Mac dump used here has a different deepest loaded station. A trace-only replay of the same candidate L0 path measured a deeper refusal at (−0.893, 42.146) mm, 3.372 mm from that datum, at 57.5° against 56.966°.

| Level | Kernel / merge / run 25 residue, mm² | Independent floor link contacts merge → run 25 | Same-family X merge → run 25 |
| --- | ---: | ---: | ---: |
| L0 | 17.262 / 18.879 / 8.771 | 1 → 0 | 49 → 49 |
| L1 | 14.959 / 18.879 / 8.771 | 1 → 1 | 29 → 29 |
| L2 | 13.975 / 20.628 / 8.771 | 1 → 1 | 18 → 18 |
| L3 | 0.000 / 0.000 / 0.000 | 0 → 0 | 3 → 3 |
| L4 | 0.000 / 0.000 / 0.000 | 0 → 0 | 2 → 2 |
| L5 | 0.000 / 0.000 / 0.000 | 0 → 0 | 10 → 10 |
| L6 | 0.000 / 0.000 / 0.000 | 0 → 0 | 0 → 0 |

L0 has zero independent floor-link contacts, wrong-direction length, rapid collisions, protected-stock or illegal-centre chords, above-allowance length and omitted cut or entry chords. Its finishing records are 4.629 of 6705.083 mm of cutting (0.069%). The inherited L1 and L2 independent link witnesses remain. The all-level posted Bracket replay has zero contacts, direction, rapid collisions, entry violations and omissions.

| Level | First changed source → candidate chord range | Old cut chords removed | New cut chords |
| --- | --- | ---: | ---: |
| L0 | 13361–13361 → 13361–13588 | 0 | 200 |
| L1 | 13097–13098 → 13097–13324 | 0 | 200 |
| L2 | 4458–4459 → 4458–4684 | 0 | 197 |
| L3 | byte-identical after-path | 0 | 0 |
| L4 | byte-identical after-path | 0 | 0 |
| L5 | byte-identical after-path | 0 | 0 |
| L6 | byte-identical after-path | 0 | 0 |

The exact serialized point and move-kind diff preserves every prior cut chord. All new stock removal on L0–L2 lies inside the frozen fillet XY footprint. The modified local approaches and their clearance transfers include air chords outside the cutter-dilated mask. Changing the L2 departure also changes L3 incoming-transfer metadata. Its after-path remains identical. [Exact chord diff](bracket-after-paths.json)

## Manifold gates and residue

| Replay | Kernel residue, mm² | Run 24 → merge → run 25 residue, mm² | Independent floor contacts | Wrong-direction mm | Rapid collisions | Omitted cut / entry | X | Run 24 → 25 plan s |
| --- | ---: | ---: | ---: | ---: | ---: | --- | ---: | ---: |
| L5 isolated | 154.793 | 195.776 → 195.592 → 160.893 | 0 | 0.000 | 0 | 0 / 0 | 0 | 6.871 → 31.920 |
| L6 isolated | 188.288 | 194.106 → 193.438 → 189.773 | 0 | 0.000 | 0 | 0 / 0 | 0 | 6.719 → 14.248 |
| Whole schedule, posted gates | 954.448 | 2003.669 → 1868.994 → 1862.042 | 5 in planar section replay | 0.000 posted | 0 posted | 0 / 0 posted | — | 52.243 → 73.951 |

The merged isolated L6 replay omitted 5 chords. The merged whole-schedule replay omitted 3 on L6 and 27 on L7. The wall hook restored both isolated zero gates and the posted whole-schedule zero gates. The whole-schedule independent floor-contact column uses separate planar verification. The posted gate below uses committed 3D stock. The isolated and scheduled path histories produce different residue.

| Whole-schedule level | Kernel residue, mm² | Run 25 residue, mm² |
| --- | ---: | ---: |
| L0 | 40.289 | 68.546 |
| L1 | 2.549 | 0.000 |
| L2 | 184.535 | 260.903 |
| L3 | 190.696 | 255.586 |
| L4 | 22.931 | 27.079 |
| L5 | 154.793 | 193.623 |
| L6 | 188.288 | 197.947 |
| L7 | 170.367 | 184.887 |
| L8 | 0.000 | 144.624 |
| L9 | 0.000 | 176.282 |
| L10 | 0.000 | 176.282 |
| L11 | 0.000 | 176.282 |

| Posted Manifold time, s | Kernel | Run 23 | Run 24 | Run 25 |
| --- | ---: | ---: | ---: | ---: |
| Cycle | 2601.596 | 1593.552 | 2212.728 | 2280.191 |
| Cutting | 1339.354 | 1097.823 | 1281.454 | 1329.984 |
| Fed links plus rapids | 844.841 | 352.302 | 787.848 | 806.781 |
| Entry | 417.401 | 143.426 | 143.426 | 143.426 |

The largest scheduled residue outside L5/L6 is on L8–L11. L8 records 175.887 mm² of planner residue at (53.797, 72.359) mm after the checked passes stopped. L9–L11 each record 192.762 mm² at (52.016, 72.359) mm because the interior front lacked wall clearance or minimum live stock removal. The table uses the independent reachable subset. Dedicated stay-down cycle optimization remains gated by coverage.

## Cached production camcheck

The cached release test executable is `chipwise_cam-fb661380b5ec815f`. Its SHA-256 is `c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3`. Production crates, manifests, posts, acceptance inputs and the run 15d replay models match `4605c8c2`. The offline workspace rebuild lacks vendored haecceity. All three samples were run with the merged band and again with the run 25 planner.

| Sample | Replay | Fed link stock contact, mm | Wrong-direction mm | Rapid collisions | Omitted cuts / entries | Result |
| --- | --- | ---: | ---: | ---: | --- | --- |
| bracket | merge | 0.000 | 0.000 | 0 | 0 / 0 | pass |
| bracket | run 25 | 0.000 | 0.000 | 0 | 0 / 0 | pass |
| manifold | merge | 0.000 | 0.000 | 0 | 30 / 0 | fail |
| manifold | run 25 | 0.000 | 0.000 | 0 | 0 / 0 | pass |
| mold | merge | 0.000 | 0.000 | 0 | 70 / 0 | fail |
| mold | run 25 | 0.000 | 0.000 | 0 | 70 / 0 | fail |

Mold run 25 reports L7 missing horizontal floor cutting, L10 missing horizontal floor cutting, L11 omitted 57 planned cut chords, L12 omitted 13 planned cut chords, L14 missing horizontal floor cutting.

The first omitted wall chords on L11 and L12 have `no_certified_arrival`. Their destination stations are (50.670, 68.667) mm on L11 and (7.154, 33.819) mm on L12.

Entry violations are zero in all six posted receipts. Manifold has horizontal floor cutting on all 12 levels.

## Coupon acceptance

The R/64 reach raster measures residue. d retains its ideal-reachable ceiling and a 1 mm² normalized twin spread. Each cusp twin uses its own production kernel residue limit. Every variant must also pass geometry, finishing and the zero gates. The columns list independent floor travel contact chords, wrong-direction mm, failed rapid chords and posted omissions. Planar coupons have no posted replay, shown as —. X counts proper crossings within a cutting family.

The production reference uses the cached, unchanged `Adaptive::generate` implementation on a one-level section made from the coupon polygons. The scratch adapter preserves the stock, protected stock, legal centre domain, wall and climb direction. It restores the outer enclosing keep-out ring required by the kernel section and uses the same reach mask to evaluate the returned path. The e dump raw centre-domain and offset boundaries intersect, overlap or backtrack under `Region2` validation. An 8-decimal nonzero-winding union allows the kernel to run, merging the legal sub-band neck into one component. It leaves 845.991 mm² on the original mask. That number is shown separately because the union changes the input topology. The e dump gate uses the documented allowance-gap subtraction on the raw coupon.

### d-off-centre-rectangle

| Variant | Residue run 23 → 24 → 25 / gate, mm² | Zero gates run 24 → 25 | X run 24 → 25 | Plan s run 24 → 25 | Result |
| --- | ---: | --- | ---: | ---: | --- |
| base | 2.188 → 1.239 → 1.230 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.074 → 1.997 | pass |
| rotate | 2.188 → 1.239 → 1.230 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.084 → 1.993 | pass |
| shift | 2.188 → 1.239 → 1.230 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.062 → 1.992 | pass |
| mirror | 2.180 → 1.257 → 1.230 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.011 → 2.051 | pass |
| double | 8.754 → 4.957 → 4.922 / 26.214 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.071 → 2.008 | pass |
| wall-plus | 2.188 → 1.274 → 1.266 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.086 → 2.038 | pass |
| wall-minus | 2.742 → 1.863 → 1.863 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.505 → 2.677 | pass |
| dump | 2.197 → 1.564 → 1.556 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.107 → 2.028 | pass |

8/8 pass.

### e-one-boss

| Variant | Residue run 23 → 24 → 25 / gate, mm² | Zero gates run 24 → 25 | X run 24 → 25 | Plan s run 24 → 25 | Result |
| --- | ---: | --- | ---: | ---: | --- |
| base | 787.755 → 125.367 → 102.630 / 116.587 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 6.220 → 22.922 | pass |
| rotate | 787.755 → 125.367 → 102.630 / 124.708 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 6.008 → 23.780 | pass |
| shift | 787.755 → 125.367 → 102.630 / 94.808 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 6.103 → 23.145 | coverage |
| mirror | 784.107 → 187.049 → 159.521 / 117.255 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 6.934 → 25.905 | coverage |
| double | 3151.020 → 501.469 → 410.520 / 491.168 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 6.164 → 22.428 | pass |
| wall-plus | 787.913 → 184.008 → 159.759 / 104.880 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 7.429 → 25.530 | coverage |
| wall-minus | 821.566 → 159.495 → 159.073 / 775.969 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 8.278 → 9.515 | pass |
| dump | 795.639 → 140.643 → 138.278 (137.769 adjusted) / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 4.390 → 7.648 | coverage |

4/8 pass.

### o-boss-bridge

| Variant | Residue run 23 → 24 → 25 / gate, mm² | Zero gates run 24 → 25 | X run 24 → 25 | Plan s run 24 → 25 | Result |
| --- | ---: | --- | ---: | ---: | --- |
| base | 189.686 → 186.390 → 159.732 / 170.631 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 5.095 → 25.450 | pass |
| rotate | 189.686 → 186.390 → 159.732 / 180.633 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 5.075 → 26.231 | pass |
| shift | 189.686 → 186.390 → 159.732 / 178.506 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 5.072 → 25.164 | pass |
| mirror | 188.429 → 186.319 → 171.114 / 144.483 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 7.801 → 21.334 | coverage |
| double | 758.742 → 745.559 → 638.930 / 697.148 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 5.069 → 24.705 | pass |
| wall-plus | 190.793 → 186.680 → 159.829 / 180.633 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 5.097 → 25.378 | pass |
| wall-minus | 220.052 → 216.237 → 171.053 / 170.692 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 8.381 → 39.911 | coverage |
| dump | 231.688 → 198.606 → 162.211 / 149.695 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 4.609 → 29.555 | coverage |

5/8 pass.

### r-boss-wall-corner

| Variant | Residue run 23 → 24 → 25 / gate, mm² | Zero gates run 24 → 25 | X run 24 → 25 | Plan s run 24 → 25 | Result |
| --- | ---: | --- | ---: | ---: | --- |
| base | 68.810 → 64.521 → 64.529 / 54.870 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.250 → 3.122 | coverage |
| rotate | 68.810 → 64.521 → 64.529 / 62.587 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.249 → 3.126 | coverage |
| shift | 68.810 → 64.521 → 64.529 / 71.191 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.249 → 3.143 | pass |
| mirror | 63.185 → 61.198 → 57.709 / 87.003 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.016 → 5.249 | pass |
| double | 275.238 → 258.082 → 258.117 / 220.148 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.255 → 3.247 | coverage |
| wall-plus | 63.554 → 66.612 → 64.406 / 75.568 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.243 → 3.226 | pass |
| wall-minus | 73.512 → 71.851 → 49.975 / 48.401 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.627 → 20.763 | coverage |
| dump | 87.662 → 70.576 → 70.233 / 51.812 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 1.148 → 5.079 | coverage |

3/8 pass.

### f-two-bosses

| Variant | Residue run 23 → 24 → 25 / gate, mm² | Zero gates run 24 → 25 | X run 24 → 25 | Plan s run 24 → 25 | Result |
| --- | ---: | --- | ---: | ---: | --- |
| base | 45.132 → 33.539 → 33.847 / 43.945 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.914 → 6.341 | pass |
| rotate | 45.132 → 33.539 → 33.847 / 46.397 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.914 → 6.391 | pass |
| shift | 45.132 → 33.539 → 33.847 / 46.301 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.908 → 6.643 | pass |
| mirror | 45.132 → 32.862 → 33.223 / 52.330 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.977 → 6.976 | pass |
| double | 180.527 → 134.156 → 135.387 / 215.262 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.906 → 6.698 | pass |
| wall-plus | 44.886 → 32.115 → 32.449 / 43.444 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 3.989 → 7.253 | pass |
| wall-minus | 38.540 → 34.040 → 34.014 / 42.891 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 5.138 → 8.854 | pass |
| dump | 78.486 → 31.465 → 31.315 / 39.243 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 2.555 → 7.016 | pass |

8/8 pass.

Machinist views compare the d merge against run 25 and f run 24 against run 25. [d before](d/before.png) · [d after](d/after.png) · [f before](f/before.png) · [f after](f/after.png)

## Cusp bridge and pinch footprints

The masks are frozen connected components from run 24 on the R/64 grid. Each “cleared / left” pair is measured in that mask, in mm². Depth is the farthest stock cell swept from that side, measured in mm from the original mask edge. The angle is the engagement of the executed chord at that witness. A dash means that replay did not reach the frozen footprint from that side. The rejected load is a separate measurement. Finishing gaps labelled “engagement at allowance” exceeded the 56.966° cap in a tested approach.

| Shape and patch | Mask centroid, mm | Kernel cleared / left | Kernel depth west / east | Run 25 cleared / left | Run 25 depth west / east |
| --- | --- | ---: | --- | ---: | --- |
| manifold-5 south | (41.662, 22.580) | 22.351 / 74.856 | 6.609 @ 40.0° / 6.797 @ 46.5° | 22.201 / 75.006 | 6.047 @ 34.0° / 7.078 @ 37.0° |
| manifold-5 north | (42.348, 51.495) | 31.324 / 65.900 | 6.891 @ 45.5° / 7.734 @ 45.5° | 16.699 / 80.525 | 7.641 @ 50.0° / — |
| manifold-6 south | (41.565, 22.541) | 17.077 / 80.323 | 6.984 @ 22.0° / 5.859 @ 43.5° | 4.333 / 93.067 | — / 5.672 @ 41.5° |
| manifold-6 north | (42.199, 51.416) | 6.882 / 88.515 | — / 6.328 @ 20.5° | 0.000 / 95.396 | — / — |
| e-one-boss upper | (42.124, 37.052) | 7.928 / 54.606 | 5.672 @ 37.5° / 5.953 @ 38.0° | 8.481 / 54.053 | 5.766 @ 39.0° / 5.766 @ 26.5° |
| e-one-boss lower | (42.131, 10.849) | 17.525 / 40.456 | 6.141 @ 45.0° / 6.422 @ 32.0° | 14.089 / 43.893 | 5.953 @ 38.5° / 6.328 @ 21.0° |
| o-boss-bridge lower | (35.864, 9.470) | 23.757 / 68.722 | 6.984 @ 39.5° / 6.891 @ 47.0° | 21.023 / 71.455 | 5.953 @ 47.0° / 7.734 @ 52.0° |
| o-boss-bridge upper | (36.005, 38.535) | 5.871 / 83.259 | 6.047 @ 34.0° / 6.047 @ 31.0° | 5.537 / 83.593 | 6.328 @ 23.5° / 5.578 @ 32.5° |
| r-boss-wall-corner main | (34.003, 17.294) | 16.523 / 40.008 | 7.078 @ 40.0° / — | 0.000 / 56.531 | — / — |
| r-boss-wall-corner upper | (27.230, 40.423) | 0.000 / 6.038 | — / — | 0.000 / 6.038 | — / — |
| f-two-bosses SE | (42.715, 8.066) | 1.793 / 5.739 | — / 6.141 @ 29.0° | 0.000 / 7.532 | — / — |
| f-two-bosses NW | (29.402, 39.992) | 0.000 / 5.581 | — / — | 0.000 / 5.581 | — / — |
| f-two-bosses NE | (42.428, 39.778) | 1.090 / 4.280 | — / 5.484 @ 42.0° | 0.000 / 5.370 | — / — |
| f-two-bosses SW | (29.554, 8.156) | 0.079 / 5.212 | 5.391 @ 42.5° / — | 0.000 / 5.291 | — / — |

### Recorded stops

The planner measures each gap in its own chart. The preceding table uses the independent frozen footprints, so areas can differ at the edges.

| Shape and patch | Planner gap location, mm | Area, mm² | Recorded stop |
| --- | --- | ---: | --- |
| manifold-5 south | (41.109, 22.359) | 76.175 | engagement at allowance |
| manifold-5 north | (43.172, 51.516) | 80.851 | engagement at allowance |
| manifold-6 south | (41.297, 22.641) | 94.447 | engagement at allowance |
| manifold-6 north | (42.234, 51.422) | 95.722 | engagement at allowance |
| e-one-boss upper | (42.234, 37.172) | 55.723 | engagement at allowance |
| e-one-boss lower | (42.047, 10.547) | 45.439 | engagement above normal ceiling |
| o-boss-bridge lower | (34.922, 9.328) | 72.721 | engagement at allowance |
| o-boss-bridge upper | (36.234, 38.578) | 84.885 | engagement at allowance |
| r-boss-wall-corner main | (33.984, 17.297) | 57.252 | engagement at allowance |
| r-boss-wall-corner upper | (27.328, 40.641) | 6.223 | engagement above normal ceiling |
| f-two-bosses SE | (42.703, 7.922) | 7.726 | engagement above normal ceiling |
| f-two-bosses NW | (29.484, 40.172) | 5.722 | engagement above normal ceiling |
| f-two-bosses NE | (42.328, 39.891) | 5.484 | engagement at allowance |
| f-two-bosses SW | (29.672, 8.109) | 5.423 | engagement at allowance |

- e dump retains 69.478 mm² at (41.859, 10.828) under `engagement above normal ceiling`.
- e dump retains 67.623 mm² at (42.234, 37.172) under `centre-domain or protected-stock chord limit`.

The raw e dump allowance subtraction consists of small disconnected remnants along the four outer shoulders. They lie away from both bridge footprints, so a bridge penetration depth does not apply. Their exact point list is in the candidate's `level-0-after.json`.

| Outer shoulder | X range, mm | Y range, mm | Gap count | Area, mm² |
| --- | --- | --- | ---: | ---: |
| southwest | 8.016–12.047 | 6.328–11.578 | 20 | 0.176 |
| southeast | 59.953–63.141 | 6.328–8.953 | 12 | 0.105 |
| northwest | 9.141–12.047 | 39.516–41.672 | 8 | 0.070 |
| northeast | 59.859–63.047 | 39.141–41.672 | 11 | 0.158 |

## Scope and verification

`wedge::certify(planner: &mut Planner<'_>, run: &[Point], finishing: bool) -> Outcome`

Supply a directed wall or bank piece in climb order, starting on the cleared side. The rule checks the live cutter sweep, legal centre, protected-stock clearance, climb, engagement and available finishing budget. A stopped piece can return its useful prefix and a measured leftover with a reason. The caller selects the family, commits the prefix, updates live stock and withdraws. Use `wedge::withdraw(planner, &committed_run)` for a checked retrace with axial clearance when the swept capsule ends. The box wall-lap hook calls `wedge::recover_wall(planner, span, remaining)`. It keeps ordinary wall recovery, checks the scheduled arrival on enclosed spans and tries a local inset or continuation on a refused open span.

Candidate cuts in the independent coupon chart initially showed left-side witness lengths of 0.050 mm on e base at (35.392, 13.848), 0.071 mm on e wall-plus at (34.289, 35.906) and 0.080 mm on o mirror at (−44.373, 37.320). Before committing a terminal peel in an unscheduled section, the planner now replays the draft commit in the independent chart and rejects left-side stock or unrecorded engagement. The posted planner continues to check its chronological scheduled stock.

The deepest Bracket B0.2 dead end still uses axial clearance when neither a roll-off nor a retrace has a full swept capsule. A separate departure trial certified one earlier roll-off at (−2.762, 43.212) mm and kept L0 at 8.771 mm². Its L2 residue rose to 13.104 mm² and the deepest tip still required axial clearance. The Bracket marker covers the prescribed B0.2 area and zero-motion gates.

A trial of extra inboard straight-wall setbacks improved e mirror to 137.355 mm² and wall-plus to 130.913 mm². Both still exceeded their kernel limits of 117.255 and 104.880 mm². Extending the bank tail and tapering the departure separately left Manifold L5 at 161.947 mm² and L6 at 190.283 mm², above both the selected candidate and the kernel. The selected search records the bridge limits and leaves the per-level sample coverage gate open.

The focused release tests passed 36 planner checks and 25 evaluator checks. Each group retained one existing ignored test. The replays use `RAYON_NUM_THREADS=1`, the project Nix shell and frozen dump and posted-model inputs. The detailed tagged paths, stock masks, audit scripts and synthetic kernel receipts are at `/private/tmp/s5-run25/`.

| Rust file relative to `plan/wavefront/` | Added | Removed | Change |
| --- | ---: | ---: | --- |
| `arrival.rs` | 55 | 2 | Independent climb and load replay for unscheduled terminal peels |
| `closed.rs` | 31 | 1 | Inboard retry for a straight wall strip |
| `closed_corner.rs` | 119 | 22 | Inboard rounded peel, straight-wall continuation and cusp candidates |
| `crossings.rs` | 8 | 1 | Preserve the world section for independent replay |
| `mod.rs` | 1 | 1 | One wall-lap call to the shared wedge rule |
| `wedge.rs` | 376 | 23 | Live-bank advances, local wall continuations and allowance stops |

The added Rust has zero occurrences of `114`, `84`, `104`, `74`, `8.4`, `16.8`, hard-coded level indices or fixture XY pairs. The numeric-pair search finds two dimensionless shape-factor lists. The depth used by the certificate is the section's actual floor plane.
