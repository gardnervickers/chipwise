# S5 round 4 run 13b

Production CuttingQuality and CycleSplit govern posted direction, fed-link contact, cycle and entry. The spike checks per-chord section geometry, engagement, lifts, station returns, orderliness and tiny motion. The sample goal is at most the kernel cycle. The per-level legacy cycle gate retains the required 20% improvement.

## Posted operation totals

| Sample | Cycle s | Entry s | Wrong direction mm | Fed-link contact mm | Lifts | Station returns | Plan s | Budget s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 1342.30 → 1074.67 → 430.35 | 1.21 → 27.34 → 0.93 | 0.000 → 0.000 → 0.000 | 0.000 → 18.700 → 14.993 | 424 → 15 → 37 | 794 → 0 → 0 | 3.277 → 1.481 → 0.834 | 3 |
| Manifold | 2601.60 → 3794.61 → 2575.08 | 417.40 → 1551.36 → 447.20 | 0.000 → 15.870 → 0.000 | 0.000 → 286.454 → 274.481 | 340 → 721 → 810 | 2174 → 0 → 0 | 4.372 → 31.996 → 13.918 | 3 |
| Mold | 1720.45 → 3557.77 → 2782.16 | 255.09 → 393.83 → 278.76 | 0.000 → 0.000 → 0.000 | 0.000 → 661.634 → 672.310 | 376 → 113 → 222 | 713 → 0 → 0 | 6.943 → 11.963 → 4.633 | 5 |

Values run kernel → run 12 → run 13b. Run 12 planning uses its published minimum. Run 13b planning uses the sum of the measured level plans, including the last chronological clearance pass. Kernel timing covers the recorded operation. Lifts and station returns use the independent spike definitions. Inter-level rapid stitches count in posted time and stay associated with their destination levels.

## Direction diagnosis

All 28 offending run 12 moves were on two Manifold L1 wall-offset ranges, chords 380–467 and 473–491. The first wrong-direction midpoint is on chord 382 at chart (34.58184, 44.38125, −6.8). The leading semicircle had 90° of stock on the left and 84° on the right. The first left stock probe was (34.7928, 50.3775, −6.7999), inside the original blank and outside the supplemental floor's removable mask. The planar gauge started from that local target and omitted the surrounding cavity stock. CuttingQuality starts from the full blank and subtracts prior physical cutter sweeps in timestamp order. Where the schedule has never reached a supplemental floor and a kernel ramp lands in a sparse enclosed target, run 13b includes that cavity's original stock in the route planning mask when the target occupies less than 25% of the cavity. This changed one cavity on Manifold L1. The independent evaluator still uses the original dump for target residue and section gates.

## Feed links and entries

The committed-stock certificate includes the full blank, clears a raster cell only when the cutter covers its entire area continuously from its recorded surface, and inflates lateral transit by 0.05 mm. A separate floor-station test checks full angular coverage of an axial arrival disc by previously cut poses. A blocked link may lift to the shallowest certified horizontal transit if the destination has a certified axial arrival. If neither route can be certified, the path retains the original chord as a witness and omits its certificate. The comparison records these as an explicit miss.

Reused source entry blocks recover the kernel curve and feed when their flattened points match. In-air axial travel moves at rapid speed up to its certified clearance height. The posted replay combines runs of collinear cutting chords without changing the travelled line. Both transformations retain the planar path used by the independent readback.

Every run 12 and run 13b contact is attributed to its destination chord in the replay JSON. The CSVs identify the enclosing link range and stock class at the first witness of each contributing chord. A chord can sample more than one stock class. The contact regression compares attributed lengths and decoded move counts directly to the CuttingQuality totals on every replay.

| Sample | Level | Stock at first witness | Run 12 → run 13b contact mm |
| --- | --- | --- | --- |
| Bracket | L0 | target removable stock | 0.861 → 0.861 |
| Bracket | L1 | target removable stock | 0.861 → 0.861 |
| Bracket | L2 | blank outside level target | 16.979 → 13.272 |
| Manifold | L0 | target removable stock | 1.266 → 0.940 |
| Manifold | L1 | blank outside level target | 94.768 → 90.382 |
| Manifold | L1 | target removable stock | 0.842 → 0.375 |
| Manifold | L2 | target removable stock | 40.215 → 37.404 |
| Manifold | L3 | target removable stock | 40.215 → 37.404 |
| Manifold | L5 | target removable stock | 36.119 → 36.119 |
| Manifold | L6 | target removable stock | 37.101 → 35.929 |
| Manifold | L7 | target removable stock | 35.929 → 35.929 |
| Mold | L0 | target removable stock | 1.486 → 1.486 |
| Mold | L1 | target removable stock | 1.109 → 1.109 |
| Mold | L2 | target removable stock | 6.841 → 6.732 |
| Mold | L3 | target removable stock | 1.311 → 0.749 |
| Mold | L6 | blank outside level target | 105.191 → 105.191 |
| Mold | L6 | target removable stock | 2.248 → 2.248 |
| Mold | L11 | target removable stock | 0.374 → 0.000 |
| Mold | L12 | blank outside level target | 529.526 → 541.247 |
| Mold | L12 | target removable stock | 13.111 → 13.111 |
| Mold | L13 | target removable stock | 0.438 → 0.438 |

## Planning work and posted motion cost

The per-level region graph uses directed connection costs, Held–Karp through 12 regions and bounded greedy plus directed 2-opt beyond 12. Its station estimates use the posted XYZ exact-stop model with the operation feeds and per-axis limits of 300 mm/s and 1,000 mm/s². Every edge receives a deterministic work limit. The linked motion comparison below uses the actual emitted tagged chords and measures the posted representation separately. A graph estimate uses candidate stations, which can differ from the final pass endpoints.

A zero-valued certifier counter on an empty floor indicates no route work. The planner's older normalized timing estimate is retained only for discrepancy reporting.

| Sample | Total ms | Cut checks ms | Link and order ms | Final certificate ms | Candidate trials | Cut chord checks | Route nodes | Graph edge evaluations | Reused entry groups | Shortened descents | Direct returns | Blocked routes lifted | Uncertified chords |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 834.38 | 293.20 | 8.03 | 18.92 | 309 | 29975 | 1062 | 0 | 0 | 9 | 0 | 37 | 122 |
| Manifold | 13917.52 | 11291.31 | 19.58 | 76.88 | 376647 | 2585891 | 2277 | 342 | 16 | 803 | 0 | 148 | 1375 |
| Mold | 4633.36 | 3144.20 | 80.78 | 100.12 | 5030 | 353477 | 7870 | 60 | 16 | 219 | 0 | 107 | 4383 |

## Bracket per-level metrics

[Posted replay](./bracket/after-camcheck.json) · [Independent comparison](./bracket/metrics.json) · [Run 12 witnesses](./bracket/run12-contact-witnesses.csv) · [Run 13b witnesses](./bracket/run13b-contact-witnesses.csv)

Link columns give group count / posted seconds. Estimate deltas are spike estimate minus posted time. The tagged-link delta tests the exact-stop model against the elapsed posted tagged moves.

| Level | Entry s K → 12 → 13b | Kernel cycle s | 13b cycle s | Entry estimate Δs | Cycle estimate Δs | Tangent | Fed stay-down | Rapid stay-down | Lift | Tagged time Δ% | Plan ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 1.21 → 4.85 → 0.00 | 234.50 | 103.47 | 0.00 | -41.79 | 46 / 6.36 | 3 / 0.11 | 15 / 11.77 | 13 / 8.68 | -0.000 | 201.59 |
| L1 | 0.00 → 3.48 → 0.72 | 249.01 | 104.72 | -0.53 | -42.49 | 46 / 6.36 | 3 / 0.11 | 14 / 10.06 | 14 / 10.00 | -0.000 | 187.37 |
| L2 | 0.00 → 0.93 → 0.21 | 248.03 | 54.05 | -0.14 | -18.97 | 32 / 4.29 | 6 / 0.46 | 10 / 6.63 | 9 / 5.79 | -0.000 | 104.80 |
| L3 | 0.00 → 5.38 → 0.00 | 167.19 | 52.32 | 0.00 | -23.45 | 20 / 2.84 | 0 / 0.00 | 6 / 4.61 | 5 / 2.85 | 0.000 | 93.59 |
| L4 | 0.00 → 7.15 → 0.00 | 193.96 | 52.57 | 0.00 | -23.43 | 20 / 2.84 | 0 / 0.00 | 6 / 4.61 | 5 / 3.24 | -0.000 | 94.69 |
| L5 | 0.00 → 3.03 → 0.00 | 159.73 | 20.11 | 0.00 | -5.20 | 12 / 1.63 | 0 / 0.00 | 6 / 3.35 | 3 / 1.26 | -0.000 | 44.64 |
| L6 | 0.00 → 2.52 → 0.00 | 89.88 | 43.11 | 0.00 | -21.34 | 10 / 1.61 | 0 / 0.00 | 4 / 2.24 | 2 / 0.69 | -0.000 | 107.71 |

Orderliness violations are unexcepted counts. Headings and spacing show run 12 → run 13b.

| Level | Directed p95 ° | Spacing CV | Adjacent % | Families | Early switches | Non-tangent / radius | Heading jumps | Crossings | Tiny moves | Short family | Fed air % | Misses |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 2.9 → 2.9 | 0.142 → 0.142 | 100.0 | 2 | 0 | 0 / 1 | 0 | 0 | 0 | 0 | 0.7 | posted fed-link contact, uncertified stay-down travel, inconsistent lead radius |
| L1 | 2.9 → 2.9 | 0.142 → 0.142 | 100.0 | 2 | 0 | 0 / 1 | 0 | 0 | 0 | 0 | 0.7 | posted entry, posted fed-link contact, uncertified stay-down travel, inconsistent lead radius |
| L2 | 2.0 → 2.0 | 0.694 → 0.694 | 100.0 | 2 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 2.2 | posted entry, posted fed-link contact, uncertified stay-down travel, spacing uniformity |
| L3 | 3.5 → 3.5 | 0.027 → 0.027 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | — |
| L4 | 3.5 → 3.5 | 0.027 → 0.027 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | — |
| L5 | 1.3 → 1.3 | 0.002 → 0.002 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | uncertified stay-down travel |
| L6 | 3.2 → 3.2 | 0.134 → 0.134 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | — |

## Manifold per-level metrics

[Posted replay](./manifold/after-camcheck.json) · [Independent comparison](./manifold/metrics.json) · [Run 12 witnesses](./manifold/run12-contact-witnesses.csv) · [Run 13b witnesses](./manifold/run13b-contact-witnesses.csv)

Link columns give group count / posted seconds. Estimate deltas are spike estimate minus posted time. The tagged-link delta tests the exact-stop model against the elapsed posted tagged moves.

| Level | Entry s K → 12 → 13b | Kernel cycle s | 13b cycle s | Entry estimate Δs | Cycle estimate Δs | Tangent | Fed stay-down | Rapid stay-down | Lift | Tagged time Δ% | Plan ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 22.54 → 91.61 → 25.34 | 364.49 | 373.79 | -19.13 | -229.08 | 2 / 0.51 | 28 / 7.60 | 17 / 20.56 | 73 / 60.41 | 0.000 | 2054.73 |
| L1 | 15.13 → 20.50 → 19.40 | 224.52 | 344.47 | -14.67 | -210.39 | 4 / 1.68 | 32 / 8.48 | 10 / 9.46 | 64 / 52.37 | -0.000 | 1216.65 |
| L2 | 52.94 → 171.38 → 57.91 | 384.96 | 325.04 | -44.14 | -197.82 | 2 / 0.37 | 13 / 3.65 | 2 / 0.00 | 136 / 82.57 | 0.000 | 2130.21 |
| L3 | 74.82 → 254.45 → 82.34 | 404.86 | 375.38 | -62.82 | -225.67 | 2 / 0.37 | 13 / 3.65 | 1 / 0.00 | 150 / 104.99 | -0.000 | 2204.68 |
| L4 | 30.52 → 45.18 → 37.21 | 40.60 | 45.23 | -27.90 | -31.09 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 12 / 5.78 | 0.000 | 20.68 |
| L5 | 62.93 → 261.70 → 64.02 | 396.79 | 349.23 | -49.35 | -208.77 | 2 / 0.37 | 13 / 3.53 | 2 / 0.00 | 127 / 100.43 | 0.000 | 2068.59 |
| L6 | 76.00 → 342.87 → 77.77 | 397.86 | 371.92 | -59.96 | -223.65 | 1 / 0.64 | 12 / 3.50 | 1 / 0.00 | 136 / 118.15 | -0.000 | 2135.69 |
| L7 | 82.53 → 352.48 → 83.21 | 351.96 | 355.40 | -64.13 | -220.25 | 0 / 0.00 | 12 / 3.50 | 2 / 0.00 | 128 / 109.88 | -0.000 | 2022.08 |
| L8 | 0.00 → 2.13 → 0.00 | 9.13 | 8.89 | 0.00 | -0.79 | 1 / 0.31 | 0 / 0.00 | 0 / 0.00 | 2 / 0.63 | 0.000 | 17.06 |
| L9 | 0.00 → 2.48 → 0.00 | 8.51 | 8.57 | 0.00 | -0.43 | 1 / 0.31 | 0 / 0.00 | 0 / 0.00 | 2 / 0.69 | 0.000 | 16.63 |
| L10 | 0.00 → 2.83 → 0.00 | 8.58 | 8.62 | 0.00 | -0.44 | 1 / 0.31 | 0 / 0.00 | 0 / 0.00 | 2 / 0.73 | 0.000 | 15.33 |
| L11 | 0.00 → 3.76 → 0.00 | 9.34 | 8.53 | 0.00 | -0.24 | 1 / 0.31 | 0 / 0.00 | 0 / 0.00 | 2 / 0.84 | 0.000 | 15.16 |

Orderliness violations are unexcepted counts. Headings and spacing show run 12 → run 13b.

| Level | Directed p95 ° | Spacing CV | Adjacent % | Families | Early switches | Non-tangent / radius | Heading jumps | Crossings | Tiny moves | Short family | Fed air % | Misses |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 11.3 → 11.1 | 2.759 → 2.759 | 55.7 | 7 | 0 | 0 / 1 | 1 | 0 | 55 | 17 | 0.5 | reversals, posted cycle, posted entry, posted fed-link contact, reachable residue, pocket residue, total residue, plan time, uncertified stay-down travel, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, cut heading jumps, tiny moves, short family passes |
| L1 | 1.0 → 7.7 | 1.361 → 2.852 | 63.5 | 4 | 7 | 0 / 0 | 1 | 0 | 49 | 25 | 55.9 | reversals, posted cycle, posted entry, posted fed-link contact, reachable residue, total residue, lateral p95, plan time, uncertified stay-down travel, pattern count, spacing uniformity, order monotonicity, early region switches, cut heading jumps, tiny moves, short family passes, fed air |
| L2 | 16.6 → 16.9 | 2.714 → 2.714 | 81.4 | 9 | 0 | 0 / 0 | 4 | 0 | 119 | 1 | 0.5 | reversals, posted cycle, posted entry, posted fed-link contact, reachable residue, pocket residue, total residue, lateral p95, plan time, uncertified stay-down travel, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes |
| L3 | 17.7 → 17.7 | 2.568 → 2.568 | 80.0 | 10 | 0 | 0 / 0 | 10 | 0 | 135 | 1 | 0.6 | reversals, posted cycle, posted entry, posted fed-link contact, reachable residue, pocket residue, total residue, lateral p95, plan time, uncertified stay-down travel, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes |
| L4 | 180.0 → 180.0 | 1.717 → 1.717 | 88.9 | 3 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 3.5 | posted cycle, posted entry, reachable residue, pocket residue, total residue, lateral p95, neighbour parallelism, spacing uniformity, order monotonicity |
| L5 | 14.4 → 14.4 | 2.562 → 2.562 | 81.2 | 7 | 0 | 0 / 0 | 11 | 0 | 132 | 1 | 0.5 | reversals, posted cycle, posted entry, posted fed-link contact, reachable residue, pocket residue, total residue, lateral p95, plan time, uncertified stay-down travel, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes |
| L6 | 17.8 → 17.8 | 2.601 → 2.601 | 76.5 | 7 | 0 | 0 / 0 | 15 | 0 | 141 | 0 | 0.0 | reversals, posted cycle, posted entry, posted fed-link contact, reachable residue, pocket residue, total residue, plan time, uncertified stay-down travel, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves |
| L7 | 19.3 → 19.3 | 2.752 → 2.752 | 81.9 | 6 | 0 | 0 / 0 | 8 | 0 | 121 | 1 | 0.0 | reversals, posted cycle, posted entry, posted fed-link contact, reachable residue, pocket residue, total residue, lateral p95, plan time, uncertified stay-down travel, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes |
| L8 | — → — | — → — | — | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | posted cycle |
| L9 | — → — | — → — | — | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | posted cycle |
| L10 | — → — | — → — | — | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | posted cycle |
| L11 | — → — | — → — | — | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | posted cycle |

## Mold per-level metrics

[Posted replay](./mold/after-camcheck.json) · [Independent comparison](./mold/metrics.json) · [Run 12 witnesses](./mold/run12-contact-witnesses.csv) · [Run 13b witnesses](./mold/run13b-contact-witnesses.csv)

Link columns give group count / posted seconds. Estimate deltas are spike estimate minus posted time. The tagged-link delta tests the exact-stop model against the elapsed posted tagged moves.

| Level | Entry s K → 12 → 13b | Kernel cycle s | 13b cycle s | Entry estimate Δs | Cycle estimate Δs | Tangent | Fed stay-down | Rapid stay-down | Lift | Tagged time Δ% | Plan ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 7.79 → 8.93 → 6.96 | 28.54 | 27.58 | -5.44 | -22.04 | 0 / 0.00 | 3 / 0.15 | 0 / 0.00 | 2 / 0.42 | -0.000 | 60.37 |
| L1 | 8.60 → 10.39 → 8.60 | 26.51 | 28.69 | -6.70 | -22.94 | 0 / 0.00 | 2 / 0.11 | 0 / 0.00 | 2 / 0.28 | -0.001 | 57.40 |
| L2 | 10.23 → 12.36 → 10.23 | 26.94 | 26.83 | -7.95 | -21.24 | 0 / 0.00 | 11 / 1.12 | 0 / 0.00 | 2 / 0.39 | -0.001 | 36.89 |
| L3 | 22.72 → 33.40 → 22.72 | 335.92 | 216.74 | -17.30 | -93.13 | 1 / 0.19 | 62 / 22.43 | 30 / 41.03 | 21 / 14.35 | 0.000 | 1146.24 |
| L4 | 11.86 → 14.27 → 11.86 | 24.71 | 23.46 | -9.21 | -18.57 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 2 / 0.24 | -0.000 | 32.89 |
| L5 | 11.86 → 14.24 → 11.86 | 23.83 | 19.77 | -9.21 | -15.52 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 2 / 0.23 | -0.000 | 34.82 |
| L6 | 0.00 → 0.65 → 0.15 | 164.44 | 25.96 | -0.09 | -13.95 | 0 / 0.00 | 28 / 11.11 | 13 / 8.85 | 2 / 0.33 | 0.000 | 70.67 |
| L7 | 13.02 → 15.62 → 13.02 | 22.25 | 22.56 | -10.10 | -17.77 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 2 / 0.24 | -0.000 | 36.58 |
| L8 | 14.59 → 18.04 → 14.59 | 34.40 | 18.72 | -11.32 | -14.58 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 2 / 0.24 | -0.000 | 23.30 |
| L9 | 14.50 → 18.40 → 14.50 | 28.16 | 18.94 | -11.28 | -14.79 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 2 / 0.25 | -0.000 | 16.80 |
| L10 | 15.50 → 20.44 → 15.50 | 21.34 | 18.02 | -11.96 | -13.99 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 2 / 0.26 | -0.000 | 12.97 |
| L11 | 50.18 → 112.66 → 59.59 | 419.06 | 1220.75 | -41.90 | -858.40 | 14 / 6.58 | 114 / 28.72 | 27 / 11.97 | 118 / 133.91 | 0.000 | 1798.59 |
| L12 | 0.00 → 34.32 → 12.80 | 337.21 | 1012.64 | -8.99 | -731.13 | 23 / 10.97 | 190 / 57.90 | 28 / 13.30 | 86 / 85.27 | 0.000 | 1250.86 |
| L13 | 24.02 → 27.68 → 26.16 | 153.88 | 40.32 | -19.52 | -23.23 | 1 / 0.64 | 1 / 0.05 | 0 / 0.00 | 5 / 1.81 | 0.001 | 29.79 |
| L14 | 23.97 → 24.06 → 23.97 | 36.40 | 25.00 | -17.87 | -18.69 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 2 / 0.30 | -0.000 | 1.28 |
| L15 | 26.25 → 26.35 → 26.25 | 26.70 | 26.93 | -19.54 | -20.01 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 2 / 0.30 | 0.000 | 1.02 |
| L16 | 0.00 → 0.00 → 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 0.000 | N/A |
| L17 | 0.00 → 2.02 → 0.00 | 10.16 | 9.24 | 0.00 | -0.36 | 1 / 0.31 | 0 / 0.00 | 0 / 0.00 | 2 / 0.62 | -0.000 | 18.16 |

Orderliness violations are unexcepted counts. Headings and spacing show run 12 → run 13b.

| Level | Directed p95 ° | Spacing CV | Adjacent % | Families | Early switches | Non-tangent / radius | Heading jumps | Crossings | Tiny moves | Short family | Fed air % | Misses |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 6.7 → 6.7 | 1.400 → 1.400 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 1 | 0.0 | reversals, posted cycle, posted fed-link contact, plan time, uncertified stay-down travel, spacing uniformity, short family passes |
| L1 | 2.9 → 2.9 | 1.366 → 1.366 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | reversals, posted cycle, posted fed-link contact, plan time, uncertified stay-down travel, spacing uniformity |
| L2 | 10.2 → 10.2 | 0.573 → 0.573 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | reversals, posted cycle, posted fed-link contact, uncertified stay-down travel, neighbour parallelism, spacing uniformity |
| L3 | 0.4 → 0.4 | 2.206 → 2.206 | 92.0 | 4 | 0 | 0 / 0 | 0 | 0 | 14 | 7 | 2.7 | reversals, posted fed-link contact, reachable residue, pocket residue, total residue, plan time, uncertified stay-down travel, pattern count, spacing uniformity, tiny moves, short family passes |
| L4 | 3.0 → 3.0 | 0.633 → 0.633 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | reversals, posted cycle, spacing uniformity |
| L5 | 4.1 → 4.1 | 0.773 → 0.773 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | reversals, posted cycle, spacing uniformity |
| L6 | 0.0 → 0.0 | 0.065 → 0.065 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 14 | 0 | 5.4 | posted entry, posted fed-link contact, uncertified stay-down travel, tiny moves, fed air |
| L7 | 2.6 → 2.6 | 1.524 → 1.524 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | reversals, posted cycle, lateral p95, spacing uniformity |
| L8 | 5.8 → 5.8 | 1.551 → 1.551 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | reversals, lateral p95, spacing uniformity |
| L9 | 3.3 → 3.3 | 1.429 → 1.429 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | reversals, lateral p95, spacing uniformity |
| L10 | 7.0 → 7.0 | 1.515 → 1.515 | 100.0 | 1 | 0 | 0 / 0 | 0 | 0 | 1 | 0 | 0.0 | reversals, posted cycle, lateral p95, spacing uniformity, tiny moves |
| L11 | 5.4 → 5.4 | 1.436 → 1.436 | 33.6 | 4 | 0 | 0 / 0 | 0 | 0 | 27 | 15 | 0.8 | posted cycle, posted entry, reachable residue, pocket residue, total residue, lateral p95, plan time, uncertified stay-down travel, Mold lifts, spacing uniformity, order monotonicity, tiny moves, short family passes |
| L12 | 5.4 → 5.4 | 1.176 → 1.176 | 37.4 | 1 | 0 | 0 / 0 | 0 | 0 | 10 | 9 | 3.9 | posted cycle, posted entry, posted fed-link contact, reachable residue, total residue, lateral p95, uncertified stay-down travel, Mold lifts, spacing uniformity, order monotonicity, tiny moves, short family passes |
| L13 | 180.0 → 180.0 | 0.681 → 0.681 | 100.0 | 2 | 0 | 0 / 0 | 0 | 0 | 0 | 1 | 0.0 | posted entry, posted fed-link contact, reachable residue, pocket residue, total residue, uncertified stay-down travel, neighbour parallelism, spacing uniformity, short family passes |
| L14 | — → — | — → — | — | 0 | 0 | 0 / 0 | 0 | 0 | 5 | 0 | 0.0 | reachable residue, pocket residue, total residue, lateral p95, tiny moves |
| L15 | — → — | — → — | — | 0 | 0 | 0 / 0 | 0 | 0 | 6 | 0 | 0.0 | posted cycle, lateral p95, tiny moves |
| L16 | — → — | — → — | — | 0 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | — |
| L17 | — → — | — → — | — | 1 | 0 | 0 / 0 | 0 | 0 | 0 | 0 | 0.0 | posted cycle |

## Machinist views reviewed

I inspected all 37 generated views. Bracket retains the even right-side lanes and crowded notch peels on L0–L2. Manifold L1 now shows a growing pocket from the retained entry followed by the wall bands. L2–L3 and L5–L7 still show bunching at both lobe tips. Manifold L8–L11 remains single-wrap. Mold L6 still shows short parallel passes and fed returns at the left rest-stock patch. Mold L11–L12 shows tightly packed arcs around the boss and crowded turns by the upper and lower ends of the raised block. Mold L16 is empty and L17 is a perimeter wrap.

## Remaining work

Mold L16 has no legal centre component and no kernel points. Its lateral p95 and isolated plan-time gates are vacuous.

The unverified links need a physically cleared launch or arrival, or a new locally checked cutting approach. Mold L6 and L12 need a corrected predecessor stock boundary and certified stay-down stations. Dense fallback geometry on Mold L11–L12 still dominates its posted cycle. Manifold pocket fallback and Mold exterior fallback still dominate the release plan budgets in cutting checks. Job A can reduce rejected front trials and emitted fallback length and can hand off a cut-side approach with certified clearance around each station.

The run stayed on commit 95008e1c and used single-threaded release planning and focused tests. It used the project Nix shell, offline Cargo with six build jobs and the existing temporary vendor mirror for the posted tests. Run 12 reference files were opened read-only. To reproduce the plan, set `S5_POST_MODEL` to each sample's `posted-model.json` and run `s5 plan target/s5/$sample out/run13b/$sample`. Run the ignored `s5_after_camcheck` test with `S5_SAMPLE` and `S5_AFTER_DIR` set, then run `s5 compare` on the same dump and destination. For a fresh model, replay an existing path with the same planned operation and take its emitted `planner_model`.

## Determinism and acceptance

All 37 levels reproduced the path, tags, witnesses and counters on a second release plan after timing fields were removed. The operation table uses the first plan above.

| Sample | Identical levels | First plan s | Repeat s |
| --- | --- | --- | --- |
| Bracket | 7 | 0.834 | 0.892 |
| Manifold | 12 | 13.918 | 14.170 |
| Mold | 18 | 4.633 | 4.706 |

The maximum absolute tagged-motion model error was 0.00014% for Bracket, 0.00041% for Manifold and 0.00149% for Mold. This compares the emitted connection chords and their decoded timing. The region graph uses proxy endpoints before each region is generated.

All independent planar certificates passed their centre-domain, protected-overlap and engagement checks. The largest recorded finishing fraction was 0.181%, on Mold. Posted fed-link contact still failed on every sample. Reachable residue decreased from 46.20 to 36.41 mm² on Bracket and increased from 954.45 to 1,439.96 mm² on Manifold and 350.27 to 763.14 mm² on Mold.
