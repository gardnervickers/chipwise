# S5 run6 comparison

All table values are before → after. Engagement percentiles weight engaged lateral length. Under-half includes air cuts. Low-load length is below quarter aim and excludes the tagged wall contour. Entry length includes 3D Ramp and Plunge travel. Entry max is the forward-arc angle where an entry reaches the dumped plane. Pure axial entry has no forward-arc angle. Finish percentages use lateral cut length. Kernel totals time the full production operation. Spike totals sum the individual level plans. Pocket residue is the reachable subset inside holes in the protected section. The planner gap raster and independent replay are sampled separately.

Rev/return gives in-cut reversals and station returns. Short/s gives the short-pass count and short-run seconds. Lift/cross gives lifts and crossing lead chords. Cut crossings counts proper intersections between independently replayed loaded cut chords from distinct passes. Entry shows the peak projected angle and three-dimensional length. The two plan times are kernel and spike in milliseconds.

## Bracket

Estimated cycle 827.98 → 414.80 s. Aim 45.57°.
Kernel release, 1 thread. Spike release, 1 thread. Kernel level scope is isolated operation from section request through linking, and shared full-schedule work and inter-level transitions are excluded.
Reachable residue held or improved on every level.
Enclosed reachable residue held or improved on every level.
Independent replay recorded zero lateral or geometry violations across 7 levels.

| Level | Rev/return | Short/s | Lift/cross | Cut crossings | Lateral p50/p95/max ° | Entry °/mm | Under half | Finish | Low-load mm | Reach/pocket/total mm² | Cycle s | Plan ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 | 10/169 → 0/3 | 455/13.12 → 0/0.00 | 107/129 → 3/0 | 156 → 12 | 40.0/45.0/49.5 → 44.5/45.5/50.0 | 0.0/14.3 → 0.0/57.2 | 18.17% → 32.57% | 0.00% → 0.00% | 306.2 → 425.4 | 17.26/0.00/539.29 → 13.39/0.00/529.93 | 128.77 → 97.58 | 417.75 → 345.08 |
| 1 | 13/186 → 0/3 | 468/12.76 → 0/0.00 | 87/219 → 3/0 | 152 → 12 | 40.0/45.0/49.0 → 44.5/45.5/50.0 | 0.0/0.0 → 0.0/40.8 | 18.53% → 32.57% | 0.00% → 0.00% | 305.7 → 425.4 | 14.96/0.00/332.97 → 13.39/0.00/325.91 | 146.58 → 97.15 | 467.56 → 342.32 |
| 2 | 6/57 → 0/2 | 322/15.03 → 0/0.00 | 62/138 → 2/0 | 40 → 2 | 34.0/44.0/49.0 → 46.0/46.0/50.0 | 0.0/0.0 → 0.0/32.6 | 53.88% → 44.25% | 0.00% → 0.00% | 1290.2 → 283.8 | 13.97/0.00/326.14 → 13.39/0.00/325.56 | 140.00 → 61.90 | 535.37 → 207.32 |
| 3 | 12/91 → 0/0 | 357/8.83 → 0/0.00 | 58/184 → 1/0 | 121 → 4 | 39.5/45.0/49.0 → 43.0/44.0/48.5 | 0.0/0.0 → 0.0/25.3 | 28.47% → 39.94% | 0.00% → 0.00% | 303.4 → 143.8 | 0.00/0.00/11.49 → 0.00/0.00/0.28 | 116.58 → 46.58 | 446.82 → 123.20 |
| 4 | 8/101 → 0/0 | 397/10.75 → 0/0.00 | 56/256 → 1/0 | 142 → 4 | 36.0/44.5/49.0 → 43.0/44.0/48.5 | 0.0/0.0 → 0.0/33.7 | 30.11% → 39.94% | 0.00% → 0.00% | 315.3 → 143.8 | 0.00/0.00/10.87 → 0.00/0.00/0.27 | 135.28 → 46.80 | 548.94 → 123.50 |
| 5 | 3/53 → 0/0 | 213/8.55 → 0/0.00 | 39/89 → 0/0 | 34 → 0 | 36.5/44.5/49.0 → 42.5/43.0/43.0 | 0.0/0.0 → 0.0/17.9 | 65.14% → 57.52% | 0.00% → 0.00% | 844.4 → 130.5 | 0.00/0.00/2.01 → 0.00/0.00/0.00 | 103.12 → 36.85 | 515.89 → 30.29 |
| 6 | 5/137 → 0/0 | 205/7.10 → 0/0.00 | 15/10 → 1/0 | 44 → 5 | 33.0/43.5/47.0 → 20.5/43.5/48.5 | 0.0/0.0 → 0.0/59.8 | 45.76% → 56.05% | 0.00% → 0.00% | 244.9 → 108.0 | 0.00/0.00/18.91 → 0.00/0.00/0.54 | 57.66 → 27.95 | 329.74 → 139.19 |
| **Total** | 57/794 → 0/8 | 2417/76.15 → 0/0.00 | 424/1025 → 11/0 | 689 → 39 | 38.5/44.5/49.5 → 43.0/46.0/50.0 | 0.0/14.3 → 0.0/267.4 | 34.69% → 40.04% | 0.00% → 0.00% | 3610.1 → 1660.6 | 46.20/0.00/1241.68 → 40.16/0.00/1182.48 | 827.98 → 414.80 | 3277.25 → 1310.90 |

### Per-level gate misses

Cycle compares with the kernel. Lifts compare with run 5. The new loaded-crossing column is also shown for the unchanged Bracket path. An em dash indicates a pass.

| Level | Misses |
|---:|---|
| 0 | cut crossings |
| 1 | cut crossings |
| 2 | cut crossings |
| 3 | cut crossings |
| 4 | cut crossings |
| 5 | — |
| 6 | cut crossings |

The first Bracket pass exceeded the kernel timing on L0 and L1. This table uses repeat 2, with the median total planning time across three subsequent single-threaded plans. All repeats reproduced the same paths.
[Bracket timing repeats](bracket/timing-repeats.json).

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

Estimated cycle 1287.69 → 1004.31 s. Aim 45.57°.
Kernel release, 1 thread. Spike release, 1 thread. Kernel level scope is isolated operation from section request through linking, and shared full-schedule work and inter-level transitions are excluded.
Reachable residue increased on levels 0, 1, 2, 3, 4, 5, 6, 7.
Enclosed reachable residue increased on levels 0, 2, 3, 4, 5, 6, 7.
Independent replay recorded zero lateral or geometry violations across 12 levels.

| Level | Rev/return | Short/s | Lift/cross | Cut crossings | Lateral p50/p95/max ° | Entry °/mm | Under half | Finish | Low-load mm | Reach/pocket/total mm² | Cycle s | Plan ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 | 49/370 → 6/0 | 865/32.33 → 31/2.34 | 91/489 → 88/0 | 260 → 0 | 34.5/43.5/49.5 → 33.0/46.0/50.0 | 180.0/257.2 → 180.0/1506.4 | 20.65% → 16.43% | 0.00% → 0.00% | 488.4 → 373.5 | 40.29/36.36/118.21 → 77.19/66.39/156.05 | 191.36 → 140.57 | 507.95 → 16911.68 |
| 1 | 20/187 → 1/0 | 428/13.93 → 6/0.79 | 52/159 → 11/0 | 80 → 0 | 35.5/44.5/49.0 → 26.0/41.0/50.0 | 67.5/169.6 → 67.5/265.6 | 76.39% → 44.24% | 0.00% → 0.00% | 1721.2 → 238.5 | 2.55/0.00/18.41 → 5.46/0.00/20.46 | 127.74 → 48.76 | 615.22 → 77.41 |
| 2 | 112/361 → 54/0 | 950/48.43 → 139/5.61 | 58/708 → 155/29 | 478 → 0 | 27.0/43.5/51.0 → 31.5/43.5/50.0 | 180.0/604.2 → 180.0/2169.0 | 36.33% → 6.72% | 0.00% → 0.00% | 642.7 → 31.5 | 184.54/184.54/265.27 → 299.50/299.50/369.03 | 188.64 → 125.92 | 613.84 → 2493.67 |
| 3 | 116/316 → 62/0 | 888/46.84 → 134/4.74 | 46/728 → 154/34 | 535 → 0 | 27.0/43.5/50.0 → 31.5/43.5/50.0 | 180.0/857.7 → 180.0/2988.7 | 36.55% → 6.68% | 0.00% → 0.00% | 666.0 → 32.2 | 190.70/190.70/271.49 → 297.22/297.22/367.18 | 194.09 → 146.23 | 624.42 → 2433.62 |
| 4 | 13/7 → 0/0 | 39/1.08 → 6/0.23 | 0/45 → 8/0 | 17 → 0 | 22.5/38.0/48.5 → 26.0/30.5/49.0 | 180.0/357.0 → 180.0/495.6 | 63.32% → 51.11% | 0.00% → 0.00% | 25.6 → 6.8 | 22.93/22.93/49.27 → 30.39/30.39/56.51 | 14.81 → 13.64 | 94.61 → 19.95 |
| 5 | 105/324 → 57/0 | 869/48.58 → 130/5.04 | 44/734 → 143/12 | 458 → 0 | 27.0/43.5/50.5 → 31.5/43.5/50.0 | 180.0/716.4 → 180.0/3302.8 | 34.17% → 5.62% | 0.00% → 0.00% | 554.5 → 21.0 | 154.79/154.79/209.24 → 271.58/271.58/315.04 | 192.60 → 152.22 | 568.48 → 2149.54 |
| 6 | 91/371 → 59/0 | 887/47.75 → 130/5.62 | 32/726 → 145/24 | 366 → 0 | 27.0/43.5/49.0 → 31.0/43.5/50.0 | 180.0/867.3 → 180.0/4094.9 | 35.09% → 5.48% | 0.00% → 0.00% | 552.0 → 22.6 | 188.29/188.29/242.89 → 273.93/273.93/317.71 | 190.53 → 171.99 | 552.07 → 2329.59 |
| 7 | 83/238 → 57/0 | 733/43.44 → 130/22.18 | 17/748 → 143/41 | 469 → 0 | 26.5/40.5/49.5 → 30.0/41.5/50.0 | 180.0/942.7 → 180.0/4381.1 | 30.53% → 4.89% | 0.00% → 0.00% | 333.3 → 22.0 | 170.37/170.37/211.15 → 282.33/282.33/325.44 | 150.98 → 169.74 | 632.80 → 2622.28 |
| 8 | 0/0 → 0/0 | 0/0.00 → 0/0.00 | 0/0 → 0/0 | 0 → 0 | 39.5/43.5/43.5 → 37.5/43.5/49.0 | 0.0/0.0 → 0.0/25.2 | 9.22% → 10.16% | 0.00% → 0.00% | 12.2 → 2.2 | 0.00/0.00/15.96 → 0.00/0.00/0.04 | 9.75 → 8.61 | 29.33 → 47.42 |
| 9 | 0/0 → 0/0 | 0/0.00 → 0/0.00 | 0/0 → 0/0 | 0 → 0 | 39.5/43.5/43.5 → 37.5/43.5/49.0 | 0.0/0.0 → 0.0/29.4 | 9.22% → 10.16% | 0.00% → 0.00% | 12.2 → 2.2 | 0.00/0.00/15.96 → 0.00/0.00/0.04 | 8.68 → 8.72 | 28.66 → 53.13 |
| 10 | 0/0 → 0/0 | 0/0.00 → 0/0.00 | 0/0 → 0/0 | 0 → 0 | 39.5/43.5/43.5 → 37.5/43.5/49.0 | 0.0/0.0 → 0.0/33.6 | 9.22% → 10.16% | 0.00% → 0.00% | 12.2 → 2.2 | 0.00/0.00/15.96 → 0.00/0.00/0.04 | 8.79 → 8.82 | 31.08 → 63.25 |
| 11 | 0/0 → 0/0 | 0/0.00 → 0/0.00 | 0/0 → 0/0 | 0 → 0 | 39.5/43.5/43.5 → 37.5/43.5/49.0 | 0.0/0.0 → 0.0/44.6 | 9.22% → 10.16% | 0.00% → 0.00% | 12.2 → 2.2 | 0.00/0.00/15.96 → 0.00/0.00/0.04 | 9.73 → 9.10 | 31.12 → 42.82 |
| **Total** | 589/2174 → 296/0 | 5659/282.36 → 706/46.54 | 340/4337 → 847/140 | 2663 → 0 | 28.5/43.5/51.0 → 32.5/43.5/50.0 | 180.0/4772.2 → 180.0/19337.0 | 35.43% → 12.79% | 0.00% → 0.00% | 5032.6 → 756.9 | 954.45/947.97/1449.78 → 1537.60/1521.35/1927.56 | 1287.69 → 1004.31 | 4372.34 → 29244.36 |

### Per-level gate misses

Cycle compares with the kernel. Lifts compare with run 5. The new loaded-crossing column is also shown for the unchanged Bracket path. An em dash indicates a pass.

| Level | Misses |
|---:|---|
| 0 | reversals, reachable residue, plan time |
| 1 | reversals, reachable residue |
| 2 | reversals, reachable residue, plan time |
| 3 | reversals, reachable residue, plan time |
| 4 | cycle, reachable residue, p95 |
| 5 | reversals, reachable residue, plan time |
| 6 | reversals, cycle, reachable residue, plan time |
| 7 | reversals, cycle, reachable residue, plan time |
| 8 | cycle, plan time |
| 9 | cycle, plan time |
| 10 | cycle, plan time |
| 11 | cycle, plan time |

### Planner paths

- Spiral revolutions 42. L0 12, L2 6, L3 6, L5 6, L6 6, L7 6.
- Reused entry chords 8144. L0 261, L1 365, L2 838, L3 1246, L4 44, L5 1530, L6 1850, L7 2010.
- Open strip passes 19. L0 10, L1 9.
- Open strip down returns 0.
- Notch cleanup passes 0.
- Trochoid 0.
- Corner arc 0.

### Planner decisions and fallbacks

- `contour_air_lift` (2) on levels 0. clear contour span ended this pass. First on L0 near (103.59, -4.18).
- `contour_air_link` (113) on levels 0, 1, 2, 3, 5, 6, 7. clear contour span was faster than a lift. First on L0 near (36.88, 50.36).
- `corner_arc_blocked` (4) on levels 0. no corner fillet passed the centre, entry, and load checks. First on L0 near (-0.62, 69.78).
- `enclosed_entry_reused` (16) on levels 0, 1, 2, 3, 4, 5, 6, 7. source descent and its floor footprint passed the geometry checks. First on L0 near (37.36, 37.00).
- `entry_spiral` (42) on levels 0, 2, 3, 5, 6, 7. counterclockwise outward wrap with at least 90 percent loaded length. First on L0 near (37.36, 37.00).
- `entry_spiral_end` (1) on levels 1. engagement above normal ceiling. First on L1 near (37.29, 33.20).
- `entry_spiral_wall_touch` (11) on levels 0, 2, 3, 5, 6, 7. complete loaded lap reached the pocket wall. First on L0 near (34.03, 50.54).
- `pocket_front` (695) on levels 0, 1, 2, 3, 5, 6, 7. bounded material-distance contour. First on L0 near (40.47, 24.78).
- `pocket_terminal_blocked` (1) on levels 5. candidate crosses a committed cut outside a swept-clear link. First on L5 near (31.93, 26.00).
- `pocket_terminal_blocked` (2) on levels 3, 5. engagement above normal ceiling. First on L3 near (51.05, 49.17).
- `pocket_terminal_front` (77) on levels 2, 3, 5, 6, 7. advanced a checked climb sweep towards a pinched centre tip. First on L2 near (31.62, 49.78).
- `racetrack_ridge_slotted` (4) on levels 0, 2, 3, 4. the reused floor racetrack already sweeps the narrow centre ridge. First on L0 near (84.50, 37.00).
- `slot_end` (24) on levels 0, 2, 3, 4. short terminal front across the end of the cleared slot. First on L0 near (85.15, 44.19).
- `slot_front` (8) on levels 0, 2, 3, 4. one-way wall approach from the source racetrack ridge. First on L0 near (84.50, 45.05).
- `wall_pass` (1) on levels 0. finishing rail on the legal side of the wall. First on L0 near (108.92, 65.62).
- `wall_pass_blocked` (1) on levels 0. candidate crosses a committed cut outside a swept-clear link. First on L0 near (1.41, 72.73).

### Planner gaps across levels

- `below_planning_raster_resolution` (359) on levels 0, 1, 2, 3, 5, 6, 7, 8, 9, 10, 11. fine replay found residue between occupied planning samples. 9.54 mm² total. Largest 1.74 mm² on L0 near (55.17, 56.58).
- `uncut_stock` (10) on levels 0, 2, 3, 4, 5. candidate crosses a committed cut outside a swept-clear link. 205.04 mm² total. Largest 128.59 mm² on L5 near (41.48, 22.45).
- `uncut_stock` (8) on levels 3, 5. engagement above normal ceiling. 210.59 mm² total. Largest 107.51 mm² on L5 near (42.33, 51.52).
- `uncut_stock` (7) on levels 0. minimum three-point cutting radius. 0.43 mm² total. Largest 0.33 mm² on L0 near (3.61, 65.58).
- `uncut_stock` (5) on levels 0. no admissible continuation at the minimum stepover. 16.66 mm² total. Largest 13.63 mm² on L0 near (52.17, 64.36).
- `uncut_stock` (98) on levels 0, 1, 2, 3, 4, 5, 6, 7. the checked passes did not sweep this reachable stock. 1141.83 mm² total. Largest 129.41 mm² on L7 near (42.42, 51.61).
- `unreachable_stock` (127) on levels 0, 1, 2, 3, 4, 5, 6, 7. no legal centre can reach this stock with the cutter footprint. 343.46 mm² total. Largest 6.38 mm² on L0 near (79.36, 23.86).

### Reachable planner patches by level

- L0. 87.86 mm² across 28 planner patches. Largest 16.00 mm² near (82.55, 50.77). candidate crosses a committed cut outside a swept-clear link.
- L1. 5.82 mm² across 9 planner patches. Largest 2.40 mm² near (90.14, 65.30). the checked passes did not sweep this reachable stock.
- L2. 305.17 mm² across 20 planner patches. Largest 124.62 mm² near (41.30, 22.45). the checked passes did not sweep this reachable stock.
- L3. 303.35 mm² across 21 planner patches. Largest 122.90 mm² near (41.58, 22.36). the checked passes did not sweep this reachable stock.
- L4. 31.66 mm² across 2 planner patches. Largest 16.00 mm² near (82.55, 50.77). candidate crosses a committed cut outside a swept-clear link.
- L5. 275.81 mm² across 8 planner patches. Largest 128.59 mm² near (41.48, 22.45). candidate crosses a committed cut outside a swept-clear link.
- L6. 278.67 mm² across 21 planner patches. Largest 118.52 mm² near (42.14, 22.36). the checked passes did not sweep this reachable stock.
- L7. 286.22 mm² across 19 planner patches. Largest 129.41 mm² near (42.42, 51.61). the checked passes did not sweep this reachable stock.

### Cut centreline crossings in the after path

This geometric check counts proper intersections of Cut and WallContour chord interiors. Contiguous chords of these kinds form a pass. Shared endpoints and collinear retraces are excluded. Each intersection contributes one chord pair, while a pass pair can intersect multiple times. Lead and Link crossings have a separate metric in the main table. Dashed lines in the images include transitions at multiple heights. A cut-tagged chord may be in air at a crossing.

| Level | Chord pairs across passes | Distinct pass pairs | Chord pairs within a pass | First chart location |
|---:|---:|---:|---:|---|
| 0 | 0 | 0 | 0 | — |
| 1 | 0 | 0 | 0 | — |
| 2 | 0 | 0 | 0 | — |
| 3 | 0 | 0 | 0 | — |
| 4 | 0 | 0 | 0 | — |
| 5 | 0 | 0 | 0 | — |
| 6 | 0 | 0 | 0 | — |
| 7 | 0 | 0 | 0 | — |
| 8 | 0 | 0 | 0 | — |
| 9 | 0 | 0 | 0 | — |
| 10 | 0 | 0 | 0 | — |
| 11 | 0 | 0 | 0 | — |

### Manifold level 5 release profile

The run-5 stage timings are from the original result. The instrumented run-5 replay reproduced the path and decisions. Counters are deterministic.

| Stage | Run 5 ms | Run 6 ms |
|---|---:|---:|
| Fields | 53.83 | 47.31 |
| Tracing | 517.17 | 33.01 |
| Engagement control | 516.13 | 0.00 |
| Checks | 47647.03 | 1823.54 |
| Links | 4373.47 | 0.24 |
| **Total** | 54318.00 | 2149.54 |

| Counter | Run 5 | Run 6 |
|---|---:|---:|
| Distance updates | 105 | 151 |
| Contour traces | 405 | 523 |
| Candidate trials | 142181 | 77,794 |
| Chord checks | 4055152 | 419,105 |
| Clear chords | 2404126 | 295,889 |
| Engagement samples | 13517848 | 319,768 |
| Direct links | — | 1 |
| Retraced links | — | 0 |
| Lattice links | — | 0 |
| Blocked link endpoints | — | 141 |
| Slower links | — | 0 |
| Link nodes | — | 0 |

Level 5 had 5,190 loaded cut crossings and 5,807 geometric cut-chord pairs across passes in run 5. Both counts are zero in run 6.

### Manifold level 5 bridge checks

At the upper bridge the centre lobes are 8.701 mm apart. At the lower bridge the gap is 8.708 mm. Each bridge centroid lies within cutter reach of both lobes. The disconnected legal centre domains prohibit a stay-down crossing. Four separate slivers around the bridges lie outside cutter reach and total 13.57 mm² in the run-5 planner raster.

Run 5 rejected upper-bridge approach samples at (54.435, 47.316) for 53.0° engagement and at (54.948, 47.978) for a 2.808 mm turn radius against 2.841 mm required. A lower-bridge proposal at (30.625, 26.556) had 0.5° left engagement and a point at (31.231, 27.656) had −0.144 mm sampled centre clearance. The nearest committed centres were about 10 mm from either bridge location.

Of level 5’s 88 actual run-5 contour-gap lifts, 86 were otherwise faster at depth and were rejected by the historical link-crossing guard. Two were slower on the contour. Two other trailing spans ended without a lift.

The terminal pass diagnostics below show the last rejected sample at each tip. Early engagement rejection records the first measurable amount above the limit.

| Tip | Remaining samples in tip disc | Check | At | Value / limit |
|---|---:|---|---|---:|
| (37.65, 50.66) | 6593 | engagement_deg | (32.55, 48.92) | 50.500 / 50.130 |
| (37.64, 23.34) | 8091 | committed_cut_crossings | (31.93, 26.00) | 1.000 / 0.000 |
| (46.37, 50.66) | 6985 | engagement_deg | (51.59, 49.07) | 50.500 / 50.130 |
| (46.38, 23.34) | 7407 | committed_cut_crossings | (51.81, 24.63) | 1.000 / 0.000 |

[L6 before and after](manifold/manifold-level-6-before-after.png), [L7 before and after](manifold/manifold-level-7-before-after.png), [L5 before and after](manifold/manifold-level-5-before-after.png), [Full comparison](manifold/metrics.json).

