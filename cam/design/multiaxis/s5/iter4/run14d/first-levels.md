# Run 14d first levels

Checkpoint A measures source candidate `6d078e72`. Both levels miss the kernel coverage and zero-omission gates. Reachable residue fell from run 14c on both levels. Posted wrong-direction cutting and fed-link contact measure zero on both.

Mold retains the nested bay. Additional passes close much of the band around the boss and remove stock along the exterior walls. The planner accepts three south funnel arcs and one north funnel arc before chronological certification. Both funnels retain broad wedges, and the south leaves more independent residue than in run 14c.

Manifold retains the entry loops and attempts arcs from both lobes. The left-side extension bunches around the first shoulder. The right-side cuts stay close to its entry loops. The outer wall-offset bands remove much of the prior perimeter stock. The lobe finishers leave both far tips and both bridge patches unswept. Three emitted runs measure zero forward engagement throughout, totalling 2.583 mm.

The planner keeps the Dirichlet field for the nested bay fronts and loaded entry loops. After those passes, it assigns connected live-stock patches of at least 2.0 mm² to the nearest legal centre domain. The neck separates the Mold funnels. In the leftover solve, the cleared-side boundary supplies zero and missing wall faces carry zero flux. A small patch around the geodesically farthest station supplies one. The step predictor uses the slowest sampled gradient on the loaded arc to limit the widest gap, with smaller steps in narrowing spans. A bounded retry can rebuild a field from updated stock. The final wall-offset bands and exact wall attempts work against the stock left by the arcs and neck rule. The wall-offset bands subdivide long straight chords before checking the load floor against live stock. The longest emitted cutting chord fell from 80.007 to 7.543 mm on Mold and from 100.032 to 6.862 mm on Manifold after subdivision was added.

The arc trials use one-way climb orientation, accept only loaded core arcs, and preserve the loaded-crossing guard. The allowed finishing stretches use the recorded 1.25× ceiling and the existing one-percent length budget. The planner checks proposed starts against its incremental swept columns on the level. Final chronological certification replays the operation across preceding levels and owns emitted arrivals and omissions.

[Run 14c prototype comparison](../run14c/first-levels.md)

| Level | Posted cycle s | Entry s | Wrong direction mm | Fed-link contact mm | Reachable residue mm² | Lifts | Reversals | Loaded chord crossings | Plan ms | Non-cutting s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Mold L11 | 419.06 → 486.54 → 503.45 | 50.18 → 50.18 → 50.18 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 170.89 → 932.99 → 852.01 | 109 → 61 → 71 | 39 → 0 → 0 | 99 → 9 → 15 | 2175.54 → 2772.86 → 3425.74 | 143.60 → 51.22 → 55.92 |
| Manifold L5 | 396.79 → 176.38 → 201.24 | 62.93 → 62.93 → 62.93 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 154.79 → 1205.15 → 1064.31 | 44 → 41 → 86 | 105 → 51 → 40 | 423 → 19 → 6 | 1335.31 → 1001.68 → 2087.79 | 130.83 → 33.60 → 58.02 |

Values run kernel → run 14c → run 14d. Kernel and run 14d timings use the same host and release fixtures for this run. Non-cutting time combines posted fed links, lifts and rapids. Full paths supplied chronological stock to the posted replay.

- Mold L11 gate misses include posted cycle, reachable residue, pocket residue, total residue, plan time, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes.
- Manifold L5 gate misses include reversals, reachable residue, pocket residue, total residue, lateral p95, plan time, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes.

## Mold L11

| Level | Trace ms | Field ms | Check ms | Engagement replay ms | Final link checks ms | Candidate trials | Chord checks | Exact front trials | Field reported complete | All solved attempts | Omitted cut chords | Omitted cut mm | Omitted entry chords |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Mold L11 | 12.22 | 339.71 | 487.48 | 1283.25 | 932.55 | 1009 | 26130 | 494 | 0 | 1 | 43 | 15.65 | 0 |

The chronological certifier omitted 43 proposed cutting chords covering 15.649 mm and 0 entry chords. It recorded 11 blocked arrivals and 2 cutting rejections during swept replay. The planner recorded 19.677 mm of finishing allowance.

Blocked arrivals refer to source chord indices in the proposed path before chronological replay.

| Blocked arrival source chord | Chart destination mm | Depth mm | Reason |
| --- | --- | --- | --- |
| 2494 | (94.001, 19.774) | -8.400 | no certified entry or connecting route |
| 2505 | (79.999, 20.226) | -8.400 | no certified entry or connecting route |
| 12201 | (52.371, 87.139) | -8.400 | no certified entry or connecting route |
| 12264 | (49.643, 3.636) | -8.400 | no certified entry or connecting route |
| 12317 | (49.275, 6.651) | -8.400 | no certified entry or connecting route |
| 12344 | (49.275, 6.693) | -8.400 | no certified entry or connecting route |
| 12371 | (49.275, 6.424) | -8.400 | no certified entry or connecting route |
| 12395 | (41.494, 67.293) | -8.400 | no certified entry or connecting route |
| 12413 | (49.439, 5.693) | -8.400 | no certified entry or connecting route |
| 14357 | (50.828, 0.483) | -8.400 | no certified entry or connecting route |
| 14372 | (50.231, 1.542) | -8.400 | no certified entry or connecting route |

| Centre region | Open | Last bulk u | Accepted chains | Wall branches | Complete |
| --- | --- | --- | --- | --- | --- |
| 0 | True | 0.941560 | 59 | 5 | False |

### Leftover regions

The patch ledger measures connected stock on the planner raster, through the last committed finisher. The production and funnel tables measure independent residue on the emitted path after chronological replay. An arc can sweep cells in an adjacent patch whose zone was assigned no arc of its own.

| Region | Witness mm | Area mm² | Finisher | Arcs | Far patch mm | Residue after mm² | Reason for remaining gap |
| --- | --- | --- | --- | --- | --- | --- | --- |
| boss-top band and perimeter | (112.65, 39.53) | 302.20 | wall-offset band | 0 | — | 20.67 | engagement above finishing ceiling |
| south funnel | (49.65, 28.65) | 369.28 | leftover arcs and wall-offset band | 3 | (50.40, 41.78) | 351.00 | loaded harmonic chord crosses a committed loaded cut |
| boss-top band and perimeter | (13.65, 42.53) | 164.53 | leftover arcs and wall-offset band | 0 | — | 74.39 | engagement above finishing ceiling |
| north funnel | (49.65, 56.03) | 391.08 | leftover arcs | 1 | (50.40, 42.53) | 390.94 | loaded harmonic chord crosses a committed loaded cut |

The finer planner replay groups adjacent residue and uses a nearby refusal as its witness. A fine patch can span multiple finisher zones.

| Final planner gap ≥2 mm² | Witness mm | Area mm² | Reason |
| --- | --- | --- | --- |
| uncut stock | (84.52, 1.64) | 5.16 | the checked passes did not sweep this reachable stock |
| below planning raster resolution | (112.36, 41.95) | 7.51 | fine replay found residue between occupied planning samples |
| uncut stock | (48.33, 43.17) | 823.64 | no certified climb slot from a swept shoulder; the neck is narrower than the minimum trochoid |
| unreachable stock | (74.77, 14.77) | 6.18 | no legal centre can reach this stock with the cutter footprint |
| uncut stock | (74.11, 18.52) | 17.27 | the checked passes did not sweep this reachable stock |
| uncut stock | (99.98, 21.05) | 17.12 | the checked passes did not sweep this reachable stock |
| unreachable stock | (99.23, 14.77) | 6.18 | no legal centre can reach this stock with the cutter footprint |
| unreachable stock | (74.67, 25.17) | 5.97 | no legal centre can reach this stock with the cutter footprint |
| unreachable stock | (99.33, 25.17) | 5.97 | no legal centre can reach this stock with the cutter footprint |

### Neck

The 0.299502 mm centre neck at (50.520, 42.075) remains a recorded gap. The planner found no certified climb slot from a swept shoulder, and the minimum trochoid exceeds the available width. The kernel also leaves the neck unslotted, with its nearest cutting chord 10.684 mm from the neck centre. [Run 14a neck readback](../run14a/report.md#mold-l11-neck)

### Funnel residue

The independent R/64 raster uses the run 14c chart windows on the boss side of the block's west face. The neck station separates the two windows.

| Funnel | X range mm | Y range mm | Kernel mm² | Run 14c mm² | Run 14d mm² | Gate |
| --- | --- | --- | --- | --- | --- | --- |
| South | 38.370–56.670 | 2.000–42.075 | 71.759 | 348.573 | 353.969 | Fail |
| North | 38.370–56.670 | 42.075–82.000 | 71.494 | 391.587 | 391.223 | Fail |

### Air fraction by emitted pass

The independent R/64 replay scores emitted cutting chords. 43 of 76 passes have more than half their cut length below 22.786°. 0 passes measure zero engagement throughout. The zero column counts forward engagement samples. The trim filter separately tests predicted stock removal inside the swept cutter capsule on the live planner raster. Chord ranges use inclusive destination indices.

| Pass | Emitted chords | Family | Cut mm | Below half aim mm | Below half aim % | Zero engagement mm | Zero engagement % |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 2411–2445 | one way offset | 13.126 | 9.730 | 74.1 | 0.449 | 3.4 |
| 2 | 2449–2483 | one way offset | 13.126 | 0.832 | 6.3 | 0.373 | 2.8 |
| 3 | 2487–2490 | corner peel | 0.891 | 0.669 | 75.0 | 0.149 | 16.7 |
| 4 | 2494–2497 | corner peel | 0.891 | 0.669 | 75.0 | 0.000 | 0.0 |
| 5 | 2504–2576 | offset ring | 29.899 | 23.140 | 77.4 | 0.234 | 0.8 |
| 6 | 2583–2654 | offset ring | 29.352 | 23.088 | 78.7 | 0.262 | 0.9 |
| 7 | 2661–2781 | offset ring | 50.423 | 20.984 | 41.6 | 0.418 | 0.8 |
| 8 | 2785–2916 | offset ring | 54.201 | 23.939 | 44.2 | 0.390 | 0.7 |
| 9 | 2920–3101 | offset ring | 74.797 | 21.791 | 29.1 | 0.000 | 0.0 |
| 10 | 3108–3281 | offset ring | 72.166 | 21.881 | 30.3 | 0.084 | 0.1 |
| 11 | 3285–3708 | offset ring | 174.811 | 61.799 | 35.4 | 0.225 | 0.1 |
| 12 | 3715–4142 | offset ring | 176.164 | 52.139 | 29.6 | 0.262 | 0.1 |
| 13 | 4149–4575 | offset ring | 175.759 | 41.385 | 23.5 | 0.087 | 0.0 |
| 14 | 4582–5007 | offset ring | 175.330 | 31.241 | 17.8 | 0.175 | 0.1 |
| 15 | 5014–5435 | offset ring | 173.685 | 22.751 | 13.1 | 0.175 | 0.1 |
| 16 | 5442–5860 | offset ring | 172.405 | 18.156 | 10.5 | 0.262 | 0.2 |
| 17 | 5867–6276 | offset ring | 168.742 | 16.016 | 9.5 | 0.263 | 0.2 |
| 18 | 6283–6691 | offset ring | 168.386 | 18.553 | 11.0 | 0.078 | 0.0 |
| 19 | 6698–7094 | offset ring | 163.507 | 15.550 | 9.5 | 0.312 | 0.2 |
| 20 | 7101–7119 | offset ring | 7.575 | 7.575 | 100.0 | 0.247 | 3.3 |
| 21 | 7126–7150 | offset ring | 10.046 | 10.046 | 100.0 | 0.082 | 0.8 |
| 22 | 7154–7548 | offset ring | 162.494 | 17.272 | 10.6 | 0.000 | 0.0 |
| 23 | 7552–7941 | offset ring | 160.629 | 18.005 | 11.2 | 0.000 | 0.0 |
| 24 | 7948–7971 | offset ring | 9.728 | 9.728 | 100.0 | 0.312 | 3.2 |
| 25 | 7978–8001 | offset ring | 9.728 | 9.728 | 100.0 | 0.234 | 2.4 |
| 26 | 8008–8389 | offset ring | 157.304 | 16.866 | 10.7 | 0.000 | 0.0 |
| 27 | 8396–8774 | offset ring | 155.955 | 18.008 | 11.5 | 0.000 | 0.0 |
| 28 | 8781–8804 | offset ring | 9.675 | 9.675 | 100.0 | 0.078 | 0.8 |
| 29 | 8811–8832 | offset ring | 8.873 | 8.873 | 100.0 | 0.082 | 0.9 |
| 30 | 8836–9209 | offset ring | 153.939 | 18.401 | 12.0 | 0.156 | 0.1 |
| 31 | 9213–9581 | offset ring | 151.839 | 18.145 | 12.0 | 0.078 | 0.1 |
| 32 | 9585–9945 | offset ring | 148.661 | 16.822 | 11.3 | 0.159 | 0.1 |
| 33 | 9949–9969 | offset ring | 8.489 | 8.092 | 95.3 | 0.324 | 3.8 |
| 34 | 9977–9998 | offset ring | 8.915 | 8.915 | 100.0 | 0.320 | 3.6 |
| 35 | 10002–10362 | offset ring | 148.693 | 18.468 | 12.4 | 0.000 | 0.0 |
| 36 | 10366–10369 | offset ring | 1.653 | 1.653 | 100.0 | 0.992 | 60.0 |
| 37 | 10373–10373 | unclassified | 4.723 | 4.723 | 100.0 | 2.130 | 45.1 |
| 38 | 10374–10719 | offset ring | 142.645 | 20.015 | 14.0 | 0.411 | 0.3 |
| 39 | 10723–11063 | offset ring | 140.581 | 89.075 | 63.4 | 0.082 | 0.1 |
| 40 | 11070–11079 | offset ring | 3.905 | 3.200 | 81.9 | 0.791 | 20.3 |
| 41 | 11083–11091 | offset ring | 3.693 | 3.693 | 100.0 | 0.246 | 6.7 |
| 42 | 11095–11426 | offset ring | 136.942 | 89.479 | 65.3 | 0.328 | 0.2 |
| 43 | 11433–11450 | offset ring | 7.210 | 7.210 | 100.0 | 0.078 | 1.1 |
| 44 | 11454–11784 | offset ring | 136.635 | 90.470 | 66.2 | 0.000 | 0.0 |
| 45 | 11785–11804 | offset ring | 7.814 | 7.728 | 98.9 | 0.568 | 7.3 |
| 46 | 11808–11820 | offset ring | 5.095 | 4.471 | 87.7 | 0.560 | 11.0 |
| 47 | 11824–12153 | offset ring | 136.136 | 73.002 | 53.6 | 0.000 | 0.0 |
| 48 | 12154–12169 | offset ring | 6.129 | 2.799 | 45.7 | 0.330 | 5.4 |
| 49 | 12176–12181 | offset ring | 2.451 | 2.451 | 100.0 | 0.406 | 16.6 |
| 50 | 12185–12228 | offset ring | 17.962 | 7.040 | 39.2 | 1.954 | 10.9 |
| 51 | 12232–12238 | offset ring | 2.789 | 2.789 | 100.0 | 1.195 | 42.9 |
| 52 | 12242–12242 | unclassified | 6.000 | 6.000 | 100.0 | 3.375 | 56.2 |
| 53 | 12243–12259 | offset ring | 6.868 | 1.453 | 21.2 | 0.000 | 0.0 |
| 54 | 12263–12276 | offset ring | 5.415 | 5.257 | 97.1 | 0.760 | 14.0 |
| 55 | 12280–12285 | offset ring | 2.395 | 2.395 | 100.0 | 0.846 | 35.3 |
| 56 | 12292–12295 | offset ring | 1.596 | 1.596 | 100.0 | 0.541 | 33.9 |
| 57 | 12302–12302 | unclassified | 6.411 | 6.411 | 100.0 | 5.389 | 84.1 |
| 58 | 12303–12308 | offset ring | 2.442 | 2.442 | 100.0 | 0.565 | 23.1 |
| 59 | 12312–12315 | offset ring | 1.594 | 1.594 | 100.0 | 0.466 | 29.2 |
| 60 | 12319–12333 | offset ring | 5.866 | 5.866 | 100.0 | 0.384 | 6.5 |
| 61 | 12340–12340 | unclassified | 6.000 | 4.781 | 79.7 | 2.906 | 48.4 |
| 62 | 12341–12347 | offset ring | 2.873 | 0.000 | 0.0 | 0.000 | 0.0 |
| 63 | 12351–12352 | offset ring | 0.820 | 0.820 | 100.0 | 0.495 | 60.4 |
| 64 | 12356–12356 | unclassified | 7.543 | 7.543 | 100.0 | 6.798 | 90.1 |
| 65 | 12357–12559 | offset ring | 80.165 | 80.165 | 100.0 | 0.145 | 0.2 |
| 66 | 12563–12703 | offset ring | 54.907 | 54.907 | 100.0 | 0.073 | 0.1 |
| 67 | 12707–12727 | offset ring | 8.618 | 1.477 | 17.1 | 0.082 | 1.0 |
| 68 | 12734–12734 | unclassified | 1.500 | 1.500 | 100.0 | 1.031 | 68.7 |
| 69 | 12735–12882 | offset ring | 58.592 | 4.639 | 7.9 | 0.000 | 0.0 |
| 70 | 12889–13102 | offset ring | 85.013 | 8.077 | 9.5 | 0.801 | 0.9 |
| 71 | 13109–13257 | offset ring | 58.744 | 6.798 | 11.6 | 0.408 | 0.7 |
| 72 | 13261–13550 | wall offset | 64.569 | 2.418 | 3.7 | 0.000 | 0.0 |
| 73 | 13554–13561 | wall offset | 3.053 | 3.053 | 100.0 | 0.993 | 32.5 |
| 74 | 13568–14164 | wall offset | 220.470 | 35.028 | 15.9 | 3.793 | 1.7 |
| 75 | 14171–14171 | unclassified | 6.000 | 6.000 | 100.0 | 2.156 | 35.9 |
| 76 | 14172–14185 | wall offset | 5.773 | 4.206 | 72.9 | 0.000 | 0.0 |

[Before and after](mold/mold-level-11-before-after.png) · [Machinist view](mold/machinist-level-11.png)

## Manifold L5

| Level | Trace ms | Field ms | Check ms | Engagement replay ms | Final link checks ms | Candidate trials | Chord checks | Exact front trials | Field reported complete | All solved attempts | Omitted cut chords | Omitted cut mm | Omitted entry chords |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Manifold L5 | 2.86 | 563.42 | 229.43 | 772.86 | 376.44 | 828 | 17090 | 828 | 0 | 3 | 148 | 50.26 | 0 |

The chronological certifier omitted 148 proposed cutting chords covering 50.262 mm and 0 entry chords. It recorded 26 blocked arrivals and 3 cutting rejections during swept replay. The planner recorded 0.558 mm of finishing allowance.

Blocked arrivals refer to source chord indices in the proposed path before chronological replay.

| Blocked arrival source chord | Chart destination mm | Depth mm | Reason |
| --- | --- | --- | --- |
| 2614 | (27.103, 24.150) | -16.800 | no certified entry or connecting route |
| 2672 | (20.959, 31.868) | -16.800 | no certified entry or connecting route |
| 2693 | (20.878, 31.753) | -16.800 | no certified entry or connecting route |
| 2708 | (21.024, 31.980) | -16.800 | no certified entry or connecting route |
| 2742 | (20.660, 31.823) | -16.800 | no certified entry or connecting route |
| 2989 | (22.152, 36.028) | -16.800 | no certified entry or connecting route |
| 3009 | (22.193, 36.069) | -16.800 | no certified entry or connecting route |
| 3015 | (20.982, 34.149) | -16.800 | no certified entry or connecting route |
| 3052 | (21.972, 35.851) | -16.800 | no certified entry or connecting route |
| 3077 | (23.043, 36.528) | -16.800 | no certified entry or connecting route |
| 3080 | (22.074, 35.958) | -16.800 | no certified entry or connecting route |
| 3104 | (21.939, 35.832) | -16.800 | no certified entry or connecting route |
| 3126 | (23.035, 36.538) | -16.800 | no certified entry or connecting route |
| 3129 | (22.065, 35.973) | -16.800 | no certified entry or connecting route |
| 3151 | (22.947, 36.536) | -16.800 | no certified entry or connecting route |
| 3177 | (23.173, 36.584) | -16.800 | no certified entry or connecting route |
| 3180 | (22.122, 36.127) | -16.800 | no certified entry or connecting route |
| 3198 | (23.381, 36.647) | -16.800 | no certified entry or connecting route |
| 3288 | (29.068, 30.326) | -16.800 | no certified entry or connecting route |
| 4324 | (-4.701, 0.119) | -16.800 | no certified entry or connecting route |
| 4522 | (-0.110, 78.633) | -16.800 | no certified entry or connecting route |
| 4787 | (108.345, 74.860) | -16.800 | no certified entry or connecting route |
| 4992 | (102.944, -4.896) | -16.800 | no certified entry or connecting route |
| 5453 | (-2.102, 76.869) | -16.800 | no certified entry or connecting route |
| 5465 | (-1.783, 77.323) | -16.800 | no certified entry or connecting route |
| 6012 | (105.174, -3.549) | -16.800 | no certified entry or connecting route |

| Centre region | Open | Last bulk u | Accepted chains | Wall branches | Complete |
| --- | --- | --- | --- | --- | --- |
| 3 | False | 0.764088 | 12 | 0 | False |
| 2 | False | 0.822261 | 47 | 4 | False |
| 0 | True | 0.967580 | 22 | 6 | False |

### Leftover regions

The patch ledger measures connected stock on the planner raster, through the last committed finisher. The production and funnel tables measure independent residue on the emitted path after chronological replay. An arc can sweep cells in an adjacent patch whose zone was assigned no arc of its own.

| Region | Witness mm | Area mm² | Finisher | Arcs | Far patch mm | Residue after mm² | Reason for remaining gap |
| --- | --- | --- | --- | --- | --- | --- | --- |
| right lobe | (55.65, 31.65) | 575.86 | leftover arcs and wall-offset band | 2 | (46.65, 23.40) | 573.05 | engagement above normal ceiling |
| left lobe | (28.65, 42.53) | 554.91 | leftover arcs and wall-offset band | 35 | (37.28, 23.40) | 504.84 | engagement above normal ceiling |
| exterior wall band | (30.90, 1.65) | 312.33 | wall-offset band | 0 | — | 63.84 | no certified leftover or wall-offset continuation reached this stock |
| exterior wall band | (102.90, 36.90) | 102.94 | wall-offset band | 0 | — | 0.00 | — |
| exterior wall band | (52.28, 72.90) | 147.94 | wall-offset band | 0 | — | 0.00 | — |

The finer planner replay groups adjacent residue and uses a nearby refusal as its witness. A fine patch can span multiple finisher zones.

| Final planner gap ≥2 mm² | Witness mm | Area mm² | Reason |
| --- | --- | --- | --- |
| uncut stock | (51.98, 1.64) | 9.39 | no certified leftover or wall-offset continuation reached this stock |
| uncut stock | (1.64, 36.98) | 6.57 | the checked passes did not sweep this reachable stock |
| unreachable stock | (15.89, 18.89) | 6.16 | no legal centre can reach this stock with the cutter footprint |
| uncut stock | (50.30, 37.83) | 1068.70 | engagement above normal ceiling |
| unreachable stock | (42.05, 17.86) | 5.02 | no legal centre can reach this stock with the cutter footprint |
| unreachable stock | (68.11, 18.89) | 6.16 | no legal centre can reach this stock with the cutter footprint |
| unreachable stock | (15.80, 55.08) | 6.07 | no legal centre can reach this stock with the cutter footprint |
| unreachable stock | (68.20, 55.08) | 6.07 | no legal centre can reach this stock with the cutter footprint |
| unreachable stock | (42.05, 56.11) | 4.76 | no legal centre can reach this stock with the cutter footprint |

### Bridge clearance

Clearance and residue use the same reference patches as run 14c.

| Bridge | Kernel cleared mm² | Run 14c cleared mm² | Run 14d cleared mm² | Gate |
| --- | --- | --- | --- | --- |
| South | 17.376 | 0.000 | 0.000 | Fail |
| North | 26.209 | 0.000 | 0.000 | Fail |
| Total | 43.585 | 0.000 | 0.000 | Fail |

| Bridge | Kernel residue mm² | Run 14c residue mm² | Run 14d residue mm² |
| --- | --- | --- | --- |
| South | 73.854 | 91.230 | 91.230 |
| North | 65.900 | 92.109 | 92.109 |
| Total | 139.755 | 183.340 | 183.340 |

### Air fraction by emitted pass

The independent R/64 replay scores emitted cutting chords. 85 of 112 passes have more than half their cut length below 22.786°. 3 passes measure zero engagement throughout. The zero column counts forward engagement samples. The trim filter separately tests predicted stock removal inside the swept cutter capsule on the live planner raster. Chord ranges use inclusive destination indices.

| Pass | Emitted chords | Family | Cut mm | Below half aim mm | Below half aim % | Zero engagement mm | Zero engagement % |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 767–830 | spiral to offset | 19.892 | 10.355 | 52.1 | 0.000 | 0.0 |
| 2 | 831–870 | spiral to offset | 21.221 | 7.568 | 35.7 | 0.000 | 0.0 |
| 3 | 871–913 | spiral to offset | 22.672 | 6.451 | 28.5 | 0.000 | 0.0 |
| 4 | 914–960 | spiral to offset | 24.718 | 4.929 | 19.9 | 0.000 | 0.0 |
| 5 | 961–1010 | spiral to offset | 26.715 | 7.406 | 27.7 | 0.000 | 0.0 |
| 6 | 1011–1062 | spiral to offset | 28.125 | 14.236 | 50.6 | 0.000 | 0.0 |
| 7 | 1063–1117 | spiral to offset | 29.857 | 15.154 | 50.8 | 0.000 | 0.0 |
| 8 | 1118–1175 | spiral to offset | 31.182 | 19.273 | 61.8 | 0.000 | 0.0 |
| 9 | 1176–1235 | spiral to offset | 32.311 | 23.044 | 71.3 | 0.000 | 0.0 |
| 10 | 1239–1256 | offset ring | 7.339 | 7.339 | 100.0 | 0.458 | 6.2 |
| 11 | 1260–1271 | offset ring | 5.025 | 5.025 | 100.0 | 0.823 | 16.4 |
| 12 | 1275–1275 | unclassified | 1.020 | 1.020 | 100.0 | 1.020 | 100.0 |
| 13 | 1276–1279 | offset ring | 1.596 | 1.596 | 100.0 | 0.541 | 33.9 |
| 14 | 1283–1288 | offset ring | 2.348 | 2.348 | 100.0 | 0.561 | 23.9 |
| 15 | 1292–1296 | offset ring | 2.037 | 0.978 | 48.0 | 0.326 | 16.0 |
| 16 | 2064–2127 | spiral to offset | 19.677 | 12.798 | 65.0 | 0.000 | 0.0 |
| 17 | 2128–2168 | spiral to offset | 21.759 | 3.168 | 14.6 | 0.000 | 0.0 |
| 18 | 2169–2213 | spiral to offset | 24.013 | 3.180 | 13.2 | 0.000 | 0.0 |
| 19 | 2214–2262 | spiral to offset | 26.078 | 6.073 | 23.3 | 0.000 | 0.0 |
| 20 | 2263–2315 | spiral to offset | 28.116 | 9.261 | 32.9 | 0.000 | 0.0 |
| 21 | 2316–2371 | spiral to offset | 29.876 | 14.351 | 48.0 | 0.000 | 0.0 |
| 22 | 2372–2430 | spiral to offset | 31.594 | 17.114 | 54.2 | 0.000 | 0.0 |
| 23 | 2431–2491 | spiral to offset | 32.812 | 23.288 | 71.0 | 0.000 | 0.0 |
| 24 | 2492–2554 | spiral to offset | 34.271 | 22.739 | 66.3 | 0.000 | 0.0 |
| 25 | 2558–2570 | offset ring | 5.333 | 5.253 | 98.5 | 0.391 | 7.3 |
| 26 | 2574–2576 | offset ring | 1.062 | 1.062 | 100.0 | 0.352 | 33.1 |
| 27 | 2580–2583 | offset ring | 1.670 | 0.866 | 51.8 | 0.353 | 21.2 |
| 28 | 2587–2598 | offset ring | 4.609 | 4.609 | 100.0 | 0.390 | 8.5 |
| 29 | 2602–2615 | offset ring | 5.647 | 5.037 | 89.2 | 0.000 | 0.0 |
| 30 | 2619–2633 | offset ring | 5.923 | 5.923 | 100.0 | 1.062 | 17.9 |
| 31 | 2637–2640 | offset ring | 1.488 | 1.488 | 100.0 | 0.471 | 31.6 |
| 32 | 2644–2646 | offset ring | 1.187 | 1.187 | 100.0 | 0.493 | 41.5 |
| 33 | 2650–2654 | offset ring | 1.954 | 1.954 | 100.0 | 0.647 | 33.1 |
| 34 | 2658–2661 | offset ring | 1.588 | 1.588 | 100.0 | 0.803 | 50.5 |
| 35 | 2665–2666 | offset ring | 0.784 | 0.316 | 40.3 | 0.000 | 0.0 |
| 36 | 2670–2672 | offset ring | 1.178 | 1.178 | 100.0 | 0.553 | 46.9 |
| 37 | 2676–2679 | offset ring | 1.482 | 1.482 | 100.0 | 0.389 | 26.2 |
| 38 | 2683–2683 | unclassified | 0.300 | 0.300 | 100.0 | 0.150 | 50.0 |
| 39 | 2684–2684 | offset ring | 0.395 | 0.158 | 40.0 | 0.000 | 0.0 |
| 40 | 2688–2689 | offset ring | 0.787 | 0.787 | 100.0 | 0.398 | 50.6 |
| 41 | 2693–2695 | offset ring | 1.165 | 0.933 | 80.1 | 0.313 | 26.9 |
| 42 | 2699–2701 | offset ring | 1.202 | 1.202 | 100.0 | 0.413 | 34.3 |
| 43 | 2705–2710 | offset ring | 2.391 | 2.072 | 86.6 | 0.721 | 30.1 |
| 44 | 2714–2724 | offset ring | 4.260 | 3.928 | 92.2 | 0.319 | 7.5 |
| 45 | 2728–2730 | offset ring | 1.076 | 1.076 | 100.0 | 0.362 | 33.6 |
| 46 | 2734–2737 | offset ring | 1.593 | 1.593 | 100.0 | 0.083 | 5.2 |
| 47 | 2741–2758 | offset ring | 7.412 | 6.948 | 93.7 | 0.470 | 6.3 |
| 48 | 2762–2780 | offset ring | 7.878 | 5.503 | 69.8 | 0.000 | 0.0 |
| 49 | 2784–2805 | offset ring | 9.028 | 1.823 | 20.2 | 0.000 | 0.0 |
| 50 | 2809–2821 | offset ring | 5.050 | 0.229 | 4.5 | 0.000 | 0.0 |
| 51 | 2825–2827 | offset ring | 1.206 | 1.206 | 100.0 | 0.489 | 40.6 |
| 52 | 2831–2832 | offset ring | 0.784 | 0.784 | 100.0 | 0.704 | 89.7 |
| 53 | 2836–2844 | offset ring | 3.486 | 3.331 | 95.5 | 1.316 | 37.7 |
| 54 | 2848–2853 | offset ring | 2.547 | 2.547 | 100.0 | 0.682 | 26.8 |
| 55 | 2857–2858 | offset ring | 0.776 | 0.776 | 100.0 | 0.540 | 69.6 |
| 56 | 2862–2866 | offset ring | 1.924 | 1.924 | 100.0 | 1.291 | 67.1 |
| 57 | 2870–2871 | offset ring | 0.700 | 0.700 | 100.0 | 0.350 | 50.1 |
| 58 | 2875–2876 | offset ring | 0.753 | 0.753 | 100.0 | 0.600 | 79.7 |
| 59 | 2880–2880 | offset ring | 0.379 | 0.379 | 100.0 | 0.152 | 40.0 |
| 60 | 2884–2889 | offset ring | 2.279 | 2.048 | 89.9 | 0.367 | 16.1 |
| 61 | 2893–2893 | offset ring | 0.381 | 0.381 | 100.0 | 0.076 | 20.0 |
| 62 | 2897–2902 | offset ring | 2.200 | 2.200 | 100.0 | 0.821 | 37.3 |
| 63 | 2906–2922 | offset ring | 6.652 | 6.652 | 100.0 | 1.076 | 16.2 |
| 64 | 2926–2929 | offset ring | 1.613 | 1.613 | 100.0 | 0.658 | 40.8 |
| 65 | 2933–2940 | offset ring | 3.297 | 3.297 | 100.0 | 0.643 | 19.5 |
| 66 | 2944–2946 | offset ring | 1.125 | 1.125 | 100.0 | 0.381 | 33.8 |
| 67 | 2950–2955 | offset ring | 2.178 | 2.178 | 100.0 | 0.357 | 16.4 |
| 68 | 2959–2965 | offset ring | 2.623 | 2.623 | 100.0 | 0.480 | 18.3 |
| 69 | 2969–2969 | unclassified | 1.500 | 1.235 | 82.4 | 0.794 | 52.9 |
| 70 | 2976–2977 | offset ring | 0.715 | 0.715 | 100.0 | 0.364 | 50.8 |
| 71 | 2981–2987 | offset ring | 2.707 | 2.707 | 100.0 | 0.399 | 14.7 |
| 72 | 2991–3004 | offset ring | 5.455 | 3.841 | 70.4 | 0.000 | 0.0 |
| 73 | 3008–3022 | offset ring | 5.918 | 2.495 | 42.2 | 0.000 | 0.0 |
| 74 | 3026–3034 | offset ring | 3.550 | 0.227 | 6.4 | 0.000 | 0.0 |
| 75 | 3038–3041 | offset ring | 1.485 | 1.485 | 100.0 | 0.385 | 25.9 |
| 76 | 3045–3049 | offset ring | 2.016 | 0.887 | 44.0 | 0.161 | 8.0 |
| 77 | 3053–3054 | wall offset | 0.780 | 0.780 | 100.0 | 0.780 | 100.0 |
| 78 | 3058–3058 | unclassified | 3.022 | 2.564 | 84.8 | 1.282 | 42.4 |
| 79 | 3059–3073 | wall offset | 3.006 | 0.714 | 23.7 | 0.000 | 0.0 |
| 80 | 3077–3078 | wall offset | 0.784 | 0.784 | 100.0 | 0.784 | 100.0 |
| 81 | 3082–3082 | unclassified | 3.000 | 3.000 | 100.0 | 2.344 | 78.1 |
| 82 | 3083–3092 | wall offset | 3.497 | 3.422 | 97.9 | 0.234 | 6.7 |
| 83 | 3099–3118 | offset ring | 8.100 | 7.710 | 95.2 | 0.000 | 0.0 |
| 84 | 3125–3145 | offset ring | 8.513 | 8.513 | 100.0 | 0.156 | 1.8 |
| 85 | 3152–3170 | offset ring | 7.645 | 7.645 | 100.0 | 0.078 | 1.0 |
| 86 | 3177–3201 | offset ring | 10.091 | 9.077 | 90.0 | 0.312 | 3.1 |
| 87 | 3205–3225 | offset ring | 8.228 | 5.606 | 68.1 | 0.488 | 5.9 |
| 88 | 3232–3243 | offset ring | 4.722 | 1.336 | 28.3 | 0.634 | 13.4 |
| 89 | 3247–3254 | offset ring | 3.238 | 3.076 | 95.0 | 0.163 | 5.0 |
| 90 | 3261–3278 | offset ring | 7.227 | 3.563 | 49.3 | 0.234 | 3.2 |
| 91 | 3285–3295 | offset ring | 4.350 | 0.936 | 21.5 | 0.078 | 1.8 |
| 92 | 3302–3304 | offset ring | 1.219 | 1.219 | 100.0 | 0.569 | 46.7 |
| 93 | 3308–3315 | offset ring | 3.236 | 3.236 | 100.0 | 0.162 | 5.0 |
| 94 | 3316–3320 | offset ring | 1.612 | 1.142 | 70.9 | 0.000 | 0.0 |
| 95 | 3327–3498 | offset ring | 69.535 | 69.535 | 100.0 | 0.228 | 0.3 |
| 96 | 3502–3748 | offset ring | 100.359 | 100.359 | 100.0 | 0.722 | 0.7 |
| 97 | 3752–3990 | offset ring | 98.385 | 98.385 | 100.0 | 0.082 | 0.1 |
| 98 | 3994–3994 | unclassified | 3.000 | 3.000 | 100.0 | 1.594 | 53.1 |
| 99 | 3995–4164 | offset ring | 70.006 | 3.624 | 5.2 | 0.577 | 0.8 |
| 100 | 4168–4168 | unclassified | 3.000 | 3.000 | 100.0 | 1.688 | 56.2 |
| 101 | 4169–4410 | offset ring | 99.411 | 2.780 | 2.8 | 0.000 | 0.0 |
| 102 | 4414–4414 | unclassified | 1.500 | 1.500 | 100.0 | 0.281 | 18.7 |
| 103 | 4415–4587 | offset ring | 70.368 | 3.034 | 4.3 | 0.000 | 0.0 |
| 104 | 4591–4591 | unclassified | 3.000 | 2.156 | 71.9 | 0.562 | 18.7 |
| 105 | 4592–4830 | offset ring | 98.370 | 3.622 | 3.7 | 0.576 | 0.6 |
| 106 | 4834–5022 | wall offset | 74.145 | 7.936 | 10.7 | 2.630 | 3.5 |
| 107 | 5029–5029 | unclassified | 3.000 | 3.000 | 100.0 | 1.636 | 54.5 |
| 108 | 5030–5496 | wall offset | 181.147 | 181.147 | 100.0 | 0.000 | 0.0 |
| 109 | 5500–5507 | wall offset | 1.751 | 1.751 | 100.0 | 0.073 | 4.2 |
| 110 | 5514–5520 | wall offset | 2.105 | 1.741 | 82.7 | 0.337 | 16.0 |
| 111 | 5527–5527 | unclassified | 6.862 | 6.862 | 100.0 | 5.842 | 85.1 |
| 112 | 5528–5833 | wall offset | 115.237 | 18.034 | 15.6 | 0.146 | 0.1 |

[Before and after](manifold/manifold-level-5-before-after.png) · [Machinist view](manifold/machinist-level-5.png)

## Replay

The same-box kernel baselines came from the unchanged release `s5_section_dump` fixture and a separate `CARGO_TARGET_DIR`. The section geometry and kernel paths match run 14c. Planning used the corresponding posted models, `--fronts harmonic-trial`, and complete chronological paths for Mold and Manifold. The report renders and compares only L11 and L5.

Both unchanged `s5_after_camcheck` invocations wrote their posted evidence and failed the omission assertions. The independent `s5 compare` replay provides reachable residue, crossings, reversals, and the four figures. The spike's `run14c_prototype_evidence` test measures funnel windows and per-pass engagement on the R/64 raster. The bridge readback uses `bridge_reach.py` and the same historical Manifold L5 reference path as run 14c.

All planning and replay ran under the project Nix shell in release, with `CARGO_BUILD_JOBS=8`, `RUST_TEST_THREADS=8`, `RAYON_NUM_THREADS=1`, and Cargo `-j 8`.

All 37 levels planned. Eight focused PDE and solved-front tests passed. On the two isolated posted-model inputs, repeated plans matched after excluding timing fields.
