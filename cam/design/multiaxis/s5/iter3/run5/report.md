# S5 run5 comparison

All table values are before → after. Engagement percentiles weight engaged lateral length. Under-half includes air cuts. Low-load length is below quarter aim and excludes the tagged wall contour. Entry length includes 3D Ramp and Plunge travel. Entry max is the forward-arc angle where an entry reaches the dumped plane. Pure axial entry has no forward-arc angle. Finish percentages use lateral cut length. Kernel totals time the full production operation. Spike totals sum the individual level plans. Pocket residue is the reachable subset inside holes in the protected section. The planner gap raster and independent replay are sampled separately.

Rev/return gives in-cut reversals and station returns. Short/s gives the short-pass count and short-run seconds. Lift/cross gives lifts and crossing lead chords. Entry shows the peak projected angle and three-dimensional length. The two plan times are kernel and spike in milliseconds.

## Bracket

Estimated cycle 827.98 → 414.80 s. Aim 45.57°.
Kernel release, 1 thread. Spike release, 1 thread. Kernel level scope is isolated operation from section request through linking, and shared full-schedule work and inter-level transitions are excluded.
Reachable residue held or improved on every level.
Enclosed reachable residue held or improved on every level.
Independent replay recorded zero lateral or geometry violations across 7 levels.

| Level | Rev/return | Short/s | Lift/cross | Lateral p50/p95/max ° | Entry °/mm | Under half | Finish | Low-load mm | Reach/pocket/total mm² | Cycle s | Plan ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 | 10/169 → 0/3 | 455/13.12 → 0/0.00 | 107/129 → 3/0 | 40.0/45.0/49.5 → 44.5/45.5/50.0 | 0.0/14.3 → 0.0/57.2 | 18.17% → 32.57% | 0.00% → 0.00% | 306.2 → 425.4 | 17.26/0.00/539.29 → 13.39/0.00/529.93 | 128.77 → 97.58 | 417.75 → 385.21 |
| 1 | 13/186 → 0/3 | 468/12.76 → 0/0.00 | 87/219 → 3/0 | 40.0/45.0/49.0 → 44.5/45.5/50.0 | 0.0/0.0 → 0.0/40.8 | 18.53% → 32.57% | 0.00% → 0.00% | 305.7 → 425.4 | 14.96/0.00/332.97 → 13.39/0.00/325.91 | 146.58 → 97.15 | 467.56 → 371.89 |
| 2 | 6/57 → 0/2 | 322/15.03 → 0/0.00 | 62/138 → 2/0 | 34.0/44.0/49.0 → 46.0/46.0/50.0 | 0.0/0.0 → 0.0/32.6 | 53.88% → 44.25% | 0.00% → 0.00% | 1290.2 → 283.8 | 13.97/0.00/326.14 → 13.39/0.00/325.56 | 140.00 → 61.90 | 535.37 → 215.51 |
| 3 | 12/91 → 0/0 | 357/8.83 → 0/0.00 | 58/184 → 1/0 | 39.5/45.0/49.0 → 43.0/44.0/48.5 | 0.0/0.0 → 0.0/25.3 | 28.47% → 39.94% | 0.00% → 0.00% | 303.4 → 143.8 | 0.00/0.00/11.49 → 0.00/0.00/0.28 | 116.58 → 46.58 | 446.82 → 124.72 |
| 4 | 8/101 → 0/0 | 397/10.75 → 0/0.00 | 56/256 → 1/0 | 36.0/44.5/49.0 → 43.0/44.0/48.5 | 0.0/0.0 → 0.0/33.7 | 30.11% → 39.94% | 0.00% → 0.00% | 315.3 → 143.8 | 0.00/0.00/10.87 → 0.00/0.00/0.27 | 135.28 → 46.80 | 548.94 → 122.54 |
| 5 | 3/53 → 0/0 | 213/8.55 → 0/0.00 | 39/89 → 0/0 | 36.5/44.5/49.0 → 42.5/43.0/43.0 | 0.0/0.0 → 0.0/17.9 | 65.14% → 57.52% | 0.00% → 0.00% | 844.4 → 130.5 | 0.00/0.00/2.01 → 0.00/0.00/0.00 | 103.12 → 36.85 | 515.89 → 31.05 |
| 6 | 5/137 → 0/0 | 205/7.10 → 0/0.00 | 15/10 → 1/0 | 33.0/43.5/47.0 → 20.5/43.5/48.5 | 0.0/0.0 → 0.0/59.8 | 45.76% → 56.05% | 0.00% → 0.00% | 244.9 → 108.0 | 0.00/0.00/18.91 → 0.00/0.00/0.54 | 57.66 → 27.95 | 329.74 → 136.89 |
| **Total** | 57/794 → 0/8 | 2417/76.15 → 0/0.00 | 424/1025 → 11/0 | 38.5/44.5/49.5 → 43.0/46.0/50.0 | 0.0/14.3 → 0.0/267.4 | 34.69% → 40.04% | 0.00% → 0.00% | 3610.1 → 1660.6 | 46.20/0.00/1241.68 → 40.16/0.00/1182.48 | 827.98 → 414.80 | 3277.25 → 1387.82 |

### Planner paths

- Spiral revolutions 5. L0 1, L1 1, L3 1, L4 1, L6 1.
- Reused entry chords 0.
- Open strip passes 63. L0 17, L1 17, L2 11, L3 6, L4 6, L5 6.
- Open strip down returns 57. L0 16, L1 16, L2 10, L3 5, L4 5, L5 5.
- Notch cleanup passes 9. L0 3, L1 3, L2 3.
- Trochoid 0.
- Corner arc 0.

### Planner decisions and fallbacks

- `wall_patch` (20) on levels 0, 1, 2, 3, 4, 6. localized partial wall approach reduced engagement. First on L0 near (5.00, -3.44).

### Planner gaps across levels

- `below_planning_raster_resolution` (182) on levels 0, 1, 3, 4, 6. fine replay found residue between occupied planning samples. 1.65 mm² total. Largest 0.03 mm² on L6 near (122.30, 74.67).
- `uncut_stock` (3) on levels 0, 1, 2. engagement above normal ceiling. 40.16 mm² total. Largest 13.39 mm² on L0 near (4.55, 41.95).
- `uncut_stock` (11) on levels 0, 1, 3, 4, 6. the checked passes did not sweep this reachable stock. 0.10 mm² total. Largest 0.01 mm² on L0 near (4.55, 80.30).
- `unreachable_stock` (10) on levels 0, 1, 2, 3, 4. no legal centre can reach this stock with the cutter footprint. 1140.57 mm² total. Largest 312.17 mm² on L0 near (18.70, 41.95).

### Reachable planner patches by level

- L0. 13.40 mm² across 3 planner patches. Largest 13.39 mm² near (4.55, 41.95). engagement above normal ceiling.
- L1. 13.40 mm² across 3 planner patches. Largest 13.39 mm² near (4.55, 41.95). engagement above normal ceiling.
- L2. 13.39 mm² across 1 planner patches. Largest 13.39 mm² near (4.55, 41.95). engagement above normal ceiling.
- L3. 0.02 mm² across 2 planner patches. Largest 0.01 mm² near (4.55, 80.30). the checked passes did not sweep this reachable stock.
- L4. 0.02 mm² across 2 planner patches. Largest 0.01 mm² near (4.55, 80.30). the checked passes did not sweep this reachable stock.
- L6. 0.03 mm² across 3 planner patches. Largest 0.01 mm² near (119.67, 80.11). the checked passes did not sweep this reachable stock.

### Cut centreline crossings in the after path

This geometric check counts proper intersections of Cut and WallContour chord interiors. Contiguous chords of these kinds form a pass. Shared endpoints and collinear retraces are excluded. Each intersection contributes one chord pair, while a pass pair can intersect multiple times. Lead and Link crossings have a separate metric in the main table. Dashed lines in the images include transitions at multiple heights. A cut-tagged chord may be in air at a crossing.

| Level | Chord pairs across passes | Distinct pass pairs | Chord pairs within a pass | First chart location |
|---:|---:|---:|---:|---|
| 0 | 72 | 41 | 0 | (126.49, 86.53) |
| 1 | 72 | 41 | 0 | (126.49, 86.53) |
| 2 | 16 | 10 | 0 | (-4.37, 31.67) |
| 3 | 17 | 9 | 0 | (126.68, 86.43) |
| 4 | 17 | 9 | 0 | (126.68, 86.43) |
| 5 | 0 | 0 | 0 | — |
| 6 | 9 | 5 | 0 | (110.25, 88.39) |

[L3 before and after](bracket/bracket-level-3-before-after.png), [L4 before and after](bracket/bracket-level-4-before-after.png), [Full comparison](bracket/metrics.json).

## Manifold

Estimated cycle 1287.69 → 1416.72 s. Aim 45.57°.
Kernel release, 1 thread. Spike release, 1 thread. Kernel level scope is isolated operation from section request through linking, and shared full-schedule work and inter-level transitions are excluded.
Reachable residue increased on levels 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11.
Enclosed reachable residue increased on levels 0, 2, 3, 4, 5, 6, 7.
Independent replay recorded zero lateral or geometry violations across 12 levels.

| Level | Rev/return | Short/s | Lift/cross | Lateral p50/p95/max ° | Entry °/mm | Under half | Finish | Low-load mm | Reach/pocket/total mm² | Cycle s | Plan ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 | 49/370 → 6/0 | 865/32.33 → 108/12.23 | 91/489 → 170/0 | 34.5/43.5/49.5 → 32.5/46.5/50.0 | 180.0/257.2 → 180.0/2679.0 | 20.65% → 49.83% | 0.00% → 0.00% | 488.4 → 1674.8 | 40.29/36.36/118.21 → 65.07/58.32/139.83 | 191.36 → 223.56 | 507.95 → 55940.97 |
| 1 | 20/187 → 1/0 | 428/13.93 → 9/1.07 | 52/159 → 40/0 | 35.5/44.5/49.0 → 19.0/45.5/49.5 | 67.5/169.6 → 67.5/515.0 | 76.39% → 74.03% | 0.00% → 0.00% | 1721.2 → 1307.4 | 2.55/0.00/18.41 → 10.22/0.00/31.85 | 127.74 → 71.95 | 615.22 → 23226.71 |
| 2 | 112/361 → 83/0 | 950/48.43 → 152/15.55 | 58/708 → 187/0 | 27.0/43.5/51.0 → 25.5/44.5/50.0 | 180.0/604.2 → 180.0/2495.4 | 36.33% → 57.16% | 0.00% → 0.00% | 642.7 → 1378.9 | 184.54/184.54/265.27 → 313.33/297.55/383.35 | 188.64 → 176.67 | 613.84 → 60603.76 |
| 3 | 116/316 → 84/0 | 888/46.84 → 150/15.77 | 46/728 → 187/0 | 27.0/43.5/50.0 → 26.0/44.5/50.0 | 180.0/857.7 → 180.0/3450.7 | 36.55% → 56.73% | 0.00% → 0.00% | 666.0 → 1357.7 | 190.70/190.70/271.49 → 306.33/290.51/376.25 | 194.09 → 199.04 | 624.42 → 65160.16 |
| 4 | 13/7 → 0/0 | 39/1.08 → 6/0.23 | 0/45 → 8/0 | 22.5/38.0/48.5 → 26.0/30.5/49.0 | 180.0/357.0 → 180.0/495.6 | 63.32% → 51.11% | 0.00% → 0.00% | 25.6 → 6.8 | 22.93/22.93/49.27 → 30.39/30.39/56.51 | 14.81 → 13.64 | 94.61 → 305.38 |
| 5 | 105/324 → 83/0 | 869/48.58 → 166/19.81 | 44/734 → 182/0 | 27.0/43.5/50.5 → 25.0/44.0/50.0 | 180.0/716.4 → 180.0/4012.6 | 34.17% → 58.48% | 0.00% → 0.00% | 554.5 → 1482.1 | 154.79/154.79/209.24 → 274.51/258.70/318.38 | 192.60 → 215.13 | 568.48 → 54318.00 |
| 6 | 91/371 → 83/0 | 887/47.75 → 167/19.84 | 32/726 → 182/0 | 27.0/43.5/49.0 → 25.0/44.0/50.0 | 180.0/867.3 → 180.0/4923.7 | 35.09% → 58.50% | 0.00% → 0.00% | 552.0 → 1483.6 | 188.29/188.29/242.89 → 274.48/258.67/318.36 | 190.53 → 237.23 | 552.07 → 54729.13 |
| 7 | 83/238 → 83/0 | 733/43.44 → 165/21.66 | 17/748 → 175/0 | 26.5/40.5/49.5 → 16.5/44.5/50.0 | 180.0/942.7 → 180.0/5155.5 | 30.53% → 65.78% | 0.00% → 0.00% | 333.3 → 1453.4 | 170.37/170.37/211.15 → 258.67/258.67/302.55 | 150.98 → 231.59 | 632.80 → 40602.87 |
| 8 | 0/0 → 0/0 | 0/0.00 → 0/0.00 | 0/0 → 3/0 | 39.5/43.5/43.5 → 41.0/43.5/43.5 | 0.0/0.0 → 0.0/100.8 | 9.22% → 9.84% | 0.00% → 0.00% | 12.2 → 14.3 | 0.00/0.00/15.96 → 15.88/0.00/15.93 | 9.75 → 11.18 | 29.33 → 1378.13 |
| 9 | 0/0 → 0/0 | 0/0.00 → 0/0.00 | 0/0 → 3/0 | 39.5/43.5/43.5 → 41.0/43.5/43.5 | 0.0/0.0 → 0.0/117.6 | 9.22% → 9.84% | 0.00% → 0.00% | 12.2 → 14.3 | 0.00/0.00/15.96 → 15.88/0.00/15.93 | 8.68 → 11.60 | 28.66 → 1401.32 |
| 10 | 0/0 → 0/0 | 0/0.00 → 0/0.00 | 0/0 → 3/0 | 39.5/43.5/43.5 → 41.0/43.5/43.5 | 0.0/0.0 → 0.0/134.4 | 9.22% → 9.84% | 0.00% → 0.00% | 12.2 → 14.3 | 0.00/0.00/15.96 → 15.88/0.00/15.93 | 8.79 → 12.02 | 31.08 → 1399.56 |
| 11 | 0/0 → 0/0 | 0/0.00 → 0/0.00 | 0/0 → 3/0 | 39.5/43.5/43.5 → 41.0/43.5/43.5 | 0.0/0.0 → 0.0/178.4 | 9.22% → 9.84% | 0.00% → 0.00% | 12.2 → 14.3 | 0.00/0.00/15.96 → 15.88/0.00/15.93 | 9.73 → 13.12 | 31.12 → 1380.82 |
| **Total** | 589/2174 → 423/0 | 5659/282.36 → 923/106.16 | 340/4337 → 1143/0 | 28.5/43.5/51.0 → 29.5/45.5/50.0 | 180.0/4772.2 → 180.0/24258.8 | 35.43% → 55.19% | 0.00% → 0.00% | 5032.6 → 10201.8 | 954.45/947.97/1449.78 → 1596.53/1452.82/1990.82 | 1287.69 → 1416.72 | 4372.34 → 360446.80 |

### Planner paths

- Spiral revolutions 32. L0 12, L2 4, L3 4, L5 4, L6 4, L7 4.
- Reused entry chords 8144. L0 261, L1 365, L2 838, L3 1246, L4 44, L5 1530, L6 1850, L7 2010.
- Open strip passes 0.
- Open strip down returns 0.
- Notch cleanup passes 0.
- Trochoid 0.
- Corner arc 5. L1.

### Planner decisions and fallbacks

- `contour_air_lift` (486) on levels 0, 1, 2, 3, 5, 6, 7. clear contour span ended this pass. First on L0 near (40.15, 50.40).
- `contour_air_link` (315) on levels 0, 1, 2, 3, 5, 6, 7. clear contour span was faster than a lift. First on L0 near (35.28, 50.43).
- `corner_arc` (5) on levels 1. progressive radius-limited concave corner cut. First on L1 near (-1.49, 69.33).
- `corner_arc_blocked` (53) on levels 0, 1, 2, 3, 4, 5, 6, 7. no corner fillet passed the centre, entry, and load checks. First on L0 near (84.56, 44.54).
- `enclosed_entry_reused` (16) on levels 0, 1, 2, 3, 4, 5, 6, 7. source descent and its floor footprint passed the geometry checks. First on L0 near (37.36, 37.00).
- `entry_spiral` (32) on levels 0, 2, 3, 5, 6, 7. counterclockwise outward wrap with at least 90 percent loaded length. First on L0 near (37.36, 37.00).
- `entry_spiral_end` (11) on levels 0, 2, 3, 5, 6, 7. centre-domain or protected-stock chord limit. First on L0 near (39.24, 50.82).
- `entry_spiral_end` (1) on levels 1. engagement above normal ceiling. First on L1 near (37.29, 33.20).
- `entry_spiral_open_prefix` (12) on levels 0, 1, 2, 3, 5, 6, 7. verified one-way arc preceding the wall-clamped fronts. First on L0 near (47.99, 37.00).
- `racetrack_ridge_slotted` (4) on levels 0, 2, 3, 4. the reused floor racetrack already sweeps the narrow centre ridge. First on L0 near (84.50, 37.00).
- `slot_end` (24) on levels 0, 2, 3, 4. short terminal front across the end of the cleared slot. First on L0 near (85.15, 44.19).
- `slot_front` (8) on levels 0, 2, 3, 4. one-way wall approach from the source racetrack ridge. First on L0 near (84.50, 45.05).
- `smaller_stepover` (483) on levels 0, 1, 2, 3, 5, 6, 7. the wider contour could not make a sustained cut within the guards. First on L0 near (22.28, 31.99).
- `wall_pass` (4) on levels 0, 1. finishing rail on the legal side of the wall. First on L0 near (62.51, 49.91).

### Planner gaps across levels

- `below_planning_raster_resolution` (375) on levels 0, 1, 2, 3, 5, 6, 7, 8, 9, 10, 11. fine replay found residue between occupied planning samples. 130.94 mm² total. Largest 9.36 mm² on L8 near (52.08, 72.42).
- `uncut_stock` (7) on levels 0, 2, 3, 5, 6, 7. engagement above normal ceiling. 168.02 mm² total. Largest 121.23 mm² on L3 near (41.39, 51.52).
- `uncut_stock` (6) on levels 0. minimum three-point cutting radius. 0.42 mm² total. Largest 0.33 mm² on L0 near (3.61, 65.58).
- `uncut_stock` (49) on levels 0, 1, 2, 3, 4, 5, 6, 7. no admissible continuation at the minimum stepover. 1283.99 mm² total. Largest 122.18 mm² on L2 near (42.42, 22.55).
- `uncut_stock` (4) on levels 0, 2, 3, 4. no cleared tangential entry or swept-clearance link. 63.99 mm² total. Largest 16.00 mm² on L0 near (82.55, 50.77).
- `unreachable_stock` (127) on levels 0, 1, 2, 3, 4, 5, 6, 7. no legal centre can reach this stock with the cutter footprint. 343.46 mm² total. Largest 6.38 mm² on L0 near (79.36, 23.86).

### Reachable planner patches by level

- L0. 75.65 mm² across 21 planner patches. Largest 16.00 mm² near (82.55, 50.77). no cleared tangential entry or swept-clearance link.
- L1. 17.07 mm² across 8 planner patches. Largest 15.94 mm² near (49.83, 64.36). no admissible continuation at the minimum stepover.
- L2. 304.13 mm² across 8 planner patches. Largest 122.18 mm² near (42.42, 22.55). no admissible continuation at the minimum stepover.
- L3. 297.00 mm² across 9 planner patches. Largest 121.23 mm² near (41.39, 51.52). engagement above normal ceiling.
- L4. 31.66 mm² across 2 planner patches. Largest 16.00 mm² near (82.55, 50.77). no cleared tangential entry or swept-clearance link.
- L5. 263.65 mm² across 6 planner patches. Largest 120.51 mm² near (41.95, 51.52). no admissible continuation at the minimum stepover.
- L6. 263.64 mm² across 6 planner patches. Largest 120.50 mm² near (41.95, 51.52). no admissible continuation at the minimum stepover.
- L7. 263.64 mm² across 6 planner patches. Largest 120.50 mm² near (41.95, 51.52). no admissible continuation at the minimum stepover.

### Cut centreline crossings in the after path

This geometric check counts proper intersections of Cut and WallContour chord interiors. Contiguous chords of these kinds form a pass. Shared endpoints and collinear retraces are excluded. Each intersection contributes one chord pair, while a pass pair can intersect multiple times. Lead and Link crossings have a separate metric in the main table. Dashed lines in the images include transitions at multiple heights. A cut-tagged chord may be in air at a crossing.

| Level | Chord pairs across passes | Distinct pass pairs | Chord pairs within a pass | First chart location |
|---:|---:|---:|---:|---|
| 0 | 1746 | 394 | 0 | (45.75, 43.61) |
| 1 | 1887 | 263 | 0 | (37.28, 38.05) |
| 2 | 3985 | 1149 | 0 | (62.88, 46.70) |
| 3 | 3979 | 1132 | 0 | (62.88, 46.70) |
| 4 | 0 | 0 | 0 | — |
| 5 | 5807 | 1560 | 0 | (26.70, 33.08) |
| 6 | 5809 | 1562 | 0 | (26.70, 33.08) |
| 7 | 5796 | 1557 | 0 | (26.70, 33.08) |
| 8 | 3 | 3 | 0 | (104.41, 77.99) |
| 9 | 3 | 3 | 0 | (104.41, 77.99) |
| 10 | 3 | 3 | 0 | (104.41, 77.99) |
| 11 | 3 | 3 | 0 | (104.41, 77.99) |

[L6 before and after](manifold/manifold-level-6-before-after.png), [L7 before and after](manifold/manifold-level-7-before-after.png), [L5 before and after](manifold/manifold-level-5-before-after.png), [Full comparison](manifold/metrics.json).

