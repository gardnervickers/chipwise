# S5 round 4 run 14c

## Verdict

All 37 levels were planned, posted through the existing production replay, and compared. Both prototypes miss coverage and zero omissions. Mold L11 keeps its nested bay and cuts the mouth of the south funnel. The north funnel attempts retain no cutting arc. Manifold L5 cuts a stack of right lobe arcs and a shorter left arc bundle, while the far tips and both bridges remain unswept.

The posted returns meet the kernel time at both prototypes, with zero fed-link contact. Mold L11 takes 51.22 s in non-cutting moves versus 143.60 s for the kernel, and Manifold L5 takes 33.60 s versus 130.83 s. Reachable residue rises to 932.99 mm² on Mold L11 and 1,205.15 mm² on Manifold L5. Both are worse than run 14a. The shorter Manifold posted cycle covers substantially less stock.

Same-run whole-operation timing passes Bracket at 6.53 s versus 7.61 s. Manifold takes 15.64 s versus 11.59 s, and Mold takes 23.77 s versus 21.07 s. All three exceed the original absolute 3/3/5 s goals.

[Prototype comparisons, four pictures, and per-pass air fractions](first-levels.md)

## Posted operation totals

| Sample | Posted cycle s | Entry s | Wrong direction mm | Fed-link contact mm | Reachable residue mm² | Lifts | Reversals | Loaded chord crossings | Plan ms | Non-cutting s | Spike/kernel | Run 14c misses |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 1342.54 → 430.35 → 451.70 → 451.70 | 1.21 → 0.93 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 14.993 → 0.000 → 0.000 | 46.20 → 36.41 → 79.19 → 79.19 | 424 → 37 → 46 → 46 | 57 → 0 → 0 → 0 | 475 → 0 → 16 → 16 | 7606.32 → 834.38 → 7411.05 → 6525.48 | 622.37 → 84.33 → 83.30 → 83.30 | 0.86× | native replay assertions, reachable residue, loaded crossings |
| Manifold | 2601.60 → 2575.08 → 1736.89 → 1759.47 | 417.40 → 447.20 → 416.19 → 416.19 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 274.481 → 0.000 → 0.000 | 954.45 → 1439.96 → 5324.61 → 6775.34 | 340 → 810 → 375 → 359 | 589 → 516 → 231 → 272 | 2357 → 0 → 205 → 150 | 11589.18 → 13917.52 → 16250.54 → 15638.82 | 844.84 → 710.94 → 299.61 → 309.94 | 1.35× | native replay assertions, slower than same-run kernel, reachable residue, reversals, loaded crossings |
| Mold | 1712.60 → 2782.16 → 1696.41 → 1598.35 | 255.09 → 278.76 → 254.26 → 254.26 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 672.310 → 0.000 → 0.000 | 350.27 → 763.14 → 1382.69 → 1788.75 | 377 → 222 → 324 → 252 | 259 → 68 → 61 → 61 | 416 → 0 → 77 → 32 | 21074.65 → 4633.36 → 44716.52 → 23766.00 | 537.11 → 462.10 → 262.90 → 217.46 | 1.13× | native replay assertions, slower than same-run kernel, reachable residue, reversals, loaded crossings |

Values run kernel → run 13b → run 14a → run 14c. The kernel and run 14c columns use the current posted replay and independent comparison, including the same-run release plan timings. Historical values come from the published run 14a comparison. Non-cutting time is posted fed links plus rapids, including retracts in whichever bucket matches their command.

## Planning work

| Sample | Trace ms | Field ms | Check ms | Engagement replay ms | Final link checks ms | Candidate trials | Chord checks | Exact front trials | Field reported complete | All solved attempts | Omitted cut chords | Omitted cut mm | Omitted entry chords |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 24.88 | 390.19 | 45.24 | 1827.89 | 730.25 | 317 | 31639 | 0 | 0 | 0 | 189 | 82.30 | 0 |
| Manifold | 74.55 | 1130.30 | 659.84 | 4429.11 | 2713.07 | 5259 | 68928 | 2467 | 0 | 22 | 257 | 104.44 | 0 |
| Mold | 177.06 | 815.01 | 402.60 | 3746.47 | 3293.55 | 1505 | 66295 | 612 | 2 | 16 | 222 | 84.43 | 0 |

## Bracket per-level metrics

| Level | Posted cycle s | Entry s | Wrong direction mm | Fed-link contact mm | Reachable residue mm² | Lifts | Reversals | Loaded chord crossings | Plan ms | Non-cutting s | Run 14c misses |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 234.50 → 103.47 → 101.01 → 101.01 | 1.21 → 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.861 → 0.000 → 0.000 | 17.26 → 12.14 → 23.24 → 23.24 | 107 → 11 → 15 → 15 | 10 → 0 → 0 → 0 | 100 → 0 → 8 → 8 | 1122.96 → 201.59 → 1278.88 → 1485.06 | 91.53 → 20.99 → 20.12 → 20.12 | reachable residue, total residue, plan time, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L1 | 249.01 → 104.72 → 103.27 → 103.27 | 0.00 → 0.72 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.861 → 0.000 → 0.000 | 14.96 → 12.14 → 23.24 → 23.24 | 87 → 12 → 15 → 15 | 13 → 0 → 0 → 0 | 96 → 0 → 8 → 8 | 1040.63 → 187.37 → 1171.74 → 871.87 | 105.90 → 21.52 → 22.38 → 22.38 | reachable residue, total residue, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L2 | 248.05 → 54.05 → 47.21 → 47.21 | 0.00 → 0.21 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 13.272 → 0.000 → 0.000 | 13.97 → 12.14 → 32.71 → 32.71 | 62 → 7 → 7 → 7 | 6 → 0 → 0 → 0 | 23 → 0 → 0 → 0 | 1375.09 → 104.80 → 958.91 → 434.04 | 97.91 → 15.00 → 11.12 → 11.12 | reachable residue, total residue, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, short family passes |
| L3 | 167.45 → 52.32 → 52.21 → 52.21 | 0.00 → 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 → 0.00 | 58 → 3 → 3 → 3 | 12 → 0 → 0 → 0 | 86 → 0 → 0 → 0 | 997.64 → 93.59 → 493.87 → 305.84 | 92.83 → 8.60 → 8.49 → 8.49 | — |
| L4 | 193.91 → 52.57 → 52.57 → 52.57 | 0.00 → 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 → 0.00 | 56 → 3 → 3 → 3 | 8 → 0 → 0 → 0 | 102 → 0 → 0 → 0 | 1220.87 → 94.69 → 404.66 → 306.52 | 109.56 → 8.85 → 8.85 → 8.85 | — |
| L5 | 159.73 → 20.11 → 52.35 → 52.35 | 0.00 → 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 → 0.00 | 39 → 1 → 3 → 3 | 3 → 0 → 0 → 0 | 29 → 0 → 0 → 0 | 1464.49 → 44.64 → 2599.33 → 2752.92 | 81.17 → 5.63 → 8.63 → 8.63 | plan time, fed air |
| L6 | 89.88 → 43.11 → 43.07 → 43.07 | 0.00 → 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 → 0.00 | 15 → 0 → 0 → 0 | 5 → 0 → 0 → 0 | 39 → 0 → 0 → 0 | 856.84 → 107.71 → 503.67 → 369.24 | 43.47 → 3.75 → 3.71 → 3.71 | — |

## Manifold per-level metrics

| Level | Posted cycle s | Entry s | Wrong direction mm | Fed-link contact mm | Reachable residue mm² | Lifts | Reversals | Loaded chord crossings | Plan ms | Non-cutting s | Run 14c misses |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 364.49 → 373.79 → 357.74 → 363.03 | 22.54 → 25.34 → 21.32 → 21.32 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.940 → 0.000 → 0.000 | 40.29 → 300.44 → 313.82 → 290.24 | 91 → 71 → 60 → 53 | 49 → 6 → 8 → 8 | 194 → 0 → 35 → 8 | 1408.48 → 2054.73 → 2739.15 → 1920.00 | 134.97 → 88.94 → 40.46 → 42.58 | reversals, posted cycle, reachable residue, pocket residue, total residue, plan time, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L1 | 224.52 → 344.47 → 348.82 → 353.56 | 15.13 → 19.40 → 15.13 → 15.13 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 90.756 → 0.000 → 0.000 | 2.55 → 5.92 → 31.25 → 18.32 | 52 → 62 → 53 → 45 | 20 → 6 → 8 → 8 | 24 → 0 → 17 → 9 | 2237.51 → 1216.65 → 5629.42 → 7145.58 | 82.74 → 72.58 → 39.00 → 40.55 | reversals, posted cycle, reachable residue, total residue, plan time, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, early region switches, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes, fed air |
| L2 | 384.96 → 325.04 → 159.23 → 161.99 | 52.94 → 57.91 → 52.94 → 52.94 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 37.404 → 0.000 → 0.000 | 184.54 → 260.71 → 1007.82 → 1232.61 | 58 → 134 → 47 → 48 | 112 → 101 → 43 → 51 | 451 → 0 → 33 → 15 | 1637.00 → 2130.21 → 1285.46 → 1218.70 | 128.25 → 86.97 → 27.60 → 28.77 | reversals, reachable residue, pocket residue, total residue, independent replay, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L3 | 404.86 → 375.38 → 186.72 → 189.18 | 74.82 → 82.34 → 74.82 → 74.82 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 37.404 → 0.000 → 0.000 | 190.70 → 222.25 → 1006.95 → 1237.55 | 46 → 148 → 47 → 49 | 116 → 107 → 43 → 51 | 484 → 0 → 35 → 25 | 1978.30 → 2204.68 → 1250.35 → 1588.19 | 128.66 → 109.38 → 33.58 → 33.93 | reversals, reachable residue, pocket residue, total residue, independent replay, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L4 | 40.60 → 45.23 → 37.12 → 37.34 | 30.52 → 37.21 → 30.52 → 30.52 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 22.93 → 26.45 → 28.30 → 28.30 | 0 → 10 → 7 → 7 | 13 → 0 → 0 → 0 | 17 → 0 → 0 → 0 | 266.66 → 20.68 → 247.10 → 97.52 | 6.71 → 6.52 → 5.29 → 5.52 | posted cycle, reachable residue, pocket residue, total residue, lateral p95, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, tiny moves |
| L5 | 396.79 → 349.23 → 171.50 → 176.38 | 62.93 → 64.02 → 62.93 → 62.93 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 36.119 → 0.000 → 0.000 | 154.79 → 216.76 → 979.44 → 1205.15 | 44 → 125 → 39 → 41 | 105 → 101 → 43 → 51 | 423 → 0 → 33 → 19 | 1761.99 → 2068.59 → 1864.63 → 1001.68 | 130.83 → 104.63 → 31.50 → 33.60 | reversals, reachable residue, pocket residue, total residue, independent replay, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L6 | 397.86 → 371.92 → 190.72 → 191.92 | 76.00 → 77.77 → 76.00 → 76.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 35.929 → 0.000 → 0.000 | 188.29 → 190.03 → 979.09 → 1204.11 | 32 → 134 → 41 → 42 | 91 → 99 → 43 → 51 | 328 → 0 → 25 → 26 | 1877.39 → 2135.69 → 1082.03 → 891.91 | 129.09 → 122.66 → 35.34 → 36.77 | reversals, reachable residue, pocket residue, total residue, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L7 | 351.96 → 355.40 → 166.50 → 179.98 | 82.53 → 83.21 → 82.53 → 82.53 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 35.929 → 0.000 → 0.000 | 170.37 → 217.41 → 977.93 → 928.00 | 17 → 126 → 25 → 30 | 83 → 96 → 43 → 52 | 436 → 0 → 27 → 48 | 1984.17 → 2022.08 → 859.94 → 777.83 | 100.67 → 114.24 → 19.67 → 26.61 | reversals, reachable residue, pocket residue, total residue, cut omitted after blocked arrival, pattern count, spacing uniformity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L8 | 9.13 → 8.89 → 29.12 → 26.78 | 0.00 → 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 → 157.76 | 0 → 0 → 14 → 11 | 0 → 0 → 0 → 0 | 0 → 0 → 0 → 0 | 121.51 → 17.06 → 320.01 → 232.84 | 1.15 → 1.49 → 16.28 → 15.67 | short passes, posted cycle, reachable residue, total residue, plan time, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, inconsistent lead radius, cut heading jumps, tiny moves, short family passes, posted non-cutting time |
| L9 | 8.51 → 8.57 → 30.01 → 26.54 | 0.00 → 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 → 157.76 | 0 → 0 → 14 → 11 | 0 → 0 → 0 → 0 | 0 → 0 → 0 → 0 | 120.38 → 16.63 → 303.54 → 280.34 | 0.51 → 1.17 → 17.17 → 15.42 | short passes, posted cycle, reachable residue, total residue, plan time, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, inconsistent lead radius, cut heading jumps, tiny moves, short family passes, posted non-cutting time |
| L10 | 8.58 → 8.62 → 30.60 → 27.07 | 0.00 → 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 → 157.76 | 0 → 0 → 14 → 11 | 0 → 0 → 0 → 0 | 0 → 0 → 0 → 0 | 126.40 → 15.33 → 301.44 → 270.04 | 0.53 → 1.22 → 17.76 → 15.96 | short passes, posted cycle, reachable residue, total residue, plan time, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, inconsistent lead radius, cut heading jumps, tiny moves, short family passes, posted non-cutting time |
| L11 | 9.34 → 8.53 → 28.81 → 25.69 | 0.00 → 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 → 157.76 | 0 → 0 → 14 → 11 | 0 → 0 → 0 → 0 | 0 → 0 → 0 → 0 | 129.46 → 15.16 → 367.46 → 214.20 | 0.74 → 1.13 → 15.97 → 14.58 | short passes, posted cycle, reachable residue, total residue, plan time, cut omitted after blocked arrival, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, inconsistent lead radius, cut heading jumps, tiny moves, short family passes, posted non-cutting time |

## Mold per-level metrics

| Level | Posted cycle s | Entry s | Wrong direction mm | Fed-link contact mm | Reachable residue mm² | Lifts | Reversals | Loaded chord crossings | Plan ms | Non-cutting s | Run 14c misses |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 28.62 → 27.58 → 23.99 → 23.46 | 7.79 → 6.96 → 6.96 → 6.96 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 1.486 → 0.000 → 0.000 | 0.00 → 0.00 → 8.03 → 8.03 | 2 → 0 → 2 → 1 | 17 → 6 → 8 → 8 | 8 → 0 → 0 → 0 | 75.96 → 60.37 → 101.11 → 55.22 | 4.70 → 0.57 → 1.41 → 0.72 | reversals, posted cycle, reachable residue, pocket residue, total residue, pattern count, spacing uniformity, inconsistent lead radius, tiny moves |
| L1 | 26.51 → 28.69 → 23.06 → 24.29 | 8.60 → 8.60 → 8.60 → 8.60 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 1.109 → 0.000 → 0.000 | 0.00 → 0.00 → 8.25 → 0.00 | 0 → 0 → 0 → 1 | 17 → 6 → 8 → 9 | 7 → 0 → 0 → 0 | 78.71 → 57.40 → 98.41 → 43.51 | 3.41 → 0.66 → 0.59 → 0.98 | reversals, posted cycle, total residue, pattern count, spacing uniformity, inconsistent lead radius |
| L2 | 26.94 → 26.83 → 25.54 → 26.29 | 10.23 → 10.23 → 10.23 → 10.23 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 6.732 → 0.000 → 0.000 | 0.00 → 0.00 → 3.74 → 0.00 | 0 → 0 → 2 → 1 | 17 → 8 → 10 → 10 | 10 → 0 → 0 → 0 | 113.01 → 36.89 → 80.60 → 54.91 | 3.69 → 1.95 → 1.52 → 1.08 | reversals, posted cycle, total residue, pattern count, spacing uniformity, inconsistent lead radius, tiny moves |
| L3 | 335.92 → 216.74 → 178.97 → 179.21 | 22.72 → 22.72 → 22.72 → 22.72 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.749 → 0.000 → 0.000 | 47.29 → 147.21 → 145.34 → 145.46 | 104 → 19 → 48 → 49 | 34 → 8 → 12 → 11 | 48 → 0 → 0 → 0 | 1975.78 → 1146.24 → 3744.05 → 1713.16 | 102.35 → 78.46 → 38.77 → 39.07 | reversals, reachable residue, pocket residue, total residue, pattern count, spacing uniformity, untagged passes, inconsistent lead radius, cut heading jumps, tiny moves, short family passes |
| L4 | 24.71 → 23.46 → 14.92 → 14.92 | 11.86 → 11.86 → 11.86 → 11.86 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 82.65 → 82.65 | 0 → 0 → 0 → 0 | 17 → 9 → 2 → 2 | 38 → 0 → 0 → 0 | 97.66 → 32.89 → 29.73 → 17.05 | 3.38 → 0.93 → 0.93 → 0.93 | reversals, reachable residue, pocket residue, total residue, lateral p95 |
| L5 | 23.85 → 19.77 → 22.11 → 22.62 | 11.86 → 11.86 → 11.86 → 11.86 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 6.60 → 2.84 | 0 → 0 → 0 → 2 | 12 → 7 → 11 → 10 | 7 → 0 → 0 → 0 | 179.54 → 34.82 → 98.40 → 44.87 | 4.58 → 0.67 → 0.63 → 1.12 | reversals, posted cycle, reachable residue, pocket residue, total residue, lateral p95, pattern count, neighbour parallelism, spacing uniformity, inconsistent lead radius, cut heading jumps, tiny moves |
| L6 | 164.44 → 25.96 → 140.27 → 140.26 | 0.00 → 0.15 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 107.439 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 → 0.00 | 25 → 0 → 46 → 46 | 0 → 0 → 0 → 0 | 0 → 0 → 0 → 0 | 1272.19 → 70.67 → 3066.57 → 1947.19 | 28.68 → 21.19 → 34.35 → 34.34 | posted cycle, plan time, pattern count, spacing uniformity, untagged passes, cut heading jumps, tiny moves, short family passes, fed air, posted non-cutting time |
| L7 | 22.15 → 22.56 → 16.06 → 17.11 | 13.02 → 13.02 → 13.02 → 13.02 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 22.58 → 20.56 | 0 → 0 → 0 → 1 | 6 → 9 → 2 → 3 | 11 → 0 → 0 → 0 | 176.36 → 36.58 → 19.28 → 14.52 | 4.53 → 1.06 → 0.98 → 1.20 | reversals, reachable residue, pocket residue, total residue, lateral p95, pattern count, neighbour parallelism, spacing uniformity, inconsistent lead radius, tiny moves |
| L8 | 26.45 → 18.72 → 17.03 → 17.09 | 14.59 → 14.59 → 14.59 → 14.59 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 15.66 → 15.66 | 0 → 0 → 0 → 0 | 6 → 4 → 2 → 2 | 1 → 0 → 0 → 0 | 205.91 → 23.30 → 19.51 → 15.31 | 6.66 → 0.68 → 0.67 → 0.73 | reversals, reachable residue, pocket residue, total residue, lateral p95, tiny moves |
| L9 | 28.20 → 18.94 → 16.58 → 16.58 | 14.50 → 14.50 → 14.50 → 14.50 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.01 → 0.00 → 9.20 → 9.20 | 0 → 0 → 0 → 0 | 13 → 7 → 2 → 2 | 32 → 0 → 0 → 0 | 231.65 → 16.80 → 15.14 → 9.84 | 7.74 → 0.69 → 0.68 → 0.68 | reversals, reachable residue, pocket residue, total residue, lateral p95, tiny moves |
| L10 | 21.34 → 18.02 → 18.01 → 18.01 | 15.50 → 15.50 → 15.50 → 15.50 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.01 → 0.00 → 0.00 → 0.00 | 0 → 0 → 0 → 0 | 11 → 4 → 4 → 4 | 20 → 0 → 0 → 0 | 197.90 → 12.97 → 54.45 → 36.85 | 3.13 → 0.69 → 0.69 → 0.69 | reversals, posted cycle, lateral p95, spacing uniformity, tiny moves |
| L11 | 419.06 → 1220.75 → 552.01 → 486.54 | 50.18 → 59.59 → 50.18 → 50.18 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 170.89 → 419.48 → 681.70 → 932.99 | 109 → 116 → 105 → 61 | 39 → 0 → 0 → 0 | 99 → 0 → 45 → 9 | 3539.84 → 1798.59 → 5655.97 → 2772.86 | 143.60 → 180.93 → 74.71 → 51.22 | posted cycle, reachable residue, pocket residue, total residue, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut heading jumps, cut crossings, tiny moves, short family passes |
| L12 | 337.28 → 1012.64 → 514.35 → 482.68 | 0.00 → 12.80 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 554.358 → 0.000 → 0.000 | 122.62 → 184.90 → 388.82 → 561.24 | 76 → 84 → 96 → 68 | 29 → 0 → 0 → 0 | 54 → 0 → 30 → 23 | 12509.14 → 1250.86 → 31104.28 → 16422.48 | 132.43 → 167.57 → 81.75 → 62.12 | posted cycle, reachable residue, total residue, plan time, independent replay, cut omitted after blocked arrival, pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, cut crossings, tiny moves, short family passes, fed air |
| L13 | 153.88 → 40.32 → 60.39 → 50.57 | 24.02 → 26.16 → 24.02 → 24.02 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.438 → 0.000 → 0.000 | 5.33 → 5.64 → 5.70 → 5.70 | 54 → 3 → 16 → 11 | 22 → 0 → 0 → 0 | 62 → 0 → 2 → 0 | 1733.93 → 29.79 → 334.62 → 282.80 | 78.48 → 2.97 → 15.56 → 9.75 | reachable residue, pocket residue, total residue, independent replay, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, inconsistent lead radius, cut heading jumps, tiny moves, short family passes |
| L14 | 36.40 → 25.00 → 26.79 → 26.79 | 23.97 → 23.97 → 23.97 → 23.97 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 3.32 → 5.11 → 3.62 → 3.62 | 7 → 0 → 2 → 2 | 19 → 0 → 0 → 0 | 19 → 0 → 0 → 0 | 182.06 → 1.28 → 20.13 → 28.76 | 7.96 → 1.03 → 2.40 → 2.41 | reachable residue, pocket residue, total residue, lateral p95, cut omitted after blocked arrival, pattern count, neighbour parallelism, untagged passes, cut heading jumps, tiny moves |
| L15 | 26.70 → 26.93 → 28.23 → 28.23 | 26.25 → 26.25 → 26.25 → 26.25 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.79 → 0.79 → 0.79 → 0.79 | 0 → 0 → 1 → 1 | 0 → 0 → 0 → 0 | 0 → 0 → 0 → 0 | 216.08 → 1.02 → 9.29 → 18.81 | 0.21 → 0.68 → 1.60 → 1.60 | posted cycle, lateral p95, posted non-cutting time |
| L16 | 0.00 → 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 → 0.00 | 0 → 0 → 0 → 0 | 0 → 0 → 0 → 0 | 0 → 0 → 0 → 0 | — → — → 13.16 → 12.97 | 0.00 → 0.00 → 0.00 → 0.00 | — |
| L17 | 10.16 → 9.24 → 18.08 → 23.69 | 0.00 → 0.00 → 0.00 → 0.00 | 0.000 → 0.000 → 0.000 → 0.000 | 0.000 → 0.000 → 0.000 → 0.000 | 0.00 → 0.00 → 0.00 → 0.00 | 0 → 0 → 6 → 8 | 0 → 0 → 0 → 0 | 0 → 0 → 0 → 0 | 575.88 → 18.16 → 251.80 → 274.89 | 1.57 → 1.36 → 5.66 → 8.84 | short passes, posted cycle, pattern count, neighbour parallelism, spacing uniformity, order monotonicity, inconsistent lead radius, cut heading jumps, tiny moves, posted non-cutting time |

## Native production replay assertion failures

### Bracket

- L0 omitted 57 planned cut chords
- L1 omitted 57 planned cut chords
- L2 omitted 75 planned cut chords

### Manifold

- L0 omitted 46 planned cut chords
- L1 omitted 51 planned cut chords
- L2 omitted 36 planned cut chords
- L3 omitted 36 planned cut chords
- L4 omitted 3 planned cut chords
- L5 omitted 25 planned cut chords
- L6 omitted 33 planned cut chords
- L7 omitted 23 planned cut chords
- L8 omitted 1 planned cut chords
- L9 omitted 1 planned cut chords
- L10 omitted 1 planned cut chords
- L11 omitted 1 planned cut chords

### Mold

- L11 omitted 33 planned cut chords
- L12 has 1 posted rapid stock collisions
- L12 omitted 149 planned cut chords
- L14 omitted 40 planned cut chords

## Open-floor arrival retries

| Sample | Level | Wider mask selected | Discarded plan ms |
| --- | --- | --- | --- |
| Bracket | L5 | true | 2439.26 |
| Manifold | L1 | true | 4839.06 |
| Mold | L6 | true | 311.87 |
| Mold | L12 | true | 13549.76 |

The production assertions reject 189 omitted Bracket cut chords, 257 Manifold cut chords, and 222 Mold cut chords. All three production outputs report zero omitted entry chords, wrong-direction cutting, fed-link stock contact and entry violations. Their planner models exactly match the models supplied to planning. [Bracket replay](bracket/after-camcheck.json) · [Manifold replay](manifold/after-camcheck.json) · [Mold replay](mold/after-camcheck.json)

Independent replay passes 32 of 37 levels. Manifold L2, L3, and L5 each have 0.09273 mm above the normal engagement ceiling without a matching finish record. At L5 it starts near (57.746, 36.425). Mold L12 has 0.08247 mm above normal without a matching record. Mold L13 has 0.09375 mm above the finishing ceiling. Every level stays within the finishing-length budget. These violations remain in the comparison even where posted direction and contact pass.

The wide-mask retry still runs on Bracket L5, Manifold L1, and Mold L6 and L12. It costs 2.44 s, 4.84 s, 0.31 s and 13.55 s respectively in discarded plans alone. The accepted retries still leave 51 omitted chords on Manifold L1 and 149 on Mold L12. Mold L11 planner engagement replay drops from 1.83 to 0.97 s and final link certification from 2.60 to 1.04 s on this measurement. Manifold L5 drops from 0.58 to 0.43 s in engagement replay and from 0.78 to 0.17 s in final certification. These are profile timings on the shared host.

No bay-with-bundle, enclosed-lobe or neck/channel region qualifies for a `REGION` line. Mold L13 and L17 report complete plain exterior wraps. L13 fails independent replay. L17 is a perimeter wrap without a bay, funnel or neck.

## Field selection and limits

The candidate preserves the harmonic bay guide around the boss. It classifies the long wall beside the neck, defers the wall-side strip, and tries separate arcs from the wide end of each funnel. Those arcs use the locally legal width, bend toward the neck, and reduce the station advance when a candidate exceeds the cut limit. The vector wall remains the final attempt. The southern funnel retains an entrance family. The north overlap and the deeper south overlap still hit previously loaded bay chords, and the west wall stops at the finishing ceiling. A variant that refreshed the bay field before the funnel improved the connected planner gap from 904.29 to 708.84 mm² on Mold L11 and raised emitted omissions from 33 to 48 chords. The frozen comparison uses the earlier candidate throughout.

Trim opens at the load floor and stays open to half that floor. At late shoulders, short legal gaps can be bridged and isolated fragments can be deferred. The old top-shoulder fragment cloud is absent in the prototype view. Substantial reachable stock remains, and many emitted runs still cut below half aim for most of their length. The [per-pass air table](first-levels.md) reports those runs. The initial bay pass and late lobe spacing are still too light across parts of their spans.

For enclosed pockets, the step predictor uses the minimum sampled `|grad u| × allowed width` at loaded stations, with a curvature correction for the entry loops. The widest sampled gap governs the increment. The planner leaves the laps once the loaded portion shrinks, follows the advancing nose in the climb direction, and offers tangent starts from swept predecessor stations. It tries smaller increments and local corrections near the nose. The exact wall reuses the existing measured 1.25× finishing ceiling, with recorded spans restricted to under 1% of cut length. Both Manifold L5 tips still fail the finishing engagement test and neither bridge patch is reached.

## Mold L11 neck

The channel remains 0.299502 mm wide at chart Y = 42.075439 mm. The kernel has no floor crossing there. The nearest kernel cuts on either shoulder are 10.684 mm from the neck centre. The spike excludes the neck collar from the area guide and tries the existing checked channel rule. The retained gap records the lack of a certified slot from the swept shoulder and insufficient room for the minimum trochoid. The funnel residue windows include the broader shoulders separately from this narrow channel diagnosis. [Run 14a neck readback](../run14a/report.md#Mold-L11-neck)

## Arrival and timing handoff

Front starts can reuse an exact station from a previous cut or approach through the cleared side along the previous tangent. The coarse arrival sampler ranks candidates before exact replay. Each harmonic chord is measured once within that replay. The crossing gate rejects a proper intersection with a committed loaded chord only when the candidate also measures above 5°. The planner still runs exact replay on some rejected front candidates. Its timing includes those trials.

Tangent continuation is offered when geometry permits. The existing return helper compares a candidate stay-down route with a lift using its motion cost model. The chronological certifier can shorten the lift or replace an invalid return with a directly certified rapid. There is no joint time comparison across all alternative tangent starts, stay-down routes, and lifted returns at the actual stock state. The posted non-cutting metric uses fed links plus rapids and lifts.

The front-side sweep knows the level's section stock and its own committed geometry. The chronological verifier owns the stock columns from preceding levels and certifies links and cuts after the front is chosen. Consequently a cleared-looking approach can fail in production and invalidate the front's assumed stock history. Incremental certification across that interface requires the planner to propose each arrival and cut against the same chronological state that will be committed. A refusal must feed back before the dependent pass advances. The existing final verifier and release replay assertions remain in place.

The run 14b open-floor retry is in `cam/spikes/s5-front/src/main.rs`. It remains in Job B. The replay retains the original input unless the wider-mask trial improves the omitted length under the existing acceptance checks. The run reports discarded trial work alongside measured plan time.

## Reproduce

The source candidate is `9fcab9c1`. Use the same-run release dumps and a posted model emitted by `s5_after_camcheck` for the same operation. The run used the frozen models from `target/s5/<sample>/posted-model.json`. The timing dump ran the existing release `s5_section_dump` test executable with a separate `CARGO_TARGET_DIR` so it preserved the existing dumps.

```sh
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
project=~/src/github.com/gardnervickers/chipwise
dump=/tmp/s5-run14c-kernel/s5
out="$PWD/target/s5/run14c"
spike=cam/spikes/s5-front
s5="$spike/target/release/s5"
nix develop "$project" -c cargo build --release --locked -j 8 --manifest-path "$spike/Cargo.toml"
for sample in mold manifold bracket; do
  case "$sample" in
    mold) levels=$(seq -s, 0 17) ;;
    manifold) levels=$(seq -s, 0 11) ;;
    bracket) levels=$(seq -s, 0 6) ;;
  esac
  S5_POST_MODEL="$dump/$sample/posted-model.json" \
    nix develop "$project" -c "$s5" plan "$dump/$sample" "$out/$sample" --fronts harmonic-trial
  S5_SAMPLE="$sample" S5_AFTER_DIR="$out/$sample" \
    nix develop "$project" -c cargo test --release --locked -j 8 -p chipwise-cam --lib s5_after_camcheck -- --ignored --nocapture
  nix develop "$project" -c "$s5" compare "$dump/$sample" "$out/$sample" --levels "$levels"
done
S5_DUMP_ROOT="$dump" S5_RUN14C_DIR="$out" nix develop "$project" -c \
  cargo test --release --locked -j 8 --manifest-path "$spike/Cargo.toml" run14c_prototype_evidence -- --ignored
```

The production test writes its JSON before asserting the omission gate. Run comparison even when that test returns a gate failure. Use `bridge_reach.py "$dump/manifold/level-5.json" "$reference" --candidate "$out/manifold/level-5-after.json"` with the historical run 13b plan rebuilt on the same section as in run 14a. The measured patch reference was the `e214f31b` Manifold L5 replay. The separate focused release runs passed 21 planner and 19 evaluator tests. The two-prototype evidence test also passed.

## Machinist views

Reviewed the machinist views for all 37 levels and both prototype paired views.

- Bracket L0 and L1 cut the right band and retain small left-notch fragments. L2 keeps the right band with no retained left-notch cuts. L3 through L5 keep the right bands and perimeter. L6 shows the light perimeter wrap.
- Manifold L0 and L1 show dense rings in the upper pocket and passes along the north edge. L2, L3, and L5 through L7 show the asymmetric lobe pattern with a longer right arc bundle. L4 keeps its narrow slot rails. L8 through L11 show light perimeter cuts and separate corners.
- Mold L0 through L2, L4 through L5 and L7 through L10 show shrinking circular cuts. L3 and L6 use outside-access lanes. L11 and L12 retain the nested bay and leave visible shoulder stock. L13 and L17 show perimeter wraps. L13 through L15 show the separate straight slot cuts and L16 is the empty schedule slot.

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
