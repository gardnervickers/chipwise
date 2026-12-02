# S5 run 4 before and after metrics

Revs are in-cut reversals. Returns are station returns. The engagement percentiles weight engaged cut length. Low-load share uses cut length excluding the tagged wall contour. The before dump has no tagged wall contour. Per-level kernel times are isolated production chains. Kernel totals time the full production operation. Spike totals sum level times.

## Bracket

Estimated cycle 827.98 → 411.47 s (-50.3%). Before engaged cut 10,919.8 mm. After median engagement 0.94× aim.

| Level | Revs | Returns | Short passes | Short run s | Lifts | Crossing leads | Eng p50/p95/max / aim ° | Finish % | Cut mm | Low-load mm (%) | Wall mm | Reachable mm² | Total residue mm² | Cycle s | Kernel → spike ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 | 10 → 0 | 169 → 2 | 455 → 0 | 13.12 → 0.00 | 107 → 4 | 129 → 0 | 40.0/45.0/49.5 / 45.6 → 44.5/45.5/50.0 / 45.6 | 0.00% → 0.00% | 2,648.6 → 2,711.9 | 306.2 (11.56%) → 425.4 (18.20%) | 0.0 → 374.0 | 17.26 → 13.39 | 539.29 → 529.93 | 128.77 → 95.97 | 417.75 → 350.28 |
| 1 | 13 → 0 | 186 → 2 | 468 → 0 | 12.76 → 0.00 | 87 → 4 | 219 → 0 | 40.0/45.0/49.0 / 45.6 → 44.5/45.5/50.0 / 45.6 | 0.00% → 0.00% | 2,662.8 → 2,711.9 | 305.7 (11.48%) → 425.4 (18.20%) | 0.0 → 374.0 | 14.96 → 13.39 | 332.97 → 325.91 | 146.58 → 95.43 | 467.56 → 334.89 |
| 2 | 6 → 0 | 57 → 2 | 322 → 0 | 15.03 → 0.00 | 62 → 2 | 138 → 0 | 34.0/44.0/49.0 / 45.6 → 46.0/46.0/50.0 / 45.6 | 0.00% → 0.00% | 2,604.3 → 1,572.5 | 1,290.2 (49.54%) → 283.8 (23.68%) | 0.0 → 374.0 | 13.97 → 13.39 | 326.14 → 325.56 | 140.00 → 61.90 | 535.37 → 198.26 |
| 3 | 12 → 0 | 91 → 0 | 357 → 0 | 8.83 → 0.00 | 58 → 1 | 184 → 0 | 39.5/45.0/49.0 / 45.6 → 43.0/44.0/48.5 / 45.6 | 0.00% → 0.00% | 1,449.4 → 1,531.5 | 303.4 (20.93%) → 143.8 (12.85%) | 0.0 → 413.0 | 0.00 → 0.00 | 11.49 → 0.28 | 116.58 → 46.58 | 446.82 → 117.10 |
| 4 | 8 → 0 | 101 → 0 | 397 → 0 | 10.75 → 0.00 | 56 → 1 | 256 → 0 | 36.0/44.5/49.0 / 45.6 → 43.0/44.0/48.5 / 45.6 | 0.00% → 0.00% | 1,559.6 → 1,531.5 | 315.3 (20.22%) → 143.8 (12.85%) | 0.0 → 413.0 | 0.00 → 0.00 | 10.87 → 0.27 | 135.28 → 46.80 | 548.94 → 118.61 |
| 5 | 3 → 0 | 53 → 0 | 213 → 0 | 8.55 → 0.00 | 39 → 0 | 89 → 0 | 36.5/44.5/49.0 / 45.6 → 42.5/43.0/43.0 / 45.6 | 0.00% → 0.00% | 1,404.5 → 1,001.8 | 844.4 (60.12%) → 130.5 (22.17%) | 0.0 → 413.0 | 0.00 → 0.00 | 2.01 → 0.00 | 103.12 → 36.85 | 515.89 → 28.49 |
| 6 | 5 → 0 | 137 → 0 | 205 → 0 | 7.10 → 0.00 | 15 → 1 | 10 → 0 | 33.0/43.5/47.0 / 45.6 → 20.5/43.5/48.5 / 45.6 | 0.00% → 0.00% | 922.1 → 1,039.2 | 244.9 (26.56%) → 108.0 (17.61%) | 0.0 → 426.1 | 0.00 → 0.00 | 18.91 → 0.54 | 57.66 → 27.95 | 329.74 → 134.56 |
| **Total** | 57 → 0 | 794 → 6 | 2,417 → 0 | 76.15 → 0.00 | 424 → 13 | 1,025 → 0 | 38.5/44.5/49.5 / 45.6 → 43.0/46.0/50.0 / 45.6 | 0.00% → 0.00% | 13,251.3 → 12,100.2 | 3,610.1 (27.24%) → 1,660.6 (17.83%) | 0.0 → 2,787.3 | 46.20 → 40.16 | 1,241.68 → 1,182.48 | 827.98 → 411.47 | 3,277.25 → 1,282.19 |

Independent replay recorded zero safety violations on all 7 levels.

Planner paths and gaps

- Spiral revolutions 5. level 0 (1), level 1 (1), level 3 (1), level 4 (1), level 6 (1).
- Reused entry chords 0.
- Notch cleanup passes 9. level 0 (3), level 1 (3), level 2 (3).
- Open strip down returns 57. level 0 (16), level 1 (16), level 2 (10), level 3 (5), level 4 (5), level 5 (5).
- Open strip passes 63. level 0 (17), level 1 (17), level 2 (11), level 3 (6), level 4 (6), level 5 (6).
- `wall_patch` with 20 event(s) on levels 0, 1, 2, 3, 4, 6. localized partial wall approach reduced engagement. First on level 0 near (5.00, -3.44).
- `below_planning_raster_resolution` with 182 event(s) on levels 0, 1, 3, 4, 6. fine replay found residue between occupied planning samples. 1.65 mm² total. Largest patch 0.03 mm² on level 6 near (122.30, 74.67).
- `uncut_stock` with 3 event(s) on levels 0, 1, 2. engagement above normal ceiling. 40.16 mm² total. Largest patch 13.39 mm² on level 0 near (4.55, 41.95).
- `uncut_stock` with 11 event(s) on levels 0, 1, 3, 4, 6. the checked passes did not sweep this reachable stock. 0.10 mm² total. Largest patch 0.01 mm² on level 0 near (4.55, 80.30).
- `unreachable_stock` with 10 event(s) on levels 0, 1, 2, 3, 4. no legal centre can reach this stock with the cutter footprint. 1,140.57 mm² total. Largest patch 312.17 mm² on level 0 near (18.70, 41.95).
- Level 0 has 13.40 mm² across 3 reachable uncut patches. Largest 13.39 mm² near (4.55, 41.95) with reason `engagement above normal ceiling`.
- Level 1 has 13.40 mm² across 3 reachable uncut patches. Largest 13.39 mm² near (4.55, 41.95) with reason `engagement above normal ceiling`.
- Level 2 has 13.39 mm² across 1 reachable uncut patches. Largest 13.39 mm² near (4.55, 41.95) with reason `engagement above normal ceiling`.
- Level 3 has 0.02 mm² across 2 reachable uncut patches. Largest 0.01 mm² near (4.55, 80.30) with reason `the checked passes did not sweep this reachable stock`.
- Level 4 has 0.02 mm² across 2 reachable uncut patches. Largest 0.01 mm² near (4.55, 80.30) with reason `the checked passes did not sweep this reachable stock`.
- Level 6 has 0.03 mm² across 3 reachable uncut patches. Largest 0.01 mm² near (119.67, 80.11) with reason `the checked passes did not sweep this reachable stock`.

Paired views [bracket level 3](bracket/bracket-level-3-before-after.png), [bracket level 4](bracket/bracket-level-4-before-after.png). [Full comparison](bracket/metrics.json).

## Manifold

Estimated cycle 1287.69 → 255.49 s (-80.2%). Before engaged cut 17,403.1 mm. After median engagement 0.77× aim.

| Level | Revs | Returns | Short passes | Short run s | Lifts | Crossing leads | Eng p50/p95/max / aim ° | Finish % | Cut mm | Low-load mm (%) | Wall mm | Reachable mm² | Total residue mm² | Cycle s | Kernel → spike ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 | 54 → 0 | 370 → 0 | 865 → 2 | 32.33 → 0.27 | 91 → 11 | 489 → 0 | 34.5/44.0/180.0 / 45.6 → 35.0/45.5/49.5 / 45.6 | 0.00% → 0.00% | 3,480.1 → 807.8 | 505.1 (14.51%) → 50.3 (6.23%) | 0.0 → 0.0 | 40.29 → 2,779.08 | 118.21 → 2,877.44 | 191.36 → 28.65 | 507.95 → 398.20 |
| 1 | 23 → 0 | 187 → 0 | 428 → 5 | 13.93 → 0.69 | 52 → 11 | 159 → 0 | 35.5/44.5/67.5 / 45.6 → 35.0/44.5/47.5 / 45.6 | 0.00% → 0.00% | 2,412.7 → 457.2 | 1,733.1 (71.83%) → 116.8 (25.56%) | 0.0 → 0.0 | 2.55 → 379.21 | 18.41 → 401.31 | 127.74 → 20.07 | 615.22 → 140.25 |
| 2 | 119 → 0 | 361 → 0 | 950 → 0 | 48.43 → 0.00 | 58 → 5 | 708 → 0 | 27.0/43.5/180.0 / 45.6 → 35.0/38.0/48.5 / 45.6 | 0.00% → 0.00% | 2,903.3 → 560.9 | 660.3 (22.74%) → 39.8 (7.09%) | 0.0 → 0.0 | 184.54 → 2,030.98 | 265.27 → 2,123.17 | 188.64 → 22.28 | 613.84 → 226.93 |
| 3 | 123 → 0 | 316 → 0 | 888 → 0 | 46.84 → 0.00 | 46 → 5 | 728 → 0 | 27.0/43.5/180.0 / 45.6 → 35.0/38.0/48.5 / 45.6 | 0.00% → 0.00% | 2,922.5 → 560.9 | 683.7 (23.39%) → 39.8 (7.09%) | 0.0 → 0.0 | 190.70 → 2,030.87 | 271.49 → 2,123.07 | 194.09 → 26.68 | 624.42 → 224.57 |
| 4 | 15 → 0 | 7 → 0 | 39 → 0 | 1.08 → 0.00 | 0 → 0 | 45 → 0 | 22.5/180.0/180.0 / 45.6 → 0.0/0.0/0.0 / 45.6 | 0.00% → 0.00% | 95.3 → 0.0 | 41.6 (43.61%) → 0.0 (0.00%) | 0.0 → 0.0 | 22.93 → 357.28 | 49.27 → 384.34 | 14.81 → 0.00 | 94.61 → 9.60 |
| 5 | 110 → 0 | 324 → 0 | 869 → 0 | 48.58 → 0.00 | 44 → 5 | 734 → 0 | 27.0/43.5/180.0 / 45.6 → 35.0/38.0/48.5 / 45.6 | 0.00% → 0.00% | 2,788.6 → 560.9 | 556.2 (19.94%) → 39.8 (7.09%) | 0.0 → 0.0 | 154.79 → 1,673.44 | 209.24 → 1,738.60 | 192.60 → 30.39 | 568.48 → 197.69 |
| 6 | 96 → 0 | 371 → 0 | 887 → 0 | 47.75 → 0.00 | 32 → 5 | 726 → 0 | 27.0/43.5/180.0 / 45.6 → 35.0/38.0/48.5 / 45.6 | 0.00% → 0.00% | 2,693.2 → 560.9 | 553.7 (20.56%) → 39.8 (7.09%) | 0.0 → 0.0 | 188.29 → 1,673.38 | 242.89 → 1,738.56 | 190.53 → 34.09 | 552.07 → 198.29 |
| 7 | 87 → 0 | 238 → 0 | 733 → 0 | 43.44 → 0.00 | 17 → 0 | 748 → 0 | 26.5/42.5/180.0 / 45.6 → 0.0/0.0/0.0 / 45.6 | 0.00% → 0.00% | 2,094.6 → 0.0 | 335.0 (15.99%) → 0.0 (0.00%) | 0.0 → 0.0 | 170.37 → 1,673.21 | 211.15 → 1,722.37 | 150.98 → 18.93 | 632.80 → 41.29 |
| 8 | 0 → 0 | 0 → 1 | 0 → 0 | 0.00 → 0.00 | 0 → 0 | 0 → 0 | 39.5/43.5/43.5 / 45.6 → 42.5/43.0/43.0 / 45.6 | 0.00% → 0.00% | 386.7 → 796.4 | 12.2 (3.17%) → 59.2 (14.22%) | 0.0 → 379.8 | 0.00 → 0.00 | 15.96 → 0.04 | 9.75 → 18.40 | 29.33 → 33.55 |
| 9 | 0 → 0 | 0 → 1 | 0 → 0 | 0.00 → 0.00 | 0 → 0 | 0 → 0 | 39.5/43.5/43.5 / 45.6 → 42.5/43.0/43.0 / 45.6 | 0.00% → 0.00% | 386.7 → 796.4 | 12.2 (3.17%) → 59.2 (14.22%) | 0.0 → 379.8 | 0.00 → 0.00 | 15.96 → 0.04 | 8.68 → 18.50 | 28.66 → 33.70 |
| 10 | 0 → 0 | 0 → 1 | 0 → 0 | 0.00 → 0.00 | 0 → 0 | 0 → 0 | 39.5/43.5/43.5 / 45.6 → 42.5/43.0/43.0 / 45.6 | 0.00% → 0.00% | 386.7 → 796.4 | 12.2 (3.17%) → 59.2 (14.22%) | 0.0 → 379.8 | 0.00 → 0.00 | 15.96 → 0.04 | 8.79 → 18.61 | 31.08 → 34.15 |
| 11 | 0 → 0 | 0 → 1 | 0 → 0 | 0.00 → 0.00 | 0 → 0 | 0 → 0 | 39.5/43.5/43.5 / 45.6 → 42.5/43.0/43.0 / 45.6 | 0.00% → 0.00% | 386.7 → 796.4 | 12.2 (3.17%) → 59.2 (14.22%) | 0.0 → 379.8 | 0.00 → 0.00 | 15.96 → 0.04 | 9.73 → 18.88 | 31.12 → 34.60 |
| **Total** | 627 → 0 | 2,174 → 4 | 5,659 → 7 | 282.36 → 0.96 | 340 → 42 | 4,337 → 0 | 28.5/43.5/180.0 / 45.6 → 35.0/43.0/49.5 / 45.6 | 0.00% → 0.00% | 20,936.8 → 6,694.1 | 5,117.6 (24.44%) → 563.2 (10.88%) | 0.0 → 1,519.4 | 954.45 → 12,597.44 | 1,449.78 → 13,108.98 | 1,287.69 → 255.49 | 4,372.34 → 1,572.82 |

Independent replay recorded zero safety violations on all 12 levels.
Levels 4, 7 emitted no planar cutting.

Planner paths and gaps

- Spiral revolutions 0.
- Reused entry chords 7468. level 0 (199), level 1 (319), level 2 (718), level 3 (1118), level 5 (1438), level 6 (1758), level 7 (1918).
- Notch cleanup passes 0.
- Open strip down returns 0.
- Open strip passes 16. level 8 (4), level 9 (4), level 10 (4), level 11 (4).
- `corner_arc` with 5 event(s) on levels 0, 1. progressive radius-limited concave corner cut. First on level 0 near (104.25, 70.60).
- `corner_arc_blocked` with 38 event(s) on levels 0, 1, 2, 3, 4, 5, 6, 7. no corner fillet passed the centre, entry, and load checks. First on level 0 near (63.63, 50.25).
- `enclosed_entry_axial_finish` with 12 event(s) on levels 0, 1, 2, 3, 5, 6, 7. reused descent with a stationary finish of at most 0.05 mm. First on level 0 near (37.32, 36.53).
- `enclosed_entry_blocked` with 16 event(s) on levels 0, 1, 2, 3, 4, 5, 6, 7. enclosed entry exceeds normal floor engagement ceiling. First on level 0 near (37.36, 37.00).
- `smaller_stepover` with 12 event(s) on levels 0, 1, 2, 3, 5, 6. the wider contour could not make a sustained cut within the guards. First on level 0 near (107.32, 75.48).
- `trochoid_blocked` with 2 event(s) on levels 0, 1. drifting circles did not meet the target on the right. First on level 0 near (90.10, 74.70).
- `trochoid_blocked` with 5 event(s) on levels 2, 3, 5, 6, 7. no cleared tangential entry or swept-clearance link. First on level 2 near (20.37, 40.60).
- `trochoid_blocked` with 9 event(s) on levels 0, 2, 3, 4, 5, 6. no legal drifting-circle ridge along the failed cut. First on level 0 near (63.63, 48.76).
- `wall_pass` with 11 event(s) on levels 0, 2, 3, 5, 6. finishing rail on the legal side of the wall. First on level 0 near (94.69, 75.40).
- `below_planning_raster_resolution` with 73 event(s) on levels 0, 1, 2, 3, 5, 6, 8, 9, 10, 11. fine replay found residue between occupied planning samples. 0.84 mm² total. Largest patch 0.08 mm² on level 0 near (95.95, 69.42).
- `uncut_stock` with 10 event(s) on levels 0, 2, 3, 4, 5, 6, 7. enclosed entry exceeds normal floor engagement ceiling. 11,888.72 mm² total. Largest patch 2,029.25 mm² on level 0 near (43.27, 37.36).
- `uncut_stock` with 24 event(s) on levels 0, 1, 2, 3, 5, 6. no admissible continuation at the minimum stepover. 44.89 mm² total. Largest patch 9.40 mm² on level 0 near (51.98, 1.64).
- `uncut_stock` with 15 event(s) on levels 0, 1, 2, 3, 5, 6. no cleared tangential entry or swept-clearance link. 831.08 mm² total. Largest patch 407.82 mm² on level 0 near (51.98, 66.89).
- `unreachable_stock` with 127 event(s) on levels 0, 1, 2, 3, 4, 5, 6, 7. no legal centre can reach this stock with the cutter footprint. 343.46 mm² total. Largest patch 6.38 mm² on level 0 near (79.36, 23.86).
- Level 0 has 2,813.40 mm² across 20 reachable uncut patches. Largest 2,029.25 mm² near (43.27, 37.36) with reason `enclosed entry exceeds normal floor engagement ceiling`.
- Level 1 has 386.72 mm² across 9 reachable uncut patches. Largest 385.44 mm² near (52.08, 66.80) with reason `no cleared tangential entry or swept-clearance link`.
- Level 2 has 2,060.12 mm² across 5 reachable uncut patches. Largest 1,684.49 mm² near (33.80, 38.48) with reason `enclosed entry exceeds normal floor engagement ceiling`.
- Level 3 has 2,059.99 mm² across 5 reachable uncut patches. Largest 1,684.36 mm² near (33.80, 38.48) with reason `enclosed entry exceeds normal floor engagement ceiling`.
- Level 4 has 359.48 mm² across 1 reachable uncut patches. Largest 359.48 mm² near (84.52, 36.98) with reason `enclosed entry exceeds normal floor engagement ceiling`.
- Level 5 has 1,700.40 mm² across 4 reachable uncut patches. Largest 1,684.26 mm² near (33.80, 38.48) with reason `enclosed entry exceeds normal floor engagement ceiling`.
- Level 6 has 1,700.36 mm² across 4 reachable uncut patches. Largest 1,684.21 mm² near (33.80, 38.48) with reason `enclosed entry exceeds normal floor engagement ceiling`.
- Level 7 has 1,684.21 mm² across 1 reachable uncut patches. Largest 1,684.21 mm² near (33.80, 38.48) with reason `enclosed entry exceeds normal floor engagement ceiling`.

Paired views [manifold level 5](manifold/manifold-level-5-before-after.png), [manifold level 6](manifold/manifold-level-6-before-after.png). [Full comparison](manifold/metrics.json).

## Mold

Estimated cycle 877.67 → 1301.38 s (+48.3%). Before engaged cut 13,020.7 mm. After median engagement 0.97× aim.

| Level | Revs | Returns | Short passes | Short run s | Lifts | Crossing leads | Eng p50/p95/max / aim ° | Finish % | Cut mm | Low-load mm (%) | Wall mm | Reachable mm² | Total residue mm² | Cycle s | Kernel → spike ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 | 20 → 0 | 2 → 0 | 31 → 0 | 0.95 → 0.00 | 2 → 74 | 20 → 0 | 28.0/55.5/180.0 / 45.6 → 44.5/46.5/50.0 / 45.6 | 0.00% → 0.00% | 306.3 → 3,258.8 | 37.6 (12.27%) → 226.6 (6.95%) | 0.0 → 0.0 | 5,479.14 → 782.75 | 5,520.40 → 826.38 | 11.63 → 121.89 | 30.69 → 787.97 |
| 1 | 18 → 0 | 2 → 0 | 25 → 0 | 0.98 → 0.00 | 0 → 74 | 9 → 0 | 28.0/77.5/180.0 / 45.6 → 44.5/46.5/50.0 / 45.6 | 0.00% → 0.00% | 275.9 → 3,258.8 | 26.3 (9.55%) → 226.6 (6.95%) | 0.0 → 0.0 | 5,471.19 → 750.80 | 5,515.04 → 797.16 | 10.17 → 110.00 | 30.22 → 820.84 |
| 2 | 20 → 0 | 4 → 0 | 29 → 0 | 1.04 → 0.00 | 0 → 74 | 17 → 0 | 28.0/94.0/180.0 / 45.6 → 44.5/46.5/50.0 / 45.6 | 0.00% → 0.00% | 241.7 → 3,258.1 | 26.9 (11.11%) → 226.0 (6.94%) | 0.0 → 0.0 | 5,463.46 → 716.79 | 5,507.27 → 763.22 | 9.81 → 110.35 | 50.18 → 818.57 |
| 3 | 39 → 0 | 24 → 0 | 339 → 0 | 9.91 → 0.00 | 104 → 74 | 182 → 0 | 40.0/45.0/180.0 / 45.6 → 44.5/46.5/50.0 / 45.6 | 0.00% → 0.00% | 4,176.9 → 3,258.8 | 277.3 (6.64%) → 226.6 (6.95%) | 0.0 → 0.0 | 47.29 → 682.03 | 76.79 → 726.24 | 173.72 → 117.95 | 475.74 → 812.84 |
| 4 | 20 → 0 | 1 → 0 | 24 → 0 | 1.06 → 0.00 | 0 → 74 | 15 → 0 | 27.0/132.5/180.0 / 45.6 → 44.5/46.5/50.0 / 45.6 | 0.00% → 0.00% | 182.2 → 3,258.8 | 44.7 (24.53%) → 226.6 (6.95%) | 0.0 → 0.0 | 5,450.50 → 643.45 | 5,493.06 → 687.75 | 8.90 → 110.72 | 33.27 → 797.06 |
| 5 | 15 → 0 | 4 → 0 | 44 → 0 | 1.00 → 0.00 | 0 → 74 | 37 → 0 | 27.5/152.0/180.0 / 45.6 → 44.5/46.5/50.0 / 45.6 | 0.00% → 0.00% | 116.7 → 3,258.1 | 20.5 (17.55%) → 226.0 (6.94%) | 0.0 → 0.0 | 5,442.86 → 603.44 | 5,485.19 → 647.66 | 8.52 → 111.13 | 61.85 → 779.12 |
| 6 | 0 → 0 | 3 → 0 | 14 → 0 | 2.55 → 0.00 | 25 → 3 | 24 → 0 | 38.0/45.0/48.0 / 45.6 → 34.5/42.0/49.0 / 45.6 | 0.00% → 0.00% | 2,872.1 → 406.1 | 2,611.0 (90.91%) → 81.6 (20.09%) | 0.0 → 0.0 | 0.00 → 0.00 | 0.00 → 0.00 | 87.25 → 10.49 | 212.69 → 141.58 |
| 7 | 8 → 0 | 4 → 0 | 59 → 1 | 1.73 → 0.25 | 0 → 80 | 15 → 0 | 33.0/165.0/180.0 / 45.6 → 43.5/47.0/50.0 / 45.6 | 0.00% → 0.00% | 65.5 → 2,543.7 | 14.3 (21.88%) → 244.8 (9.62%) | 0.0 → 0.0 | 5,066.20 → 1,782.33 | 5,111.20 → 1,828.50 | 8.04 → 98.07 | 57.63 → 1,022.95 |
| 8 | 15 → 0 | 48 → 0 | 237 → 1 | 3.28 → 0.17 | 0 → 71 | 174 → 0 | 26.0/159.0/180.0 / 45.6 → 44.0/46.5/50.0 / 45.6 | 0.00% → 0.00% | 68.6 → 2,274.1 | 30.4 (44.41%) → 209.0 (9.19%) | 0.0 → 0.0 | 4,869.82 → 1,680.71 | 4,918.13 → 1,731.09 | 14.62 → 89.48 | 129.07 → 887.52 |
| 9 | 16 → 0 | 66 → 0 | 153 → 4 | 2.64 → 1.04 | 0 → 69 | 120 → 0 | 20.5/152.0/180.0 / 45.6 → 44.0/46.5/50.0 / 45.6 | 0.00% → 0.00% | 52.0 → 2,248.9 | 21.8 (41.96%) → 188.6 (8.39%) | 0.0 → 0.0 | 4,779.84 → 1,554.58 | 4,829.26 → 1,605.12 | 11.04 → 88.98 | 92.46 → 824.52 |
| 10 | 14 → 0 | 4 → 0 | 57 → 1 | 0.99 → 0.14 | 0 → 74 | 42 → 0 | 21.0/152.0/180.0 / 45.6 → 44.0/46.5/50.0 / 45.6 | 0.00% → 0.00% | 27.1 → 2,326.4 | 11.5 (42.41%) → 239.2 (10.28%) | 0.0 → 0.0 | 4,713.46 → 1,419.55 | 4,763.36 → 1,470.67 | 6.56 → 95.57 | 94.39 → 925.06 |
| 11 | 40 → 0 | 306 → 0 | 759 → 3 | 26.95 → 0.25 | 108 → 78 | 340 → 0 | 38.5/45.0/180.0 / 45.6 → 43.5/46.5/50.0 / 45.6 | 0.00% → 0.00% | 3,698.4 → 2,281.4 | 387.2 (10.47%) → 242.1 (10.61%) | 0.0 → 0.0 | 287.04 → 1,545.59 | 320.29 → 1,596.64 | 206.89 → 98.12 | 925.53 → 1,001.47 |
| 12 | 29 → 0 | 141 → 0 | 527 → 2 | 23.99 → 0.14 | 75 → 63 | 274 → 0 | 38.5/44.5/49.0 / 45.6 → 44.0/46.5/50.0 / 45.6 | 0.00% → 0.00% | 3,341.7 → 1,729.4 | 878.3 (26.28%) → 180.8 (10.45%) | 0.0 → 0.0 | 122.62 → 827.23 | 193.46 → 898.07 | 191.68 → 78.83 | 3,386.68 → 341.73 |
| 13 | 23 → 0 | 89 → 0 | 312 → 0 | 9.43 → 0.00 | 54 → 5 | 120 → 0 | 25.5/43.5/180.0 / 45.6 → 35.0/41.5/48.5 / 45.6 | 0.00% → 0.00% | 952.1 → 631.5 | 311.6 (32.73%) → 40.5 (6.42%) | 0.0 → 0.0 | 5.33 → 195.16 | 40.61 → 258.93 | 95.77 → 21.91 | 473.63 → 160.14 |
| 14 | 21 → 0 | 15 → 0 | 38 → 0 | 1.33 → 0.00 | 7 → 5 | 60 → 0 | 7.0/180.0/180.0 / 45.6 → 35.0/41.5/42.0 / 45.6 | 0.00% → 0.00% | 96.9 → 753.3 | 80.2 (82.76%) → 160.5 (21.30%) | 0.0 → 0.0 | 624.46 → 304.18 | 688.51 → 369.05 | 14.74 → 19.76 | 81.82 → 207.06 |
| 15 | 0 → 0 | 0 → 0 | 0 → 0 | 0.00 → 0.00 | 0 → 0 | 0 → 0 | 0.0/0.0/0.0 / 45.6 → 0.0/0.0/0.0 / 45.6 | 0.00% → 0.00% | 0.0 → 0.0 | 0.0 (0.00%) → 0.0 (0.00%) | 0.0 → 0.0 | 0.00 → 0.00 | 209.57 → 209.57 | 0.00 → 0.00 | — → 3.71 |
| 16 | 0 → 0 | 0 → 0 | 0 → 0 | 0.00 → 0.00 | 0 → 0 | 0 → 0 | 43.5/43.5/43.5 / 45.6 → 13.0/43.0/46.0 / 45.6 | 0.00% → 0.00% | 426.6 → 870.5 | 12.2 (2.87%) → 19.9 (4.42%) | 0.0 → 419.8 | 0.00 → 0.00 | 41.76 → 6.18 | 18.34 → 18.15 | 186.38 → 28.95 |
| **Total** | 298 → 0 | 713 → 0 | 2,648 → 12 | 87.82 → 1.98 | 375 → 892 | 1,449 → 0 | 39.0/45.0/180.0 / 45.6 → 44.0/46.5/50.0 / 45.6 | 0.00% → 0.00% | 16,900.8 → 35,616.9 | 4,791.9 (28.35%) → 2,965.2 (8.42%) | 0.0 → 419.8 | 47,823.22 → 13,488.58 | 48,713.91 → 14,422.23 | 877.67 → 1,301.38 | 6,575.90 → 10,361.09 |

Independent replay recorded zero safety violations on all 17 levels.
Levels 15 emitted no planar cutting.

Planner paths and gaps

- Spiral revolutions 3. level 6 (2), level 16 (1).
- Reused entry chords 2827. level 0 (120), level 1 (159), level 2 (199), level 3 (199), level 4 (239), level 5 (239), level 7 (265), level 8 (359), level 9 (419), level 10 (571), level 11 (23), level 13 (35).
- Notch cleanup passes 0.
- Open strip down returns 0.
- Open strip passes 0.
- `closed_front_spiral` with 2 event(s) on levels 6. tangential blend completed a loaded closed front. First on level 6 near (20.69, 30.13).
- `corner_arc_blocked` with 56 event(s) on levels 0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14. no corner fillet passed the centre, entry, and load checks. First on level 0 near (95.41, 18.42).
- `enclosed_entry_above_level` with 2 event(s) on levels 12, 16. production entry ends above this dumped level. First on level 12 near (82.07, 52.00).
- `enclosed_entry_axial_finish` with 12 event(s) on levels 0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 13. reused descent with a stationary finish of at most 0.05 mm. First on level 0 near (84.97, 51.53).
- `enclosed_entry_blocked` with 14 event(s) on levels 0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 13, 14. enclosed entry exceeds normal floor engagement ceiling. First on level 0 near (85.00, 52.00).
- `finish_region` with 1 event(s) on levels 6. verified sweep completes the raster component. First on level 6 near (30.43, 33.36).
- `open_edge_rail` with 1 event(s) on levels 11. straight classified open edge supports a one-way pass. First on level 11 near (7.20, 5.25).
- `smaller_stepover` with 51 event(s) on levels 0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14. the wider contour could not make a sustained cut within the guards. First on level 0 near (53.42, 88.53).
- `trochoid_blocked` with 5 event(s) on levels 0, 1, 2, 3, 4. no cleared tangential entry or swept-clearance link. First on level 0 near (75.96, 52.43).
- `trochoid_blocked` with 33 event(s) on levels 0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14. no legal drifting-circle ridge along the failed cut. First on level 0 near (95.41, 18.42).
- `wall_pass` with 31 event(s) on levels 0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14. finishing rail on the legal side of the wall. First on level 0 near (69.87, -4.39).
- `wall_pass_blocked` with 1 event(s) on levels 15. no cleared entrance for the wall contour. First on level 15 near (57.00, 89.14).
- `below_planning_raster_resolution` with 225 event(s) on levels 0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14. fine replay found residue between occupied planning samples. 92.54 mm² total. Largest patch 14.90 mm² on level 14 near (112.36, 41.67).
- `uncut_stock` with 14 event(s) on levels 0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 13, 14. enclosed entry exceeds normal floor engagement ceiling. 3,189.38 mm² total. Largest patch 391.48 mm² on level 3 near (86.95, 20.02).
- `uncut_stock` with 100 event(s) on levels 0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 13, 14. no admissible continuation at the minimum stepover. 6,039.58 mm² total. Largest patch 1,235.50 mm² on level 7 near (46.83, 40.92).
- `uncut_stock` with 23 event(s) on levels 0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14. no cleared tangential entry or swept-clearance link. 4,088.43 mm² total. Largest patch 413.35 mm² on level 0 near (86.95, 20.02).
- `uncut_stock` with 1 event(s) on levels 12. the checked passes did not sweep this reachable stock. 426.89 mm² total. Largest patch 426.89 mm² on level 12 near (49.55, 60.80).
- `unreachable_stock` with 274 event(s) on levels 0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16. no legal centre can reach this stock with the cutter footprint. 585.40 mm² total. Largest patch 209.57 mm² on level 15 near (86.95, 20.02).
- Level 0 has 806.73 mm² across 8 reachable uncut patches. Largest 413.35 mm² near (86.95, 20.02) with reason `no cleared tangential entry or swept-clearance link`.
- Level 1 has 776.61 mm² across 8 reachable uncut patches. Largest 407.06 mm² near (86.95, 20.02) with reason `no cleared tangential entry or swept-clearance link`.
- Level 2 has 742.45 mm² across 8 reachable uncut patches. Largest 399.34 mm² near (86.95, 20.02) with reason `no cleared tangential entry or swept-clearance link`.
- Level 3 has 705.00 mm² across 8 reachable uncut patches. Largest 391.48 mm² near (86.95, 20.02) with reason `enclosed entry exceeds normal floor engagement ceiling`.
- Level 4 has 666.25 mm² across 8 reachable uncut patches. Largest 383.84 mm² near (86.95, 20.02) with reason `no cleared tangential entry or swept-clearance link`.
- Level 5 has 625.84 mm² across 8 reachable uncut patches. Largest 376.19 mm² near (86.95, 20.02) with reason `no cleared tangential entry or swept-clearance link`.
- Level 7 has 1,791.10 mm² across 21 reachable uncut patches. Largest 1,235.50 mm² near (46.83, 40.92) with reason `no admissible continuation at the minimum stepover`.
- Level 8 has 1,692.30 mm² across 18 reachable uncut patches. Largest 1,175.72 mm² near (47.30, 43.55) with reason `no admissible continuation at the minimum stepover`.
- Level 9 has 1,580.11 mm² across 14 reachable uncut patches. Largest 1,110.16 mm² near (48.14, 45.23) with reason `no admissible continuation at the minimum stepover`.
- Level 10 has 1,430.35 mm² across 13 reachable uncut patches. Largest 1,024.46 mm² near (48.52, 45.42) with reason `no admissible continuation at the minimum stepover`.
- Level 11 has 1,556.38 mm² across 14 reachable uncut patches. Largest 1,201.47 mm² near (47.39, 40.08) with reason `no admissible continuation at the minimum stepover`.
- Level 12 has 827.18 mm² across 2 reachable uncut patches. Largest 426.89 mm² near (49.55, 60.80) with reason `the checked passes did not sweep this reachable stock`.
- Level 13 has 217.46 mm² across 4 reachable uncut patches. Largest 178.91 mm² near (91.45, 20.02) with reason `enclosed entry exceeds normal floor engagement ceiling`.
- Level 14 has 326.53 mm² across 4 reachable uncut patches. Largest 288.11 mm² near (87.05, 20.02) with reason `enclosed entry exceeds normal floor engagement ceiling`.

Paired views [mold level 11](mold/mold-level-11-before-after.png), [mold level 12](mold/mold-level-12-before-after.png). [Full comparison](mold/metrics.json).

