# S5 run 20u

The baseline is the production-scheduled scalar wavefront planner at `994c44f1`. The subsequent run 20s and 20t commits contain measurement and trace artifacts. The production workloads use the frozen Bracket, Manifold and Mold schedules. The coupon matrix uses the same 19 fixtures and eight variants as run 20s.

The stock-preserving candidate with scheduled wall stations retained matched all 37 baseline residue masks. All 152 coupon variants passed their baseline-relative gates. The candidate fell short of halving curved-front chords. The main reduction limit was preserving the live planning stock between passes.

## Toolpath tolerance and certification

The section reader accepts an optional roughing `toolpath_tolerance_mm` on each level. The current roughing parameters and frozen sections supply no operation-level toolpath tolerance, so this run uses the single 0.010 mm default. The normalized planner chart converts that physical length to chart units. The dump band remains the boundary allowance.

The fitter works on the selected, loaded body of a pass. It retains the entry and departure tangents, wall lead boundaries and cut-to-travel transitions. Straight guide spans join through tangent fillets of one tool radius where the fit and neighbouring spans permit one. Larger geometric corners retain their stations at the fit stage. Guide and fillet displacement share the fit tolerance. The tessellator then chooses long forward chords within the same declared tolerance of the fitted curve, including its sampling error. For unscheduled wall spans, the dumped wall defines the guide. Each replacement chord stays on the stock side and passes the existing legal-domain and protected-stock checks. Scheduled wall runs retain the original coordinates of every station for later arrival proofs.

The planner recertifies the replacement with the existing live-stock chord guard and travel, crossing, finishing and scheduled-arrival checks. It also requires the same live planning cells after the pass and no increase in material on the independent section raster. A refused replacement uses the original pass. The fit runs in the main front and wall loop.

## Why the stock guard matters

The first candidate allowed live planning cells to move. It passed production camcheck on Bracket and Mold with zero omitted chords or uncleared travel. Bracket L2 changed from 20 to 11 wall runs, and the existing left-fillet gap grew by 3.9902 mm². On Mold L11 the one-way pass tags fell from 162 to 125 and the stop labelled “front has no certified approach from cleared stock” grew from 286.849 to 355.535 mm². The largest added residue component was 66.8936 mm² near chart (50.534, 55.101) mm. Those are downstream pass-selection changes on the altered sweeps. A narrower guard that preserved only planning cells in reach of a wall produced the same Bracket family counts and residue masks as the stock-preserving variant.

| First candidate | Exported cut chords | Posted exact-stop cut (s) | Replay blended cut (s) | Reachable residue (mm²) |
| --- | ---: | ---: | ---: | ---: |
| Bracket L0 | 9,529 → 1,993 | 224.951 → 133.444 | 76.739 → 75.077 | 8.7715 → 8.7715 |
| Bracket L2 | 4,568 → 709 | 88.525 → 47.803 | 29.375 → 27.336 | 8.7715 → 12.7617 |
| Bracket total | 33,947 → 7,912 | 839.457 → 493.492 | 308.051 → 300.328 | 26.3145 → 30.3047 |
| Manifold total | 40,705 → 37,073 | 1,265.601 → 1,240.989 | 438.709 → 436.971 | 1,129.5439 → 1,128.4717 |
| Mold L11 | 20,287 → 11,704 | 388.067 → 307.190 | 107.464 → 104.953 | 346.4473 → 409.1484 |
| Mold total | 76,095 → 37,941 | 1,808.174 → 1,311.256 | 552.574 → 546.542 | 803.3379 → 870.5127 |

In the stock-preserving run, the Bracket L0 fitter proposed 7,341 → 1,116 chords across 21 major one-way trials and 1,790 → 360 chords across three ring trials. The Mold L11 trace, which includes scheduled retries, recorded 51,916 → 8,910 proposed chords across 275 one-way trials. These trials passed the local chord certificate and were refused by the subsequent pass constraints. On Bracket L0 the surviving chord reduction is 205, and the post emits 4,501 cutting blocks in both runs. The stock guard limits the curved-front reduction. Collinear merging absorbs most of the savings the guard permits.

The stock-preserving variant still changed Manifold L6 by 179 cells, adding 17 and clearing 162 for a 1.5732 mm² changed footprint. It exactly reproduced the first candidate's L6 path and residue. The wall chord count fell from 1,150 to 673, the corner-peel count rose from 854 to 897 and the posted cut block count rose from 3,762 to 3,765. Posted cutting moved from 151.913 to 152.013 seconds, and blended cutting from 50.340 to 50.423 seconds. Retaining all scheduled wall stations restored the exact L6 baseline path, annotations, incoming transfer and residue mask.

## Validation method

Posted exact-stop seconds come from production camcheck's `CycleSplit` on decoded, rounded blocks. Replay blended seconds use the independent evaluator's junction-deviation timing on lateral cutting, including the kernel's cutting leads. These cutting columns exclude ramps and plunges. Non-cutting seconds cover fed links and rapids and exclude entries. Replay also excludes between-level transfers outside the dumped chart paths. Planning wall seconds sum per-level observations from jobs that overlapped on this host. [Timing definitions](../run20s/measure.md)

Cut chord counts use nonzero lateral chords from the exported path unless the table names a later stage. In overlapping tags, the narrowest pass owns the chord. Inter-pass motion is attributed to the upcoming family, and a posted merge to its first source chord. Tiny counts show unexcepted and all tiny moves.

The residue comparison uses independent reachable-stock masks at R/64 pitch. Added cells are residue left only by the candidate. Cleared cells are residue left only by the baseline. Their sum gives the changed footprint and their difference gives the net change. The gate allows at most 0.5 mm² of change per level and no increase in a sample's total residue. The zero gates cover wrong-direction cutting, fed-link stock contact, entry violations, rapid collisions, omitted cuts and entries, unposted cuts, uncleared travel, illegal centre motion, protected overlap and failed rapid certificates.

## Production levels

| Section | Cut chords | Posted exact-stop cut (s) | Replay blended cut (s) | Tiny, unexcepted / all | Same-family crossings | Between-family crossings | Reachable residue (mm²) | Added / cleared cells | Changed footprint (mm²) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket L0 | 9529 → 9519 | 224.951 → 224.951 | 76.739 → 76.739 | 30/30 → 30/30 | 9 → 9 | 46 → 46 | 8.7715 → 8.7715 | 0 / 0 | 0.0000 |
| Bracket L1 | 9823 → 9823 | 245.935 → 245.935 | 83.421 → 83.421 | 33/33 → 33/33 | 8 → 8 | 52 → 52 | 8.7715 → 8.7715 | 0 / 0 | 0.0000 |
| Bracket L2 | 4568 → 4568 | 88.525 → 88.525 | 29.375 → 29.375 | 33/33 → 33/33 | 18 → 18 | 25 → 25 | 8.7715 → 8.7715 | 0 / 0 | 0.0000 |
| Bracket L3 | 2802 → 2802 | 78.524 → 78.524 | 32.770 → 32.770 | 4/4 → 4/4 | 1 → 1 | 3 → 3 | 0.0000 → 0.0000 | 0 / 0 | 0.0000 |
| Bracket L4 | 2921 → 2921 | 85.186 → 85.186 | 34.679 → 34.679 | 5/5 → 5/5 | 1 → 1 | 3 → 3 | 0.0000 → 0.0000 | 0 / 0 | 0.0000 |
| Bracket L5 | 2946 → 2946 | 79.818 → 79.818 | 33.184 → 33.184 | 3/3 → 3/3 | 1 → 1 | 5 → 5 | 0.0000 → 0.0000 | 0 / 0 | 0.0000 |
| Bracket L6 | 1358 → 1358 | 36.518 → 36.518 | 17.884 → 17.884 | 0/0 → 0/0 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0 / 0 | 0.0000 |
| **Bracket total** | 33947 → 33937 | 839.457 → 839.457 | 308.051 → 308.051 | 108/108 → 108/108 | 38 → 38 | 134 → 134 | 26.3145 → 26.3145 | 0 / 0 | 0.0000 |
| Manifold L0 | 7239 → 6887 | 215.469 → 214.693 | 65.761 → 65.535 | 114/114 → 113/113 | 29 → 30 | 34 → 27 | 64.1865 → 64.1865 | 0 / 0 | 0.0000 |
| Manifold L1 | 6039 → 6010 | 196.139 → 196.615 | 63.519 → 63.781 | 108/108 → 108/108 | 19 → 19 | 22 → 19 | 0.2021 → 0.2021 | 0 / 0 | 0.0000 |
| Manifold L2 | 4471 → 4471 | 152.558 → 152.558 | 48.552 → 48.552 | 227/227 → 227/227 | 0 → 0 | 37 → 37 | 255.3662 → 255.3662 | 0 / 0 | 0.0000 |
| Manifold L3 | 4759 → 4759 | 158.850 → 158.850 | 50.078 → 50.078 | 269/269 → 269/269 | 0 → 0 | 25 → 25 | 223.7871 → 223.7871 | 0 / 0 | 0.0000 |
| Manifold L4 | 166 → 137 | 6.428 → 5.217 | 2.192 → 2.192 | 19/19 → 19/19 | 3 → 3 | 6 → 6 | 26.5166 → 26.5166 | 0 / 0 | 0.0000 |
| Manifold L5 | 4624 → 4624 | 155.641 → 155.641 | 51.493 → 51.493 | 246/246 → 246/246 | 0 → 0 | 31 → 31 | 183.4805 → 183.4805 | 0 / 0 | 0.0000 |
| Manifold L6 | 4879 → 4879 | 151.913 → 151.913 | 50.340 → 50.340 | 230/230 → 230/230 | 0 → 0 | 35 → 35 | 189.8438 → 189.8438 | 0 / 0 | 0.0000 |
| Manifold L7 | 4370 → 4370 | 140.758 → 140.758 | 42.280 → 42.280 | 218/218 → 218/218 | 0 → 0 | 21 → 21 | 185.9854 → 185.9854 | 0 / 0 | 0.0000 |
| Manifold L8 | 886 → 833 | 21.760 → 21.701 | 15.798 → 15.787 | 5/5 → 5/5 | 1 → 1 | 15 → 15 | 0.0439 → 0.0439 | 0 / 0 | 0.0000 |
| Manifold L9 | 1091 → 1020 | 22.042 → 22.054 | 16.234 → 16.227 | 8/8 → 8/8 | 2 → 2 | 20 → 20 | 0.0439 → 0.0439 | 0 / 0 | 0.0000 |
| Manifold L10 | 1091 → 1020 | 22.042 → 22.054 | 16.234 → 16.227 | 8/8 → 8/8 | 2 → 2 | 20 → 20 | 0.0439 → 0.0439 | 0 / 0 | 0.0000 |
| Manifold L11 | 1090 → 1020 | 22.001 → 22.054 | 16.226 → 16.227 | 8/8 → 8/8 | 2 → 2 | 20 → 20 | 0.0439 → 0.0439 | 0 / 0 | 0.0000 |
| **Manifold total** | 40705 → 40030 | 1265.601 → 1264.108 | 438.709 → 438.720 | 1460/1460 → 1459/1459 | 58 → 59 | 286 → 276 | 1129.5439 → 1129.5439 | 0 / 0 | 0.0000 |
| Mold L0 | 979 → 942 | 46.273 → 45.284 | 12.587 → 12.586 | 0/0 → 0/0 | 2295 → 2318 | 0 → 0 | 10.7139 → 10.7139 | 0 / 0 | 0.0000 |
| Mold L1 | 1067 → 1055 | 52.796 → 52.456 | 14.867 → 14.849 | 14/14 → 14/14 | 4200 → 4140 | 1 → 1 | 9.7910 → 9.7910 | 0 / 0 | 0.0000 |
| Mold L2 | 349 → 349 | 12.346 → 12.346 | 2.964 → 2.964 | 0/0 → 0/0 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0 / 0 | 0.0000 |
| Mold L3 | 16554 → 16416 | 480.445 → 480.227 | 138.103 → 138.103 | 33/33 → 33/33 | 61 → 61 | 311 → 311 | 119.3379 → 119.3379 | 0 / 0 | 0.0000 |
| Mold L4 | 64 → 64 | 2.075 → 2.075 | 0.543 → 0.543 | 3/3 → 3/3 | 0 → 0 | 0 → 0 | 67.1572 → 67.1572 | 0 / 0 | 0.0000 |
| Mold L5 | 177 → 177 | 3.981 → 3.981 | 1.020 → 1.020 | 5/5 → 5/5 | 0 → 0 | 1 → 1 | 13.4824 → 13.4824 | 0 / 0 | 0.0000 |
| Mold L6 | 14660 → 13997 | 438.145 → 436.450 | 148.852 → 148.818 | 13/13 → 13/13 | 16 → 16 | 269 → 269 | 0.0000 → 0.0000 | 0 / 0 | 0.0000 |
| Mold L7 | 50 → 50 | 1.883 → 1.883 | 0.408 → 0.408 | 0/0 → 0/0 | 0 → 0 | 0 → 0 | 12.6387 → 12.6387 | 0 / 0 | 0.0000 |
| Mold L8 | 282 → 282 | 5.092 → 5.092 | 0.909 → 0.909 | 0/0 → 0/0 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0 / 0 | 0.0000 |
| Mold L9 | 112 → 112 | 2.296 → 2.296 | 0.453 → 0.453 | 1/1 → 1/1 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0 / 0 | 0.0000 |
| Mold L10 | 50 → 50 | 1.096 → 1.096 | 0.154 → 0.154 | 1/1 → 1/1 | 0 → 0 | 0 → 0 | 2.7070 → 2.7070 | 0 / 0 | 0.0000 |
| Mold L11 | 20287 → 19663 | 388.067 → 387.679 | 107.464 → 107.422 | 163/163 → 160/160 | 180 → 180 | 155 → 136 | 346.4473 → 346.4473 | 0 / 0 | 0.0000 |
| Mold L12 | 18570 → 17318 | 324.156 → 320.809 | 89.937 → 89.466 | 184/184 → 176/176 | 170 → 170 | 288 → 247 | 209.0479 → 209.0479 | 0 / 0 | 0.0000 |
| Mold L13 | 821 → 821 | 12.735 → 12.735 | 8.861 → 8.861 | 8/8 → 8/8 | 0 → 0 | 0 → 0 | 7.4355 → 7.4355 | 0 / 0 | 0.0000 |
| Mold L14 | 208 → 208 | 3.565 → 3.565 | 0.441 → 0.441 | 8/8 → 8/8 | 0 → 0 | 0 → 0 | 3.7881 → 3.7881 | 0 / 0 | 0.0000 |
| Mold L15 | 145 → 145 | 2.804 → 2.804 | 0.323 → 0.323 | 9/9 → 9/9 | 0 → 0 | 0 → 0 | 0.7910 → 0.7910 | 0 / 0 | 0.0000 |
| Mold L16 | 0 → 0 | 0.000 → 0.000 | 0.000 → 0.000 | 0/0 → 0/0 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0 / 0 | 0.0000 |
| Mold L17 | 1720 → 1720 | 30.418 → 30.418 | 24.688 → 24.688 | 1/1 → 1/1 | 0 → 0 | 3 → 3 | 0.0000 → 0.0000 | 0 / 0 | 0.0000 |
| **Mold total** | 76095 → 73369 | 1808.174 → 1801.197 | 552.574 → 552.008 | 443/443 → 432/432 | 6922 → 6885 | 1028 → 968 | 803.3379 → 803.3379 | 0 / 0 | 0.0000 |

## Cutting by pass type

| Section | Pass type | Cut chords | Posted exact-stop cut (s) | Replay blended cut (s) |
| --- | ---: | ---: | ---: | ---: |
| Bracket L0 | offset_ring | 1791 → 1791 | 72.938 → 72.938 | 26.419 → 26.419 |
| Bracket L0 | one_way_offset | 6832 → 6822 | 130.733 → 130.733 | 41.081 → 41.081 |
| Bracket L0 | wall_offset | 906 → 906 | 21.281 → 21.281 | 9.240 → 9.240 |
| Bracket L0 | kernel, untagged | 2570 | 141.766 | 59.756 |
| Bracket L3 | offset_ring | 598 → 598 | 21.372 → 21.372 | 8.973 → 8.973 |
| Bracket L3 | one_way_offset | 1504 → 1504 | 40.142 → 40.142 | 14.520 → 14.520 |
| Bracket L3 | wall_offset | 700 → 700 | 17.011 → 17.011 | 9.277 → 9.277 |
| Bracket L3 | kernel, untagged | 1409 | 74.625 | 33.933 |
| Bracket total | offset_ring | 5956 → 5956 | 229.885 → 229.885 | 88.896 → 88.896 |
| Bracket total | one_way_offset | 23103 → 23093 | 493.333 → 493.333 | 161.149 → 161.149 |
| Bracket total | wall_offset | 4888 → 4888 | 116.238 → 116.238 | 58.006 → 58.006 |
| Manifold L6 | corner_peel | 854 → 854 | 14.203 → 14.203 | 9.094 → 9.094 |
| Manifold L6 | one_way_offset | 2550 → 2550 | 105.706 → 105.706 | 27.732 → 27.732 |
| Manifold L6 | spiral | 325 → 325 | 12.916 → 12.916 | 2.878 → 2.878 |
| Manifold L6 | wall_offset | 1150 → 1150 | 19.087 → 19.087 | 10.637 → 10.637 |
| Manifold L6 | kernel, untagged | 4949 | 192.774 | 69.837 |
| Manifold total | corner_peel | 5849 → 5849 | 94.219 → 94.219 | 62.438 → 62.438 |
| Manifold total | offset_ring | 2521 → 2492 | 63.049 → 61.838 | 32.685 → 32.685 |
| Manifold total | one_way_offset | 21354 → 20714 | 793.968 → 793.896 | 214.511 → 214.563 |
| Manifold total | spiral | 4195 → 4195 | 168.805 → 168.805 | 37.949 → 37.949 |
| Manifold total | wall_offset | 6786 → 6780 | 145.560 → 145.350 | 91.125 → 91.083 |
| Mold L11 | one_way_offset | 19851 → 19227 | 377.144 → 376.756 | 102.129 → 102.087 |
| Mold L11 | wall_offset | 436 → 436 | 10.923 → 10.923 | 5.335 → 5.335 |
| Mold L11 | kernel, untagged | 4813 | 225.280 | 86.927 |
| Mold total | corner_peel | 1009 → 1009 | 18.445 → 18.445 | 2.645 → 2.645 |
| Mold total | offset_ring | 7500 → 7451 | 344.991 → 343.662 | 110.821 → 110.802 |
| Mold total | one_way_offset | 64574 → 61866 | 1375.296 → 1369.406 | 407.275 → 406.680 |
| Mold total | spiral | 551 → 551 | 21.711 → 21.711 | 4.777 → 4.777 |
| Mold total | wall_offset | 2461 → 2492 | 47.731 → 47.972 | 27.057 → 27.104 |

## Whole-operation timing

| Sample | Planner | Posted exact-stop cut (s) | Replay blended cut (s) | Posted exact-stop non-cut (s) | Replay blended non-cut (s) | Planning wall (s) | Reachable residue (mm²) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | Kernel | 718.956 | 301.572 | 622.367 | 526.470 | 10.825 | 46.1953 |
| Bracket | Wavefront 994c44f1 | 839.457 | 308.051 | 136.669 | 130.427 | 41.937 | 26.3145 |
| Bracket | Run 20u | 839.457 | 308.051 | 136.669 | 130.427 | 54.958 | 26.3145 |
| Manifold | Kernel | 1339.354 | 514.797 | 844.841 | 675.902 | 14.381 | 954.4482 |
| Manifold | Wavefront 994c44f1 | 1265.601 | 438.709 | 874.225 | 873.969 | 610.445 | 1129.5439 |
| Manifold | Run 20u | 1264.108 | 438.720 | 873.307 | 873.189 | 547.154 | 1129.5439 |
| Mold | Kernel | 920.406 | 373.480 | 537.110 | 435.547 | 40.591 | 350.2705 |
| Mold | Wavefront 994c44f1 | 1808.174 | 552.574 | 285.180 | 259.730 | 146.761 | 803.3379 |
| Mold | Run 20u | 1801.197 | 552.008 | 282.950 | 258.017 | 162.521 | 803.3379 |

## Production reconstruction

| Section | Exported cut chords | Collinear merges | Reconstructed cut moves | Posted cut moves |
| --- | ---: | ---: | ---: | ---: |
| Bracket L0 | 9529 → 9519 | 5028 → 5018 | 4501 → 4501 | 4501 → 4501 |
| Bracket L3 | 2802 → 2802 | 1309 → 1309 | 1493 → 1493 | 1493 → 1493 |
| Bracket total | 33947 → 33937 | 17358 → 17348 | 16589 → 16589 | 16589 → 16589 |
| Manifold L6 | 4879 → 4879 | 1117 → 1117 | 3762 → 3762 | 3762 → 3762 |
| Manifold total | 40705 → 40030 | 10462 → 9821 | 30243 → 30209 | 30243 → 30209 |
| Mold L11 | 20287 → 19663 | 8510 → 7896 | 11777 → 11767 | 11777 → 11767 |
| Mold total | 76095 → 73369 | 32106 → 29740 | 43989 → 43629 | 43989 → 43629 |

## Production gates

| Sample | Camcheck baseline / candidate | Zero gates baseline / candidate | Largest level net change (mm²) | Largest changed footprint (mm²) | Total residue change (mm²) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | pass / pass | all zero / all zero | 0.0000 | 0.0000 | +0.0000 |
| Manifold | non-cutting assertion / non-cutting assertion | all zero / all zero | 0.0000 | 0.0000 | +0.0000 |
| Mold | pass / pass | all zero / all zero | 0.0000 | 0.0000 | +0.0000 |

Manifold camcheck reached only the known non-cutting assertion. The candidate posted 873.307 s against 844.841 s for the kernel and 874.225 s for the baseline wavefront. All safety counts were zero.

## Arc estimate at 0.010 mm

The estimate fits endpoint-preserving lines and circular arcs up to half a turn. It chooses the longest feasible prefix found by a greedy search, checks radial deviation along the sampled curve segments and preserves direction and pass boundaries. It uses smooth-fit traces when the exported pass contains their directed endpoints. The matched traces cover one Bracket L0 chord and 27 Mold L11 chords. The remaining spans use the exported cut polyline as a proxy. For sampled fits, one sixteenth of the tolerance covers sampling error. The all-motion estimates retain existing entry and travel block counts. Posted and replayed motion uses linear chords.

| Section | Posted cut blocks | Estimated line blocks | Estimated arc blocks | Estimated cut blocks | Retained entry and travel blocks | Estimated all-motion blocks |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket L0 | 4,501 | 122 | 348 | 470 | 194 | 664 |
| Mold L11 | 11,767 | 335 | 727 | 1,062 | 718 | 1,780 |

## Coupon matrix

| Coupon | Scored | Exact-fit refusals | Path or tag changes | Regressions |
| --- | ---: | ---: | ---: | --- |
| a-straight-band | 8/8 | 0 | 8 | — |
| b-convex-band | 8/8 | 0 | 0 | — |
| c-round-pocket | 8/8 | 0 | 1 | — |
| d-off-centre-rectangle | 8/8 | 0 | 8 | — |
| e-one-boss | 8/8 | 0 | 8 | — |
| f-two-bosses | 8/8 | 0 | 8 | — |
| g-narrow-channel | 8/8 | 0 | 2 | — |
| h-bottleneck | 8/8 | 0 | 6 | — |
| i-funnel | 8/8 | 0 | 8 | — |
| j-reserved-bore | 8/8 | 0 | 8 | — |
| k-one-pass-skin | 8/8 | 0 | 0 | — |
| l-asymmetric-skin | 8/8 | 0 | 0 | — |
| m-tool-diameter | 8/8 | 8 | 0 | — |
| n-short-side-band | 8/8 | 0 | 8 | — |
| o-boss-bridge | 8/8 | 0 | 8 | — |
| p-island-funnel | 8/8 | 0 | 8 | — |
| q-exterior-thin-skin | 8/8 | 0 | 8 | — |
| r-boss-wall-corner | 8/8 | 0 | 8 | — |
| s-thin-floor-pocket | 8/8 | 0 | 0 | — |
| **Total** | 152/152 | 8 | 97 | 0 |

All 133 normalized twin comparisons passed.

The seven focused wavefront tests passed. The production schedules exercised the frozen sections covered by the existing ignored termination test. The repository fast check scoped to `d6dc1f81` passed.

The complete raw production and coupon receipts are under `/tmp/s5-run20u/scheduled-wall` on the NixOS host. The baseline receipts are under `/tmp/s5-run20s/base`.
