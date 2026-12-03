# S5 run 9 comparison

Level tables show kernel → run 8 → run 9 in the same dumped sections. Reachable residue and load are from independent replay. Timings compare the isolated level plans. Kernel total planning time measures the shared full operation and spike total sums separate levels. An em dash marks an unavailable observation or an empty gate-miss list.

## Mold L11 combined-wall trial

The archived trial left **4,220.82 mm²** of independently reachable residue. The largest planner patch was **4,208.15 mm²** near (44.30, 40.73). The archived trial and run 9 use identical section geometry and baseline motions. Only their timing fields differ.

Reconstructing the width calculation from the archived trial dump gives a maximum sampled stock-to-wall distance of 27.742 mm at (2.025, 83.025). With the 6 mm cutter radius and two 3 mm coarse-grid pitches, the trial planned a 39.742 mm span over 23 layers at 1.728 mm. The 60-layer limit was inactive. Ten of the 12 emitted exterior offset passes reached x < −6.7 mm and worked the far-left corners. The other two worked the far-right corners.

The first recorded rejection was a minimum-radius violation at (25.514, 88.753). Its distances from the two cutter-centre walls were 25.533 and 25.872 mm, within 0.339 mm of each other at the medial join. The next six nominal offsets hit the normal engagement ceiling around x = −5.0 to −5.4 mm as round-wall distance decreased from 23.77 to 15.13 mm. Along the bottom edge two offsets hit left-side stock, followed by five normal-ceiling rejections. The old routine committed individual intervals, continued its inward sweep after a failed interval, and declared the exterior complete when any interval had committed. The remaining offsets therefore met stock from missed passes, and the return status suppressed the continuation that could have removed it.

[Archived trial metrics](probes/mold-l11-run8-combined/metrics.json) · [Archived trial machinist view](probes/mold-l11-run8-combined/machinist-level-11.png)

## Machinist review

All 37 machinist views were reviewed. Distances and gate comparisons below use the dumped chart and the existing replay thresholds.

- **Bracket L0–L6.** The vector wall-distance path reproduces the run 8 geometry, lead and pass tags, and residue on every level. The right-side lanes and perimeter wraps retain their regular spacing. The raster L2 probe left **19.67 mm²** reachable with spacing CV **2.953**, against **12.14 mm²** and **0.694** for the retained path. The notch peels still converge at the mouth near chart (4.64, 41.95). The kernel reachable gate is **13.97 mm²**. [L2 raster probe](probes/bracket-l2-raster/metrics.json)
- **Manifold L0–L1.** The outer edge uses aligned passes. L0 has a **222.31 mm²** planner patch near (51.80, 66.05), where the primary exterior fronts stopped in the recessed edge. L1 uses only a few crescent cuts in its pocket and leaves smaller isolated exterior gaps.
- **Manifold L2–L7.** L2–L3 and L5–L7 still use the pocket fallback. The spiral handoff hit the load or committed-crossing checks before reaching a full wall-distance lap. The lobe flanks still bunch toward the ends, and the constrained paths use short forward feeds and lifts near the boss. L5 leaves bridge patches of **93.64** and **92.48 mm²** near (42.23, 22.36) and (42.52, 51.61) in planner replay. L4 cuts the narrow slot on opposing climb rails and leaves its terminal crescents.
- **Manifold L8–L11.** Each thin outer band uses one wrap, with zero reachable residue. The shallow curve into the wrap still fails the one-tool-radius lead fit. Cycle and plan time miss the kernel gates on these short levels.
- **Mold L0–L5 and L7–L10.** The small round refinements read as concentric cuts. Short blends crowd their seams and affect legacy reversal and spacing counts. L3 has deliberate exterior lanes but leaves a **102.45 mm²** planner patch in the oblong pocket near (86.95, 26.11). The circular fallback now leaves a 1 µm centre margin. On L2 the archived one-sample gouge was in that fallback after entry, and the inset eliminates it.
- **Mold L6.** The isolated rest patch clears with parallel partial fronts and zero reachable residue. The tiny-feed and fed-air gates still count the short, lightly loaded ends of those fronts. A three-diameter minimum feed stretch is a poor proxy for orderliness on this small, sparse patch. It still records real lightly loaded motion.
- **Mold L11.** The exterior picture changes from a fan of separate strokes to nested curves around the boss and continuous approaches to the block. The bounded intermediate contours keep advancing through the first combined-wall rejection. They are dense on the left and at both rounded joins. The residual fallback still leaves a **367.35 mm²** planner patch near (50.39, 43.83) between the two walls. The associated slot-end crescents remain. More passes trade away cycle time even though planner work and lift count fall.
- **Mold L12.** The exterior uses one nested family, with two residual planner patches of **92.68** and **92.21 mm²** near (51.42, 49.92) and (51.42, 34.08). At both ends the intermediate contours crowd the fillet and the stock-edge links cluster. L13 wraps cleanly but carries short exterior caps and an isolated narrow slot. L14–L15 are source racetrack finishes with tiny entry or end motion. L16 has no legal cutter-centre component. Its lateral p95 of zero and unavailable kernel plan time still fail the legacy gate. L17 has one steady outer wrap and the same shallow lead-fit miss as the late Manifold levels.

The spacing CV uses nearest points on preceding emitted passes. At a rounded medial join, closest-point distances include the fillet geometry, changes in contour topology, and the ends of partial fronts. That sample is measuring more than the ladder's nominal normal spacing. The tight straight runs between inserted substeps on Mold L11 and L12 also show real variation, so the spacing miss remains in the report. The gates and thresholds are unchanged.

## Bracket

Estimated cycle 827.98 → 257.32 → 257.32 s. Lateral aim 45.57°.
The kernel used release with 1 thread. The spike used release with 1 thread.
Legacy gates passed on every level. Orderliness and tiny-motion gates missed on L2. Independent verification passed on every level.
Spike family occurrences across the level regions are corner peel (3), offset ring (7).

Machinist views [L0](bracket/machinist-level-0.png) · [L1](bracket/machinist-level-1.png) · [L2](bracket/machinist-level-2.png) · [L3](bracket/machinist-level-3.png) · [L4](bracket/machinist-level-4.png) · [L5](bracket/machinist-level-5.png) · [L6](bracket/machinist-level-6.png).

[L3 before and after](bracket/bracket-level-3-before-after.png), [L4 before and after](bracket/bracket-level-4-before-after.png), [Full metrics](bracket/metrics.json).

### Legacy gates

Each level requires zero reversals, at least 50% fewer legacy short passes, at least 20% lower estimated cycle time, no higher residue or planning time, lateral engagement p95 within 5° of aim, and a passing independent replay. Mold additionally requires at most the kernel lift count. Timing uses release builds with one thread.

| Level | Reversals | Short passes | Cycle s | Reachable / enclosed / total residue mm² | Lateral p95 / peak ° | Plan ms | Lifts | Finishing |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 10 → 0 → 0 | 455 → 6 → 6 | 128.77 → 62.13 → 62.13 | 17.26/0.00/539.29 → 12.14/0.00/528.72 → 12.14/0.00/528.72 | 45.0/49.5 → 45.5/53.0 → 45.5/53.0 | 417.75 → 196.79 → 189.79 | 107 → 3 → 3 | 0.00% → 0.07% → 0.07% |
| 1 | 13 → 0 → 0 | 468 → 6 → 6 | 146.58 → 61.69 → 61.69 | 14.96/0.00/332.97 → 12.14/0.00/324.70 → 12.14/0.00/324.70 | 45.0/49.0 → 45.5/53.0 → 45.5/53.0 | 467.56 → 183.53 → 177.74 | 87 → 3 → 3 | 0.00% → 0.07% → 0.07% |
| 2 | 6 → 0 → 0 | 322 → 6 → 6 | 140.00 → 34.76 → 34.76 | 13.97/0.00/326.14 → 12.14/0.00/324.31 → 12.14/0.00/324.31 | 44.0/49.0 → 45.5/53.0 → 45.5/53.0 | 535.37 → 102.22 → 98.90 | 62 → 0 → 0 | 0.00% → 0.14% → 0.14% |
| 3 | 12 → 0 → 0 | 357 → 0 → 0 | 116.58 → 30.23 → 30.23 | 0.00/0.00/11.49 → 0.00/0.00/0.30 → 0.00/0.00/0.30 | 45.0/49.0 → 44.5/45.0 → 44.5/45.0 | 446.82 → 96.02 → 91.66 | 58 → 4 → 4 | 0.00% → 0.00% → 0.00% |
| 4 | 8 → 0 → 0 | 397 → 0 → 0 | 135.28 → 30.77 → 30.77 | 0.00/0.00/10.87 → 0.00/0.00/0.30 → 0.00/0.00/0.30 | 44.5/49.0 → 44.5/45.0 → 44.5/45.0 | 548.94 → 94.26 → 92.05 | 56 → 4 → 4 | 0.00% → 0.00% → 0.00% |
| 5 | 3 → 0 → 0 | 213 → 0 → 0 | 103.12 → 15.60 → 15.60 | 0.00/0.00/2.01 → 0.00/0.00/0.00 → 0.00/0.00/0.00 | 44.5/49.0 → 43.5/43.5 → 43.5/43.5 | 515.89 → 43.53 → 43.10 | 39 → 1 → 1 | 0.00% → 0.00% → 0.00% |
| 6 | 5 → 0 → 0 | 205 → 0 → 0 | 57.66 → 22.13 → 22.13 | 0.00/0.00/18.91 → 0.00/0.00/0.62 → 0.00/0.00/0.62 | 43.5/47.0 → 41.5/48.5 → 41.5/48.5 | 329.74 → 107.18 → 106.07 | 15 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| **Total** | 57 → 0 → 0 | 2417 → 18 → 18 | 827.98 → 257.32 → 257.32 | 46.20/0.00/1241.68 → 36.41/0.00/1178.96 → 36.41/0.00/1178.96 | 44.5/49.5 → 45.5/53.0 → 45.5/53.0 | 3277.25 → 823.53 → 799.31 | 424 → 15 → 15 | 0.00% → 0.05% → 0.05% |

### Orderliness

Directed headings use the full circle. Axial headings fold into 180°. The spacing column is the worst regional coefficient of variation. Per-region values and comparison sample counts are in the full metrics. Adjacent pairs use a 1.5-stepover radius. Pattern counts sum distinct families within each region. Lead columns show the non-tangent, inconsistent-radius, and inspected totals. A heading jump above 15° fails lead tangency. Smoothness shows p99 heading change per mm followed by the count of cutting jumps over 30°. The gates allow directed p95 up to 10° and spacing CV up to 0.15. They require at least 90% adjacent pairs, one unexcepted family per region, zero run-6-style loaded cut crossings, and zero unexcepted early switches, lead violations, or cutting jumps. The supplemental geometric crossing count checks every cut-tagged chord across different passes, including chords in air.

| Level | Neighbour p95 directed/axial ° | Worst spacing CV | Adjacent pairs, early switches | Patterns/regions | Non-tangent/radius/total leads | Smoothness °/mm, jumps | Cut crossings loaded/geometric |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 60.0/59.1 → 2.9/2.9 → 2.9/2.9 | 1.886 → 0.142 → 0.142 | 390/487 (80.08%), 0 early → 23/23 (100.00%), 0 early → 23/23 (100.00%), 0 early | 2/1 inferred → 2/1 → 2/1 | 0/0/0 → 0/0/54 → 0/0/54 | 9.5/12 → 9.6/0 → 9.6/0 | 156/214 → 0/0 → 0/0 |
| 1 | 50.6/50.1 → 2.9/2.9 → 2.9/2.9 | 1.905 → 0.142 → 0.142 | 404/501 (80.64%), 0 early → 23/23 (100.00%), 0 early → 23/23 (100.00%), 0 early | 2/1 inferred → 2/1 → 2/1 | 0/0/0 → 0/0/54 → 0/0/54 | 9.5/14 → 9.6/0 → 9.6/0 | 152/204 → 0/0 → 0/0 |
| 2 | 67.5/67.1 → 2.0/2.0 → 2.0/2.0 | 1.833 → 0.694 → 0.694 | 258/359 (71.87%), 17 early → 16/16 (100.00%), 0 early → 16/16 (100.00%), 0 early | 4/2 inferred → 2/2 → 2/2 | 0/0/0 → 0/0/36 → 0/0/36 | 9.5/8 → 15.2/0 → 15.2/0 | 40/87 → 0/0 → 0/0 |
| 3 | 45.0/45.0 → 3.5/3.5 → 3.5/3.5 | 1.146 → 0.027 → 0.027 | 267/378 (70.63%), 0 early → 6/6 (100.00%), 0 early → 6/6 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/20 → 0/0/20 | 9.5/8 → 9.6/0 → 9.6/0 | 121/144 → 0/0 → 0/0 |
| 4 | 71.6/66.7 → 3.5/3.5 → 3.5/3.5 | 1.411 → 0.027 → 0.027 | 307/421 (72.92%), 0 early → 6/6 (100.00%), 0 early → 6/6 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/20 → 0/0/20 | 9.5/9 → 9.6/0 → 9.6/0 | 142/167 → 0/0 → 0/0 |
| 5 | 61.3/61.3 → 1.3/1.3 → 1.3/1.3 | 1.092 → 0.002 → 0.002 | 129/230 (56.09%), 0 early → 5/5 (100.00%), 0 early → 5/5 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/12 → 0/0/12 | 9.5/4 → 9.6/0 → 9.6/0 | 34/57 → 0/0 → 0/0 |
| 6 | 15.0/15.0 → 3.2/3.2 → 3.2/3.2 | 1.211 → 0.134 → 0.134 | 162/216 (75.00%), 0 early → 2/2 (100.00%), 0 early → 2/2 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/10 → 0/0/10 | 13.2/4 → 9.6/0 → 9.6/0 | 44/45 → 0/0 → 0/0 |

### Tiny moves, short family passes, and fed air

Tiny moves measure uninterrupted feed stretches under three tool diameters. Tangent leads join their cut stretches. Short family passes are below 25% of their region's median cutting length. The reported fed-air share sums entire feed stretches whose length is more than half below 5°. The final column gives the share of all fed length measured below 5°. The gates require zero unexcepted tiny moves and short family passes and less than 5% fed air.

| Level | Tiny moves / mm | Short family passes | Fed-air stretches / mm / share | Fed length below 5° |
| ---: | --- | --- | --- | --- |
| 0 | 889/1294.77 → 9 (9 recorded)/118.28 → 9 (9 recorded)/118.28 | 134 → 6 (6 recorded) → 6 (6 recorded) | 721/825.57/24.97% → 3/31.45/1.40% → 3/31.45/1.40% | 25.36% → 10.81% → 10.81% |
| 1 | 940/1569.93 → 9 (9 recorded)/118.28 → 9 (9 recorded)/118.28 | 136 → 6 (6 recorded) → 6 (6 recorded) | 770/1120.92/30.99% → 3/31.45/1.40% → 3/31.45/1.40% | 31.34% → 10.82% → 10.82% |
| 2 | 701/1959.47 → 6 (6 recorded)/54.72 → 6 (6 recorded)/54.72 | 84 → 0 → 0 | 583/2495.87/67.81% → 5/45.81/3.75% → 5/45.81/3.75% | 63.25% → 15.37% → 15.37% |
| 3 | 696/1604.00 → 3 (3 recorded)/54.74 → 3 (3 recorded)/54.74 | 37 → 0 → 0 | 582/1316.55/49.10% → 0/0.00/0.00% → 0/0.00/0.00% | 49.85% → 7.41% → 7.41% |
| 4 | 803/2066.34 → 3 (3 recorded)/54.74 → 3 (3 recorded)/54.74 | 62 → 0 → 0 | 687/1660.64/53.53% → 0/0.00/0.00% → 0/0.00/0.00% | 54.28% → 7.40% → 7.40% |
| 5 | 430/1604.07 → 0/0.00 → 0/0.00 | 30 → 0 → 0 | 376/1864.50/74.74% → 0/0.00/0.00% → 0/0.00/0.00% | 75.35% → 12.16% → 12.16% |
| 6 | 413/869.82 → 4 (4 recorded)/66.61 → 4 (4 recorded)/66.61 | 26 → 1 (1 recorded) → 1 (1 recorded) | 339/637.08/43.24% → 0/0.00/0.00% → 0/0.00/0.00% | 44.59% → 3.05% → 3.05% |

### Gate misses by level, run 8 → run 9

| Level | Legacy | Orderliness and tiny-motion | Independent verification |
| ---: | --- | --- | --- |
| 0 | — → — | — → — | — → — |
| 1 | — → — | — → — | — → — |
| 2 | — → — | spacing uniformity → spacing uniformity | — → — |
| 3 | — → — | — → — | — → — |
| 4 | — → — | — → — | — → — |
| 5 | — → — | — → — | — → — |
| 6 | — → — | — → — | — → — |

### Largest fed-air and shortest feed offenders

Up to five entries per planner and diagnostic. Coordinates are in chart millimetres. Chord numbers index the destination point in the original path.

| Level | Planner | Diagnostic | Length mm | Chart coordinates | Chords | Recorded reason |
| ---: | --- | --- | --- | --- | --- | --- |
| 1 | Kernel | Tiny move | 0.0003 | (8.71, 88.28) | 3368–3368 | — |
| 3 | Kernel | Tiny move | 0.0005 | (-4.37, 10.00) | 1851–1851 | — |
| 2 | Kernel | Tiny move | 0.0014 | (89.57, 88.35) | 3152–3152 | — |
| 5 | Kernel | Tiny move | 0.0038 | (-4.35, 10.82) | 1602–1602 | — |
| 4 | Kernel | Tiny move | 0.0040 | (118.35, 73.79) | 2607–2607 | — |
| 1 | Kernel | Short family pass | 0.0077 | (-4.27, 75.63) | 1731–1731 | — |
| 4 | Kernel | Short family pass | 0.0105 | (-4.11, 76.64) | 977–977 | — |
| 4 | Kernel | Short family pass | 0.0116 | (7.95, -4.22) | 1285–1285 | — |
| 3 | Kernel | Short family pass | 0.0120 | (-4.11, 76.64) | 874–874 | — |
| 1 | Kernel | Short family pass | 0.0121 | (-4.11, 76.64) | 1753–1753 | — |
| 5 | Kernel | Fed-air stretch | 457.12 | (-4.45, 79.85) | 4–265 | — |
| 2 | Kernel | Fed-air stretch | 445.84 | (128.54, 32.20) | 4–227 | — |
| 2 | Kernel | Fed-air stretch | 117.32 | (125.82, 39.68) | 357–425 | — |
| 2 | Kernel | Fed-air stretch | 115.29 | (127.17, 35.91) | 287–353 | — |
| 2 | Kernel | Fed-air stretch | 110.85 | (120.92, 43.74) | 555–621 | — |
| 2 | Spike | Tiny move | 7.52 | (-1.59, 42.02) | 3293–3311 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Spike | Tiny move | 7.78 | (-1.36, 42.02) | 3313–3331 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Spike | Tiny move | 8.91 | (-3.37, 42.02) | 3185–3209 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Spike | Tiny move | 9.97 | (-1.82, 42.02) | 3267–3291 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Spike | Tiny move | 10.02 | (-2.76, 42.02) | 3211–3237 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 0 | Spike | Short family pass | 7.45 | (-3.77, 38.92) | 6025–6041 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 1 | Spike | Short family pass | 7.45 | (-3.77, 38.92) | 6025–6041 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 0 | Spike | Short family pass | 7.46 | (-4.32, 37.83) | 5962–5980 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 1 | Spike | Short family pass | 7.46 | (-4.32, 37.83) | 5962–5980 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 0 | Spike | Short family pass | 7.54 | (-4.21, 38.20) | 5994–6011 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 1 | Spike | Fed-air stretch | 10.84 | (-1.82, 42.02) | 6020–6046 | — |
| 0 | Spike | Fed-air stretch | 10.84 | (-1.82, 42.02) | 6020–6046 | — |
| 2 | Spike | Fed-air stretch | 10.52 | (-2.16, 42.02) | 3239–3265 | — |
| 0 | Spike | Fed-air stretch | 10.42 | (-1.36, 42.02) | 6074–6098 | — |
| 1 | Spike | Fed-air stretch | 10.42 | (-1.36, 42.02) | 6074–6098 | — |

### Planner work, run 8 → run 9

Stage times are wall-clock measurements. Counters describe deterministic work.

| Level | Traces | Candidate trials | Chord checks | Fields ms | Tracing ms | Checks ms | Links ms |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 0 → 0 | 85 → 85 | 6674 → 6674 | 34.91 → 32.82 | 1.18 → 1.13 | 69.47 → 67.30 | 0.42 → 0.42 |
| 1 | 0 → 0 | 85 → 85 | 6674 → 6674 | 27.71 → 27.21 | 1.26 → 1.17 | 67.34 → 66.42 | 0.39 → 0.37 |
| 2 | 0 → 0 | 61 → 61 | 3634 → 3634 | 20.53 → 19.35 | 1.41 → 1.43 | 34.52 → 33.53 | 0.44 → 0.42 |
| 3 | 0 → 0 | 25 → 25 | 3220 → 3220 | 13.05 → 11.36 | 2.33 → 2.29 | 33.59 → 32.44 | 0.04 → 0.04 |
| 4 | 0 → 0 | 25 → 25 | 3220 → 3220 | 12.46 → 11.78 | 2.47 → 2.45 | 32.94 → 32.15 | 0.04 → 0.04 |
| 5 | 0 → 0 | 6 → 6 | 1470 → 1470 | 7.87 → 7.81 | 1.34 → 1.29 | 14.48 → 14.11 | 0.05 → 0.04 |
| 6 | 0 → 0 | 14 → 14 | 5013 → 5013 | 9.87 → 10.69 | 2.89 → 2.63 | 49.23 → 48.28 | 0.02 → 0.02 |

### Reachable stock and terminal checks

- L0 leaves 3 reachable planner patches. The largest is 12.14 mm² near (4.64, 41.95). the checked passes did not sweep this reachable stock.
- L1 leaves 3 reachable planner patches. The largest is 12.14 mm² near (4.64, 41.95). the checked passes did not sweep this reachable stock.
- L2 leaves 1 reachable planner patches. The largest is 12.14 mm² near (4.64, 41.95). the checked passes did not sweep this reachable stock.
- L3 leaves 2 reachable planner patches. The largest is 0.01 mm² near (4.55, 80.30). the checked passes did not sweep this reachable stock.
- L4 leaves 2 reachable planner patches. The largest is 0.01 mm² near (4.55, 80.30). the checked passes did not sweep this reachable stock.
- L6 leaves 4 reachable planner patches. The largest is 0.01 mm² near (119.67, 80.11). the checked passes did not sweep this reachable stock.

## Manifold

Estimated cycle 1287.69 → 991.85 → 1057.98 s. Lateral aim 45.57°.
The kernel used release with 1 thread. The spike used release with 1 thread.
Legacy gates missed on L0, L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11. Orderliness and tiny-motion gates missed on L0, L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11. Independent verification passed on every level.
Spike family occurrences across the level regions are corner peel (13), offset ring (10), one way offset (5), spiral→offset (11), wall offset (12).

Machinist views [L0](manifold/machinist-level-0.png) · [L1](manifold/machinist-level-1.png) · [L2](manifold/machinist-level-2.png) · [L3](manifold/machinist-level-3.png) · [L4](manifold/machinist-level-4.png) · [L5](manifold/machinist-level-5.png) · [L6](manifold/machinist-level-6.png) · [L7](manifold/machinist-level-7.png) · [L8](manifold/machinist-level-8.png) · [L9](manifold/machinist-level-9.png) · [L10](manifold/machinist-level-10.png) · [L11](manifold/machinist-level-11.png).

[L6 before and after](manifold/manifold-level-6-before-after.png), [L7 before and after](manifold/manifold-level-7-before-after.png), [L5 before and after](manifold/manifold-level-5-before-after.png), [Full metrics](manifold/metrics.json).

### Legacy gates

Each level requires zero reversals, at least 50% fewer legacy short passes, at least 20% lower estimated cycle time, no higher residue or planning time, lateral engagement p95 within 5° of aim, and a passing independent replay. Mold additionally requires at most the kernel lift count. Timing uses release builds with one thread.

| Level | Reversals | Short passes | Cycle s | Reachable / enclosed / total residue mm² | Lateral p95 / peak ° | Plan ms | Lifts | Finishing |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 49 → 6 → 6 | 865 → 30 → 44 | 191.36 → 139.25 → 144.60 | 40.29/36.36/118.21 → 69.59/58.80/148.92 → 279.11/58.80/358.81 | 43.5/49.5 → 43.5/50.0 → 43.5/50.0 | 507.95 → 7260.70 → 1522.53 | 91 → 57 → 54 | 0.00% → 0.00% → 0.00% |
| 1 | 20 → 1 → 1 | 428 → 6 → 18 | 127.74 → 41.19 → 61.22 | 2.55/0.00/18.41 → 5.46/0.00/20.46 → 5.92/0.00/27.62 | 44.5/49.0 → 41.0/50.0 → 31.5/52.5 | 615.22 → 84.39 → 172.34 | 52 → 3 → 3 | 0.00% → 0.00% → 0.13% |
| 2 | 112 → 101 → 101 | 950 → 114 → 119 | 188.64 → 123.46 → 133.61 | 184.54/184.54/265.27 → 261.91/261.91/332.69 → 261.91/261.91/348.69 | 43.5/51.0 → 43.5/50.0 → 39.0/50.0 | 613.84 → 2009.29 → 2076.65 | 58 → 128 → 128 | 0.00% → 0.00% → 0.00% |
| 3 | 116 → 107 → 107 | 888 → 129 → 134 | 194.09 → 151.15 → 161.30 | 190.70/190.70/271.49 → 223.45/223.45/294.22 → 223.45/223.45/310.22 | 43.5/50.0 → 43.5/50.0 → 39.5/50.0 | 624.42 → 2083.26 → 2154.67 | 46 → 142 → 142 | 0.00% → 0.00% → 0.00% |
| 4 | 13 → 0 → 0 | 39 → 6 → 6 | 14.81 → 13.56 → 13.56 | 22.93/22.93/49.27 → 27.65/27.65/53.48 → 27.65/27.65/53.48 | 38.0/48.5 → 38.5/49.0 → 38.5/49.0 | 94.61 → 23.39 → 20.49 | 0 → 8 → 8 | 0.00% → 0.00% → 0.00% |
| 5 | 105 → 101 → 101 | 869 → 110 → 115 | 192.60 → 147.93 → 158.06 | 154.79/154.79/209.24 → 216.76/216.76/261.44 → 216.76/216.76/277.44 | 43.5/50.5 → 43.5/50.0 → 39.0/50.0 | 568.48 → 1846.81 → 1915.81 | 44 → 121 → 121 | 0.00% → 0.00% → 0.00% |
| 6 | 91 → 99 → 99 | 887 → 122 → 127 | 190.53 → 175.14 → 185.44 | 188.29/188.29/242.89 → 190.03/190.03/234.71 → 190.03/190.03/250.71 | 43.5/49.0 → 43.5/50.0 → 39.0/50.0 | 552.07 → 1976.01 → 2057.70 | 32 → 133 → 133 | 0.00% → 0.00% → 0.00% |
| 7 | 83 → 97 → 97 | 733 → 115 → 115 | 150.98 → 164.80 → 164.80 | 170.37/170.37/211.15 → 217.41/217.41/262.10 → 217.41/217.41/262.10 | 40.5/49.5 → 40.5/50.0 → 40.5/50.0 | 632.80 → 1808.51 → 1863.12 | 17 → 124 → 124 | 0.00% → 0.00% → 0.00% |
| 8 | 0 → 0 → 0 | 0 → 0 → 0 | 9.75 → 8.64 → 8.64 | 0.00/0.00/15.96 → 0.00/0.00/0.04 → 0.00/0.00/0.04 | 43.5/43.5 → 43.5/49.0 → 43.5/49.0 | 29.33 → 28.62 → 59.54 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 9 | 0 → 0 → 0 | 0 → 0 → 0 | 8.68 → 8.75 → 8.75 | 0.00/0.00/15.96 → 0.00/0.00/0.04 → 0.00/0.00/0.04 | 43.5/43.5 → 43.5/49.0 → 43.5/49.0 | 28.66 → 28.54 → 58.69 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 10 | 0 → 0 → 0 | 0 → 0 → 0 | 8.79 → 8.85 → 8.85 | 0.00/0.00/15.96 → 0.00/0.00/0.04 → 0.00/0.00/0.04 | 43.5/43.5 → 43.5/49.0 → 43.5/49.0 | 31.08 → 29.55 → 59.49 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 11 | 0 → 0 → 0 | 0 → 0 → 0 | 9.73 → 9.13 → 9.13 | 0.00/0.00/15.96 → 0.00/0.00/0.04 → 0.00/0.00/0.04 | 43.5/43.5 → 43.5/49.0 → 43.5/49.0 | 31.12 → 29.19 → 58.62 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| **Total** | 589 → 512 → 512 | 5659 → 632 → 678 | 1287.69 → 991.85 → 1057.98 | 954.45/947.97/1449.78 → 1212.26/1196.01/1608.17 → 1422.24/1196.01/1889.20 | 43.5/51.0 → 43.5/50.0 → 43.5/52.5 | 4372.34 → 17208.25 → 12019.65 | 340 → 716 → 713 | 0.00% → 0.00% → 0.01% |

### Orderliness

Directed headings use the full circle. Axial headings fold into 180°. The spacing column is the worst regional coefficient of variation. Per-region values and comparison sample counts are in the full metrics. Adjacent pairs use a 1.5-stepover radius. Pattern counts sum distinct families within each region. Lead columns show the non-tangent, inconsistent-radius, and inspected totals. A heading jump above 15° fails lead tangency. Smoothness shows p99 heading change per mm followed by the count of cutting jumps over 30°. The gates allow directed p95 up to 10° and spacing CV up to 0.15. They require at least 90% adjacent pairs, one unexcepted family per region, zero run-6-style loaded cut crossings, and zero unexcepted early switches, lead violations, or cutting jumps. The supplemental geometric crossing count checks every cut-tagged chord across different passes, including chords in air.

| Level | Neighbour p95 directed/axial ° | Worst spacing CV | Adjacent pairs, early switches | Patterns/regions | Non-tangent/radius/total leads | Smoothness °/mm, jumps | Cut crossings loaded/geometric |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 58.4/53.8 → 11.4/10.4 → 11.3/9.4 | 1.220 → 2.759 → 2.759 | 743/907 (81.92%), 0 early → 75/100 (75.00%), 0 early → 61/111 (54.95%), 0 early | 7/3 inferred → 6/3 → 6/3 | 0/0/0 → 0/0/0 → 0/0/1 | 19.1/27 → 31.5/1 → 30.2/1 | 260/351 → 0/0 → 0/0 |
| 1 | 60.0/60.0 → 9.8/9.8 → 1.0/1.0 | 1.404 → 3.070 → 1.361 | 340/448 (75.89%), 11 early → 15/18 (83.33%), 0 early → 18/40 (45.00%), 0 early | 7/3 inferred → 3/2 → 2/2 | 0/0/0 → 0/0/0 → 0/0/4 | 19.1/8 → 15.5/0 → 17.4/0 | 80/127 → 0/0 → 0/0 |
| 2 | 61.2/59.9 → 22.9/18.7 → 16.6/14.2 | 1.450 → 2.714 → 2.714 | 859/979 (87.74%), 0 early → 131/159 (82.39%), 0 early → 134/165 (81.21%), 0 early | 11/4 inferred → 8/4 → 8/4 | 0/0/0 → 0/1/1 → 0/0/2 | 19.1/53 → 53.8/4 → 51.9/4 | 478/568 → 0/0 → 0/0 |
| 3 | 59.1/56.9 → 24.0/19.1 → 17.7/14.6 | 1.450 → 2.568 → 2.568 | 801/913 (87.73%), 0 early → 139/172 (80.81%), 0 early → 142/178 (79.78%), 0 early | 11/4 inferred → 9/4 → 9/4 | 0/0/0 → 0/1/1 → 0/0/2 | 19.1/63 → 54.3/10 → 52.4/10 | 535/584 → 0/0 → 0/0 |
| 4 | 180.0/82.9 → 180.0/31.8 → 180.0/31.8 | 1.219 → 1.725 → 1.725 | 29/40 (72.50%), 0 early → 6/7 (85.71%), 0 early → 6/7 (85.71%), 0 early | 2/1 inferred → 2/1 → 2/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/0 → 22.0/0 → 22.0/0 | 17/18 → 0/0 → 0/0 |
| 5 | 52.3/50.9 → 18.2/18.2 → 14.4/14.4 | 1.542 → 2.562 → 2.562 | 791/893 (88.58%), 0 early → 127/154 (82.47%), 0 early → 130/160 (81.25%), 0 early | 8/3 inferred → 7/3 → 7/3 | 0/0/0 → 0/1/1 → 0/0/2 | 19.1/44 → 53.9/11 → 51.2/11 | 458/533 → 0/0 → 0/0 |
| 6 | 52.5/52.1 → 17.8/17.8 → 13.9/13.9 | 1.450 → 2.601 → 2.601 | 796/906 (87.86%), 0 early → 127/166 (76.51%), 0 early → 130/172 (75.58%), 0 early | 8/3 inferred → 7/3 → 7/3 | 0/0/0 → 0/1/1 → 0/0/2 | 19.1/41 → 55.5/15 → 53.4/15 | 366/408 → 0/0 → 0/0 |
| 7 | 58.3/58.2 → 19.3/19.3 → 19.3/19.3 | 1.338 → 2.752 → 2.752 | 696/749 (92.92%), 0 early → 131/160 (81.88%), 0 early → 131/160 (81.88%), 0 early | 6/2 inferred → 6/2 → 6/2 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/34 → 55.7/8 → 55.7/8 | 469/514 → 0/0 → 0/0 |
| 8 | —/— → —/— → —/— | — → — → — | 0/0 (—), 0 early → 0/0 (—), 0 early → 0/0 (—), 0 early | 1/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/1/1 → 0/1/1 | 9.0/0 → 9.2/0 → 9.2/0 | 0/0 → 0/0 → 0/0 |
| 9 | —/— → —/— → —/— | — → — → — | 0/0 (—), 0 early → 0/0 (—), 0 early → 0/0 (—), 0 early | 1/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/1/1 → 0/1/1 | 9.0/0 → 9.2/0 → 9.2/0 | 0/0 → 0/0 → 0/0 |
| 10 | —/— → —/— → —/— | — → — → — | 0/0 (—), 0 early → 0/0 (—), 0 early → 0/0 (—), 0 early | 1/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/1/1 → 0/1/1 | 9.0/0 → 9.2/0 → 9.2/0 | 0/0 → 0/0 → 0/0 |
| 11 | —/— → —/— → —/— | — → — → — | 0/0 (—), 0 early → 0/0 (—), 0 early → 0/0 (—), 0 early | 1/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/1/1 → 0/1/1 | 9.0/0 → 9.2/0 → 9.2/0 | 0/0 → 0/0 → 0/0 |

### Tiny moves, short family passes, and fed air

Tiny moves measure uninterrupted feed stretches under three tool diameters. Tangent leads join their cut stretches. Short family passes are below 25% of their region's median cutting length. The reported fed-air share sums entire feed stretches whose length is more than half below 5°. The final column gives the share of all fed length measured below 5°. The gates require zero unexcepted tiny moves and short family passes and less than 5% fed air.

| Level | Tiny moves / mm | Short family passes | Fed-air stretches / mm / share | Fed length below 5° |
| ---: | --- | --- | --- | --- |
| 0 | 1783/3920.11 → 67 (13 recorded)/957.04 → 64 (13 recorded)/797.55 | 238 → 17 → 26 | 1373/2626.65/45.38% → 4/9.09/0.22% → 8/42.37/0.96% | 45.78% → 9.17% → 7.29% |
| 1 | 864/1796.72 → 4/77.25 → 11/113.42 | 90 → 1 → 14 | 756/3150.82/83.90% → 3/45.51/3.29% → 6/50.99/2.45% | 80.44% → 25.33% → 10.68% |
| 2 | 2008/4774.93 → 134 (19 recorded)/1101.14 → 138 (19 recorded)/1118.59 | 145 → 8 (8 recorded) → 9 (8 recorded) | 1412/2952.58/55.13% → 4/5.55/0.23% → 8/23.00/0.82% | 54.71% → 9.54% → 9.05% |
| 3 | 1898/4856.10 → 154 (23 recorded)/1156.91 → 158 (23 recorded)/1174.36 | 125 → 10 (10 recorded) → 11 (10 recorded) | 1356/3058.12/56.25% → 10/15.41/0.63% → 14/32.86/1.15% | 55.51% → 10.12% → 9.55% |
| 4 | 87/291.12 → 13 (13 recorded)/66.99 → 13 (13 recorded)/66.99 | 14 → 0 → 0 | 70/221.33/76.03% → 3/2.35/3.51% → 3/2.35/3.51% | 73.17% → 4.29% → 4.29% |
| 5 | 1845/4613.44 → 130 (2 recorded)/1063.30 → 134 (2 recorded)/1081.50 | 111 → 6 (6 recorded) → 7 (6 recorded) | 1283/2819.08/54.27% → 7/16.30/0.70% → 11/34.50/1.25% | 54.16% → 9.98% → 9.31% |
| 6 | 1888/4558.21 → 147 (6 recorded)/1111.23 → 151 (6 recorded)/1130.93 | 109 → 6 (6 recorded) → 7 (6 recorded) | 1308/2844.91/55.36% → 5/12.69/0.53% → 9/32.39/1.15% | 55.14% → 10.52% → 9.94% |
| 7 | 1578/4081.39 → 133 (12 recorded)/1057.68 → 133 (12 recorded)/1057.68 | 84 → 13 (12 recorded) → 13 (12 recorded) | 1042/2434.93/57.29% → 4/12.84/0.66% → 4/12.84/0.66% | 57.25% → 12.07% → 12.07% |
| 8 | 0/0.00 → 0/0.00 → 0/0.00 | 0 → 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 2.72% → 0.78% → 0.78% |
| 9 | 0/0.00 → 0/0.00 → 0/0.00 | 0 → 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 2.72% → 0.78% → 0.78% |
| 10 | 0/0.00 → 0/0.00 → 0/0.00 | 0 → 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 2.72% → 0.78% → 0.78% |
| 11 | 0/0.00 → 0/0.00 → 0/0.00 | 0 → 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 2.72% → 0.78% → 0.78% |

### Gate misses by level, run 8 → run 9

| Level | Legacy | Orderliness and tiny-motion | Independent verification |
| ---: | --- | --- | --- |
| 0 | reversals, reachable residue, pocket residue, total residue, plan time → reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | — → — |
| 1 | reversals, reachable residue, total residue → reversals, reachable residue, total residue, lateral p95 | pattern count, spacing uniformity, order monotonicity, tiny moves, short family passes → spacing uniformity, order monotonicity, tiny moves, short family passes | — → — |
| 2 | reversals, reachable residue, pocket residue, total residue, plan time → reversals, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, cut heading jumps, tiny moves → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | — → — |
| 3 | reversals, reachable residue, pocket residue, total residue, plan time → reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, cut heading jumps, tiny moves → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | — → — |
| 4 | cycle, reachable residue, pocket residue, total residue, lateral p95 → cycle, reachable residue, pocket residue, total residue, lateral p95 | neighbour parallelism, spacing uniformity, order monotonicity → neighbour parallelism, spacing uniformity, order monotonicity | — → — |
| 5 | reversals, reachable residue, pocket residue, total residue, plan time → reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, cut heading jumps, tiny moves → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | — → — |
| 6 | reversals, cycle, reachable residue, pocket residue, plan time → reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, cut heading jumps, tiny moves → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | — → — |
| 7 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | — → — |
| 8 | cycle → cycle, plan time | inconsistent lead radius → inconsistent lead radius | — → — |
| 9 | cycle → cycle, plan time | inconsistent lead radius → inconsistent lead radius | — → — |
| 10 | cycle → cycle, plan time | inconsistent lead radius → inconsistent lead radius | — → — |
| 11 | cycle → cycle, plan time | inconsistent lead radius → inconsistent lead radius | — → — |

### Largest fed-air and shortest feed offenders

Up to five entries per planner and diagnostic. Coordinates are in chart millimetres. Chord numbers index the destination point in the original path.

| Level | Planner | Diagnostic | Length mm | Chart coordinates | Chords | Recorded reason |
| ---: | --- | --- | --- | --- | --- | --- |
| 1 | Kernel | Tiny move | 0.0038 | (22.82, -4.35) | 1648–1648 | — |
| 1 | Kernel | Tiny move | 0.0038 | (27.19, -4.35) | 1984–1984 | — |
| 1 | Kernel | Tiny move | 0.0048 | (64.36, 70.34) | 1892–1892 | — |
| 1 | Kernel | Tiny move | 0.0048 | (65.23, 70.34) | 1895–1895 | — |
| 1 | Kernel | Tiny move | 0.0048 | (68.72, 70.34) | 1904–1904 | — |
| 7 | Kernel | Short family pass | 0.0121 | (31.57, 46.88) | 3862–3862 | — |
| 7 | Kernel | Short family pass | 0.0125 | (28.53, 32.00) | 1278–1278 | — |
| 6 | Kernel | Short family pass | 0.0185 | (51.08, 25.87) | 8491–8491 | — |
| 7 | Kernel | Short family pass | 0.0204 | (31.38, 46.68) | 3840–3840 | — |
| 7 | Kernel | Short family pass | 0.0224 | (28.61, 31.79) | 1262–1262 | — |
| 1 | Kernel | Fed-air stretch | 890.89 | (35.74, 27.43) | 2766–3291 | — |
| 1 | Kernel | Fed-air stretch | 372.13 | (108.43, 27.99) | 4–190 | — |
| 1 | Kernel | Fed-air stretch | 70.14 | (54.34, 71.82) | 1759–1759 | — |
| 1 | Kernel | Fed-air stretch | 58.20 | (66.21, 74.53) | 1820–1820 | — |
| 0 | Kernel | Fed-air stretch | 52.82 | (108.42, 43.95) | 1095–1107 | — |
| 3 | Spike | Tiny move | 0.0200 | (84.45, 37.00) | 5847–5847 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 4 | Spike | Tiny move | 0.0200 | (84.45, 37.00) | 41–41 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 0 | Spike | Tiny move | 0.0212 | (84.45, 37.00) | 5220–5220 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 2 | Spike | Tiny move | 0.0221 | (84.45, 37.00) | 5226–5226 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 6 | Spike | Tiny move | 0.0967 | (50.18, 48.82) | 6463–6463 | — |
| 7 | Spike | Short family pass | 0.27 | (51.80, 49.63) | 6568–6568 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 2 | Spike | Short family pass | 0.27 | (31.15, 48.95) | 2319–2319 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 6 | Spike | Short family pass | 0.27 | (32.61, 49.29) | 3056–3056 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 2 | Spike | Short family pass | 0.27 | (31.26, 49.19) | 2325–2325 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 3 | Spike | Short family pass | 0.27 | (50.43, 50.00) | 5795–5795 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 1 | Spike | Fed-air stretch | 18.86 | (31.39, 37.42) | 321–366 | — |
| 1 | Spike | Fed-air stretch | 11.08 | (-3.42, 73.28) | 2555–2584 | — |
| 0 | Spike | Fed-air stretch | 9.74 | (-4.82, 75.75) | 6641–6666 | — |
| 0 | Spike | Fed-air stretch | 8.22 | (-5.16, 75.85) | 6283–6304 | — |
| 0 | Spike | Fed-air stretch | 7.86 | (-5.29, 76.23) | 5925–5945 | — |

### Planner work, run 8 → run 9

Stage times are wall-clock measurements. Counters describe deterministic work.

| Level | Traces | Candidate trials | Chord checks | Fields ms | Tracing ms | Checks ms | Links ms |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 267 → 289 | 34847 → 22949 | 958120 → 199519 | 46.06 → 74.45 | 77.85 → 58.08 | 6922.12 → 1276.38 | 105.24 → 9.46 |
| 1 | 15 → 50 | 60 → 82 | 5345 → 10628 | 14.90 → 41.83 | 1.39 → 11.35 | 56.33 → 75.76 | 10.55 → 9.73 |
| 2 | 601 → 609 | 63985 → 63880 | 421128 → 434759 | 52.54 → 80.73 | 32.88 → 30.93 | 1682.95 → 1726.12 | 0.01 → 0.01 |
| 3 | 646 → 654 | 68852 → 68747 | 438719 → 452350 | 51.60 → 78.70 | 35.18 → 33.00 | 1742.88 → 1790.36 | 0.01 → 0.01 |
| 4 | 5 → 2 | 887 → 685 | 3170 → 2166 | 3.30 → 3.23 | 0.09 → 0.01 | 17.74 → 15.06 | 0.00 → 0.00 |
| 5 | 609 → 620 | 63792 → 63889 | 375732 → 390287 | 49.49 → 75.79 | 33.38 → 29.72 | 1538.63 → 1587.23 | 0.01 → 0.01 |
| 6 | 653 → 664 | 69247 → 69344 | 415502 → 430057 | 50.89 → 77.84 | 34.98 → 33.30 | 1648.72 → 1704.80 | 0.01 → 0.01 |
| 7 | 604 → 612 | 62350 → 62450 | 411740 → 424921 | 45.51 → 56.16 | 32.22 → 33.77 | 1517.80 → 1562.12 | 0.15 → 0.13 |
| 8 | 0 → 3 | 3 → 5 | 1714 → 4143 | 4.99 → 20.71 | 0.08 → 0.87 | 23.45 → 34.70 | 0.00 → 0.01 |
| 9 | 0 → 3 | 3 → 5 | 1714 → 4143 | 4.91 → 20.00 | 0.07 → 0.83 | 23.48 → 34.68 | 0.00 → 0.00 |
| 10 | 0 → 3 | 3 → 5 | 1714 → 4143 | 6.06 → 21.01 | 0.07 → 0.82 | 23.34 → 34.43 | 0.00 → 0.00 |
| 11 | 0 → 3 | 3 → 5 | 1714 → 4143 | 5.74 → 19.94 | 0.07 → 0.80 | 23.31 → 34.78 | 0.00 → 0.00 |

### Reachable stock and terminal checks

- L0 leaves 13 reachable planner patches. The largest is 222.31 mm² near (51.80, 66.05). candidate crosses a committed cut outside a swept-clear link.
- L0 recorded 3 × corner arc blocked. no corner fillet passed the centre, entry, and load checks.
- L0 recorded 7 × wall distance blocked. engagement above normal ceiling.
- L0 recorded 3 × wall distance blocked. no clear tangent start on distance front.
- L0 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L0 recorded 1 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L0 recorded 28 × wall distance fillet. concave wall-distance kink rounded at 0.55 tool radii; remaining stock goes to the next rung.
- L0 recorded 1 × wall distance residue fallback. a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder.
- L1 leaves 9 reachable planner patches. The largest is 11.58 mm² near (52.08, 64.36). the checked passes did not sweep this reachable stock.
- L1 recorded 1 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L1 recorded 48 × wall distance fillet. concave wall-distance kink rounded at 0.55 tool radii; remaining stock goes to the next rung.
- L2 leaves 25 reachable planner patches. The largest is 108.64 mm² near (41.02, 22.45). candidate crosses a committed cut outside a swept-clear link.
- L2 recorded 1 × pocket terminal blocked. candidate crosses a committed cut outside a swept-clear link.
- L2 recorded 1 × pocket terminal blocked. engagement above normal ceiling.
- L2 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L2 recorded 2 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L2 checked 4 terminal pocket tips.
  - Near (37.66, 50.66). 7822 reachable planning samples remain in the tip disc, engagement deg at (31.79, 47.87) (50.500 against 50.130).
  - Near (37.65, 23.34). 7575 reachable planning samples remain in the tip disc, committed cut crossings at (32.11, 25.25) (1.000 against 0.000).
  - Near (46.37, 50.66). 5071 reachable planning samples remain in the tip disc, engagement deg at (50.44, 50.20) (50.500 against 50.130).
  - Near (46.38, 23.34). 5979 reachable planning samples remain in the tip disc, committed cut crossings at (50.86, 24.01) (1.000 against 0.000).
- L3 leaves 34 reachable planner patches. The largest is 90.02 mm² near (42.14, 22.36). candidate crosses a committed cut outside a swept-clear link.
- L3 recorded 1 × pocket terminal blocked. candidate crosses a committed cut outside a swept-clear link.
- L3 recorded 1 × pocket terminal blocked. engagement above normal ceiling.
- L3 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L3 recorded 2 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L3 checked 4 terminal pocket tips.
  - Near (37.66, 50.66). 5568 reachable planning samples remain in the tip disc, committed cut crossings at (33.49, 49.99) (1.000 against 0.000).
  - Near (37.64, 23.34). 5483 reachable planning samples remain in the tip disc, committed cut crossings at (33.74, 24.95) (1.000 against 0.000).
  - Near (46.37, 50.66). 4867 reachable planning samples remain in the tip disc, engagement deg at (50.18, 50.07) (50.500 against 50.130).
  - Near (46.38, 23.34). 6269 reachable planning samples remain in the tip disc, committed cut crossings at (51.48, 23.90) (1.000 against 0.000).
- L4 leaves 2 reachable planner patches. The largest is 14.77 mm² near (84.98, 22.92). the checked passes did not sweep this reachable stock.
- L4 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L5 leaves 27 reachable planner patches. The largest is 93.64 mm² near (42.23, 22.36). engagement above normal ceiling.
- L5 recorded 3 × pocket terminal blocked. candidate crosses a committed cut outside a swept-clear link.
- L5 recorded 1 × pocket terminal blocked. engagement above normal ceiling.
- L5 recorded 2 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L5 checked 4 terminal pocket tips.
  - Near (37.65, 50.66). 5643 reachable planning samples remain in the tip disc, committed cut crossings at (33.41, 50.22) (1.000 against 0.000).
  - Near (37.64, 23.34). 5519 reachable planning samples remain in the tip disc, engagement deg at (33.43, 24.22) (50.500 against 50.130).
  - Near (46.37, 50.66). 6474 reachable planning samples remain in the tip disc, committed cut crossings at (50.92, 48.26) (1.000 against 0.000).
  - Near (46.38, 23.34). 6583 reachable planning samples remain in the tip disc, committed cut crossings at (51.42, 23.76) (1.000 against 0.000).
- L6 leaves 27 reachable planner patches. The largest is 86.89 mm² near (41.77, 22.36). candidate crosses a committed cut outside a swept-clear link.
- L6 recorded 2 × pocket terminal blocked. candidate crosses a committed cut outside a swept-clear link.
- L6 recorded 2 × pocket terminal blocked. engagement above normal ceiling.
- L6 recorded 2 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L6 checked 4 terminal pocket tips.
  - Near (37.64, 23.34). 5738 reachable planning samples remain in the tip disc, committed cut crossings at (33.70, 25.21) (1.000 against 0.000).
  - Near (37.64, 50.66). 6066 reachable planning samples remain in the tip disc, committed cut crossings at (32.96, 50.23) (1.000 against 0.000).
  - Near (46.38, 23.34). 5710 reachable planning samples remain in the tip disc, engagement deg at (50.64, 25.14) (50.500 against 50.130).
  - Near (46.37, 50.66). 4789 reachable planning samples remain in the tip disc, engagement deg at (50.13, 50.06) (50.500 against 50.130).
- L7 leaves 28 reachable planner patches. The largest is 101.50 mm² near (42.23, 51.61). candidate crosses a committed cut outside a swept-clear link.
- L7 recorded 1 × pocket terminal blocked. candidate crosses a committed cut outside a swept-clear link.
- L7 recorded 1 × pocket terminal blocked. engagement above normal ceiling.
- L7 recorded 2 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L7 checked 4 terminal pocket tips.
  - Near (37.64, 23.34). 6060 reachable planning samples remain in the tip disc, engagement deg at (32.97, 24.25) (50.500 against 50.130).
  - Near (37.64, 50.66). 6421 reachable planning samples remain in the tip disc, committed cut crossings at (32.77, 50.17) (1.000 against 0.000).
  - Near (46.38, 23.34). 6304 reachable planning samples remain in the tip disc, committed cut crossings at (51.07, 24.34) (1.000 against 0.000).
  - Near (46.38, 50.66). 6558 reachable planning samples remain in the tip disc, committed cut crossings at (50.84, 48.39) (1.000 against 0.000).
- L8 recorded 1 × wall distance exterior fallback. the analytic finishing pass covered the fragmented thin exterior fronts.
- L9 recorded 1 × wall distance exterior fallback. the analytic finishing pass covered the fragmented thin exterior fronts.
- L10 recorded 1 × wall distance exterior fallback. the analytic finishing pass covered the fragmented thin exterior fronts.
- L11 recorded 1 × wall distance exterior fallback. the analytic finishing pass covered the fragmented thin exterior fronts.

## Mold

Estimated cycle 877.67 → 589.31 → 860.11 s. Lateral aim 45.57°.
The kernel used release with 1 thread. The spike used release with 1 thread.
Legacy gates missed on L0, L1, L2, L3, L4, L5, L7, L8, L9, L10, L11, L12, L13, L14, L15, L16, L17. Orderliness and tiny-motion gates missed on L0, L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11, L12, L13, L14, L15, L17. Independent verification passed on every level.
Spike family occurrences across the level regions are corner peel (1), offset ring (6), one way offset (4), spiral→offset (10), wall offset (1).
Refinement scope applies on L0, L1, L2, L4, L5, L7, L8, L9, L10, L14, L15.

Machinist views [L0](mold/machinist-level-0.png) · [L1](mold/machinist-level-1.png) · [L2](mold/machinist-level-2.png) · [L3](mold/machinist-level-3.png) · [L4](mold/machinist-level-4.png) · [L5](mold/machinist-level-5.png) · [L6](mold/machinist-level-6.png) · [L7](mold/machinist-level-7.png) · [L8](mold/machinist-level-8.png) · [L9](mold/machinist-level-9.png) · [L10](mold/machinist-level-10.png) · [L11](mold/machinist-level-11.png) · [L12](mold/machinist-level-12.png) · [L13](mold/machinist-level-13.png) · [L14](mold/machinist-level-14.png) · [L15](mold/machinist-level-15.png) · [L16](mold/machinist-level-16.png) · [L17](mold/machinist-level-17.png).

[L12 before and after](mold/mold-level-12-before-after.png), [L13 before and after](mold/mold-level-13-before-after.png), [L11 before and after](mold/mold-level-11-before-after.png), [Full metrics](mold/metrics.json).

### Legacy gates

Each level requires zero reversals, at least 50% fewer legacy short passes, at least 20% lower estimated cycle time, no higher residue or planning time, lateral engagement p95 within 5° of aim, and a passing independent replay. Mold additionally requires at most the kernel lift count. Timing uses release builds with one thread.

| Level | Reversals | Short passes | Cycle s | Reachable / enclosed / total residue mm² | Lateral p95 / peak ° | Plan ms | Lifts | Finishing |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 17 → 6 → 6 | 31 → 3 → 3 | 11.63 → 5.61 → 5.61 | 0.00/0.00/1.18 → 0.00/0.00/0.36 → 0.00/0.00/0.37 | 41.5/48.0 → 43.5/45.5 → 43.5/45.5 | 32.27 → 40.29 → 46.71 | 2 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 1 | 15 → 6 → 6 | 25 → 0 → 0 | 10.17 → 5.03 → 5.75 | 0.00/0.00/1.21 → 2.31/2.31/3.72 → 0.00/0.00/0.34 | 42.0/48.0 → 43.5/45.5 → 43.0/45.5 | 33.32 → 35.50 → 46.62 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 2 | 17 → 8 → 8 | 29 → 9 → 11 | 9.81 → 6.02 → 5.52 | 0.00/0.00/0.94 → 0.00/0.00/0.10 → 0.00/0.00/0.02 | 42.0/48.5 → 43.0/45.5 → 43.5/45.5 | 53.61 → 37.43 → 26.65 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 3 | 34 → 14 → 8 | 339 → 4 → 8 | 173.72 → 145.10 → 124.49 | 47.29/47.29/76.79 → 58.16/58.16/83.57 → 147.21/107.60/185.97 | 44.5/49.5 → 46.0/49.5 → 42.0/49.0 | 503.21 → 206.02 → 254.96 | 104 → 11 → 10 | 0.00% → 0.00% → 0.00% |
| 4 | 17 → 9 → 9 | 24 → 0 → 0 | 8.90 → 4.88 → 4.88 | 0.00/0.00/1.49 → 0.00/0.00/0.52 → 0.00/0.00/0.54 | 42.0/48.0 → 42.5/45.5 → 42.5/45.5 | 36.94 → 24.63 → 29.79 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 5 | 12 → 7 → 7 | 44 → 0 → 0 | 8.52 → 4.25 → 4.25 | 0.00/0.00/0.97 → 0.00/0.00/0.39 → 0.00/0.00/0.38 | 43.5/48.5 → 42.5/45.5 → 42.5/45.5 | 65.78 → 20.24 → 27.39 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 6 | 0 → 0 → 0 | 14 → 0 → 1 | 87.25 → 52.36 → 12.02 | 0.00/0.00/0.00 → 0.00/0.00/0.00 → 0.00/0.00/0.00 | 45.0/48.0 → 45.0/45.5 → 42.5/42.5 | 228.36 → 30.08 → 51.51 | 25 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 7 | 6 → 7 → 9 | 59 → 0 → 0 | 8.04 → 4.35 → 4.78 | 0.00/0.00/1.51 → 0.00/0.00/0.33 → 0.00/0.00/0.33 | 44.5/49.0 → 40.5/45.5 → 39.5/45.5 | 61.71 → 17.88 → 29.80 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 8 | 13 → 7 → 4 | 237 → 1 → 0 | 14.62 → 4.48 → 4.13 | 0.00/0.00/0.47 → 0.00/0.00/0.37 → 0.00/0.00/0.44 | 44.0/48.5 → 40.0/44.5 → 40.5/44.5 | 138.70 → 16.04 → 17.64 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 9 | 13 → 7 → 7 | 153 → 0 → 0 | 11.04 → 4.14 → 4.14 | 0.01/0.01/0.55 → 0.00/0.00/0.54 → 0.00/0.00/0.54 | 42.5/47.5 → 40.0/45.5 → 40.0/45.5 | 99.68 → 9.22 → 12.15 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 10 | 11 → 4 → 4 | 57 → 0 → 0 | 6.56 → 4.02 → 4.02 | 0.01/0.01/0.69 → 0.00/0.00/0.20 → 0.00/0.00/0.22 | 43.5/47.0 → 38.5/43.5 → 39.0/43.5 | 101.14 → 6.03 → 8.91 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 11 | 39 → 0 → 0 | 759 → 38 → 19 | 218.20 → 169.71 → 346.94 | 170.89/27.63/203.84 → 408.40/33.16/450.74 → 419.48/33.16/463.68 | 45.0/50.0 → 46.5/50.0 → 37.5/50.0 | 988.08 → 26229.45 → 1295.65 | 109 → 120 → 67 | 0.00% → 0.00% → 0.00% |
| 12 | 29 → 0 → 0 | 527 → 81 → 9 | 180.37 → 130.51 → 282.31 | 122.62/0.00/193.46 → 523.49/0.00/594.33 → 184.90/0.00/255.74 | 44.5/49.0 → 47.0/50.0 → 37.5/56.5 | 3557.39 → 25595.37 → 1015.78 | 75 → 78 → 33 | 0.00% → 0.00% → 0.08% |
| 13 | 22 → 0 → 0 | 312 → 0 → 4 | 95.77 → 17.47 → 28.62 | 5.33/5.33/40.61 → 5.64/5.64/32.40 → 5.64/5.64/67.97 | 43.5/47.0 → 43.5/56.5 → 36.5/56.5 | 504.89 → 29.20 → 68.07 | 54 → 3 → 3 | 0.00% → 0.02% → 0.01% |
| 14 | 19 → 0 → 0 | 38 → 0 → 0 | 14.74 → 6.31 → 6.31 | 3.32/3.32/3.99 → 5.11/5.11/6.68 → 5.11/5.11/6.68 | 11.5/44.5 → 0.0/0.0 → 0.0/0.0 | 87.42 → 1.17 → 1.08 | 7 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 15 | 0 → 0 → 0 | 0 → 0 → 0 | 7.12 → 6.91 → 6.91 | 0.79/0.79/2.29 → 0.79/0.79/2.29 → 0.79/0.79/2.29 | 0.0/0.0 → 0.0/0.0 → 0.0/0.0 | 77.40 → 0.95 → 0.74 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 16 | 0 → 0 → 0 | 0 → 0 → 0 | 0.00 → 0.00 → 0.00 | 0.00/0.00/209.57 → 0.00/0.00/209.57 → 0.00/0.00/209.57 | 0.0/0.0 → 0.0/0.0 → 0.0/0.0 | — → 5.08 → 4.74 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 17 | 0 → 0 → 0 | 0 → 0 → 0 | 11.22 → 18.15 → 9.41 | 0.00/0.00/41.76 → 0.00/0.00/6.18 → 0.00/0.00/6.18 | 43.5/43.5 → 43.0/46.0 → 43.5/49.5 | 195.88 → 31.79 → 64.87 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| **Total** | 264 → 75 → 68 | 2648 → 136 → 55 | 877.67 → 589.31 → 860.11 | 350.27/84.39/781.34 → 1003.90/105.17/1392.28 → 763.14/152.31/1201.26 | 44.5/50.0 → 46.0/56.5 → 41.5/56.5 | 6943.03 → 52336.37 → 3003.05 | 376 → 212 → 113 | 0.00% → 0.00% → 0.03% |

### Orderliness

Directed headings use the full circle. Axial headings fold into 180°. The spacing column is the worst regional coefficient of variation. Per-region values and comparison sample counts are in the full metrics. Adjacent pairs use a 1.5-stepover radius. Pattern counts sum distinct families within each region. Lead columns show the non-tangent, inconsistent-radius, and inspected totals. A heading jump above 15° fails lead tangency. Smoothness shows p99 heading change per mm followed by the count of cutting jumps over 30°. The gates allow directed p95 up to 10° and spacing CV up to 0.15. They require at least 90% adjacent pairs, one unexcepted family per region, zero run-6-style loaded cut crossings, and zero unexcepted early switches, lead violations, or cutting jumps. The supplemental geometric crossing count checks every cut-tagged chord across different passes, including chords in air.

| Level | Neighbour p95 directed/axial ° | Worst spacing CV | Adjacent pairs, early switches | Patterns/regions | Non-tangent/radius/total leads | Smoothness °/mm, jumps | Cut crossings loaded/geometric |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 96.1/80.9 → 6.7/6.7 → 6.7/6.7 | 0.496 → 1.403 → 1.400 | 24/32 (75.00%), 0 early → 8/8 (100.00%), 0 early → 8/8 (100.00%), 0 early | 3/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/4 → 23.1/0 → 23.1/0 | 22/22 → 0/0 → 0/0 |
| 1 | 50.8/50.8 → 3.0/3.0 → 2.9/2.9 | 0.481 → 0.308 → 1.366 | 22/25 (88.00%), 0 early → 4/4 (100.00%), 0 early → 6/6 (100.00%), 0 early | 3/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/3 → 21.4/0 → 21.4/0 | 20/20 → 0/0 → 0/0 |
| 2 | 81.7/77.0 → 10.9/10.9 → 10.2/10.2 | 0.507 → 1.720 → 0.573 | 25/29 (86.21%), 0 early → 11/13 (84.62%), 0 early → 15/15 (100.00%), 0 early | 3/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/4 → 21.9/0 → 22.2/0 | 18/19 → 0/0 → 0/0 |
| 3 | 60.0/58.9 → 1.9/1.7 → 0.4/0.4 | 1.421 → 2.611 → 2.206 | 292/403 (72.46%), 0 early → 41/41 (100.00%), 0 early → 46/50 (92.00%), 0 early | 7/3 inferred → 5/3 → 4/2 | 0/0/0 → 0/33/33 → 0/0/1 | 19.1/7 → 16.9/8 → 14.6/0 | 71/134 → 0/0 → 0/0 |
| 4 | 84.4/77.8 → 3.0/3.0 → 3.0/3.0 | 0.636 → 0.635 → 0.633 | 20/25 (80.00%), 0 early → 3/3 (100.00%), 0 early → 3/3 (100.00%), 0 early | 3/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/6 → 23.5/0 → 23.5/0 | 49/49 → 0/0 → 0/0 |
| 5 | 45.0/42.5 → 4.1/4.1 → 4.1/4.1 | 0.659 → 0.776 → 0.773 | 37/44 (84.09%), 0 early → 2/2 (100.00%), 0 early → 2/2 (100.00%), 0 early | 3/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/3 → 25.9/0 → 25.9/0 | 17/17 → 0/0 → 0/0 |
| 6 | 18.3/18.3 → 0.0/0.0 → 0.0/0.0 | 1.221 → 0.000 → 0.065 | 58/58 (100.00%), 0 early → 12/12 (100.00%), 0 early → 13/13 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/14/14 → 0/0/0 | 9.5/4 → 0.0/0 → 0.0/0 | 0/19 → 0/0 → 0/0 |
| 7 | 58.3/58.3 → 3.0/3.0 → 2.6/2.6 | 1.166 → 1.113 → 1.524 | 55/58 (94.83%), 0 early → 2/2 (100.00%), 0 early → 3/3 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.9/3 → 46.4/0 → 46.4/0 | 10/10 → 0/0 → 0/0 |
| 8 | 49.1/49.1 → 36.7/36.7 → 5.8/5.8 | 1.790 → 1.712 → 1.551 | 229/236 (97.03%), 0 early → 3/3 (100.00%), 0 early → 1/1 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/0 → 48.5/0 → 48.6/0 | 88/90 → 0/0 → 0/0 |
| 9 | 60.0/60.0 → 3.3/3.3 → 3.3/3.3 | 1.420 → 1.444 → 1.429 | 148/152 (97.37%), 0 early → 2/2 (100.00%), 0 early → 2/2 (100.00%), 0 early | 1/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/0 → 52.3/0 → 52.4/0 | 82/83 → 0/0 → 0/0 |
| 10 | 71.6/71.1 → 7.1/7.1 → 7.0/7.0 | 0.858 → 1.558 → 1.515 | 56/56 (100.00%), 0 early → 1/1 (100.00%), 0 early → 1/1 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/0 → 94.9/0 → 95.1/0 | 27/27 → 0/0 → 0/0 |
| 11 | 63.0/60.0 → 22.3/18.4 → 5.4/5.4 | 1.468 → 1.574 → 1.436 | 671/808 (83.04%), 0 early → 124/154 (80.52%), 0 early → 48/143 (33.57%), 0 early | 4/2 inferred → 4/2 → 4/2 | 0/0/0 → 0/8/8 → 0/0/14 | 9.5/19 → 16.3/1 → 17.4/0 | 148/213 → 0/0 → 0/0 |
| 12 | 67.4/65.0 → 16.6/16.6 → 5.4/5.4 | 1.786 → 1.180 → 1.176 | 455/573 (79.41%), 0 early → 107/158 (67.72%), 0 early → 46/123 (37.40%), 0 early | 2/1 inferred → 2/1 → 1/1 | 0/0/0 → 0/6/6 → 0/0/23 | 9.5/18 → 15.6/0 → 17.4/0 | 61/158 → 0/0 → 0/0 |
| 13 | 180.0/45.0 → 180.0/9.5 → 4.9/1.5 | 1.093 → 0.106 → 1.191 | 206/320 (64.38%), 0 early → 1/1 (100.00%), 0 early → 3/6 (50.00%), 0 early | 4/2 inferred → 2/2 → 2/2 | 0/0/0 → 0/1/1 → 0/0/2 | 18.0/5 → 9.3/0 → 9.6/0 | 95/135 → 0/0 → 0/0 |
| 14 | 180.0/35.1 → —/— → —/— | 1.031 → — → — | 34/39 (87.18%), 0 early → 0/0 (—), 0 early → 0/0 (—), 0 early | 2/1 inferred → 0/0 → 0/0 | 0/0/0 → 0/0/0 → 0/0/0 | 218.9/4 → —/0 → —/0 | 20/37 → 0/0 → 0/0 |
| 15 | —/— → —/— → —/— | — → — → — | 0/0 (—), 0 early → 0/0 (—), 0 early → 0/0 (—), 0 early | 0/0 → 0/0 → 0/0 | 0/0/0 → 0/0/0 → 0/0/0 | —/0 → —/0 → —/0 | 0/0 → 0/0 → 0/0 |
| 16 | —/— → —/— → —/— | — → — → — | 0/0 (—), 0 early → 0/0 (—), 0 early → 0/0 (—), 0 early | 0/0 → 0/0 → 0/0 | 0/0/0 → 0/0/0 → 0/0/0 | —/0 → —/0 → —/0 | 0/0 → 0/0 → 0/0 |
| 17 | —/— → 2.6/2.6 → —/— | — → 0.467 → — | 0/0 (—), 0 early → 1/1 (100.00%), 0 early → 0/0 (—), 0 early | 1/1 inferred → 2/1 → 1/1 | 0/0/0 → 0/1/1 → 0/1/1 | 9.0/0 → 11.9/0 → 9.2/0 | 0/0 → 0/0 → 0/0 |

### Tiny moves, short family passes, and fed air

Tiny moves measure uninterrupted feed stretches under three tool diameters. Tangent leads join their cut stretches. Short family passes are below 25% of their region's median cutting length. The reported fed-air share sums entire feed stretches whose length is more than half below 5°. The final column gives the share of all fed length measured below 5°. The gates require zero unexcepted tiny moves and short family passes and less than 5% fed air.

| Level | Tiny moves / mm | Short family passes | Fed-air stretches / mm / share | Fed length below 5° |
| ---: | --- | --- | --- | --- |
| 0 | 55/225.43 → 0/0.00 → 0/0.00 | 5 → 1 → 1 | 47/154.83/35.32% → 0/0.00/0.00% → 0/0.00/0.00% | 35.40% → 12.42% → 12.15% |
| 1 | 38/187.93 → 0/0.00 → 0/0.00 | 5 → 0 → 0 | 32/125.12/32.84% → 0/0.00/0.00% → 0/0.00/0.00% | 32.27% → 0.10% → 12.63% |
| 2 | 45/179.21 → 0/0.00 → 0/0.00 | 7 → 1 → 0 | 38/118.97/35.12% → 0/0.00/0.00% → 0/0.00/0.00% | 33.37% → 28.24% → 13.40% |
| 3 | 714/2176.28 → 26/190.18 → 13/154.71 | 129 → 1 → 7 | 573/1381.53/25.63% → 35/2958.04/44.40% → 5/119.05/2.68% | 25.65% → 50.88% → 10.27% |
| 4 | 50/182.66 → 0/0.00 → 0/0.00 | 1 → 0 → 0 | 37/108.91/41.46% → 0/0.00/0.00% → 0/0.00/0.00% | 42.87% → 15.11% → 14.73% |
| 5 | 80/166.62 → 0/0.00 → 0/0.00 | 9 → 0 → 0 | 73/129.71/57.57% → 0/0.00/0.00% → 0/0.00/0.00% | 55.77% → 18.91% → 18.81% |
| 6 | 73/877.18 → 0/0.00 → 14/395.69 | 4 → 0 → 0 | 95/3099.05/93.89% → 25/2473.13/100.00% → 1/21.32/5.39% | 91.33% → 90.35% → 31.62% |
| 7 | 122/138.42 → 0/0.00 → 0/0.00 | 14 → 0 → 0 | 90/86.51/62.50% → 0/0.00/0.00% → 0/0.00/0.00% | 60.43% → 20.05% → 36.69% |
| 8 | 473/255.14 → 0/0.00 → 0/0.00 | 16 → 0 → 0 | 399/217.07/85.08% → 0/0.00/0.00% → 0/0.00/0.00% | 82.78% → 43.72% → 23.16% |
| 9 | 305/171.86 → 0/0.00 → 0/0.00 | 29 → 0 → 0 | 234/139.15/80.97% → 0/0.00/0.00% → 0/0.00/0.00% | 78.60% → 19.13% → 19.13% |
| 10 | 107/67.42 → 1/20.67 → 1/20.67 | 9 → 0 → 0 | 84/49.79/73.85% → 0/0.00/0.00% → 0/0.00/0.00% | 69.93% → 23.83% → 23.83% |
| 11 | 1563/3197.19 → 115 (11 recorded)/1961.08 → 34 (11 recorded)/372.38 | 170 → 26 (2 recorded) → 17 (2 recorded) | 1157/1935.50/35.69% → 8/687.61/16.00% → 13/116.07/1.00% | 36.58% → 28.56% → 7.62% |
| 12 | 1142/3027.62 → 83/1394.24 → 10/208.59 | 89 → 52 → 9 | 864/2459.39/49.20% → 33/1420.60/39.05% → 4/380.45/3.86% | 49.85% → 44.34% → 9.88% |
| 13 | 600/1104.44 → 7 (7 recorded)/55.95 → 11 (7 recorded)/76.76 | 104 → 0 → 0 | 539/1022.44/55.33% → 0/0.00/0.00% → 4/20.81/2.20% | 56.94% → 0.37% → 2.97% |
| 14 | 100/184.87 → 5/28.08 → 5/28.08 | 2 → 0 → 0 | 81/112.38/60.79% → 0/0.00/0.00% → 0/0.00/0.00% | 61.91% → 2.00% → 2.00% |
| 15 | 6/28.03 → 6/28.03 → 6/28.03 | 0 → 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 2.66% → 2.66% → 2.66% |
| 16 | 0/0.00 → 0/0.00 → 0/0.00 | 0 → 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 0.00% → 0.00% → 0.00% |
| 17 | 0/0.00 → 0/0.00 → 0/0.00 | 0 → 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 2.46% → 5.74% → 0.34% |

### Gate misses by level, run 8 → run 9

| Level | Legacy | Orderliness and tiny-motion | Independent verification |
| ---: | --- | --- | --- |
| 0 | reversals, plan time → reversals, plan time | spacing uniformity, short family passes → spacing uniformity, short family passes | — → — |
| 1 | reversals, reachable residue, pocket residue, total residue, plan time → reversals, plan time | spacing uniformity → spacing uniformity | — → — |
| 2 | reversals → reversals | neighbour parallelism, spacing uniformity, order monotonicity, short family passes → neighbour parallelism, spacing uniformity | gouge samples (1) → — |
| 3 | reversals, cycle, reachable residue, pocket residue, total residue → reversals, reachable residue, pocket residue, total residue | pattern count, spacing uniformity, inconsistent lead radius, cut heading jumps, tiny moves, short family passes, fed air → pattern count, spacing uniformity, tiny moves, short family passes | — → — |
| 4 | reversals → reversals | spacing uniformity → spacing uniformity | — → — |
| 5 | reversals → reversals | spacing uniformity → spacing uniformity | — → — |
| 6 | — → — | inconsistent lead radius, fed air → tiny moves, fed air | — → — |
| 7 | reversals, lateral p95 → reversals, lateral p95 | spacing uniformity → spacing uniformity | — → — |
| 8 | reversals, lateral p95 → reversals, lateral p95 | neighbour parallelism, spacing uniformity → spacing uniformity | — → — |
| 9 | reversals, lateral p95 → reversals, lateral p95 | spacing uniformity → spacing uniformity | — → — |
| 10 | reversals, lateral p95 → reversals, lateral p95 | spacing uniformity, tiny moves → spacing uniformity, tiny moves | — → — |
| 11 | reachable residue, pocket residue, total residue, plan time, Mold lifts → cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, cut heading jumps, tiny moves, short family passes, fed air → spacing uniformity, order monotonicity, tiny moves, short family passes | — → — |
| 12 | reachable residue, total residue, plan time, Mold lifts → cycle, reachable residue, total residue, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, tiny moves, short family passes, fed air → spacing uniformity, order monotonicity, tiny moves, short family passes | — → — |
| 13 | reachable residue, pocket residue → reachable residue, pocket residue, total residue, lateral p95 | neighbour parallelism, inconsistent lead radius → spacing uniformity, order monotonicity, tiny moves | — → — |
| 14 | reachable residue, pocket residue, total residue, lateral p95 → reachable residue, pocket residue, total residue, lateral p95 | tiny moves → tiny moves | — → — |
| 15 | cycle, lateral p95 → cycle, lateral p95 | tiny moves → tiny moves | — → — |
| 16 | lateral p95, plan time → lateral p95, plan time | — → — | — → — |
| 17 | cycle → cycle | pattern count, spacing uniformity, inconsistent lead radius → inconsistent lead radius | — → — |

### Largest fed-air and shortest feed offenders

Up to five entries per planner and diagnostic. Coordinates are in chart millimetres. Chord numbers index the destination point in the original path.

| Level | Planner | Diagnostic | Length mm | Chart coordinates | Chords | Recorded reason |
| ---: | --- | --- | --- | --- | --- | --- |
| 13 | Kernel | Tiny move | 0.0012 | (118.34, 7.68) | 1580–1580 | — |
| 15 | Kernel | Tiny move | 0.0035 | (94.00, 20.00) | 46–46 | — |
| 15 | Kernel | Tiny move | 0.0035 | (80.00, 20.00) | 48–48 | — |
| 15 | Kernel | Tiny move | 0.0035 | (80.00, 20.00) | 44–44 | — |
| 13 | Kernel | Tiny move | 0.0043 | (8.04, -4.34) | 1442–1442 | — |
| 8 | Kernel | Short family pass | 0.0079 | (81.99, 54.78) | 595–595 | — |
| 8 | Kernel | Short family pass | 0.0084 | (83.03, 54.58) | 559–559 | — |
| 10 | Kernel | Short family pass | 0.0085 | (81.70, 53.12) | 754–754 | — |
| 8 | Kernel | Short family pass | 0.0087 | (79.28, 51.46) | 738–738 | — |
| 7 | Kernel | Short family pass | 0.0090 | (82.66, 55.36) | 515–515 | — |
| 6 | Kernel | Fed-air stretch | 511.14 | (117.79, -0.65) | 4–319 | — |
| 12 | Kernel | Fed-air stretch | 413.96 | (64.18, 88.71) | 4–195 | — |
| 6 | Kernel | Fed-air stretch | 124.12 | (1.04, 53.93) | 587–658 | — |
| 6 | Kernel | Fed-air stretch | 120.25 | (3.64, 49.74) | 815–885 | — |
| 6 | Kernel | Fed-air stretch | 115.40 | (3.15, 56.32) | 673–739 | — |
| 15 | Spike | Tiny move | 0.0035 | (94.00, 20.00) | 43–43 | — |
| 15 | Spike | Tiny move | 0.0035 | (80.00, 20.00) | 45–45 | — |
| 15 | Spike | Tiny move | 0.0035 | (80.00, 20.00) | 41–41 | — |
| 14 | Spike | Tiny move | 0.0143 | (94.01, 20.00) | 40–40 | — |
| 14 | Spike | Tiny move | 0.0143 | (79.99, 20.00) | 38–38 | — |
| 11 | Spike | Short family pass | 0.21 | (94.00, 19.77) | 118–118 | The slotted racetrack is narrower than one stepover and its end stock requires a separate short climb advance. |
| 11 | Spike | Short family pass | 0.21 | (80.00, 20.23) | 129–129 | The slotted racetrack is narrower than one stepover and its end stock requires a separate short climb advance. |
| 12 | Spike | Short family pass | 0.37 | (42.18, 81.96) | 12893–12893 | — |
| 12 | Spike | Short family pass | 0.37 | (48.47, 82.07) | 23574–23574 | — |
| 3 | Spike | Short family pass | 0.75 | (4.49, 83.89) | 2667–2668 | — |
| 12 | Spike | Fed-air stretch | 180.37 | (5.68, 40.86) | 28528–29016 | — |
| 12 | Spike | Fed-air stretch | 175.58 | (5.37, 40.05) | 28022–28498 | — |
| 3 | Spike | Fed-air stretch | 89.05 | (-5.98, 40.65) | 532–769 | — |
| 6 | Spike | Fed-air stretch | 21.32 | (33.85, 40.83) | 1113–1169 | — |
| 11 | Spike | Fed-air stretch | 17.44 | (116.39, 88.67) | 33684–33730 | — |

### Planner work, run 8 → run 9

Stage times are wall-clock measurements. Counters describe deterministic work.

| Level | Traces | Candidate trials | Chord checks | Fields ms | Tracing ms | Checks ms | Links ms |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 5 → 4 | 49 → 56 | 3419 → 4064 | 2.75 → 4.14 | 0.12 → 0.08 | 36.69 → 41.33 | 0.00 → 0.00 |
| 1 | 5 → 3 | 75 → 55 | 3148 → 4073 | 2.42 → 4.01 | 0.10 → 0.05 | 32.17 → 41.58 | 0.00 → 0.00 |
| 2 | 5 → 3 | 49 → 29 | 3516 → 2236 | 2.19 → 3.70 | 0.09 → 0.10 | 34.34 → 21.83 | 0.00 → 0.00 |
| 3 | 59 → 80 | 2891 → 343 | 20480 → 13937 | 31.21 → 50.70 | 1.01 → 28.68 | 164.68 → 136.22 | 0.01 → 15.87 |
| 4 | 5 → 3 | 35 → 40 | 1979 → 2476 | 1.52 → 2.83 | 0.09 → 0.04 | 22.29 → 25.86 | 0.00 → 0.00 |
| 5 | 5 → 2 | 28 → 32 | 1679 → 2349 | 1.14 → 2.46 | 0.07 → 0.11 | 18.24 → 23.89 | 0.00 → 0.00 |
| 6 | 0 → 26 | 16 → 14 | 3174 → 1057 | 7.92 → 16.29 | 0.05 → 10.08 | 21.52 → 9.05 | 0.01 → 1.49 |
| 7 | 5 → 2 | 28 → 41 | 1502 → 2929 | 1.07 → 1.85 | 0.07 → 0.06 | 16.00 → 26.92 | 0.00 → 0.00 |
| 8 | 5 → 2 | 28 → 24 | 1221 → 1377 | 1.05 → 1.85 | 0.07 → 0.15 | 13.82 → 14.44 | 0.00 → 0.00 |
| 9 | 5 → 2 | 28 → 31 | 600 → 967 | 0.91 → 1.63 | 0.07 → 0.08 | 7.15 → 9.29 | 0.00 → 0.00 |
| 10 | 5 → 2 | 21 → 24 | 433 → 797 | 0.65 → 1.23 | 0.04 → 0.16 | 4.20 → 6.39 | 0.00 → 0.00 |
| 11 | 240 → 180 | 73924 → 1375 | 3021155 → 94767 | 59.61 → 154.47 | 327.20 → 99.95 | 24691.66 → 789.09 | 612.27 → 108.94 |
| 12 | 147 → 142 | 48949 → 486 | 3665300 → 79377 | 47.60 → 127.15 | 177.41 → 65.20 | 24654.74 → 621.24 | 251.44 → 89.19 |
| 13 | 5 → 5 | 318 → 232 | 2204 → 3822 | 7.48 → 32.33 | 0.14 → 0.93 | 20.46 → 30.10 | 0.00 → 0.01 |
| 14 | 5 → 2 | 1 → 0 | 1 → 0 | 0.44 → 0.43 | 0.07 → 0.01 | 0.00 → 0.00 | 0.00 → 0.00 |
| 15 | 5 → 2 | 0 → 0 | 0 → 0 | 0.30 → 0.33 | 0.06 → 0.01 | 0.00 → 0.00 | 0.00 → 0.00 |
| 16 | 0 → 0 | 0 → 0 | 0 → 0 | 5.08 → 4.74 | 0.00 → 0.00 | 0.00 → 0.00 | 0.00 → 0.00 |
| 17 | 0 → 3 | 2 → 5 | 1741 → 4556 | 8.92 → 20.50 | 0.09 → 1.01 | 22.65 → 39.60 | 0.00 → 0.00 |

### Reachable stock and terminal checks

- L0 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L1 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L2 leaves 1 reachable planner patches. The largest is 0.01 mm² near (80.86, 40.64). the checked passes did not sweep this reachable stock.
- L2 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L3 leaves 11 reachable planner patches. The largest is 102.45 mm² near (86.95, 26.11). the checked passes did not sweep this reachable stock.
- L3 recorded 1 × wall distance blocked. no clear tangent start on distance front.
- L3 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L3 recorded 1 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L3 recorded 1 × wall distance residue fallback. a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder.
- L4 leaves 5 reachable planner patches. The largest is 0.01 mm² near (91.27, 47.02). the checked passes did not sweep this reachable stock.
- L4 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L5 leaves 1 reachable planner patches. The largest is 0.01 mm² near (89.86, 58.17). the checked passes did not sweep this reachable stock.
- L5 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L7 leaves 1 reachable planner patches. The largest is 0.01 mm² near (76.64, 59.77). the checked passes did not sweep this reachable stock.
- L7 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L8 leaves 2 reachable planner patches. The largest is 0.01 mm² near (87.52, 45.14). the checked passes did not sweep this reachable stock.
- L8 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L9 leaves 3 reachable planner patches. The largest is 0.01 mm² near (88.27, 47.02). the checked passes did not sweep this reachable stock.
- L9 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L10 leaves 6 reachable planner patches. The largest is 0.01 mm² near (86.67, 46.55). the checked passes did not sweep this reachable stock.
- L10 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L11 leaves 40 reachable planner patches. The largest is 367.35 mm² near (50.39, 43.83). candidate crosses a committed cut outside a swept-clear link.
- L11 recorded 4 × wall distance blocked. no clear tangent start on distance front.
- L11 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L11 recorded 1 × wall distance entry fallback. the wall-distance pocket left a resolved patch after its reused entry.
- L11 recorded 162 × wall distance fillet. concave wall-distance kink rounded at 0.55 tool radii; remaining stock goes to the next rung.
- L11 recorded 1 × wall distance residue fallback. a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder.
- L12 leaves 2 reachable planner patches. The largest is 92.68 mm² near (51.42, 49.92). the checked passes did not sweep this reachable stock.
- L12 recorded 3 × corner arc blocked. no corner fillet passed the centre, entry, and load checks.
- L12 recorded 152 × wall distance fillet. concave wall-distance kink rounded at 0.55 tool radii; remaining stock goes to the next rung.
- L12 recorded 1 × wall distance residue fallback. a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder.
- L13 leaves 10 reachable planner patches. The largest is 10.30 mm² near (56.95, 1.64). the checked passes did not sweep this reachable stock.
- L13 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L14 leaves 35 reachable planner patches. The largest is 1.50 mm² near (87.05, 26.02). the checked passes did not sweep this reachable stock.
- L14 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L15 leaves 19 reachable planner patches. The largest is 0.03 mm² near (79.45, 14.02). the checked passes did not sweep this reachable stock.
- L15 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L17 recorded 1 × wall distance exterior fallback. the analytic finishing pass covered the fragmented thin exterior fronts.

