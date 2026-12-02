# S5 run 7 comparison

Level tables show today's kernel → the run 7 spike in the same dumped sections. Reachable residue and load are from independent replay. Timings compare the isolated level plans. Kernel total planning time measures the shared full operation and spike total sums separate levels. An em dash marks an unavailable observation or an empty gate-miss list.

## Bracket

Estimated cycle 827.98 → 257.79 s. Lateral aim 45.57°.
The kernel used release with 1 thread. The spike used release with 1 thread.
Legacy gates passed on every level. Orderliness and tiny-motion gates missed on L2. Independent verification passed on every level.
Spike family occurrences across the level regions are corner peel (3), offset ring (7).

Machinist views [L0](bracket/machinist-level-0.png) · [L1](bracket/machinist-level-1.png) · [L2](bracket/machinist-level-2.png) · [L3](bracket/machinist-level-3.png) · [L4](bracket/machinist-level-4.png) · [L5](bracket/machinist-level-5.png) · [L6](bracket/machinist-level-6.png).

[L3 before and after](bracket/bracket-level-3-before-after.png), [L4 before and after](bracket/bracket-level-4-before-after.png), [Full metrics](bracket/metrics.json).

### Legacy gates

Each level requires zero reversals, at least 50% fewer legacy short passes, at least 20% lower estimated cycle time, no higher residue or planning time, lateral engagement p95 within 5° of aim, and a passing independent replay. Timing uses release builds with one thread.

| Level | Reversals | Short passes | Cycle s | Reachable / enclosed / total residue mm² | Lateral p95 ° | Plan ms | Lifts | Finishing |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 10 → 0 | 455 → 6 | 128.77 → 62.37 | 17.26/0.00/539.29 → 12.14/0.00/528.72 | 45.0 → 45.5 | 417.75 → 194.81 | 107 → 4 | 0.00% → 0.07% |
| 1 | 13 → 0 | 468 → 6 | 146.58 → 61.83 | 14.96/0.00/332.97 → 12.14/0.00/324.70 | 45.0 → 45.5 | 467.56 → 183.02 | 87 → 4 | 0.00% → 0.07% |
| 2 | 6 → 0 | 322 → 6 | 140.00 → 34.86 | 13.97/0.00/326.14 → 12.14/0.00/324.31 | 44.0 → 45.5 | 535.37 → 100.71 | 62 → 1 | 0.00% → 0.14% |
| 3 | 12 → 0 | 357 → 0 | 116.58 → 30.23 | 0.00/0.00/11.49 → 0.00/0.00/0.30 | 45.0 → 44.5 | 446.82 → 95.21 | 58 → 4 | 0.00% → 0.00% |
| 4 | 8 → 0 | 397 → 0 | 135.28 → 30.77 | 0.00/0.00/10.87 → 0.00/0.00/0.30 | 44.5 → 44.5 | 548.94 → 92.84 | 56 → 4 | 0.00% → 0.00% |
| 5 | 3 → 0 | 213 → 0 | 103.12 → 15.60 | 0.00/0.00/2.01 → 0.00/0.00/0.00 | 44.5 → 43.5 | 515.89 → 43.45 | 39 → 1 | 0.00% → 0.00% |
| 6 | 5 → 0 | 205 → 0 | 57.66 → 22.13 | 0.00/0.00/18.91 → 0.00/0.00/0.62 | 43.5 → 41.5 | 329.74 → 106.86 | 15 → 0 | 0.00% → 0.00% |
| **Total** | 57 → 0 | 2417 → 18 | 827.98 → 257.79 | 46.20/0.00/1241.68 → 36.41/0.00/1178.96 | 44.5 → 45.5 | 3277.25 → 816.91 | 424 → 18 | 0.00% → 0.05% |

### Orderliness

Directed headings use the full circle. Axial headings fold into 180°. The spacing column is the worst regional coefficient of variation. Per-region values and comparison sample counts are in the full metrics. Adjacent pairs use a 1.5-stepover radius. Pattern counts sum distinct families within each region. Lead columns show the non-tangent, inconsistent-radius, and inspected totals. A heading jump above 15° fails lead tangency. Smoothness shows p99 heading change per mm followed by the count of cutting jumps over 30°. The gates allow directed p95 up to 10° and spacing CV up to 0.15. They require at least 90% adjacent pairs, one unexcepted family per region, zero run-6-style loaded cut crossings, and zero unexcepted early switches, lead violations, or cutting jumps. The supplemental geometric crossing count checks every cut-tagged chord across different passes, including chords in air.

| Level | Neighbour p95 directed/axial ° | Worst spacing CV | Adjacent pairs, early switches | Patterns/regions | Non-tangent/radius/total leads | Smoothness °/mm, jumps | Cut crossings loaded/geometric |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 60.0/59.1 → 2.9/2.9 | 1.886 → 0.142 | 390/487 (80.08%), 0 early → 23/23 (100.00%), 0 early | 2/1 inferred → 2/1 | 0/0/0 → 0/0/54 | 9.5/12 → 9.6/0 | 156/214 → 0/0 |
| 1 | 50.6/50.1 → 2.9/2.9 | 1.905 → 0.142 | 404/501 (80.64%), 0 early → 23/23 (100.00%), 0 early | 2/1 inferred → 2/1 | 0/0/0 → 0/0/54 | 9.5/14 → 9.6/0 | 152/204 → 0/0 |
| 2 | 67.5/67.1 → 2.0/2.0 | 1.833 → 0.694 | 258/359 (71.87%), 17 early → 16/16 (100.00%), 0 early | 4/2 inferred → 2/2 | 0/0/0 → 0/0/36 | 9.5/8 → 15.2/0 | 40/87 → 0/0 |
| 3 | 45.0/45.0 → 3.5/3.5 | 1.146 → 0.027 | 267/378 (70.63%), 0 early → 6/6 (100.00%), 0 early | 2/1 inferred → 1/1 | 0/0/0 → 0/0/20 | 9.5/8 → 9.6/0 | 121/144 → 0/0 |
| 4 | 71.6/66.7 → 3.5/3.5 | 1.411 → 0.027 | 307/421 (72.92%), 0 early → 6/6 (100.00%), 0 early | 2/1 inferred → 1/1 | 0/0/0 → 0/0/20 | 9.5/9 → 9.6/0 | 142/167 → 0/0 |
| 5 | 61.3/61.3 → 1.3/1.3 | 1.092 → 0.002 | 129/230 (56.09%), 0 early → 5/5 (100.00%), 0 early | 2/1 inferred → 1/1 | 0/0/0 → 0/0/12 | 9.5/4 → 9.6/0 | 34/57 → 0/0 |
| 6 | 15.0/15.0 → 3.2/3.2 | 1.211 → 0.134 | 162/216 (75.00%), 0 early → 2/2 (100.00%), 0 early | 2/1 inferred → 1/1 | 0/0/0 → 0/0/10 | 13.2/4 → 9.6/0 | 44/45 → 0/0 |

### Tiny moves, short family passes, and fed air

Tiny moves measure uninterrupted feed stretches under three tool diameters. Tangent leads join their cut stretches. Short family passes are below 25% of their region's median cutting length. The reported fed-air share sums entire feed stretches whose length is more than half below 5°. The final column gives the share of all fed length measured below 5°. The gates require zero unexcepted tiny moves and short family passes and less than 5% fed air.

| Level | Tiny moves / mm | Short family passes | Fed-air stretches / mm / share | Fed length below 5° |
| ---: | --- | --- | --- | --- |
| 0 | 889/1294.77 → 9 (9 recorded)/118.28 | 134 → 6 (6 recorded) | 721/825.57/24.97% → 3/31.45/1.40% | 25.36% → 10.81% |
| 1 | 940/1569.93 → 9 (9 recorded)/118.28 | 136 → 6 (6 recorded) | 770/1120.92/30.99% → 3/31.45/1.40% | 31.34% → 10.82% |
| 2 | 701/1959.47 → 6 (6 recorded)/54.72 | 84 → 0 | 583/2495.87/67.81% → 5/45.81/3.75% | 63.25% → 15.37% |
| 3 | 696/1604.00 → 3 (3 recorded)/54.74 | 37 → 0 | 582/1316.55/49.10% → 0/0.00/0.00% | 49.85% → 7.41% |
| 4 | 803/2066.34 → 3 (3 recorded)/54.74 | 62 → 0 | 687/1660.64/53.53% → 0/0.00/0.00% | 54.28% → 7.40% |
| 5 | 430/1604.07 → 0/0.00 | 30 → 0 | 376/1864.50/74.74% → 0/0.00/0.00% | 75.35% → 12.16% |
| 6 | 413/869.82 → 4 (4 recorded)/66.61 | 26 → 1 (1 recorded) | 339/637.08/43.24% → 0/0.00/0.00% | 44.59% → 3.05% |

### Gate misses by level

| Level | Legacy | Orderliness and tiny-motion | Independent verification |
| ---: | --- | --- | --- |
| 0 | — | — | — |
| 1 | — | — | — |
| 2 | — | spacing uniformity | — |
| 3 | — | — | — |
| 4 | — | — | — |
| 5 | — | — | — |
| 6 | — | — | — |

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
| 2 | Spike | Tiny move | 7.52 | (-1.59, 42.02) | 3275–3293 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Spike | Tiny move | 7.78 | (-1.36, 42.02) | 3295–3313 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Spike | Tiny move | 8.91 | (-3.37, 42.02) | 3167–3191 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Spike | Tiny move | 9.97 | (-1.82, 42.02) | 3249–3273 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Spike | Tiny move | 10.02 | (-2.76, 42.02) | 3193–3219 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 0 | Spike | Short family pass | 7.45 | (-3.77, 38.92) | 6006–6022 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 1 | Spike | Short family pass | 7.45 | (-3.77, 38.92) | 6006–6022 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 0 | Spike | Short family pass | 7.46 | (-4.32, 37.83) | 5943–5961 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 1 | Spike | Short family pass | 7.46 | (-4.32, 37.83) | 5943–5961 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 0 | Spike | Short family pass | 7.54 | (-4.21, 38.20) | 5975–5992 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 1 | Spike | Fed-air stretch | 10.84 | (-1.82, 42.02) | 6001–6027 | — |
| 0 | Spike | Fed-air stretch | 10.84 | (-1.82, 42.02) | 6001–6027 | — |
| 2 | Spike | Fed-air stretch | 10.52 | (-2.16, 42.02) | 3221–3247 | — |
| 0 | Spike | Fed-air stretch | 10.42 | (-1.36, 42.02) | 6055–6079 | — |
| 1 | Spike | Fed-air stretch | 10.42 | (-1.36, 42.02) | 6055–6079 | — |

### Increases against run 6

Raw per-level planning times include execution variability.

| Level | Run 6 → run 7 increases |
| ---: | --- |
| 0 | short passes 0.00 → 6.00, lifts 3.00 → 4.00 |
| 1 | short passes 0.00 → 6.00, lifts 3.00 → 4.00 |
| 2 | short passes 0.00 → 6.00 |
| 3 | total mm² 0.28 → 0.30, lifts 1.00 → 4.00 |
| 4 | total mm² 0.27 → 0.30, lifts 1.00 → 4.00 |
| 5 | lifts 0.00 → 1.00, plan ms 30.29 → 43.45 |
| 6 | total mm² 0.54 → 0.62, p95 error 2.07° → 4.07° |

### Reachable stock and terminal checks

- L0 leaves 3 reachable planner patches. The largest is 12.14 mm² near (4.64, 41.95). the checked passes did not sweep this reachable stock.
- L1 leaves 3 reachable planner patches. The largest is 12.14 mm² near (4.64, 41.95). the checked passes did not sweep this reachable stock.
- L2 leaves 1 reachable planner patches. The largest is 12.14 mm² near (4.64, 41.95). the checked passes did not sweep this reachable stock.
- L3 leaves 2 reachable planner patches. The largest is 0.01 mm² near (4.55, 80.30). the checked passes did not sweep this reachable stock.
- L4 leaves 2 reachable planner patches. The largest is 0.01 mm² near (4.55, 80.30). the checked passes did not sweep this reachable stock.
- L6 leaves 4 reachable planner patches. The largest is 0.01 mm² near (119.67, 80.11). the checked passes did not sweep this reachable stock.

## Manifold

Estimated cycle 1287.69 → 1009.76 s. Lateral aim 45.57°.
The kernel used release with 1 thread. The spike used release with 1 thread.
Legacy gates missed on L0, L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11. Orderliness and tiny-motion gates missed on L0, L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11. Independent verification passed on every level.
Spike family occurrences across the level regions are corner peel (13), offset ring (10), one way offset (6), spiral→offset (11), wall offset (12).

Machinist views [L0](manifold/machinist-level-0.png) · [L1](manifold/machinist-level-1.png) · [L2](manifold/machinist-level-2.png) · [L3](manifold/machinist-level-3.png) · [L4](manifold/machinist-level-4.png) · [L5](manifold/machinist-level-5.png) · [L6](manifold/machinist-level-6.png) · [L7](manifold/machinist-level-7.png) · [L8](manifold/machinist-level-8.png) · [L9](manifold/machinist-level-9.png) · [L10](manifold/machinist-level-10.png) · [L11](manifold/machinist-level-11.png).

[L6 before and after](manifold/manifold-level-6-before-after.png), [L7 before and after](manifold/manifold-level-7-before-after.png), [L5 before and after](manifold/manifold-level-5-before-after.png), [Full metrics](manifold/metrics.json).

### Legacy gates

Each level requires zero reversals, at least 50% fewer legacy short passes, at least 20% lower estimated cycle time, no higher residue or planning time, lateral engagement p95 within 5° of aim, and a passing independent replay. Timing uses release builds with one thread.

| Level | Reversals | Short passes | Cycle s | Reachable / enclosed / total residue mm² | Lateral p95 ° | Plan ms | Lifts | Finishing |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 49 → 6 | 865 → 30 | 191.36 → 149.94 | 40.29/36.36/118.21 → 72.33/61.54/151.95 | 43.5 → 43.5 | 507.95 → 16429.91 | 91 → 81 | 0.00% → 0.00% |
| 1 | 20 → 1 | 428 → 6 | 127.74 → 43.30 | 2.55/0.00/18.41 → 5.46/0.00/20.46 | 44.5 → 41.0 | 615.22 → 76.59 | 52 → 11 | 0.00% → 0.00% |
| 2 | 112 → 101 | 950 → 116 | 188.64 → 124.31 | 184.54/184.54/265.27 → 264.66/264.66/335.72 | 43.5 → 43.5 | 613.84 → 2005.20 | 58 → 130 | 0.00% → 0.00% |
| 3 | 116 → 107 | 888 → 130 | 194.09 → 151.71 | 190.70/190.70/271.49 → 226.20/226.20/297.25 | 43.5 → 43.5 | 624.42 → 2088.47 | 46 → 143 | 0.00% → 0.00% |
| 4 | 13 → 0 | 39 → 6 | 14.81 → 13.64 | 22.93/22.93/49.27 → 30.39/30.39/56.51 | 38.0 → 30.5 | 94.61 → 19.68 | 0 → 8 | 0.00% → 0.00% |
| 5 | 105 → 101 | 869 → 112 | 192.60 → 149.12 | 154.79/154.79/209.24 → 216.76/216.76/261.44 | 43.5 → 43.5 | 568.48 → 1845.31 | 44 → 123 | 0.00% → 0.00% |
| 6 | 91 → 99 | 887 → 123 | 190.53 → 175.83 | 188.29/188.29/242.89 → 190.03/190.03/234.71 | 43.5 → 43.5 | 552.07 → 1978.29 | 32 → 134 | 0.00% → 0.00% |
| 7 | 83 → 97 | 733 → 117 | 150.98 → 166.53 | 170.37/170.37/211.15 → 217.41/217.41/262.10 | 40.5 → 40.5 | 632.80 → 1861.81 | 17 → 126 | 0.00% → 0.00% |
| 8 | 0 → 0 | 0 → 0 | 9.75 → 8.64 | 0.00/0.00/15.96 → 0.00/0.00/0.04 | 43.5 → 43.5 | 29.33 → 28.77 | 0 → 0 | 0.00% → 0.00% |
| 9 | 0 → 0 | 0 → 0 | 8.68 → 8.75 | 0.00/0.00/15.96 → 0.00/0.00/0.04 | 43.5 → 43.5 | 28.66 → 30.19 | 0 → 0 | 0.00% → 0.00% |
| 10 | 0 → 0 | 0 → 0 | 8.79 → 8.85 | 0.00/0.00/15.96 → 0.00/0.00/0.04 | 43.5 → 43.5 | 31.08 → 29.08 | 0 → 0 | 0.00% → 0.00% |
| 11 | 0 → 0 | 0 → 0 | 9.73 → 9.13 | 0.00/0.00/15.96 → 0.00/0.00/0.04 | 43.5 → 43.5 | 31.12 → 29.70 | 0 → 0 | 0.00% → 0.00% |
| **Total** | 589 → 512 | 5659 → 640 | 1287.69 → 1009.76 | 954.45/947.97/1449.78 → 1223.23/1206.98/1620.30 | 43.5 → 43.5 | 4372.34 → 26423.00 | 340 → 756 | 0.00% → 0.00% |

### Orderliness

Directed headings use the full circle. Axial headings fold into 180°. The spacing column is the worst regional coefficient of variation. Per-region values and comparison sample counts are in the full metrics. Adjacent pairs use a 1.5-stepover radius. Pattern counts sum distinct families within each region. Lead columns show the non-tangent, inconsistent-radius, and inspected totals. A heading jump above 15° fails lead tangency. Smoothness shows p99 heading change per mm followed by the count of cutting jumps over 30°. The gates allow directed p95 up to 10° and spacing CV up to 0.15. They require at least 90% adjacent pairs, one unexcepted family per region, zero run-6-style loaded cut crossings, and zero unexcepted early switches, lead violations, or cutting jumps. The supplemental geometric crossing count checks every cut-tagged chord across different passes, including chords in air.

| Level | Neighbour p95 directed/axial ° | Worst spacing CV | Adjacent pairs, early switches | Patterns/regions | Non-tangent/radius/total leads | Smoothness °/mm, jumps | Cut crossings loaded/geometric |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 58.4/53.8 → 11.4/10.3 | 1.220 → 2.759 | 743/907 (81.92%), 0 early → 75/100 (75.00%), 0 early | 7/3 inferred → 6/3 | 0/0/0 → 0/0/0 | 19.1/27 → 31.5/1 | 260/351 → 0/0 |
| 1 | 60.0/60.0 → 9.8/9.8 | 1.404 → 3.070 | 340/448 (75.89%), 11 early → 15/18 (83.33%), 0 early | 7/3 inferred → 3/2 | 0/0/0 → 0/0/0 | 19.1/8 → 15.5/0 | 80/127 → 0/0 |
| 2 | 61.2/59.9 → 22.6/18.2 | 1.450 → 2.714 | 859/979 (87.74%), 0 early → 131/159 (82.39%), 0 early | 11/4 inferred → 8/4 | 0/0/0 → 0/1/1 | 19.1/53 → 52.9/3 | 478/568 → 0/0 |
| 3 | 59.1/56.9 → 23.3/18.3 | 1.450 → 2.568 | 801/913 (87.73%), 0 early → 139/172 (80.81%), 0 early | 11/4 inferred → 9/4 | 0/0/0 → 0/1/1 | 19.1/63 → 53.9/9 | 535/584 → 0/0 |
| 4 | 180.0/82.9 → 180.0/9.1 | 1.219 → 1.960 | 29/40 (72.50%), 0 early → 6/7 (85.71%), 0 early | 2/1 inferred → 2/1 | 0/0/0 → 0/0/0 | 19.1/0 → 5.4/0 | 17/18 → 0/0 |
| 5 | 52.3/50.9 → 18.2/18.2 | 1.542 → 2.562 | 791/893 (88.58%), 0 early → 127/154 (82.47%), 0 early | 8/3 inferred → 7/3 | 0/0/0 → 0/1/1 | 19.1/44 → 53.9/11 | 458/533 → 0/0 |
| 6 | 52.5/52.1 → 17.8/17.8 | 1.450 → 2.601 | 796/906 (87.86%), 0 early → 127/166 (76.51%), 0 early | 8/3 inferred → 7/3 | 0/0/0 → 0/1/1 | 19.1/41 → 55.4/14 | 366/408 → 0/0 |
| 7 | 58.3/58.2 → 19.3/19.3 | 1.338 → 2.752 | 696/749 (92.92%), 0 early → 131/160 (81.88%), 0 early | 6/2 inferred → 6/2 | 0/0/0 → 0/0/0 | 19.1/34 → 55.4/6 | 469/514 → 0/0 |
| 8 | —/— → —/— | — → — | 0/0 (—), 0 early → 0/0 (—), 0 early | 1/1 inferred → 1/1 | 0/0/0 → 0/1/1 | 9.0/0 → 9.2/0 | 0/0 → 0/0 |
| 9 | —/— → —/— | — → — | 0/0 (—), 0 early → 0/0 (—), 0 early | 1/1 inferred → 1/1 | 0/0/0 → 0/1/1 | 9.0/0 → 9.2/0 | 0/0 → 0/0 |
| 10 | —/— → —/— | — → — | 0/0 (—), 0 early → 0/0 (—), 0 early | 1/1 inferred → 1/1 | 0/0/0 → 0/1/1 | 9.0/0 → 9.2/0 | 0/0 → 0/0 |
| 11 | —/— → —/— | — → — | 0/0 (—), 0 early → 0/0 (—), 0 early | 1/1 inferred → 1/1 | 0/0/0 → 0/1/1 | 9.0/0 → 9.2/0 | 0/0 → 0/0 |

### Tiny moves, short family passes, and fed air

Tiny moves measure uninterrupted feed stretches under three tool diameters. Tangent leads join their cut stretches. Short family passes are below 25% of their region's median cutting length. The reported fed-air share sums entire feed stretches whose length is more than half below 5°. The final column gives the share of all fed length measured below 5°. The gates require zero unexcepted tiny moves and short family passes and less than 5% fed air.

| Level | Tiny moves / mm | Short family passes | Fed-air stretches / mm / share | Fed length below 5° |
| ---: | --- | --- | --- | --- |
| 0 | 1783/3920.11 → 67 (13 recorded)/983.13 | 238 → 17 | 1373/2626.65/45.38% → 6/41.79/1.01% | 45.78% → 9.78% |
| 1 | 864/1796.72 → 5/78.37 | 90 → 1 | 756/3150.82/83.90% → 4/46.63/3.36% | 80.44% → 25.39% |
| 2 | 2008/4774.93 → 135 (21 recorded)/1102.86 | 145 → 8 (8 recorded) | 1412/2952.58/55.13% → 5/7.04/0.30% | 54.71% → 9.67% |
| 3 | 1898/4856.10 → 154 (23 recorded)/1158.64 | 125 → 10 (10 recorded) | 1356/3058.12/56.25% → 11/16.90/0.69% | 55.51% → 10.24% |
| 4 | 87/291.12 → 13 (13 recorded)/68.72 | 14 → 0 | 70/221.33/76.03% → 4/3.85/5.60% | 73.17% → 8.91% |
| 5 | 1845/4613.44 → 132 (6 recorded)/1063.30 | 111 → 6 (6 recorded) | 1283/2819.08/54.27% → 7/16.30/0.70% | 54.16% → 9.98% |
| 6 | 1888/4558.21 → 148 (6 recorded)/1112.35 | 109 → 6 (6 recorded) | 1308/2844.91/55.36% → 6/13.81/0.58% | 55.14% → 10.56% |
| 7 | 1578/4081.39 → 134 (12 recorded)/1088.31 | 84 → 13 (12 recorded) | 1042/2434.93/57.29% → 5/43.48/2.20% | 57.25% → 13.43% |
| 8 | 0/0.00 → 0/0.00 | 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% | 2.72% → 0.78% |
| 9 | 0/0.00 → 0/0.00 | 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% | 2.72% → 0.78% |
| 10 | 0/0.00 → 0/0.00 | 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% | 2.72% → 0.78% |
| 11 | 0/0.00 → 0/0.00 | 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% | 2.72% → 0.78% |

### Gate misses by level

| Level | Legacy | Orderliness and tiny-motion | Independent verification |
| ---: | --- | --- | --- |
| 0 | reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | — |
| 1 | reversals, reachable residue, total residue | pattern count, spacing uniformity, order monotonicity, tiny moves, short family passes | — |
| 2 | reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, cut heading jumps, tiny moves | — |
| 3 | reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, cut heading jumps, tiny moves | — |
| 4 | cycle, reachable residue, pocket residue, total residue, lateral p95 | neighbour parallelism, spacing uniformity, order monotonicity, fed air | — |
| 5 | reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, cut heading jumps, tiny moves | — |
| 6 | reversals, cycle, reachable residue, pocket residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, cut heading jumps, tiny moves | — |
| 7 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | — |
| 8 | cycle | inconsistent lead radius | — |
| 9 | cycle, plan time | inconsistent lead radius | — |
| 10 | cycle | inconsistent lead radius | — |
| 11 | cycle | inconsistent lead radius | — |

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
| 3 | Spike | Tiny move | 0.0200 | (84.45, 37.00) | 5849–5849 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 4 | Spike | Tiny move | 0.0200 | (84.45, 37.00) | 41–41 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 0 | Spike | Tiny move | 0.0212 | (84.45, 37.00) | 5224–5224 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 2 | Spike | Tiny move | 0.0221 | (84.45, 37.00) | 5230–5230 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 6 | Spike | Tiny move | 0.0967 | (50.18, 48.82) | 6465–6465 | — |
| 7 | Spike | Short family pass | 0.27 | (51.80, 49.63) | 6566–6566 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 2 | Spike | Short family pass | 0.27 | (31.15, 48.95) | 2319–2319 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 6 | Spike | Short family pass | 0.27 | (32.61, 49.29) | 3056–3056 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 2 | Spike | Short family pass | 0.27 | (31.26, 49.19) | 2327–2327 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 3 | Spike | Short family pass | 0.27 | (50.43, 50.00) | 5795–5795 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 0 | Spike | Fed-air stretch | 31.20 | (20.48, 48.94) | 5050–5064 | — |
| 7 | Spike | Fed-air stretch | 26.57 | (30.92, 27.26) | 3000–3031 | — |
| 1 | Spike | Fed-air stretch | 23.56 | (3.36, 74.19) | 2900–2963 | — |
| 1 | Spike | Fed-air stretch | 18.86 | (31.39, 37.42) | 321–366 | — |
| 7 | Spike | Fed-air stretch | 7.28 | (27.57, 27.22) | 2824–2824 | — |

### Increases against run 6

Raw per-level planning times include execution variability.

| Level | Run 6 → run 7 increases |
| ---: | --- |
| 0 | cycle s 140.57 → 149.94, p95 error 0.43° → 2.07° |
| 1 | — |
| 2 | reversals 54.00 → 101.00 |
| 3 | reversals 62.00 → 107.00, cycle s 146.23 → 151.71 |
| 4 | — |
| 5 | reversals 57.00 → 101.00 |
| 6 | reversals 59.00 → 99.00, cycle s 171.99 → 175.83 |
| 7 | reversals 57.00 → 97.00, p95 error 4.07° → 5.07° |
| 8 | cycle s 8.61 → 8.64 |
| 9 | cycle s 8.72 → 8.75 |
| 10 | cycle s 8.82 → 8.85 |
| 11 | cycle s 9.10 → 9.13 |

### Reachable stock and terminal checks

- L0 leaves 24 reachable planner patches. The largest is 16.00 mm² near (82.55, 50.77). candidate crosses a committed cut outside a swept-clear link.
- L1 leaves 9 reachable planner patches. The largest is 2.40 mm² near (90.14, 65.30). the checked passes did not sweep this reachable stock.
- L2 leaves 23 reachable planner patches. The largest is 108.64 mm² near (41.02, 22.45). candidate crosses a committed cut outside a swept-clear link.
- L2 checked 4 terminal pocket tips.
  - Near (37.66, 50.66). 7822 reachable planning samples remain in the tip disc, engagement deg at (31.79, 47.87) (50.500 against 50.130).
  - Near (37.65, 23.34). 7575 reachable planning samples remain in the tip disc, committed cut crossings at (32.11, 25.25) (1.000 against 0.000).
  - Near (46.37, 50.66). 5071 reachable planning samples remain in the tip disc, engagement deg at (50.44, 50.20) (50.500 against 50.130).
  - Near (46.38, 23.34). 5979 reachable planning samples remain in the tip disc, committed cut crossings at (50.86, 24.01) (1.000 against 0.000).
- L3 leaves 32 reachable planner patches. The largest is 90.02 mm² near (42.14, 22.36). candidate crosses a committed cut outside a swept-clear link.
- L3 checked 4 terminal pocket tips.
  - Near (37.66, 50.66). 5568 reachable planning samples remain in the tip disc, committed cut crossings at (33.49, 49.99) (1.000 against 0.000).
  - Near (37.64, 23.34). 5483 reachable planning samples remain in the tip disc, committed cut crossings at (33.74, 24.95) (1.000 against 0.000).
  - Near (46.37, 50.66). 4867 reachable planning samples remain in the tip disc, engagement deg at (50.18, 50.07) (50.500 against 50.130).
  - Near (46.38, 23.34). 6269 reachable planning samples remain in the tip disc, committed cut crossings at (51.48, 23.90) (1.000 against 0.000).
- L4 leaves 2 reachable planner patches. The largest is 16.00 mm² near (82.55, 50.77). candidate crosses a committed cut outside a swept-clear link.
- L5 leaves 25 reachable planner patches. The largest is 93.64 mm² near (42.23, 22.36). engagement above normal ceiling.
- L5 checked 4 terminal pocket tips.
  - Near (37.65, 50.66). 5643 reachable planning samples remain in the tip disc, committed cut crossings at (33.41, 50.22) (1.000 against 0.000).
  - Near (37.64, 23.34). 5519 reachable planning samples remain in the tip disc, engagement deg at (33.43, 24.22) (50.500 against 50.130).
  - Near (46.37, 50.66). 6474 reachable planning samples remain in the tip disc, committed cut crossings at (50.92, 48.26) (1.000 against 0.000).
  - Near (46.38, 23.34). 6583 reachable planning samples remain in the tip disc, committed cut crossings at (51.42, 23.76) (1.000 against 0.000).
- L6 leaves 25 reachable planner patches. The largest is 86.89 mm² near (41.77, 22.36). candidate crosses a committed cut outside a swept-clear link.
- L6 checked 4 terminal pocket tips.
  - Near (37.64, 23.34). 5738 reachable planning samples remain in the tip disc, committed cut crossings at (33.70, 25.21) (1.000 against 0.000).
  - Near (37.64, 50.66). 6066 reachable planning samples remain in the tip disc, committed cut crossings at (32.96, 50.23) (1.000 against 0.000).
  - Near (46.38, 23.34). 5710 reachable planning samples remain in the tip disc, engagement deg at (50.64, 25.14) (50.500 against 50.130).
  - Near (46.37, 50.66). 4789 reachable planning samples remain in the tip disc, engagement deg at (50.13, 50.06) (50.500 against 50.130).
- L7 leaves 28 reachable planner patches. The largest is 101.50 mm² near (42.23, 51.61). candidate crosses a committed cut outside a swept-clear link.
- L7 checked 4 terminal pocket tips.
  - Near (37.64, 23.34). 6060 reachable planning samples remain in the tip disc, engagement deg at (32.97, 24.25) (50.500 against 50.130).
  - Near (37.64, 50.66). 6421 reachable planning samples remain in the tip disc, committed cut crossings at (32.77, 50.17) (1.000 against 0.000).
  - Near (46.38, 23.34). 6304 reachable planning samples remain in the tip disc, committed cut crossings at (51.07, 24.34) (1.000 against 0.000).
  - Near (46.38, 50.66). 6558 reachable planning samples remain in the tip disc, committed cut crossings at (50.84, 48.39) (1.000 against 0.000).

## Machinist view review

I reviewed all 19 machinist views and looked closely at the Bracket L4 and
Manifold L5 paired views.

- **Bracket L0–2.** The right band follows one set of offsets with rounded
  starts and exits. Six small curls remain at each left notch. L2 has two
  disconnected removable-stock islands. The right band measures 0.0013
  spacing CV. The notch peels narrow and take smaller advances as they
  approach the taper, giving 0.694 CV against the 0.15 limit. Reachable
  residue on each of these levels is 12.14 mm².
- **Bracket L3–4.** The vertical portions now turn as members of the same
  family as the finishing lap. The order moves inward and the long lanes
  hold their spacing. The upper seam still has a shallow convergence and
  a small rising exit. Two separate left caps on the top and bottom are
  connected by long swept-clear traverses and can still look detached.
  The three tiny stretches on each level have recorded corner-stock reasons.
- **Bracket L5–6.** L5 has stock on the right only and cuts six closely
  matched one-way offsets. One entry begins higher than the others.
  L6 has four symmetric outer corner arcs followed by the inward wraps.
  The transition into the inner wrap is still visible on the top seam.
- **Manifold L0–1.** L0 shows a clear transition from a circular entry
  into the wide pocket. The far-side spacing grows and the outside bottom
  has a row of short slanted cuts. L1 still shows a separate small loop,
  broken crescent and an exterior stack above the part.
- **Manifold L2–7.** The two boss-side lobes proceed in sequence. On L2–3
  and L5–7 the outer lobe sweeps still have many short scallops and repeated
  starts beside the boss. Both bridge openings are visible. L2–4 retain
  short moves at the narrow slot ends. L4 has 5.60% fed air from four
  predominantly low-load stretches at those ends.
- **Manifold L8–11.** The shell is an orderly perimeter with a visible
  slanted top approach that fails the tool-radius lead rule. It also
  misses the per-level 20% cycle reduction. The convex cutter-centre wall
  hull is about 380 mm. At the timing model's 50 mm/s lateral feed, a full
  wrap takes at least 7.60 s even before entry and acceleration. The
  targets for L9 and L10 are 6.95 and 7.03 s.

Manifold L5's largest two remaining planner patches are 93.64 mm² near
(42.23, 22.36) and 92.48 mm² near (42.52, 51.61). The lower tip attempt
reached 50.5° against the 50.13° normal limit. The upper and opposite
attempts hit the committed-cut crossing guard. The cutter-centre lobes
remain about 8.70 mm apart at both bridges. The new path removes more
reachable stock than run 6 but still leaves more than the kernel on L5.
Its legacy reversal count increased from 57 to 101 relative to run 6.

## Verification

The offline release runs used one execution thread and six Cargo build
jobs. All 16 focused evaluator tests and 13 focused planner tests passed.
Repeating both samples reproduced all 19 motion arrays, pass and lead
tags, exceptions, residue diagnostics and work counters. Wall-clock and
stage timings were excluded from that equality check. All 19 machinist
PNGs are 1600 px wide. Both the loaded and all-cut geometric crossing
counts are zero on every spike level.
