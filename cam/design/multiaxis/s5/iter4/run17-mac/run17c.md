# S5 run 17c

Run 17c is partial. The strict twin comparison still fails on the one-pass skin rotation and on most mirrors. The convex-band rotation now reaches the same vector wall family as the base. The one-boss mirror cuts beyond the first coil again.

## Changes to the orientation audit

The numbers refer to the [run 17b orientation audit](orientation.md).

- **#1, stock chart.** If the geometry distinguishes a single undirected long axis, the isolated raster follows that axis even when its ends have identical geometric rank. The caller's chart resolves the remaining sign ambiguity. This closes the convex-band rotation at the field dispatch and station stages. The rotationally symmetric one-pass skin still lacks a geometric axis for its seam. Its rotated trace still differs at the initial stock-distance stage.
- **#4, outer and hole roles.** Winding normalization and boss assignment check whether every chord of the candidate boundary stays inside the parent polygon. A concave parent can contain every vertex while a connecting chord crosses outside. The focused test exercises that case.
- **#7, closed contour sampling.** Harmonic pockets project their entry pose onto each closed contour before arc-length resampling. Exterior solves with a previous pose use the same projection. This removes the marching-squares seam as station zero for these contours. Equivalent projections, contour order and the seam of wall-offset vector paths can still differ.
- **#10, boss selection.** A boss belongs to an outer loop only when its entire boundary fits and no fully contained inner island owns it. Interior witnesses, equal neck candidates and shoulder ordering remain open.
- **#13, direction of trims.** The two-way low-floor span and cyclic runout experiment changed posted motion enough to leave Mold L6 empty in one candidate. It also reduced useful coupon cutting. The final build retains directed trimming and certifies candidate motions through the existing checks. The symmetry work for loaded interval grouping and run-in/runout remains open.
- **#22, leftover dispatch.** Removed the blanket exterior handoff and the enclosed-pocket handoff to connected-centre finishers. Retained the live-stock finisher when an open region has no terminal vector wall and harmonic rungs accept no cut. Without that recovery, the straight band fell from 496.1 mm of cut to zero. The recovery still has the station mismatch recorded in 17b. The finisher and its region code remain in the NixOS-owned files.
- **#26, ownership after an entry coil.** When rounded bands are ineligible and the harmonic attempt leaves bulk stock after at most one entry-sized circuit, restore the entry checkpoint and use the existing distance ladder. This uses the cutter-relative bulk threshold already used for convex recovery. The mirrored one-boss cut grows from 8.2 to 1,174.7 mm. It still differs from the base in pass count and length. The same dispatch can improve coverage while exposing additional reflected trim and station differences, as on the two-bosses and bottleneck coupons.

An experiment that sampled every chord for harmonic increment and coarse width checks changed the path on several pockets and reproduced entry-only results. It was removed. #8, #12 and #14–#20 remain open beyond the changes listed above. For exact geometric symmetries with no supplied approach pose, a unique transformed seam requires a reference that breaks the symmetry, or a comparison modulo that symmetry. This constraint accounts for only part of the remaining work. Asymmetric pockets still have trim and coverage differences.

## Sample regression bisect

The bisect rebuilt revisions against the same frozen section dumps and posted models. Manifold measurements in the table give summed level planning time from the experiment. Run 15d's published quiet time was already above budget at 3.811 s.

| Revision | Mold L6 / L12 pass tags | Manifold plan (s) | Finding |
| --- | ---: | ---: | --- |
| 6dbd1a73 | Both present | 4.029 | Run 15d reference. |
| aefcdb81 | Both present | 3.933 | Run 16 side before integration. |
| e2b8231d | 47 / 56 | 3.065 | Parent of the regression. |
| 97c2ba83 | 0 / 0 | 5.953 | Removal of the fixture switch made the leftover dispatcher claim both open regions after accepting zero chains. |
| a21c41dc | 0 / 0 | 6.022 | Both regressions reproduced in the merge. |
| 9fd5ea3c | 0 / 0 | 6.102 | Both regressions reproduced on the first-parent integration path. |
| 70b5f058 | 0 / 0 | 6.518 | The connected-strip work removed the three Manifold omissions on this merge. The missing Mold levels and timing overrun persisted. |
| a3f0331c | 0 / 0 | 6.265 | Run 17b. |

97c2ba83 introduced both missing cuts and the large Manifold timing increase. ca89df1d, integrated with the documentation-only 302e5cba, changed classification to connected centre strips and left those cuts missing. Removing the unconditional finisher dispatches let the existing bounded harmonic and vector-wall passes handle those levels. In the frozen deletion-only experiment, two adjacent terminal wall chords on Mold L11 were omitted by the posted replay. The exact terminal wall intervals now certify at the normal engagement ceiling. The guarded live-stock fallback above is the one retained finisher dispatch. [Bisect plans and receipts](/private/tmp/s5-run17c-bisect.MZmbhg/plans)


## Twin paths

The staged comparisons pass on **15/16 rotate**, **16/16 shift**, **2/16 mirror**, and **16/16 doubled** twins. The run 17b counts were 14/16, 16/16, 1/16, and 16/16 respectively. The comparison retains the run 16 tolerances and the run 17b endpoint, family order and link checks.

Each value is region count / emitted pass-tag count / distinct pass families, then cut length in mm and reachable residue in mm² on the base reach lattice. Each cell is 17b → 17c. Lengths and areas for the doubled twin are expressed in base units.

| Case | Base | Rotate | Shift | Mirror | 2× | First rotate / mirror difference in 17c |
| --- | --- | --- | --- | --- | --- | --- |
| a-straight-band | 1/17/1 · 496.1 / 61.59 → 1/17/1 · 496.1 / 61.59 | 1/17/1 · 496.1 / 61.59 → 1/17/1 · 496.1 / 61.59 | 1/17/1 · 496.1 / 61.59 → 1/17/1 · 496.1 / 61.59 | 1/17/1 · 496.1 / 61.64 → 1/17/1 · 496.1 / 61.64 | 1/17/1 · 496.1 / 61.59 → 1/17/1 · 496.1 / 61.59 | match / stations |
| b-convex-band | 1/34/1 · 1255.6 / 1.20 → 1/34/1 · 1255.6 / 1.20 | 1/25/2 · 1823.8 / 2.72 → 1/34/1 · 1255.6 / 1.20 | 1/34/1 · 1255.6 / 1.20 → 1/34/1 · 1255.6 / 1.20 | 1/34/1 · 1255.6 / 1.20 → 1/34/1 · 1255.6 / 1.20 | 1/34/1 · 1255.6 / 1.20 → 1/34/1 · 1255.6 / 1.20 | match / stations |
| c-round-pocket | 1/23/2 · 670.7 / 2.41 → 1/18/3 · 705.3 / 2.53 | 1/23/2 · 670.7 / 2.41 → 1/18/3 · 705.3 / 2.53 | 1/23/2 · 670.7 / 2.41 → 1/18/3 · 705.3 / 2.53 | 1/24/2 · 709.4 / 2.38 → 1/18/3 · 705.3 / 2.53 | 1/23/2 · 670.7 / 2.41 → 1/18/3 · 705.3 / 2.53 | match / match |
| d-off-centre-rectangle | 1/197/3 · 5342.8 / 0.98 → 1/197/3 · 5342.8 / 0.98 | 1/197/3 · 5342.8 / 0.98 → 1/197/3 · 5342.8 / 0.98 | 1/197/3 · 5342.8 / 0.98 → 1/197/3 · 5342.8 / 0.98 | 1/201/3 · 5343.0 / 0.98 → 1/201/3 · 5343.0 / 0.98 | 1/197/3 · 5342.8 / 0.98 → 1/197/3 · 5342.8 / 0.98 | match / trims |
| e-one-boss | 2/79/2 · 513.6 / 1576.05 → 2/72/3 · 1133.2 / 820.22 | 2/79/2 · 513.6 / 1576.05 → 2/72/3 · 1133.2 / 820.22 | 2/79/2 · 513.6 / 1576.05 → 2/72/3 · 1133.2 / 820.22 | 2/1/1 · 8.2 / 1705.94 → 2/82/3 · 1174.7 / 801.12 | 2/79/2 · 513.6 / 1576.05 → 2/72/3 · 1133.2 / 820.22 | match / trims |
| f-two-bosses | 2/162/3 · 1962.2 / 707.67 → 2/119/3 · 1740.1 / 77.61 | 2/162/3 · 1962.2 / 707.67 → 2/119/3 · 1740.1 / 77.61 | 2/162/3 · 1962.2 / 707.67 → 2/119/3 · 1740.1 / 77.61 | 2/162/3 · 1962.2 / 707.67 → 2/121/3 · 1744.9 / 89.25 | 2/162/3 · 1962.2 / 707.67 → 2/119/3 · 1740.1 / 77.61 | match / passes |
| g-narrow-channel | 1/7/3 · 84.7 / 30.90 → 1/7/3 · 84.7 / 30.90 | 1/7/3 · 84.7 / 30.90 → 1/7/3 · 84.7 / 30.90 | 1/7/3 · 84.7 / 30.90 → 1/7/3 · 84.7 / 30.90 | 1/7/3 · 84.7 / 30.90 → 1/7/3 · 84.7 / 30.90 | 1/7/3 · 84.7 / 30.90 → 1/7/3 · 84.7 / 30.90 | match / stations |
| h-bottleneck | 1/62/3 · 513.4 / 1046.69 → 1/90/2 · 1075.4 / 822.34 | 1/62/3 · 513.4 / 1046.69 → 1/90/2 · 1075.4 / 822.34 | 1/62/3 · 513.4 / 1046.69 → 1/90/2 · 1075.4 / 822.34 | 1/62/3 · 513.3 / 1046.74 → 1/107/2 · 1166.9 / 742.54 | 1/62/3 · 513.4 / 1046.69 → 1/90/2 · 1075.4 / 822.34 | match / passes |
| i-funnel | 1/47/2 · 281.8 / 1198.56 → 1/86/2 · 1489.0 / 186.54 | 1/47/2 · 281.8 / 1198.56 → 1/86/2 · 1489.0 / 186.54 | 1/47/2 · 281.8 / 1198.56 → 1/86/2 · 1489.0 / 186.54 | 1/33/2 · 224.0 / 1189.27 → 1/83/2 · 1463.8 / 212.36 | 1/47/2 · 281.8 / 1198.56 → 1/86/2 · 1489.0 / 186.54 | match / trims |
| j-reserved-bore | 1/19/2 · 370.1 / 638.74 → 1/93/2 · 1074.2 / 208.46 | 1/19/2 · 370.1 / 638.74 → 1/93/2 · 1074.2 / 208.46 | 1/19/2 · 370.1 / 638.74 → 1/93/2 · 1074.2 / 208.46 | 1/22/2 · 437.2 / 625.36 → 1/68/2 · 832.2 / 405.37 | 1/19/2 · 370.1 / 638.74 → 1/93/2 · 1074.2 / 208.46 | match / passes |
| k-one-pass-skin | 1/7/1 · 445.6 / 2.34 → 1/2/1 · 316.0 / 2.27 | 1/7/1 · 444.4 / 2.35 → 1/3/2 · 316.3 / 9.04 | 1/7/1 · 445.6 / 2.34 → 1/2/1 · 316.0 / 2.27 | 1/7/1 · 445.6 / 2.34 → 1/2/1 · 316.1 / 2.27 | 1/7/1 · 445.6 / 2.34 → 1/2/1 · 316.0 / 2.27 | passes / stations |
| l-asymmetric-skin | 1/25/2 · 699.9 / 2.42 → 1/18/2 · 682.8 / 2.29 | 1/25/2 · 699.9 / 2.42 → 1/18/2 · 682.8 / 2.29 | 1/25/2 · 699.9 / 2.42 → 1/18/2 · 682.8 / 2.29 | 1/25/2 · 699.9 / 2.45 → 1/18/2 · 682.8 / 2.29 | 1/25/2 · 699.9 / 2.42 → 1/18/2 · 682.8 / 2.29 | match / stations |
| m-tool-diameter | 0/0/0 · 0.0 / 0.00 → 0/0/0 · 0.0 / 0.00 | 0/0/0 · 0.0 / 0.00 → 0/0/0 · 0.0 / 0.00 | 0/0/0 · 0.0 / 0.00 → 0/0/0 · 0.0 / 0.00 | 0/0/0 · 0.0 / 0.00 → 0/0/0 · 0.0 / 0.00 | 0/0/0 · 0.0 / 0.00 → 0/0/0 · 0.0 / 0.00 | match / match |
| bracket-l4 | 1/18/1 · 1134.0 / 0.29 → 1/18/1 · 1134.0 / 0.29 | 1/18/1 · 1134.0 / 0.29 → 1/18/1 · 1134.0 / 0.29 | 1/18/1 · 1134.0 / 0.29 → 1/18/1 · 1134.0 / 0.29 | 1/18/1 · 1133.7 / 0.29 → 1/18/1 · 1133.7 / 0.29 | 1/18/1 · 1134.0 / 0.29 → 1/18/1 · 1134.0 / 0.29 | match / stations |
| manifold-l5 | 3/55/4 · 1547.6 / 1038.18 → 3/30/3 · 1021.0 / 1087.91 | 3/55/4 · 1547.6 / 1038.18 → 3/30/3 · 1021.0 / 1087.91 | 3/55/4 · 1547.6 / 1038.18 → 3/30/3 · 1021.0 / 1087.91 | 3/79/4 · 1471.0 / 1068.62 → 3/29/3 · 973.7 / 1094.65 | 3/55/4 · 1547.6 / 1038.18 → 3/30/3 · 1021.0 / 1087.91 | match / fronts |
| mold-l11 | 3/183/5 · 5393.3 / 535.61 → 3/129/4 · 5370.4 / 263.94 | 3/183/5 · 5393.3 / 535.61 → 3/129/4 · 5370.4 / 263.94 | 3/183/5 · 5393.3 / 535.61 → 3/129/4 · 5370.4 / 263.94 | 3/169/5 · 5232.9 / 550.57 → 3/157/4 · 5318.0 / 234.74 | 3/183/5 · 5393.3 / 535.61 → 3/129/4 · 5370.4 / 263.94 | match / trims |

The independent geometry replay flags 15 of 80 paths. The rotate, shift and doubled twins use the base lattice for those checks. The mirror uses its own climb handedness and native lattice.

- **uncleared_link_chords** occurs on 15 paths. a-straight-band/base, a-straight-band/rotate, a-straight-band/shift, a-straight-band/mirror, a-straight-band/double, l-asymmetric-skin/base, l-asymmetric-skin/rotate, l-asymmetric-skin/shift, l-asymmetric-skin/mirror, l-asymmetric-skin/double, manifold-l5/base, manifold-l5/rotate, manifold-l5/shift, manifold-l5/mirror, manifold-l5/double.
- **over_normal_unrecorded_mm** occurs on one path. manifold-l5/mirror.

## Reversal counts

A reversal is a change of heading greater than 148° within one cutter diameter of cutting travel (12 mm for the reference cutter) when the same window includes both left- and right-turning chord junctions or a successive cutting-chord heading jump above the existing 30° threshold. The existing short planar link history and lift reset still apply. A continuous, constant-sense coil belongs under tight turns. Tight turns whose initial centre stations are inside the floor footprint swept by the immediately preceding ramp are reported as entry spirals. The tight-turn and entry-spiral counts are descriptive and do not gate. The reversal gate still applies to qualifying mixed-sense turns and cusps.

Each isolated cell gives 17b path / old metric on the 17c path / refined metric on the 17c path. Evaluating both definitions on the same candidate motion isolates classification changes from the planner changes.

| Case | Base | Rotate | Shift | Mirror | 2× |
| --- | ---: | ---: | ---: | ---: | ---: |
| a-straight-band | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| b-convex-band | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| c-round-pocket | 22 / 17 / 0 | 22 / 17 / 0 | 22 / 17 / 0 | 22 / 17 / 0 | 22 / 17 / 0 |
| d-off-centre-rectangle | 87 / 87 / 58 | 87 / 87 / 58 | 87 / 87 / 58 | 82 / 82 / 63 | 87 / 87 / 58 |
| e-one-boss | 55 / 44 / 2 | 55 / 44 / 2 | 55 / 44 / 2 | 2 / 50 / 7 | 55 / 44 / 2 |
| f-two-bosses | 114 / 60 / 7 | 114 / 60 / 7 | 114 / 60 / 7 | 114 / 58 / 5 | 114 / 60 / 7 |
| g-narrow-channel | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| h-bottleneck | 35 / 81 / 38 | 35 / 81 / 38 | 35 / 81 / 38 | 35 / 88 / 44 | 35 / 81 / 38 |
| i-funnel | 48 / 62 / 4 | 48 / 62 / 4 | 48 / 62 / 4 | 36 / 60 / 3 | 48 / 62 / 4 |
| j-reserved-bore | 37 / 73 / 12 | 37 / 73 / 12 | 37 / 73 / 12 | 41 / 67 / 4 | 37 / 73 / 12 |
| k-one-pass-skin | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| l-asymmetric-skin | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| m-tool-diameter | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| bracket-l4 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| manifold-l5 | 47 / 44 / 2 | 47 / 44 / 2 | 47 / 44 / 2 | 37 / 40 / 1 | 47 / 44 / 2 |
| mold-l11 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |

| All scheduled levels | 17b reversals | 17c path, old metric | 17c path, refined metric | Tight turns | Entry spirals |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 0 | 0 | 0 | 20 | 0 |
| Manifold | 235 | 222 | 5 | 247 | 189 |
| Mold | 113 | 69 | 9 | 211 | 21 |

## Rounded-band recovery

Each cell gives rounded-band recoveries committed / attempted, followed by ordinary harmonic pockets independently marked complete / harmonic pocket attempts. A dash means the level never reached the harmonic pocket dispatcher. Attempt counts include nonconvex pockets for which rounded bands were ineligible. The same-run residual stock check determines completion.

| Case | Base | Rotate | Shift | Mirror | 2× |
| --- | ---: | ---: | ---: | ---: | ---: |
| a-straight-band | — | — | — | — | — |
| b-convex-band | — | — | — | — | — |
| c-round-pocket | 1/1 · 0/1 | 1/1 · 0/1 | 1/1 · 0/1 | 1/1 · 0/1 | 1/1 · 0/1 |
| d-off-centre-rectangle | 1/1 · 0/1 | 1/1 · 0/1 | 1/1 · 0/1 | 1/1 · 0/1 | 1/1 · 0/1 |
| e-one-boss | 0/0 · 0/1 | 0/0 · 0/1 | 0/0 · 0/1 | 0/0 · 0/1 | 0/0 · 0/1 |
| f-two-bosses | 0/0 · 0/2 | 0/0 · 0/2 | 0/0 · 0/2 | 0/0 · 0/2 | 0/0 · 0/2 |
| g-narrow-channel | — | — | — | — | — |
| h-bottleneck | 0/0 · 0/1 | 0/0 · 0/1 | 0/0 · 0/1 | 0/0 · 0/1 | 0/0 · 0/1 |
| i-funnel | 0/0 · 0/1 | 0/0 · 0/1 | 0/0 · 0/1 | 0/0 · 0/1 | 0/0 · 0/1 |
| j-reserved-bore | 0/0 · 0/1 | 0/0 · 0/1 | 0/0 · 0/1 | 0/0 · 0/1 | 0/0 · 0/1 |
| k-one-pass-skin | — | — | — | — | — |
| l-asymmetric-skin | — | — | — | — | — |
| m-tool-diameter | — | — | — | — | — |
| bracket-l4 | — | — | — | — | — |
| manifold-l5 | 0/0 · 0/2 | 0/0 · 0/2 | 0/0 · 0/2 | 0/0 · 0/2 | 0/0 · 0/2 |
| mold-l11 | — | — | — | — | — |

| Level | Bracket | Manifold | Mold |
| --- | ---: | ---: | ---: |
| 0 | — | 1/1 · 0/1 | 0/0 · 0/1 |
| 1 | — | 1/1 · 0/1 | 0/0 · 0/1 |
| 2 | — | 0/0 · 0/2 | 0/0 · 0/1 |
| 3 | — | 0/0 · 0/2 | 0/0 · 0/1 |
| 4 | — | — | 0/0 · 0/1 |
| 5 | — | 0/0 · 0/2 | 0/0 · 0/1 |
| 6 | — | 0/0 · 0/2 | — |
| 7 | n/a | 0/0 · 0/2 | 0/0 · 0/1 |
| 8 | n/a | — | 0/0 · 0/1 |
| 9 | n/a | — | 0/0 · 0/1 |
| 10 | n/a | — | — |
| 11 | n/a | — | — |
| 12 | n/a | n/a | — |
| 13 | n/a | n/a | — |
| 14 | n/a | n/a | — |
| 15 | n/a | n/a | — |
| 16 | n/a | n/a | — |
| 17 | n/a | n/a | — |

- Isolated base views **2/2 · 0/10**.
- All isolated views **10/10 · 0/50**.
- Posted levels **2/2 · 0/21**.

Rounded bands are the pocket method that actually cut all 12 eligible convex attempts, and the ordinary harmonic fronts completed none of them. This includes ten isolated views and two posted levels. Across the other pockets, 10 of 40 isolated attempts and all 19 posted attempts retained harmonic cuts. The others handed off to entry-based recovery or recorded remaining stock.

## Posted replay

| Sample | Fed-link stock contacts | Wrong direction | Rapid collisions | Omitted cut / entry chords | Non-cutting 17b → 17c / kernel (s) | Plan 17b → 17c / budget (s) | Replay |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Bracket | 0 | 0 | 0 | 0 / 0 | 95.788 → 95.788 / 622.617 | 2.487 → 2.499 / 3 | Pass |
| Manifold | 0 | 0 | 0 | 0 / 0 | 200.477 → 152.782 / 844.841 | 6.265 → 2.883 / 3 | Pass |
| Mold | 0 | 0 | 0 | 0 / 0 | 109.273 → 297.490 / 542.651 | 4.561 → 4.062 / 5 | Pass |

- Mold L6 emitted 47 pass tags and 105.918 s of posted cutting. The candidate and kernel both clear this open level without a floor entry.
- Mold L12 emitted 124 pass tags and 843.941 s of posted cutting. The candidate and kernel both clear this open level without a floor entry.

- Bracket [posted receipt](/private/tmp/s5-run17c/guarded-posted/bracket/after-camcheck.json) · [test log](/private/tmp/s5-run17c/guarded-posted/bracket/replay.log).
- Manifold [posted receipt](/private/tmp/s5-run17c/guarded-posted/manifold/after-camcheck.json) · [test log](/private/tmp/s5-run17c/guarded-posted/manifold/replay.log).
- Mold [posted receipt](/private/tmp/s5-run17c/guarded-posted/mold/after-camcheck.json) · [test log](/private/tmp/s5-run17c/guarded-posted/mold/replay.log).

All three focused production replays also report zero entry violations. Mold L12 cutting time increased from 345.002 s in 15d to 843.941 s in this candidate. The 17b replay omitted its cutting entirely. The posted budget in the table measures planning time.

## Checks and changed files

The 27 focused release tests passed. They cover the evaluator, closed contour stationing, ring topology and solved-front fixtures. All 80 twin plan and tagged-compare commands returned successfully. The independent replay exceptions above still prevent acceptance of the full twin corpus. The planner's existing invalid-section and raster gap paths remain the guard for input failures checked by those paths. Arbitrary-input panic freedom was not established.

The added-source literal grep found zero occurrences of 114, 84, 104, 74, 8.4 or 16.8, and zero sample names or hard-coded level/depth comparisons or assignments. The literal coordinate scan found 15 added lines. Fourteen are synthetic test geometry and assertions. The other is the existing caller-frame unit vector, now inside the chart's symmetry fallback. Report tables contain fixture and level references as evidence. The whitespace check passed.

The spike changes are:

- `orientation.py` records each harmonic pocket's recovery outcome in the twin trace summary.
- `src/eval.rs`, `src/eval/grid.rs`, `src/eval/orderliness.rs`, `src/eval/tests.rs` and `src/render.rs` refine reversal detection and report entry spirals.
- `src/plan/chart.rs`, `src/plan/contour.rs`, `src/plan/field.rs`, `src/plan/fronts_pde.rs` and `src/plan/ring_roles.rs` change the geometry chart, contour stationing and boundary containment.
- `src/plan/harmonic_front.rs`, `src/plan/harmonic_front/pocket.rs`, `src/plan/harmonic_front/simple_pocket.rs` and `src/plan/solved_front.rs` change dispatch, wall certification and pocket recovery reporting.

This report and the run 17b orientation audit are the documentation changes. No commit was made. The source diff is confined to the spike. The replay used the existing section-dump test against the emitted schedules.

[All mapped traces and measurements](/private/tmp/s5-run17c/guarded-twins/orientation.json) · [Same-motion reversal counts](/private/tmp/s5-run17c/reversal-comparison/) · [Focused test log](/private/tmp/s5-run17c/focused-tests.log)
