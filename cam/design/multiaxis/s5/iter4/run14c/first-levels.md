# Run 14c first levels

Checkpoint A records the frozen production candidate `9fcab9c1`. Mold retains the nested bay fronts and cuts a short group at the southern funnel entrance. The northern funnel was attempted and rejected before retaining a cutting arc. Manifold retains one-way arcs in both lobes beyond the entry loops. Both prototypes fail coverage and zero-omission gates.

On Mold L11, the south and north funnel overlap candidates encounter loaded crossings near (49.056, 10.887) and (48.501, 75.957). The block's west wall still hits the finishing ceiling near (50.645, 11.484). The 904.29 mm² planner gap around the boss and block persists in the emitted path. The independent reachable residue below includes the effects of all omissions. The separate slot and pocket retain their existing fallback paths.

On Manifold L5, the right lobe advances south around its nose and returns along the outer flank. The left lobe advances north. The right has a visible stack of arcs and the left has a shorter extension beyond the entry loops. The planner records a 949.00 mm² connected lobe gap. The exact wall attempts leave both far tips unreached. The field owns both lobes, and no dense fallback replaces them.

| Level | Posted cycle s | Entry s | Wrong direction mm | Fed-link contact mm | Reachable residue mm² | Lifts | Reversals | Loaded chord crossings | Plan ms | Non-cutting s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Mold L11 | 419.06 → 1220.75 → 552.01 → 486.54 | 50.18 → 59.59 → 50.18 → 50.18 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 170.89 → 419.48 → 681.70 → 932.99 | 109 → 116 → 105 → 61 | 39 → 0 → 0 → 0 | 99 → 0 → 45 → 9 | 3539.84 → 1798.59 → 5655.97 → 2772.86 | 143.60 → 180.93 → 74.71 → 51.22 |
| Manifold L5 | 396.79 → 349.23 → 171.50 → 176.38 | 62.93 → 64.02 → 62.93 → 62.93 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 36.119 → 0.000 → 0.000 | 154.79 → 216.76 → 979.44 → 1205.15 | 44 → 125 → 39 → 41 | 105 → 101 → 43 → 51 | 423 → 0 → 33 → 19 | 1761.99 → 2068.59 → 1864.63 → 1001.68 | 130.83 → 104.63 → 31.50 → 33.60 |

Values run kernel → run 13b → run 14a → run 14c. The kernel and run 14c columns use the current posted replay and independent comparison, including the same-run release plan timings. Historical values come from the published run 14a comparison. Non-cutting time is posted fed links plus rapids, including retracts in whichever bucket matches their command.

The production replay measures each sample path in chronological order. The table reports the two prototype levels.

- Mold L11 misses posted cycle, reachable residue, pocket residue, total residue, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes.
- Manifold L5 misses reversals, reachable residue, pocket residue, total residue, independent replay, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes.

## Mold L11

| Level | Trace ms | Field ms | Check ms | Engagement replay ms | Final link checks ms | Candidate trials | Chord checks | Exact front trials | Field reported complete | All solved attempts | Omitted cut chords | Omitted cut mm | Omitted entry chords |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Mold L11 | 13.58 | 187.81 | 126.61 | 971.56 | 1042.61 | 779 | 18508 | 264 | 0 | 1 | 33 | 12.68 | 0 |

The chronological certifier recorded 7 blocked arrivals and rejected 0 cut chords during cut replay. The planner recorded 17.724 mm of finishing allowance.

| Region | Open | Last u | Accepted chains | Wall branches | Complete |
| --- | --- | --- | --- | --- | --- |
| 0 | True | 0.947145 | 55 | 11 | False |

### Funnel residue

Reachable residue is the independent R/64 raster clipped to the same two chart-coordinate windows for both paths. The west edge is one cutter radius west of the boss's east pole and the east edge is the block's west face. The north and south limits are the ends of that straight face. The neck station splits the windows.

| Funnel | X range mm | Y range mm | Kernel mm² | Run 14c mm² | Gate |
| --- | --- | --- | --- | --- | --- |
| South | 38.370–56.670 | 2.000–42.075 | 71.759 | 348.573 | Fail |
| North | 38.370–56.670 | 42.075–82.000 | 71.494 | 391.587 | Fail |

### Air fraction by emitted pass

The independent engagement replay samples emitted cutting at R/64. The cutoff is 22.786°. 37 of 69 emitted passes have more than half their cut length below this angle. Chord indices are inclusive destination indices. The table scores cutting chords.

| Pass | Emitted chords | Family | Cut mm | Below half aim mm | Below half aim % |
| --- | --- | --- | --- | --- | --- |
| 1 | 2411–2445 | one way offset | 13.126 | 9.730 | 74.1 |
| 2 | 2449–2483 | one way offset | 13.126 | 0.832 | 6.3 |
| 3 | 2487–2490 | corner peel | 0.891 | 0.669 | 75.0 |
| 4 | 2494–2497 | corner peel | 0.891 | 0.669 | 75.0 |
| 5 | 2504–2576 | offset ring | 29.899 | 23.140 | 77.4 |
| 6 | 2583–2654 | offset ring | 29.352 | 23.088 | 78.7 |
| 7 | 2661–2781 | offset ring | 50.423 | 20.984 | 41.6 |
| 8 | 2785–2916 | offset ring | 54.201 | 23.939 | 44.2 |
| 9 | 2920–3101 | offset ring | 74.797 | 21.791 | 29.1 |
| 10 | 3108–3281 | offset ring | 72.166 | 21.881 | 30.3 |
| 11 | 3285–3708 | offset ring | 174.811 | 61.799 | 35.4 |
| 12 | 3715–4142 | offset ring | 176.164 | 52.139 | 29.6 |
| 13 | 4149–4575 | offset ring | 175.759 | 41.385 | 23.5 |
| 14 | 4582–5007 | offset ring | 175.330 | 31.241 | 17.8 |
| 15 | 5014–5435 | offset ring | 173.685 | 22.751 | 13.1 |
| 16 | 5442–5860 | offset ring | 172.405 | 18.156 | 10.5 |
| 17 | 5867–6276 | offset ring | 168.742 | 16.016 | 9.5 |
| 18 | 6283–6691 | offset ring | 168.386 | 18.553 | 11.0 |
| 19 | 6698–7094 | offset ring | 163.507 | 15.550 | 9.5 |
| 20 | 7101–7119 | offset ring | 7.575 | 7.575 | 100.0 |
| 21 | 7126–7150 | offset ring | 10.046 | 10.046 | 100.0 |
| 22 | 7154–7548 | offset ring | 162.494 | 17.272 | 10.6 |
| 23 | 7552–7941 | offset ring | 160.629 | 18.005 | 11.2 |
| 24 | 7948–7971 | offset ring | 9.728 | 9.728 | 100.0 |
| 25 | 7978–8001 | offset ring | 9.728 | 9.728 | 100.0 |
| 26 | 8008–8389 | offset ring | 157.304 | 16.866 | 10.7 |
| 27 | 8396–8774 | offset ring | 155.955 | 18.008 | 11.5 |
| 28 | 8781–8804 | offset ring | 9.675 | 9.675 | 100.0 |
| 29 | 8811–8832 | offset ring | 8.873 | 8.873 | 100.0 |
| 30 | 8836–9209 | offset ring | 153.939 | 18.401 | 12.0 |
| 31 | 9213–9581 | offset ring | 151.839 | 18.145 | 12.0 |
| 32 | 9585–9945 | offset ring | 148.661 | 16.822 | 11.3 |
| 33 | 9949–9969 | offset ring | 8.489 | 8.092 | 95.3 |
| 34 | 9977–9998 | offset ring | 8.915 | 8.915 | 100.0 |
| 35 | 10002–10362 | offset ring | 148.693 | 18.468 | 12.4 |
| 36 | 10366–10369 | offset ring | 1.653 | 1.653 | 100.0 |
| 37 | 10373–10373 | unclassified | 4.723 | 4.723 | 100.0 |
| 38 | 10374–10719 | offset ring | 142.645 | 20.015 | 14.0 |
| 39 | 10723–11063 | offset ring | 140.581 | 89.075 | 63.4 |
| 40 | 11070–11079 | offset ring | 3.905 | 3.200 | 81.9 |
| 41 | 11083–11091 | offset ring | 3.693 | 3.693 | 100.0 |
| 42 | 11095–11426 | offset ring | 136.942 | 89.479 | 65.3 |
| 43 | 11433–11450 | offset ring | 7.210 | 7.210 | 100.0 |
| 44 | 11454–11784 | offset ring | 136.635 | 90.470 | 66.2 |
| 45 | 11785–11804 | offset ring | 7.814 | 7.728 | 98.9 |
| 46 | 11808–11820 | offset ring | 5.095 | 4.471 | 87.7 |
| 47 | 11824–12153 | offset ring | 136.136 | 73.002 | 53.6 |
| 48 | 12154–12169 | offset ring | 6.129 | 2.799 | 45.7 |
| 49 | 12176–12181 | offset ring | 2.451 | 2.451 | 100.0 |
| 50 | 12185–12228 | offset ring | 17.962 | 7.040 | 39.2 |
| 51 | 12232–12238 | offset ring | 2.789 | 2.789 | 100.0 |
| 52 | 12242–12242 | unclassified | 6.000 | 6.000 | 100.0 |
| 53 | 12243–12259 | offset ring | 6.868 | 1.453 | 21.2 |
| 54 | 12266–12266 | unclassified | 2.143 | 2.143 | 100.0 |
| 55 | 12267–12273 | offset ring | 2.559 | 1.400 | 54.7 |
| 56 | 12280–12280 | unclassified | 6.795 | 6.795 | 100.0 |
| 57 | 12281–12297 | offset ring | 6.808 | 2.937 | 43.1 |
| 58 | 12301–12301 | unclassified | 2.683 | 1.480 | 55.2 |
| 59 | 12302–12305 | offset ring | 1.524 | 1.524 | 100.0 |
| 60 | 12309–12309 | unclassified | 0.600 | 0.600 | 100.0 |
| 61 | 12310–12320 | offset ring | 4.142 | 1.649 | 39.8 |
| 62 | 12324–12330 | offset ring | 3.507 | 2.261 | 64.5 |
| 63 | 12334–12343 | offset ring | 4.854 | 2.223 | 45.8 |
| 64 | 12350–12350 | unclassified | 0.600 | 0.600 | 100.0 |
| 65 | 12351–12502 | wall offset | 59.759 | 3.744 | 6.3 |
| 66 | 12509–12516 | wall offset | 2.673 | 2.673 | 100.0 |
| 67 | 12520–12520 | unclassified | 1.500 | 1.500 | 100.0 |
| 68 | 12521–12536 | wall offset | 6.598 | 1.485 | 22.5 |
| 69 | 12540–13037 | wall offset | 178.675 | 41.941 | 23.5 |

[Before and after](mold/mold-level-11-before-after.png) · [Machinist view](mold/machinist-level-11.png)

## Manifold L5

| Level | Trace ms | Field ms | Check ms | Engagement replay ms | Final link checks ms | Candidate trials | Chord checks | Exact front trials | Field reported complete | All solved attempts | Omitted cut chords | Omitted cut mm | Omitted entry chords |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Manifold L5 | 9.94 | 128.63 | 86.14 | 430.37 | 166.39 | 390 | 6452 | 390 | 0 | 3 | 25 | 10.98 | 0 |

The chronological certifier recorded 4 blocked arrivals and rejected 0 cut chords during cut replay. The planner recorded 1.952 mm of finishing allowance.

| Region | Open | Last u | Accepted chains | Wall branches | Complete |
| --- | --- | --- | --- | --- | --- |
| 3 | False | 0.994568 | 34 | 2 | False |
| 2 | False | 0.822261 | 11 | 1 | False |
| 0 | True | 0.967580 | 12 | 2 | False |

### Bridge clearance

| Bridge | Kernel cleared mm² | Run 14c cleared mm² | Gate |
| --- | --- | --- | --- |
| South | 17.376 | 0.000 | Fail |
| North | 26.209 | 0.000 | Fail |
| Total | 43.585 | 0.000 | Fail |

The readback uses the same bridge patches as run 14a. [Bridge evidence](manifold/bridge-reach.json)

### Air fraction by emitted pass

The independent engagement replay samples emitted cutting at R/64. The cutoff is 22.786°. 38 of 63 emitted passes have more than half their cut length below this angle. Chord indices are inclusive destination indices. The table scores cutting chords.

| Pass | Emitted chords | Family | Cut mm | Below half aim mm | Below half aim % |
| --- | --- | --- | --- | --- | --- |
| 1 | 767–830 | spiral to offset | 19.892 | 10.355 | 52.1 |
| 2 | 831–870 | spiral to offset | 21.221 | 7.568 | 35.7 |
| 3 | 871–913 | spiral to offset | 22.672 | 6.451 | 28.5 |
| 4 | 914–960 | spiral to offset | 24.718 | 4.929 | 19.9 |
| 5 | 961–1010 | spiral to offset | 26.715 | 7.406 | 27.7 |
| 6 | 1011–1062 | spiral to offset | 28.125 | 14.236 | 50.6 |
| 7 | 1063–1117 | spiral to offset | 29.857 | 15.154 | 50.8 |
| 8 | 1118–1175 | spiral to offset | 31.182 | 19.273 | 61.8 |
| 9 | 1176–1235 | spiral to offset | 32.311 | 23.044 | 71.3 |
| 10 | 1239–1280 | offset ring | 22.562 | 16.895 | 74.9 |
| 11 | 1284–1312 | offset ring | 15.670 | 10.377 | 66.2 |
| 12 | 1316–1341 | offset ring | 13.033 | 6.858 | 52.6 |
| 13 | 1345–1368 | offset ring | 12.125 | 5.543 | 45.7 |
| 14 | 1372–1396 | offset ring | 12.868 | 6.353 | 49.4 |
| 15 | 1400–1424 | offset ring | 12.677 | 6.131 | 48.4 |
| 16 | 1428–1453 | offset ring | 13.254 | 6.774 | 51.1 |
| 17 | 1457–1487 | offset ring | 14.530 | 8.508 | 58.6 |
| 18 | 1491–1522 | offset ring | 14.861 | 8.815 | 59.3 |
| 19 | 1529–1529 | unclassified | 1.020 | 0.556 | 54.5 |
| 20 | 1530–1540 | offset ring | 6.089 | 0.741 | 12.2 |
| 21 | 1544–1576 | offset ring | 16.057 | 9.856 | 61.4 |
| 22 | 1580–1605 | offset ring | 13.297 | 6.594 | 49.6 |
| 23 | 1609–1634 | offset ring | 13.212 | 6.580 | 49.8 |
| 24 | 1641–1658 | offset ring | 9.740 | 3.009 | 30.9 |
| 25 | 1662–1685 | offset ring | 12.002 | 5.553 | 46.3 |
| 26 | 1689–1715 | offset ring | 13.680 | 7.139 | 52.2 |
| 27 | 1719–1744 | offset ring | 13.452 | 6.358 | 47.3 |
| 28 | 1748–1773 | offset ring | 13.366 | 6.740 | 50.4 |
| 29 | 1777–1802 | offset ring | 13.365 | 6.578 | 49.2 |
| 30 | 1806–1832 | offset ring | 13.789 | 7.197 | 52.2 |
| 31 | 1836–1862 | offset ring | 13.818 | 6.484 | 46.9 |
| 32 | 1869–1869 | unclassified | 8.238 | 7.863 | 95.5 |
| 33 | 1870–1884 | offset ring | 8.353 | 1.490 | 17.8 |
| 34 | 1888–1894 | offset ring | 2.972 | 1.575 | 53.0 |
| 35 | 1901–1901 | unclassified | 6.000 | 6.000 | 100.0 |
| 36 | 1902–1933 | wall offset | 6.938 | 4.637 | 66.8 |
| 37 | 1940–1953 | wall offset | 5.520 | 5.520 | 100.0 |
| 38 | 1957–1969 | wall offset | 2.520 | 2.447 | 97.1 |
| 39 | 2737–2800 | spiral to offset | 19.677 | 12.798 | 65.0 |
| 40 | 2801–2841 | spiral to offset | 21.759 | 3.168 | 14.6 |
| 41 | 2842–2886 | spiral to offset | 24.013 | 3.180 | 13.2 |
| 42 | 2887–2935 | spiral to offset | 26.078 | 6.073 | 23.3 |
| 43 | 2936–2988 | spiral to offset | 28.116 | 9.261 | 32.9 |
| 44 | 2989–3044 | spiral to offset | 29.876 | 14.351 | 48.0 |
| 45 | 3045–3103 | spiral to offset | 31.594 | 17.114 | 54.2 |
| 46 | 3104–3164 | spiral to offset | 32.812 | 23.288 | 71.0 |
| 47 | 3165–3227 | spiral to offset | 34.271 | 22.739 | 66.3 |
| 48 | 3231–3247 | offset ring | 8.551 | 6.052 | 70.8 |
| 49 | 3251–3271 | wall offset | 6.115 | 3.119 | 51.0 |
| 50 | 3278–3297 | offset ring | 8.100 | 7.710 | 95.2 |
| 51 | 3304–3324 | offset ring | 8.513 | 8.513 | 100.0 |
| 52 | 3329–3329 | unclassified | 0.300 | 0.300 | 100.0 |
| 53 | 3330–3350 | offset ring | 8.513 | 8.513 | 100.0 |
| 54 | 3357–3381 | offset ring | 10.091 | 9.077 | 90.0 |
| 55 | 3385–3405 | offset ring | 8.228 | 5.606 | 68.1 |
| 56 | 3412–3423 | offset ring | 4.722 | 1.336 | 28.3 |
| 57 | 3427–3434 | offset ring | 3.238 | 3.076 | 95.0 |
| 58 | 3441–3458 | offset ring | 7.227 | 3.563 | 49.3 |
| 59 | 3465–3475 | offset ring | 4.350 | 0.936 | 21.5 |
| 60 | 3482–3484 | offset ring | 1.219 | 1.219 | 100.0 |
| 61 | 3488–3495 | offset ring | 3.236 | 3.236 | 100.0 |
| 62 | 3496–3500 | offset ring | 1.612 | 1.142 | 70.9 |
| 63 | 3501–3984 | wall offset | 185.650 | 16.771 | 9.0 |

[Before and after](manifold/manifold-level-5-before-after.png) · [Machinist view](manifold/machinist-level-5.png)
