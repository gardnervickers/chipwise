# S5 round 4 run 14a

## Verdict

Field coverage is blocked at both prototype levels. The experiment executed the field planner across the 37-level schedule, and the production and independent readbacks measure the paths it emitted. Mold L11 leaves 681.70 mm² reachable versus 170.89 mm² for the kernel. Manifold L5 leaves 979.44 mm² versus 154.79 mm² and clears zero of the kernel’s 43.585 mm² bridge target. Every production test reached its assertions and failed on omitted cuts. All three plan budgets fail.

This run started at `c61792d3`. Job B was merged into `s5-front` as `6cf4ec5d` while the prototype work was in progress. The final evidence uses Job A source checkpoint `1002f328` on top of that merge. The earlier Job A replay used the original production test. The final replay uses the existing test on the merged branch, including its assertions for clearance omissions and entry and rapid safety. Job A made no changes to either production replay or the link and entry implementation.


[Prototype detail and before/after links](first-levels.md)

## Posted operation totals

| Sample | Posted cycle s | Entry s | Wrong direction mm | Fed-link contact mm | Reachable residue mm² | Lifts | Reversals | Loaded chord crossings | Plan ms | Budget ms | Run 14a misses |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 1342.54 → 430.35 → 451.70 | 1.21 → 0.93 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 14.993 → 0.000 | 46.20 → 36.41 → 79.19 | 424 → 37 → 46 | 57 → 0 → 0 | 475 → 0 → 16 | 10820.43 → 834.38 → 7411.05 | 3000 | native replay assertions, plan budget, reachable residue, loaded crossings |
| Manifold | 2601.60 → 2575.08 → 1736.89 | 417.40 → 447.20 → 416.19 | 0.000 → 0.000 → 0.000 | 0.000 → 274.481 → 0.000 | 954.45 → 1439.96 → 5324.61 | 340 → 810 → 375 | 589 → 516 → 231 | 2357 → 0 → 205 | 14010.69 → 13917.52 → 16250.54 | 3000 | native replay assertions, plan budget, reachable residue, reversals, loaded crossings |
| Mold | 1712.60 → 2782.16 → 1696.41 | 255.09 → 278.76 → 254.26 | 0.000 → 0.000 → 0.000 | 0.000 → 672.310 → 0.000 | 350.27 → 763.14 → 1382.69 | 377 → 222 → 324 | 259 → 68 → 61 | 416 → 0 → 77 | 21683.98 → 4633.36 → 44716.52 | 5000 | native replay assertions, plan budget, reachable residue, reversals, loaded crossings |

Values run kernel → run 13b → run 14a. Kernel and run 14a use the current posted replay and spike comparison. Run 13b posted numbers and plan times come from the published run. Its independently evaluated path metrics come from the historical spike rebuilt on the new section dumps. Plan budgets cover the entire operation.

## Planning work

| Sample | Trace ms | Field ms | Check ms | Engagement replay ms | Final link checks ms | Candidate trials | Chord checks | Exact front trials | Field reported complete | All solved attempts | Omitted cut chords | Omitted cut mm | Omitted entry chords |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 34.76 | 510.62 | 68.05 | 2284.09 | 1004.60 | 317 | 31639 | 0 | 0 | 0 | 189 | 82.30 | 0 |
| Manifold | 83.29 | 1406.66 | 603.02 | 4549.17 | 4466.13 | 4384 | 55381 | 1592 | 8 | 22 | 499 | 230.67 | 0 |
| Mold | 355.33 | 1721.62 | 869.95 | 8258.10 | 6624.62 | 1667 | 70301 | 774 | 2 | 16 | 494 | 198.59 | 0 |

## Bracket per-level metrics

| Level | Posted cycle s | Entry s | Wrong direction mm | Fed-link contact mm | Reachable residue mm² | Lifts | Reversals | Loaded chord crossings | Plan ms | Run 14a misses |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 234.50 → 103.47 → 101.01 | 1.21 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 0.861 → 0.000 | 17.26 → 12.14 → 23.24 | 107 → 11 → 15 | 10 → 0 → 0 | 100 → 0 → 8 | 1356.72 → 201.59 → 1278.88 | reachable residue, total residue, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L1 | 249.01 → 104.72 → 103.27 | 0.00 → 0.72 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 0.861 → 0.000 | 14.96 → 12.14 → 23.24 | 87 → 12 → 15 | 13 → 0 → 0 | 96 → 0 → 8 | 1606.58 → 187.37 → 1171.74 | reachable residue, total residue, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L2 | 248.05 → 54.05 → 47.21 | 0.00 → 0.21 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 13.272 → 0.000 | 13.97 → 12.14 → 32.71 | 62 → 7 → 7 | 6 → 0 → 0 | 23 → 0 → 0 | 1675.85 → 104.80 → 958.91 | reachable residue, total residue, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, short family passes |
| L3 | 167.45 → 52.32 → 52.21 | 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 | 58 → 3 → 3 | 12 → 0 → 0 | 86 → 0 → 0 | 1933.55 → 93.59 → 493.87 | — |
| L4 | 193.91 → 52.57 → 52.57 | 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 | 56 → 3 → 3 | 8 → 0 → 0 | 102 → 0 → 0 | 1793.75 → 94.69 → 404.66 | — |
| L5 | 159.73 → 20.11 → 52.35 | 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 | 39 → 1 → 3 | 3 → 0 → 0 | 29 → 0 → 0 | 1628.37 → 44.64 → 2599.33 | plan time, fed air |
| L6 | 89.88 → 43.11 → 43.07 | 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 | 15 → 0 → 0 | 5 → 0 → 0 | 39 → 0 → 0 | 830.12 → 107.71 → 503.67 | — |

## Manifold per-level metrics

| Level | Posted cycle s | Entry s | Wrong direction mm | Fed-link contact mm | Reachable residue mm² | Lifts | Reversals | Loaded chord crossings | Plan ms | Run 14a misses |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 364.49 → 373.79 → 357.74 | 22.54 → 25.34 → 21.32 | 0.000 → 0.000 → 0.000 | 0.000 → 0.940 → 0.000 | 40.29 → 300.44 → 313.82 | 91 → 71 → 60 | 49 → 6 → 8 | 194 → 0 → 35 | 1619.57 → 2054.73 → 2739.15 | reversals, posted cycle, reachable residue, pocket residue, total residue, plan time, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L1 | 224.52 → 344.47 → 348.82 | 15.13 → 19.40 → 15.13 | 0.000 → 0.000 → 0.000 | 0.000 → 90.756 → 0.000 | 2.55 → 5.92 → 31.25 | 52 → 62 → 53 | 20 → 6 → 8 | 24 → 0 → 17 | 2182.52 → 1216.65 → 5629.42 | reversals, posted cycle, reachable residue, total residue, plan time, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, early region switches, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes, fed air |
| L2 | 384.96 → 325.04 → 159.23 | 52.94 → 57.91 → 52.94 | 0.000 → 0.000 → 0.000 | 0.000 → 37.404 → 0.000 | 184.54 → 260.71 → 1007.82 | 58 → 134 → 47 | 112 → 101 → 43 | 451 → 0 → 33 | 1888.24 → 2130.21 → 1285.46 | reversals, reachable residue, pocket residue, total residue, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L3 | 404.86 → 375.38 → 186.72 | 74.82 → 82.34 → 74.82 | 0.000 → 0.000 → 0.000 | 0.000 → 37.404 → 0.000 | 190.70 → 222.25 → 1006.95 | 46 → 148 → 47 | 116 → 107 → 43 | 484 → 0 → 35 | 1955.94 → 2204.68 → 1250.35 | reversals, reachable residue, pocket residue, total residue, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L4 | 40.60 → 45.23 → 37.12 | 30.52 → 37.21 → 30.52 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 22.93 → 26.45 → 28.30 | 0 → 10 → 7 | 13 → 0 → 0 | 17 → 0 → 0 | 255.80 → 20.68 → 247.10 | posted cycle, reachable residue, pocket residue, total residue, lateral p95, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, tiny moves |
| L5 | 396.79 → 349.23 → 171.50 | 62.93 → 64.02 → 62.93 | 0.000 → 0.000 → 0.000 | 0.000 → 36.119 → 0.000 | 154.79 → 216.76 → 979.44 | 44 → 125 → 39 | 105 → 101 → 43 | 423 → 0 → 33 | 1774.41 → 2068.59 → 1864.63 | reversals, reachable residue, pocket residue, total residue, plan time, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L6 | 397.86 → 371.92 → 190.72 | 76.00 → 77.77 → 76.00 | 0.000 → 0.000 → 0.000 | 0.000 → 35.929 → 0.000 | 188.29 → 190.03 → 979.09 | 32 → 134 → 41 | 91 → 99 → 43 | 328 → 0 → 25 | 1797.35 → 2135.69 → 1082.03 | reversals, reachable residue, pocket residue, total residue, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L7 | 351.96 → 355.40 → 166.50 | 82.53 → 83.21 → 82.53 | 0.000 → 0.000 → 0.000 | 0.000 → 35.929 → 0.000 | 170.37 → 217.41 → 977.93 | 17 → 126 → 25 | 83 → 96 → 43 | 436 → 0 → 27 | 2410.29 → 2022.08 → 859.94 | reversals, reachable residue, pocket residue, total residue, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut crossings, tiny moves, short family passes |
| L8 | 9.13 → 8.89 → 29.12 | 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 | 0 → 0 → 14 | 0 → 0 → 0 | 0 → 0 → 0 | 121.90 → 17.06 → 320.01 | short passes, posted cycle, plan time, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, tiny moves, short family passes |
| L9 | 8.51 → 8.57 → 30.01 | 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 | 0 → 0 → 14 | 0 → 0 → 0 | 0 → 0 → 0 | 120.86 → 16.63 → 303.54 | short passes, posted cycle, plan time, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, tiny moves, short family passes |
| L10 | 8.58 → 8.62 → 30.60 | 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 | 0 → 0 → 14 | 0 → 0 → 0 | 0 → 0 → 0 | 123.61 → 15.33 → 301.44 | short passes, posted cycle, plan time, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, tiny moves, short family passes |
| L11 | 9.34 → 8.53 → 28.81 | 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 | 0 → 0 → 14 | 0 → 0 → 0 | 0 → 0 → 0 | 130.07 → 15.16 → 367.46 | short passes, posted cycle, plan time, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, tiny moves, short family passes |

## Mold per-level metrics

| Level | Posted cycle s | Entry s | Wrong direction mm | Fed-link contact mm | Reachable residue mm² | Lifts | Reversals | Loaded chord crossings | Plan ms | Run 14a misses |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 28.62 → 27.58 → 23.99 | 7.79 → 6.96 → 6.96 | 0.000 → 0.000 → 0.000 | 0.000 → 1.486 → 0.000 | 0.00 → 0.00 → 8.03 | 2 → 0 → 2 | 17 → 6 → 8 | 8 → 0 → 0 | 100.76 → 60.37 → 101.11 | reversals, posted cycle, reachable residue, pocket residue, total residue, plan time, pattern count, spacing uniformity, inconsistent lead radius, tiny moves, short family passes |
| L1 | 26.51 → 28.69 → 23.06 | 8.60 → 8.60 → 8.60 | 0.000 → 0.000 → 0.000 | 0.000 → 1.109 → 0.000 | 0.00 → 0.00 → 8.25 | 0 → 0 → 0 | 17 → 6 → 8 | 7 → 0 → 0 | 93.80 → 57.40 → 98.41 | reversals, posted cycle, reachable residue, pocket residue, total residue, plan time, pattern count, neighbour parallelism, spacing uniformity, inconsistent lead radius, short family passes |
| L2 | 26.94 → 26.83 → 25.54 | 10.23 → 10.23 → 10.23 | 0.000 → 0.000 → 0.000 | 0.000 → 6.732 → 0.000 | 0.00 → 0.00 → 3.74 | 0 → 0 → 2 | 17 → 8 → 10 | 10 → 0 → 0 | 143.29 → 36.89 → 80.60 | reversals, posted cycle, reachable residue, pocket residue, total residue, pattern count, neighbour parallelism, spacing uniformity, inconsistent lead radius, tiny moves |
| L3 | 335.92 → 216.74 → 178.97 | 22.72 → 22.72 → 22.72 | 0.000 → 0.000 → 0.000 | 0.000 → 0.749 → 0.000 | 47.29 → 147.21 → 145.34 | 104 → 19 → 48 | 34 → 8 → 12 | 48 → 0 → 0 | 1642.25 → 1146.24 → 3744.05 | reversals, reachable residue, pocket residue, total residue, plan time, pattern count, spacing uniformity, untagged passes, inconsistent lead radius, cut heading jumps, tiny moves, short family passes |
| L4 | 24.71 → 23.46 → 14.92 | 11.86 → 11.86 → 11.86 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 82.65 | 0 → 0 → 0 | 17 → 9 → 2 | 38 → 0 → 0 | 114.11 → 32.89 → 29.73 | reversals, reachable residue, pocket residue, total residue, lateral p95 |
| L5 | 23.85 → 19.77 → 22.11 | 11.86 → 11.86 → 11.86 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 6.60 | 0 → 0 → 0 | 12 → 7 → 11 | 7 → 0 → 0 | 187.56 → 34.82 → 98.40 | reversals, posted cycle, reachable residue, pocket residue, total residue, lateral p95, spacing uniformity |
| L6 | 164.44 → 25.96 → 140.27 | 0.00 → 0.15 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 107.439 → 0.000 | 0.00 → 0.00 → 0.00 | 25 → 0 → 46 | 0 → 0 → 0 | 0 → 0 → 0 | 771.71 → 70.67 → 3066.57 | posted cycle, plan time, pattern count, spacing uniformity, untagged passes, cut heading jumps, tiny moves, short family passes, fed air |
| L7 | 22.15 → 22.56 → 16.06 | 13.02 → 13.02 → 13.02 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 22.58 | 0 → 0 → 0 | 6 → 9 → 2 | 11 → 0 → 0 | 174.43 → 36.58 → 19.28 | reversals, reachable residue, pocket residue, total residue, lateral p95 |
| L8 | 26.45 → 18.72 → 17.03 | 14.59 → 14.59 → 14.59 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 15.66 | 0 → 0 → 0 | 6 → 4 → 2 | 1 → 0 → 0 | 249.79 → 23.30 → 19.51 | reversals, reachable residue, pocket residue, total residue, lateral p95, tiny moves |
| L9 | 28.20 → 18.94 → 16.58 | 14.50 → 14.50 → 14.50 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.01 → 0.00 → 9.20 | 0 → 0 → 0 | 13 → 7 → 2 | 32 → 0 → 0 | 265.71 → 16.80 → 15.14 | reversals, reachable residue, pocket residue, total residue, lateral p95, tiny moves |
| L10 | 21.34 → 18.02 → 18.01 | 15.50 → 15.50 → 15.50 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.01 → 0.00 → 0.00 | 0 → 0 → 0 | 11 → 4 → 4 | 20 → 0 → 0 | 209.85 → 12.97 → 54.45 | reversals, posted cycle, lateral p95, spacing uniformity, tiny moves |
| L11 | 419.06 → 1220.75 → 552.01 | 50.18 → 59.59 → 50.18 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 170.89 → 419.48 → 681.70 | 109 → 116 → 105 | 39 → 0 → 0 | 99 → 0 → 45 | 3131.13 → 1798.59 → 5655.97 | posted cycle, reachable residue, pocket residue, total residue, plan time, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L12 | 337.28 → 1012.64 → 514.35 | 0.00 → 12.80 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 554.358 → 0.000 | 122.62 → 184.90 → 388.82 | 76 → 84 → 96 | 29 → 0 → 0 | 54 → 0 → 30 | 9330.88 → 1250.86 → 31104.28 | posted cycle, reachable residue, total residue, plan time, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes, fed air |
| L13 | 153.88 → 40.32 → 60.39 | 24.02 → 26.16 → 24.02 | 0.000 → 0.000 → 0.000 | 0.000 → 0.438 → 0.000 | 5.33 → 5.64 → 5.70 | 54 → 3 → 16 | 22 → 0 → 0 | 62 → 0 → 2 | 1524.25 → 29.79 → 334.62 | reachable residue, pocket residue, total residue, independent replay, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L14 | 36.40 → 25.00 → 26.79 | 23.97 → 23.97 → 23.97 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 3.32 → 5.11 → 3.62 | 7 → 0 → 2 | 19 → 0 → 0 | 19 → 0 → 0 | 170.00 → 1.28 → 20.13 | reachable residue, pocket residue, total residue, lateral p95, cut omitted after blocked arrival, pattern count, neighbour parallelism, untagged passes, cut heading jumps, tiny moves |
| L15 | 26.70 → 26.93 → 28.23 | 26.25 → 26.25 → 26.25 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.79 → 0.79 → 0.79 | 0 → 0 → 1 | 0 → 0 → 0 | 0 → 0 → 0 | 146.73 → 1.02 → 9.29 | posted cycle, lateral p95 |
| L16 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 | 0 → 0 → 0 | 0 → 0 → 0 | 0 → 0 → 0 | — → — → 13.16 | — |
| L17 | 10.16 → 9.24 → 18.08 | 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 | 0 → 0 → 6 | 0 → 0 → 0 | 0 → 0 → 0 | 650.42 → 18.16 → 251.80 | short passes, posted cycle, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, tiny moves |

## Native production replay assertion failures

### Bracket

- L0 omitted 57 planned cut chords
- L1 omitted 57 planned cut chords
- L2 omitted 75 planned cut chords

### Manifold

- L0 omitted 51 planned cut chords
- L1 omitted 56 planned cut chords
- L2 omitted 57 planned cut chords
- L3 omitted 65 planned cut chords
- L4 omitted 3 planned cut chords
- L5 omitted 54 planned cut chords
- L6 omitted 92 planned cut chords
- L7 omitted 89 planned cut chords
- L8 omitted 8 planned cut chords
- L9 omitted 8 planned cut chords
- L10 omitted 8 planned cut chords
- L11 omitted 8 planned cut chords

### Mold

- L11 omitted 279 planned cut chords
- L12 omitted 175 planned cut chords
- L14 omitted 40 planned cut chords


The shorter posted operation cycles include the effect of uncut stock. The production metrics report zero wrong-direction cutting, fed-link stock contact, and entry violations on all three samples. All three emitted planner models exactly match the stored models. The production tests rejected 189 omitted Bracket cut chords, 499 Manifold cut chords, and 494 Mold cut chords. These omissions remain in the reported clearance and coverage results.

The independent chord verification passes on 36 of 37 levels. Mold L13 has 0.09375 mm above the finishing ceiling, first measured at chart (93.944, 19.866). This measured violation survives even though the largest reporting bin is 56.5°. All levels stay below the strict 1% finishing-length budget. Mold L16 is an empty schedule slot and has no isolated kernel plan timing.

The complete harmonic attempts are plain perimeter wraps on Mold L13/L17 and Manifold L2–L3, L5–L6, and L8–L11. Neither bay with a narrow neck nor either enclosed-lobe family reaches full wall coverage. Mold L11 is the only detected split neck in this candidate and it leaves an explicit channel gap. Manifold L4 uses the existing slot routine and retains end patches. No real level qualified for a region milestone.

[Bracket posted replay](bracket/after-camcheck.json) · [Manifold posted replay](manifold/after-camcheck.json) · [Mold posted replay](mold/after-camcheck.json) · [Manifold bridge readback](manifold/bridge-reach.json)

## Field selection and limits

- Exterior contours use the harmonic potential until the next guide fails the bounded correction. The predictor samples the potential change across the intended normal width. Near a neck the solver preserves the small complementary values and can refresh its cleared boundary and advance the two shoulders independently. The wall stage then subdivides the vector offset without changing its long chords, tests the swept capsule for stock, and tries the loaded intervals. It defers the narrow block corridor to this stage and gives the corridor a dedicated tangent approach. Wall completion is only reported when the stock check on the original wall passes.
- Seeded pockets solve on the finer R/16 raster. The first traced loop is fitted to the measured entry orbit. A ray-matched blend joins sufficiently loaded laps, then the planner reduces the work to loaded arcs. Gradient prediction and coarse arrival samples guide the choice. A certified prefix can remain if the tip fails. A bounded continuation can resume from its tangent while the last completed interior phase stays fixed.
- Crossing rejection compares previously committed loaded chords with the measured engagement on the candidate chord. The threshold is 5°. Swept-clear transits may cross and the evaluator records them separately. The existing per-chord legality, climb and refined angular checks still apply. Finishing above 1.10× aim stays recorded under the 1.25× ceiling and the strict 1% length budget.
- A region handled by the harmonic planner can still record a wall gap. The trial mode retains these results without running the dense distance ladder over the same field-owned region. Other region types can still use their existing route.

## Mold L11 neck

At chart Y = 42.075439 mm the legal neck is X = 50.370029–50.669531 mm, a width of 0.299502 mm. The kernel has no floor move across that interval within 0.012 mm. Its nearest cuts are 10.684 mm from the neck centre on either shoulder, near (48.965, 31.505) and (49.512, 52.712). A 6 mm radius cutter cannot sweep the centre from either cut. The spike removes the neck from the area stencil and routes it to the checked channel rule. No climb slot from an already swept shoulder certified and the available 0.125 mm orbit radius was below the 0.188 mm planning minimum. The broader shoulder patch extends beyond the neck and is a separate wall-approach failure.


## Link and entry handoff

A harmonic candidate's stock certificate assumes its earlier committed sweeps execute in order at that floor. The integrated clearance pass can omit a cutting run when it cannot certify the arrival. Subsequent chords then encounter a different stock history. On an isolated Manifold L5 diagnostic, the same planned field counters yielded zero loaded crossings before chronological clearance and 33 loaded crossings after 54 cutting chords totaling 26.740 mm were omitted. The full-operation tables use the reread emitted path and preserve all omissions, loaded crossings and fed-link stock contact.

Preserving the field certificate across an omitted cut requires replanning its dependent suffix against the emitted stock or withholding that suffix. One option for the link and entry owner is to return the blocked arrival to front selection before accepting the dependent sweep. The field-side changes leave the existing production assertions in place and record the measured failures.

## Machinist views

Reviewed the machinist views for all 37 levels and the paired views for the two prototypes.

- Bracket L0–L1 show parallel lanes on the right and short peels at the left notch. L2 keeps the right band while the notch has no retained cut. L3–L5 keep the perimeter and right-side approaches. L6 shows a light perimeter with separate corner approaches.
- Manifold L0–L1 keep densely spaced loops in the upper pocket and bands along the north edge. L2–L3 and L5–L7 show small spiral nests and short extension arcs in the two lobes. The L5 paired view shows substantial stock on the far sides of the nests, including both bridge patches. L4 keeps the narrow slot rails. L8–L11 follow the perimeter with short corner approaches.
- Mold L0–L2, L4–L5 and L7–L10 show the shrinking circular pocket cuts. L3 and softened floor L6 use outside-access lanes to the left of the block with a return around its perimeter. L11 and L12 show the bay fronts converging along the block. L11 has long wall runs on the top, right and bottom. Its paired view shows the unswept stock on both shoulders and between the boss and block. L12 leaves the outer band less complete. L13 and L17 show exterior wraps. L13–L15 have straight slot floor cuts and L16 is the empty schedule slot.

### Bracket

- L0 [before and after](bracket/bracket-level-0-before-after.png), [machinist view](bracket/machinist-level-0.png)
- L1 [before and after](bracket/bracket-level-1-before-after.png), [machinist view](bracket/machinist-level-1.png)
- L2 [before and after](bracket/bracket-level-2-before-after.png), [machinist view](bracket/machinist-level-2.png)
- L3 [before and after](bracket/bracket-level-3-before-after.png), [machinist view](bracket/machinist-level-3.png)
- L4 [before and after](bracket/bracket-level-4-before-after.png), [machinist view](bracket/machinist-level-4.png)
- L5 [before and after](bracket/bracket-level-5-before-after.png), [machinist view](bracket/machinist-level-5.png)
- L6 [before and after](bracket/bracket-level-6-before-after.png), [machinist view](bracket/machinist-level-6.png)

### Manifold

- L0 [before and after](manifold/manifold-level-0-before-after.png), [machinist view](manifold/machinist-level-0.png)
- L1 [before and after](manifold/manifold-level-1-before-after.png), [machinist view](manifold/machinist-level-1.png)
- L2 [before and after](manifold/manifold-level-2-before-after.png), [machinist view](manifold/machinist-level-2.png)
- L3 [before and after](manifold/manifold-level-3-before-after.png), [machinist view](manifold/machinist-level-3.png)
- L4 [before and after](manifold/manifold-level-4-before-after.png), [machinist view](manifold/machinist-level-4.png)
- L5 [before and after](manifold/manifold-level-5-before-after.png), [machinist view](manifold/machinist-level-5.png)
- L6 [before and after](manifold/manifold-level-6-before-after.png), [machinist view](manifold/machinist-level-6.png)
- L7 [before and after](manifold/manifold-level-7-before-after.png), [machinist view](manifold/machinist-level-7.png)
- L8 [before and after](manifold/manifold-level-8-before-after.png), [machinist view](manifold/machinist-level-8.png)
- L9 [before and after](manifold/manifold-level-9-before-after.png), [machinist view](manifold/machinist-level-9.png)
- L10 [before and after](manifold/manifold-level-10-before-after.png), [machinist view](manifold/machinist-level-10.png)
- L11 [before and after](manifold/manifold-level-11-before-after.png), [machinist view](manifold/machinist-level-11.png)

### Mold

- L0 [before and after](mold/mold-level-0-before-after.png), [machinist view](mold/machinist-level-0.png)
- L1 [before and after](mold/mold-level-1-before-after.png), [machinist view](mold/machinist-level-1.png)
- L2 [before and after](mold/mold-level-2-before-after.png), [machinist view](mold/machinist-level-2.png)
- L3 [before and after](mold/mold-level-3-before-after.png), [machinist view](mold/machinist-level-3.png)
- L4 [before and after](mold/mold-level-4-before-after.png), [machinist view](mold/machinist-level-4.png)
- L5 [before and after](mold/mold-level-5-before-after.png), [machinist view](mold/machinist-level-5.png)
- L6 [before and after](mold/mold-level-6-before-after.png), [machinist view](mold/machinist-level-6.png)
- L7 [before and after](mold/mold-level-7-before-after.png), [machinist view](mold/machinist-level-7.png)
- L8 [before and after](mold/mold-level-8-before-after.png), [machinist view](mold/machinist-level-8.png)
- L9 [before and after](mold/mold-level-9-before-after.png), [machinist view](mold/machinist-level-9.png)
- L10 [before and after](mold/mold-level-10-before-after.png), [machinist view](mold/machinist-level-10.png)
- L11 [before and after](mold/mold-level-11-before-after.png), [machinist view](mold/machinist-level-11.png)
- L12 [before and after](mold/mold-level-12-before-after.png), [machinist view](mold/machinist-level-12.png)
- L13 [before and after](mold/mold-level-13-before-after.png), [machinist view](mold/machinist-level-13.png)
- L14 [before and after](mold/mold-level-14-before-after.png), [machinist view](mold/machinist-level-14.png)
- L15 [before and after](mold/mold-level-15-before-after.png), [machinist view](mold/machinist-level-15.png)
- L16 [before and after](mold/mold-level-16-before-after.png), [machinist view](mold/machinist-level-16.png)
- L17 [before and after](mold/mold-level-17-before-after.png), [machinist view](mold/machinist-level-17.png)

## Reproduce

Use the existing release section dumps and a posted model emitted by `s5_after_camcheck` for the same planned operation. The models in this run were extracted from the published run 13b replays and checked for exact equality against the final emitted models.

```sh
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
project=~/src/github.com/gardnervickers/chipwise
nix develop "$project" -c cargo build --release --locked -j 8 \
  --manifest-path cam/spikes/s5-front/Cargo.toml
s5=cam/spikes/s5-front/target/release/s5
out=target/s5/run14a
for sample in mold manifold bracket; do
  case "$sample" in
    mold) levels=$(seq -s, 0 17) ;;
    manifold) levels=$(seq -s, 0 11) ;;
    bracket) levels=$(seq -s, 0 6) ;;
  esac
  S5_POST_MODEL="$PWD/target/s5/$sample/posted-model.json" \
    nix develop "$project" -c "$s5" plan "target/s5/$sample" "$out/$sample" --fronts harmonic-trial
  S5_SAMPLE="$sample" S5_AFTER_DIR="$PWD/$out/$sample" \
    nix develop "$project" -c cargo test --release -j 8 -p chipwise-cam --lib \
      s5_after_camcheck -- --ignored --nocapture
  nix develop "$project" -c "$s5" compare "target/s5/$sample" "$out/$sample" --levels "$levels"
done
```

The replay writes `after-camcheck.json` before applying its assertions. Compare the emitted report even when the test exits on a measured gate. The focused release planner and evaluator tests passed 21 and 19 tests respectively. Timing is single-threaded on the shared host. The kernel timings are from this host's section dump. Historical posted numbers and timings are from run 13b.

Both release planning runs produced identical paths, tags, gaps and work counters after removing timing fields. The recorded release operation totals in the tables came from the first run, while the updated production test was building. The lower-priority repeat took 5.760 s Bracket, 14.564 s Manifold and 42.488 s Mold. Each repeat still exceeds its budget. Run 13b path metrics use the historical `e214f31b` spike on these section dumps.
