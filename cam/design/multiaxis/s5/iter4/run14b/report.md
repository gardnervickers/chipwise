# S5 run 14b

CycleSplit governs posted cycle and entry time. CuttingQuality governs
direction and fed-link contact. Each replay starts from the input blank and
reads the entire candidate operation in its emitted order. All samples use
one climb-only parameter set. The run uses the merged 13a + 13b front solver.
When a supplemental floor loses a substantial part of its planned cutting
and the kernel used open-edge access, the entry stage retries with a removable
mask that reaches the blank edge and invokes the same solver. This changed
the removable-stock input on Bracket L5, Manifold L1 and Mold L6 and L12.
The protected centre domains stayed fixed.

The interrupted Mold figure of 375.39 cutting seconds included no horizontal
cuts on L6, L12 or L14. Manifold L4 also lost its floor cuts. The production
test now records and fails missing floor cuts, omitted planned cutting,
entry regressions, contact, wrong direction, and rapid stock collisions.
Every kernel cutting floor has posted cutting in this candidate. Mold L16
is an empty schedule slot on both paths. All three posted tests fail on
remaining omitted cut chords. The contact, direction, entry and rapid-stock
checks pass.

## Operation totals

Each cell reads kernel → run 13b → run 14b. The fed-entry count groups
contiguous posted Ramp/Plunge moves. The run 13b archive lacks posted
entry-group records, so its counts come from the frozen path. Lifts and
station returns use the historical independent in-level definitions.
Kernel and run 13b plan times are their archived measurements.

| Sample | Cycle s | Cut s | Fed links s | Rapid s | Entry s | Fed entries | Wrong-direction mm | Fed contact mm / moves | Lifts | Station returns | Plan s / budget |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 1342.30 → 430.35 → 449.80 | 718.47 → 345.09 → 367.68 | 478.32 → 2.57 → 0.00 | 144.29 → 81.77 → 82.12 | 1.21 → 0.93 → 0.00 | 1 → 2 → 0 | 0.000 → 0.000 → 0.000 | 0.000 / 0 → 14.993 / 48 → 0.000 / 0 | 424 → 37 → 44 | 794 → 0 → 0 | 3.277 → 0.834 → 1.528 / 3 |
| Manifold | 2601.60 → 2575.08 → 2359.53 | 1339.35 → 1416.95 → 1380.08 | 748.09 → 36.03 → 0.56 | 96.75 → 674.91 → 562.71 | 417.40 → 447.20 → 416.19 | 17 → 73 → 16 | 0.000 → 0.000 → 0.000 | 0.000 / 0 → 274.481 / 689 → 0.000 / 0 | 340 → 810 → 876 | 2174 → 0 → 0 | 4.372 → 13.918 → 25.945 / 3 |
| Mold | 1720.45 → 2782.16 → 2472.39 | 922.71 → 2041.30 → 1903.59 | 424.04 → 137.80 → 2.02 | 118.61 → 324.30 → 312.52 | 255.09 → 278.76 → 254.26 | 16 → 82 → 16 | 0.000 → 0.000 → 0.000 | 0.000 / 0 → 672.310 / 1873 → 0.000 / 0 | 376 → 222 → 374 | 713 → 0 → 0 | 6.943 → 4.633 → 16.333 / 5 |

## Entries against the spike's posted stock

The spike replays the matching kernel entry moves verbatim. The test clones
each original native curve, feed and motion kind when its flattened entry
matches. The block count counts source moves, which can subdivide one entry.
Production checks those moves in the spike's own stock history. The CSV
records every entry and axial rapid approach, including chart coordinates,
time, checked status, decoded line ranges, collisions and fed-entry
first-removal volume. Axial approaches count in CycleSplit rapid time.
They include both initial access and later re-approaches, so their count
can exceed the number of enclosed regions. Bracket and Manifold drop the
kernel's air-only corner plunge. Mold keeps its first helix and replaces its
leading air-only axial feed with rapid. The enclosed ramp destinations are
checked against the kernel level by level.

| Sample | Cloned kernel blocks | Fed groups K → 14b | Entry s K → 14b | Production entry violations K → 14b |
| --- | --- | --- | --- | --- |
| Bracket | 0 | 1 → 0 | 1.213 → 0.000 | 0 → 0 |
| Manifold | 1038 | 17 → 16 | 417.401 → 416.187 | 0 → 0 |
| Mold | 1380 | 16 → 16 | 255.089 → 254.262 | 0 → 0 |

### Bracket

[Full entry and clearance audit](bracket/entries.csv) · [Posted replay](bracket/after-camcheck.json)

| Level | Fed groups K → 14b | Kernel type, chart XY, time and stock | 14b type, chart XY, time and stock | Open edge / inside cleared K → 14b |
| --- | --- | --- | --- | --- |
| L0 | 1 → 0 | plunge (-4.369, -4.678), 1.213 s, checked | — | 0 / 0 → 9 / 6 |
| L1 | 0 → 0 | — | — | 1 / 0 → 9 / 7 |
| L2 | 0 → 0 | — | — | 1 / 0 → 7 / 1 |
| L3 | 0 → 0 | — | — | 1 / 0 → 4 / 0 |
| L4 | 0 → 0 | — | — | 1 / 0 → 4 / 0 |
| L5 | 0 → 0 | — | — | 1 / 0 → 4 / 0 |
| L6 | 0 → 0 | — | — | 1 / 0 → 1 / 0 |

### Manifold

[Full entry and clearance audit](manifold/entries.csv) · [Posted replay](manifold/after-camcheck.json)

| Level | Fed groups K → 14b | Kernel type, chart XY, time and stock | 14b type, chart XY, time and stock | Open edge / inside cleared K → 14b |
| --- | --- | --- | --- | --- |
| L0 | 3 → 2 | plunge (-4.369, -4.678), 1.213 s, checked<br>helix (37.356, 37.000), 10.230 s, checked<br>racetrack ramp (84.447, 28.948), 11.093 s, checked | racetrack ramp (84.447, 28.948), 11.093 s, checked<br>helix (37.356, 37.000), 10.230 s, checked | 0 / 0 → 22 / 73 |
| L1 | 1 → 1 | helix (37.356, 37.000), 15.129 s, checked | helix (37.356, 37.000), 15.129 s, checked | 1 / 0 → 23 / 64 |
| L2 | 3 → 3 | helix (27.928, 28.965), 16.765 s, checked<br>helix (62.080, 45.035), 16.765 s, checked<br>racetrack ramp (84.447, 28.947), 19.414 s, checked | racetrack ramp (84.447, 28.947), 19.414 s, checked<br>helix (62.080, 45.035), 16.765 s, checked<br>helix (27.928, 28.965), 16.765 s, checked | 1 / 0 → 1 / 135 |
| L3 | 3 → 3 | helix (27.928, 28.965), 24.929 s, checked<br>helix (62.080, 45.035), 24.929 s, checked<br>racetrack ramp (84.447, 28.947), 24.967 s, checked | racetrack ramp (84.447, 28.947), 24.967 s, checked<br>helix (62.080, 45.035), 24.929 s, checked<br>helix (27.928, 28.965), 24.929 s, checked | 1 / 0 → 1 / 141 |
| L4 | 1 → 1 | racetrack ramp (84.447, 28.947), 30.515 s, checked | racetrack ramp (84.447, 28.947), 30.515 s, checked | 0 / 0 → 0 / 7 |
| L5 | 2 → 2 | helix (27.926, 28.965), 31.463 s, checked<br>helix (62.080, 45.035), 31.463 s, checked | helix (62.080, 45.035), 31.463 s, checked<br>helix (27.926, 28.965), 31.463 s, checked | 1 / 0 → 1 / 130 |
| L6 | 2 → 2 | helix (27.924, 28.965), 37.998 s, checked<br>helix (62.080, 45.035), 37.998 s, checked | helix (62.080, 45.035), 37.998 s, checked<br>helix (27.924, 28.965), 37.998 s, checked | 1 / 0 → 1 / 143 |
| L7 | 2 → 2 | helix (27.925, 28.965), 41.264 s, checked<br>helix (62.081, 45.035), 41.264 s, checked | helix (62.081, 45.035), 41.264 s, checked<br>helix (27.925, 28.965), 41.264 s, checked | 0 / 0 → 0 / 129 |
| L8 | 0 → 0 | — | — | 1 / 0 → 1 / 0 |
| L9 | 0 → 0 | — | — | 1 / 0 → 1 / 0 |
| L10 | 0 → 0 | — | — | 1 / 0 → 1 / 0 |
| L11 | 0 → 0 | — | — | 1 / 0 → 1 / 0 |

### Mold

[Full entry and clearance audit](mold/entries.csv) · [Posted replay](mold/after-camcheck.json)

| Level | Fed groups K → 14b | Kernel type, chart XY, time and stock | 14b type, chart XY, time and stock | Open edge / inside cleared K → 14b |
| --- | --- | --- | --- | --- |
| L0 | 1 → 1 | helix + plunge (85.004, 52.001), 7.791 s, checked | helix (85.004, 52.001), 6.964 s, checked | 0 / 0 → 0 / 3 |
| L1 | 1 → 1 | helix (84.992, 52.000), 8.596 s, checked | helix (84.992, 52.000), 8.596 s, checked | 0 / 0 → 0 / 1 |
| L2 | 1 → 1 | helix (84.987, 52.000), 10.228 s, checked | helix (84.987, 52.000), 10.228 s, checked | 0 / 0 → 0 / 11 |
| L3 | 2 → 2 | helix (84.992, 52.000), 10.230 s, checked<br>racetrack ramp (79.892, 19.892), 12.491 s, checked | racetrack ramp (79.892, 19.892), 12.491 s, checked<br>helix (84.992, 52.000), 10.230 s, checked | 1 / 0 → 6 / 44 |
| L4 | 1 → 1 | helix (84.992, 52.000), 11.862 s, checked | helix (84.992, 52.000), 11.862 s, checked | 0 / 0 → 0 / 0 |
| L5 | 1 → 1 | helix (84.987, 52.000), 11.865 s, checked | helix (84.987, 52.000), 11.865 s, checked | 0 / 0 → 0 / 0 |
| L6 | 0 → 0 | — | — | 1 / 0 → 6 / 41 |
| L7 | 1 → 1 | helix (84.878, 51.999), 13.021 s, checked | helix (84.878, 51.999), 13.021 s, checked | 0 / 0 → 0 / 0 |
| L8 | 1 → 1 | helix (84.338, 52.000), 14.589 s, checked | helix (84.338, 52.000), 14.589 s, checked | 0 / 0 → 0 / 0 |
| L9 | 1 → 1 | helix (83.691, 52.000), 14.497 s, checked | helix (83.691, 52.000), 14.497 s, checked | 0 / 0 → 0 / 0 |
| L10 | 1 → 1 | helix (82.956, 52.000), 15.499 s, checked | helix (82.956, 52.000), 15.499 s, checked | 0 / 0 → 0 / 0 |
| L11 | 2 → 2 | racetrack ramp (79.939, 19.939), 17.106 s, checked<br>helix (82.066, 52.000), 33.075 s, checked | helix (82.066, 52.000), 33.075 s, checked<br>racetrack ramp (79.939, 19.939), 17.106 s, checked | 1 / 0 → 105 / 96 |
| L12 | 0 → 0 | — | — | 1 / 0 → 92 / 52 |
| L13 | 1 → 1 | racetrack ramp (79.988, 19.991), 24.021 s, checked | racetrack ramp (79.988, 19.991), 24.021 s, checked | 1 / 0 → 1 / 2 |
| L14 | 1 → 1 | racetrack ramp (79.993, 20.005), 23.965 s, checked | racetrack ramp (79.993, 20.005), 23.965 s, checked | 0 / 0 → 0 / 2 |
| L15 | 1 → 1 | racetrack ramp (79.998, 20.001), 26.253 s, checked | racetrack ramp (79.998, 20.001), 26.253 s, checked | 0 / 0 → 0 / 1 |
| L16 | 0 → 0 | — | — | 0 / 0 → 0 / 0 |
| L17 | 0 → 0 | — | — | 1 / 0 → 1 / 0 |

## Posted cutting coverage

Cut length measures decoded horizontal Cut moves at the recorded floor.
CycleSplit cutting also includes Lead time. The removed area is the newly
removed footprint at floor + 0.0001 mm, sampled on a 0.25 mm mid-cell raster
through the posted stock history. It includes removal by the entry and
covers the full blank. Level presence requires floor cutting, entry to
the floor or fresh floor removal. A schedule slot with neither baseline
nor spike material work is recorded as empty.

Restoring floor presence leaves material differences. At Mold L6 the spike
removes 1,016.81 mm² more than the kernel on the sampled plane. At L12 it
removes 1,119.24 mm² less while spending 382.96 s more cutting. Mold L15's
kernel cutting bucket includes Lead seconds and its floor has a native
ramp. The spike adds a short horizontal slot cut there.

### Bracket

| Level | Chart Z mm | Present K → 14b | Cut length mm K → 14b | Removed area mm² K → 14b | Cutting s K → 14b | Open arrival mask extended | Omitted chords / mm |
| --- | --- | --- | --- | --- | --- | --- | --- |
| [L0](bracket/machinist-level-0.png) | -4.2000 | Y → Y | 2648.62 → 2212.82 | 3175.75 → 3169.56 | 141.77 → 80.53 | — | 61 / 26.98 |
| [L1](bracket/machinist-level-1.png) | -8.4000 | Y → Y | 2662.84 → 2212.82 | 3178.00 → 3169.50 | 143.11 → 80.53 | — | 61 / 26.98 |
| [L2](bracket/machinist-level-2.png) | -10.8000 | Y → Y | 2604.26 → 1174.53 | 3173.31 → 2652.50 | 150.13 → 36.09 | — | 79 / 33.12 |
| [L3](bracket/machinist-level-3.png) | -12.6000 | Y → Y | 1449.44 → 1133.25 | 1547.94 → 1547.62 | 74.15 → 43.72 | — | 0 / 0.00 |
| [L4](bracket/machinist-level-4.png) | -16.8000 | Y → Y | 1559.56 → 1133.25 | 1547.81 → 1547.50 | 84.35 → 43.72 | — | 0 / 0.00 |
| [L5](bracket/machinist-level-5.png) | -17.8000 | Y → Y | 1404.46 → 1133.25 | 1539.56 → 1547.50 | 78.56 → 43.72 | Y | 0 / 0.00 |
| [L6](bracket/machinist-level-6.png) | -19.8000 | Y → Y | 922.08 → 957.71 | 769.75 → 769.56 | 46.41 → 39.36 | — | 0 / 0.00 |

### Manifold

| Level | Chart Z mm | Present K → 14b | Cut length mm K → 14b | Removed area mm² K → 14b | Cutting s K → 14b | Open arrival mask extended | Omitted chords / mm |
| --- | --- | --- | --- | --- | --- | --- | --- |
| [L0](manifold/machinist-level-0.png) | -4.2000 | Y → Y | 3428.79 → 4118.39 | 3816.12 → 3488.38 | 206.99 → 254.64 | — | 3 / 0.61 |
| [L1](manifold/machinist-level-1.png) | -6.8000 | Y → Y | 2393.80 → 4169.85 | 2870.06 → 3156.50 | 126.64 → 256.56 | Y | 53 / 28.68 |
| [L2](manifold/machinist-level-2.png) | -8.4000 | Y → Y | 2833.12 → 2265.02 | 2704.69 → 2615.12 | 203.77 → 169.31 | — | 11 / 5.62 |
| [L3](manifold/machinist-level-3.png) | -12.6000 | Y → Y | 2852.33 → 2272.64 | 2698.75 → 2623.75 | 201.37 → 169.57 | — | 99 / 43.12 |
| [L4](manifold/machinist-level-4.png) | -15.8000 | Y → Y | 62.89 → 33.63 | 338.56 → 332.38 | 3.38 → 1.31 | — | 3 / 0.61 |
| [L5](manifold/machinist-level-5.png) | -16.8000 | Y → Y | 2750.92 → 2248.28 | 2373.25 → 2300.38 | 203.03 → 169.84 | — | 8 / 5.01 |
| [L6](manifold/machinist-level-6.png) | -21.0000 | Y → Y | 2655.48 → 2280.10 | 2339.69 → 2322.31 | 192.77 → 171.96 | — | 28 / 17.03 |
| [L7](manifold/machinist-level-7.png) | -22.8000 | Y → Y | 2056.90 → 1836.38 | 1746.31 → 1665.88 | 168.76 → 156.48 | — | 80 / 35.03 |
| [L8](manifold/machinist-level-8.png) | -25.2000 | Y → Y | 386.65 → 383.59 | 610.75 → 610.75 | 7.97 → 7.60 | — | 0 / 0.00 |
| [L9](manifold/machinist-level-9.png) | -29.4000 | Y → Y | 386.65 → 383.59 | 610.75 → 610.75 | 8.00 → 7.60 | — | 0 / 0.00 |
| [L10](manifold/machinist-level-10.png) | -33.6000 | Y → Y | 386.65 → 383.59 | 610.75 → 610.75 | 8.05 → 7.60 | — | 0 / 0.00 |
| [L11](manifold/machinist-level-11.png) | -34.5000 | Y → Y | 386.65 → 383.59 | 610.75 → 610.75 | 8.60 → 7.60 | — | 0 / 0.00 |

### Mold

| Level | Chart Z mm | Present K → 14b | Cut length mm K → 14b | Removed area mm² K → 14b | Cutting s K → 14b | Open arrival mask extended | Omitted chords / mm |
| --- | --- | --- | --- | --- | --- | --- | --- |
| [L0](mold/machinist-level-0.png) | -2.4000 | Y → Y | 287.47 → 187.18 | 458.00 → 458.38 | 16.10 → 20.23 | — | 0 / 0.00 |
| [L1](mold/machinist-level-1.png) | -3.0000 | Y → Y | 256.99 → 182.31 | 434.56 → 434.75 | 14.34 → 19.50 | — | 0 / 0.00 |
| [L2](mold/machinist-level-2.png) | -3.6000 | Y → Y | 222.88 → 147.50 | 408.38 → 409.44 | 13.02 → 15.33 | — | 0 / 0.00 |
| [L3](mold/machinist-level-3.png) | -4.2000 | Y → Y | 4129.20 → 4132.42 | 5827.56 → 5709.69 | 210.93 → 115.80 | — | 0 / 0.00 |
| [L4](mold/machinist-level-4.png) | -4.8000 | Y → Y | 163.36 → 103.07 | 347.31 → 347.81 | 9.47 → 10.67 | — | 0 / 0.00 |
| [L5](mold/machinist-level-5.png) | -5.4000 | Y → Y | 97.83 → 71.47 | 314.44 → 315.19 | 7.39 → 7.23 | — | 0 / 0.00 |
| [L6](mold/machinist-level-6.png) | -5.8000 | Y → Y | 2872.11 → 4016.92 | 4037.75 → 5054.56 | 135.76 → 105.92 | Y | 0 / 0.00 |
| [L7](mold/machinist-level-7.png) | -6.0000 | Y → Y | 47.37 → 84.81 | 278.25 → 279.69 | 4.65 → 8.48 | — | 0 / 0.00 |
| [L8](mold/machinist-level-8.png) | -6.6000 | Y → Y | 53.76 → 34.50 | 242.69 → 242.94 | 7.64 → 3.45 | — | 0 / 0.00 |
| [L9](mold/machinist-level-9.png) | -7.2000 | Y → Y | 41.28 → 37.31 | 202.00 → 201.94 | 5.96 → 3.75 | — | 0 / 0.00 |
| [L10](mold/machinist-level-10.png) | -7.8000 | Y → Y | 20.90 → 14.51 | 161.31 → 162.12 | 2.70 → 1.83 | — | 0 / 0.00 |
| [L11](mold/machinist-level-11.png) | -8.4000 | Y → Y | 3669.91 → 11172.94 | 4650.06 → 4379.50 | 225.28 → 983.63 | — | 2 / 0.41 |
| [L12](mold/machinist-level-12.png) | -11.8000 | Y → Y | 3341.73 → 6386.18 | 3954.12 → 2834.88 | 204.78 → 587.74 | Y | 8 / 6.07 |
| [L13](mold/machinist-level-13.png) | -12.6000 | Y → Y | 923.95 → 450.84 | 968.38 → 969.69 | 51.38 → 11.15 | — | 0 / 0.00 |
| [L14](mold/machinist-level-14.png) | -12.7500 | Y → Y | 68.86 → 13.81 | 281.75 → 281.50 | 4.48 → 0.42 | — | 40 / 13.51 |
| [L15](mold/machinist-level-15.png) | -12.9000 | Y → Y | 0.00 → 13.34 | 281.00 → 281.00 | 0.24 → 0.38 | — | 0 / 0.00 |
| [L16](mold/machinist-level-16.png) | -13.8000 | N → N | 0.00 → 0.00 | 0.00 → 0.00 | 0.00 → 0.00 | — | 0 / 0.00 |
| [L17](mold/machinist-level-17.png) | -13.8402 | Y → Y | 426.65 → 423.59 | 680.75 → 680.75 | 8.58 → 8.08 | — | 0 / 0.00 |

## Production fed-link contact

The certifier tests the inflated lateral capsule against committed spike stock.
If the route is blocked, it tries a direct clear rapid or a lift followed by
a certified axial arrival. Where it needs a lead it generates and checks
new climb-cut geometry. The certifier preserves link intent through checking
and records rejected arrivals. Chord witnesses reconcile against the
production CuttingQuality length and move count.

| Sample | Fed contact mm | Contact moves | Wrong-direction mm | Rapid stock findings | Omitted chord count / mm |
| --- | --- | --- | --- | --- | --- |
| Bracket | 0.000000 | 0 | 0.000000 | 0 | 201 / 87.09 |
| Manifold | 0.000000 | 0 | 0.000000 | 0 | 285 / 135.72 |
| Mold | 0.000000 | 0 | 0.000000 | 0 | 50 / 19.98 |

## Why earlier cycle estimates were optimistic

The independent evaluator includes in-level cutting, entries, fed links
and rapid/lifts. It uses one fed speed of 50 mm/s, rapid at 200 mm/s, scalar
acceleration of 2,000 mm/s² and a 0.02 mm junction-deviation model that
carries speed across chords. Its floor-clipped geometric buckets can charge
some ramp time to links.

Production uses about 83.33 mm/s nominal cut/link feed and 11.90 mm/s
nominal entry feed, retaining the source feed on matched native entries.
The XYZ limits are 300 mm/s and 1,000 mm/s² per axis. G61 exact stops
dominate dense short blocks even at the higher cutting feed. CycleSplit
charges every entry block in full and includes the inter-level rapid
stitches. Run 13b added 16, 31 and 46 such chords on Bracket, Manifold
and Mold, roughly 6.0, 7.4 and 9.7 seconds. Most of the gap comes from
in-level block timing and the lower entry feed.

The run 13b estimate below uses the evaluator's same timings rebucketed by
posted motion intent so entry appears separately from fed links.

| Sample | Cut s | Fed link s | Rapid / lift s | Entry s | Total s | Total gap s |
| --- | --- | --- | --- | --- | --- | --- |
| Bracket | 191.03 → 345.09 | 0.67 → 2.57 | 61.73 → 81.77 | 0.26 → 0.93 | 253.68 → 430.35 | 176.67 |
| Manifold | 458.15 → 1416.95 | 8.16 → 36.03 | 455.07 → 674.91 | 105.08 → 447.20 | 1026.46 → 2575.08 | 1548.62 |
| Mold | 530.38 → 2041.30 | 32.73 → 137.80 | 228.38 → 324.30 | 70.36 → 278.76 | 861.84 → 2782.16 | 1920.31 |

Run 12 shows the same split between the legacy estimate and posted time.
The posted entry column helps explain the especially large Manifold gap.

| Sample | Run 12 estimated cycle s | Run 12 posted cycle s | Run 12 posted entry s |
| --- | --- | --- | --- |
| Bracket | 257.32 | 1074.67 | 27.34 |
| Manifold | 1051.04 | 3794.61 | 1551.36 |
| Mold | 848.42 | 3557.77 | 393.83 |

## Single-threaded release planning

The minimum is from three complete sequential runs per sample. Plan time
includes access preparation and committed-stock certification. Disk I/O,
rendering and posted replay are excluded. The per-level table uses every
stage from the same fastest Manifold run. Trial checks exclude the separately
timed engagement sweeps. Certificate is the committed-stock route pass
excluding arrival work and cut replay. Engagement includes in-trial and final
cut replay. The remainder includes untimed planner control and commits.

| Sample | Run 1 s | Run 2 s | Run 3 s | Minimum s | Budget s | Identical paths |
| --- | --- | --- | --- | --- | --- | --- |
| Bracket | 1.528 | 1.561 | 1.571 | 1.528 | 3 | yes |
| Manifold | 25.945 | 26.167 | 26.246 | 25.945 | 3 | yes |
| Mold | 16.333 | 16.410 | 16.493 | 16.333 | 5 | yes |

Manifold stage times are in milliseconds. [Timing receipts](plan-times.json)

| Level | Links | Entries and setup | Order | Field | Trace | Trials | Certificate | Engagement | Discarded plan | Remainder | Total | Trials count | Chord checks |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 14.48 | 2.42 | 0.13 | 143.86 | 48.22 | 467.41 | 16.89 | 4385.29 | 0.00 | 150.75 | 5229.44 | 24530 | 362768 |
| L1 | 16.51 | 8.09 | 0.10 | 141.20 | 54.92 | 506.82 | 31.48 | 4644.16 | 3202.88 | 152.21 | 8758.38 | 24048 | 414779 |
| L2 | 0.38 | 4.26 | 0.12 | 91.25 | 27.49 | 890.01 | 18.50 | 1112.33 | 0.00 | 266.80 | 2411.13 | 65093 | 458826 |
| L3 | 0.37 | 20.84 | 0.12 | 92.71 | 30.57 | 918.76 | 38.06 | 1139.09 | 0.00 | 279.35 | 2519.88 | 69947 | 476384 |
| L4 | 0.09 | 0.77 | 0.00 | 3.27 | 0.01 | 2.06 | 0.94 | 13.74 | 0.00 | 1.56 | 22.43 | 698 | 2118 |
| L5 | 0.22 | 3.49 | 0.11 | 87.74 | 31.11 | 762.51 | 19.27 | 1104.38 | 0.00 | 255.65 | 2264.48 | 65103 | 414588 |
| L6 | 0.22 | 4.21 | 0.11 | 90.69 | 32.94 | 842.49 | 23.81 | 1147.94 | 0.00 | 272.44 | 2414.86 | 70540 | 454230 |
| L7 | 0.40 | 17.75 | 0.02 | 82.21 | 30.19 | 796.57 | 35.50 | 1050.93 | 0.00 | 237.66 | 2251.20 | 63638 | 451887 |
| L8 | 0.00 | 0.00 | 0.00 | 4.62 | 0.00 | 0.12 | 0.19 | 12.77 | 0.00 | 0.91 | 18.62 | 6 | 94 |
| L9 | 0.00 | 0.00 | 0.00 | 4.25 | 0.00 | 0.13 | 0.18 | 12.86 | 0.00 | 0.79 | 18.22 | 6 | 94 |
| L10 | 0.00 | 0.00 | 0.00 | 4.28 | 0.00 | 0.12 | 0.15 | 12.85 | 0.00 | 0.76 | 18.15 | 6 | 94 |
| L11 | 0.00 | 0.00 | 0.00 | 4.26 | 0.00 | 0.12 | 0.14 | 12.83 | 0.00 | 0.77 | 18.13 | 6 | 94 |
| Total | 32.67 | 61.82 | 0.70 | 750.34 | 255.46 | 5187.10 | 185.13 | 14649.17 | 3202.88 | 1619.64 | 25944.91 | 383621 | 3035956 |

Links, entries, order and the final route certificate consume 280.32 ms
of the best Manifold run. Trial checks and engagement consume 19.84 s.
The discarded first attempt on L1 adds 3.20 s. Manifold exceeds its
3 s budget, and Mold exceeds its 5 s budget and the kernel cycle.

## Machinist views and remaining gates

I inspected all 37 level views. Bracket L5 shows full-length outside passes
after the arrival retry. Bracket L2 still has cuts concentrated on the right.
Manifold L1 shows both an open perimeter and an enclosed pocket, and L4
shows the narrow slot cuts beyond the entry. Mold L6 has the restored
straight exterior passes, L12 shows the C-shaped passes around the boss,
L14 and L15 show narrow slot cuts, and L16 has no path.

The focused release checks passed 20 planner tests and three
stock-clearance tests. The full production gate failures and the remaining
independent geometry checks are linked by sample.

### Bracket

[Review sheet 1](bracket/inspected-levels-1.png) · [Review sheet 2](bracket/inspected-levels-2.png)

[Posted replay gate output](bracket/posted-replay.log) · [Independent checks](bracket/metrics.json)

| Independent gate miss | Levels |
| --- | --- |
| reachable residue | L0, L1, L2 |
| total residue | L0, L1, L2 |
| cut omitted after blocked arrival | L0, L1, L2 |
| pattern count | L0, L1, L2 |
| spacing uniformity | L0, L1, L2 |
| untagged passes | L0, L1, L2 |
| inconsistent lead radius | L0, L1 |
| cut heading jumps | L0, L1 |
| cut crossings | L0, L1 |
| tiny moves | L0, L1 |
| short family passes | L0, L1, L2 |
| order monotonicity | L2 |
| plan time | L5 |
| fed air | L5 |

### Manifold

[Review sheet 1](manifold/inspected-levels-1.png) · [Review sheet 2](manifold/inspected-levels-2.png)

[Posted replay gate output](manifold/posted-replay.log) · [Independent checks](manifold/metrics.json)

| Independent gate miss | Levels |
| --- | --- |
| reversals | L0, L1, L2, L3, L5, L6, L7 |
| posted cycle | L0, L1, L3, L4, L5, L6, L7, L8, L9, L10, L11 |
| reachable residue | L0, L1, L2, L3, L4, L5, L6, L7 |
| pocket residue | L0, L2, L3, L4, L5, L6, L7 |
| total residue | L0, L1, L2, L3, L4, L5, L6, L7 |
| plan time | L0, L1, L2, L3, L5, L6, L7 |
| cut omitted after blocked arrival | L0, L1, L2, L3, L4, L5, L6, L7 |
| pattern count | L0, L1, L2, L3, L4, L5, L6, L7 |
| neighbour parallelism | L0, L1, L2, L3, L4, L5, L6, L7 |
| spacing uniformity | L0, L1, L2, L3, L4, L5, L6, L7 |
| order monotonicity | L0, L1, L2, L3, L4, L5, L6, L7 |
| untagged passes | L0, L1, L2, L3, L4, L5, L6, L7 |
| inconsistent lead radius | L0, L1 |
| cut heading jumps | L0, L1, L2, L3, L5, L6, L7 |
| cut crossings | L0, L2, L3, L5, L6, L7 |
| tiny moves | L0, L1, L2, L3, L4, L5, L6, L7 |
| short family passes | L0, L1, L2, L3, L5, L6, L7 |
| early region switches | L1 |
| fed air | L1 |
| lateral p95 | L4, L7 |

### Mold

[Review sheet 1](mold/inspected-levels-1.png) · [Review sheet 2](mold/inspected-levels-2.png) · [Review sheet 3](mold/inspected-levels-3.png)

[Posted replay gate output](mold/posted-replay.log) · [Independent checks](mold/metrics.json)

| Independent gate miss | Levels |
| --- | --- |
| reversals | L0, L1, L2, L3, L4, L5, L7, L8, L9, L10 |
| posted cycle | L0, L1, L2, L4, L5, L6, L7, L10, L11, L12, L15, L17 |
| plan time | L0, L1, L3, L6, L11, L12 |
| pattern count | L0, L1, L2, L3, L6, L11, L12, L14 |
| spacing uniformity | L0, L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11, L12 |
| untagged passes | L0, L1, L2, L3, L6, L11, L12, L14 |
| tiny moves | L0, L1, L2, L3, L6, L10, L11, L12, L14 |
| short family passes | L0, L1, L3, L6, L11, L12 |
| fed air | L0, L1, L2, L6, L12 |
| neighbour parallelism | L2, L13, L14 |
| cut crossings | L2, L11 |
| reachable residue | L3, L11, L12, L13, L14 |
| pocket residue | L3, L11, L13, L14 |
| total residue | L3, L11, L12, L13, L14 |
| cut heading jumps | L3, L6, L11, L12, L14 |
| lateral p95 | L7, L8, L9, L10, L11, L12, L14, L15 |
| cut omitted after blocked arrival | L11, L12, L14 |
| order monotonicity | L11, L12 |
| non-tangent leads | L11 |
| inconsistent lead radius | L11 |

## Reproduction

Use the project Nix development shell with
XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache, release/offline Cargo
and eight build jobs. Set RAYON_NUM_THREADS=1 and RUST_TEST_THREADS=1.
Use the archived run 13b posted model via S5_POST_MODEL and the original
target/s5 sample dumps. Run plan, the ignored s5_after_camcheck test and
compare in that order. The worktree lacks the vendored Quiddity source, so
the focused production harness was built through the existing local
temporary mirror linked to this checkout and its cached dependency.

