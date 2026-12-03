# S5 run 22t

## Baseline at 401b85c8

The frozen production sections use the run 15d posted-stock models. The three experimental flags are off. The run 21p per-level exports and non-timing annotations match byte for byte between the re-gated build and the bitmap build at 44ac6f92. The two commits through 401b85c8 add reports and receipts. [Motion and annotation hashes](../run21p/baseline-paths.tsv)

| Sample | Planning command s, min of 3 | Exported plan timers s, min of 3 | Budget s | Earlier trials / emitted pass | Posted exact-stop s | Replay blended s | Production zero gates |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Bracket | 85.081 | 73.545 | 3 | 96.4 | 972.650 | 441.413 | 0 / 0 / 0 / 0 / 0 / 0 |
| Manifold | 976.739 | 723.436 | 3 | 102.5 | 2,316.012 | 1,274.531 | 0 / 0 / 0 / 0 / 0 / 0 |
| Mold | 219.008 | 137.931 | 5 | 139.5 | 2,114.911 | 788.943 | 0 / 0 / 0 / 0 / 0 / 0 |

The planning command includes posted scheduling, discarded attempts and export. The run 21p releases set `RAYON_NUM_THREADS=4` and shared an eight-CPU affinity allowance. The earlier trial rates count chain certification calls on 70148732, including calls from discarded level attempts. [Timing receipts](../run21p/timings.tsv), [Trial profile](../run21p/profile.md)

The six gate columns are engaged fed link, wrong direction, rapid collision, entry violation, omitted cut chord and omitted entry chord. Tagged replay succeeded for all three samples. Bracket and Mold passed production camcheck. Manifold still fails the separate posted non-cutting assertion at 888.501 s against the kernel’s 844.841 s. [Production re-gate](../run21p/report.md#production-re-gate)

All 168 variants of 21 coupons completed tagged replay, with eight expected exact-fit refusals. Each path and its checked tags match the run 20c flag-off export. On those matching exports, the historical normalized twin scorer found 47 existing failures across 147 base–variant pairs on pass-family, cut-length, residue and relative replay checks. The count excludes the optional sampled geometry check. The synthetic coupons have no production post. Six of 21 base coupons met the 1 s budget. Coupon e took 170.674 s and coupon o took 326.591 s at their minima of three runs. [Coupon re-gate](../run21p/report.md#production-re-gate), [Coupon diagnostics](../run20c/report.md#coupon-matrix)

### Reachable residue per level

Areas in mm² come from independent tagged replay at the levels listed in the frozen sections. Raw sample checks and replay metrics are in `/tmp/s5-run21p/baseline/run-1`. The bitmap exports are in `/tmp/s5-run21p/bitmap-combined/run-1`.

| Level | Bracket | Manifold | Mold |
| ---: | ---: | ---: | ---: |
| 0 | 8.771484 | 47.039062 | 10.713867 |
| 1 | 8.771484 | 0.000000 | 9.791016 |
| 2 | 8.771484 | 224.578125 | 0.000000 |
| 3 | 0.000000 | 231.750000 | 100.037109 |
| 4 | 0.000000 | 26.367188 | 66.823242 |
| 5 | 0.000000 | 169.541016 | 13.482422 |
| 6 | 0.000000 | 168.389648 | 0.000000 |
| 7 | — | 165.348633 | 12.638672 |
| 8 | — | 0.043945 | 0.000000 |
| 9 | — | 0.043945 | 0.000000 |
| 10 | — | 0.043945 | 2.707031 |
| 11 | — | 0.043945 | 344.961914 |
| 12 | — | — | 209.153320 |
| 13 | — | — | 7.435547 |
| 14 | — | — | 3.788086 |
| 15 | — | — | 0.791016 |
| 16 | — | — | 0.000000 |
| 17 | — | — | 0.000000 |
| Total | 26.314453 | 1,033.189453 | 782.323242 |
