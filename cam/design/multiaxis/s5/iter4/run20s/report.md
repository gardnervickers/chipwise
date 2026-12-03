# S5 run 20s

**STOP.** Mold L11 cleared two additional R/64 cells (0.017578 mm²). Manifold L6 left 17 new residue cells and cleared 162 that the baseline left. Both levels exceeded the one-cell change limit. The branch retains the 994c44f1 planner. The tested source is available as a reproducible patch. [Candidate patch](retessellate.patch)

## Baseline and method

The scalar baseline is `994c44f1`. Production checks used the whole frozen Bracket, Manifold and Mold schedules. The independent evaluator compared reachable-stock masks cell by cell on its R/64 raster. The row labeled “Added / cleared” counts cells left only by the candidate and cells left only by the baseline. Tiny moves are the evaluator's run-level counts, with the unexcepted count first. Plan time is the measured planning wall time summed across levels. Jobs overlapped on the same host. [Timing baseline](measure.md)

| Sample | Reachable residue, wavefront / kernel (mm²) | Posted non-cutting, wavefront / kernel (s) | Same-family crossings, wavefront / kernel |
| --- | ---: | ---: | ---: |
| Bracket | 26.314 / 46.195 | 136.669 / 622.367 | 38 / 377 |
| Manifold | 1129.544 / 954.448 | 874.225 / 844.841 | 58 / 675 |
| Mold | 803.338 / 350.271 | 285.180 / 537.110 | 6922 / 420 |

Manifold's baseline camcheck wrote its receipt with all zero-gate counts at zero and failed the separate non-cutting-time assertion. The 11-cell Mold L0 patch from run 20r, centered at (92.45, 46.30) mm, is present in both the `994c44f1` baseline and the final candidate.

## Candidate

The shared fitter runs on selected main-loop front and wall bodies before recertification. Tangent quadratic blends stay within half a planning-raster pitch including the tessellation error. The tessellator uses the section's declared chord error and the existing section tolerance fallback. It retains endpoint tangents, wall lead boundaries and cut-to-travel transitions. A revised trial must pass the existing chord and travel checks and retain the same planning-raster residue. This covers the main planning loop. Exterior-rim finishing and thin-floor cleanup use separate hooks.

The first attempt omitted two production wall chords on each of Bracket L0 and L1. An earlier wall fit had moved off a station reused for a later scheduled arrival. The planning-raster comparison missed the loss of that exact station. The revision coalesces scheduled wall spans only when the original stations lie on the replacement chords, preserving the geometric sweep used by the arrival witness. The final attempt also compared the two pass sweeps on the independent section raster. Mold L11 still had 165 pass tags and 314 link tags, down from 168 and 321 on the baseline. The two later candidates produced the same final path and tags on that level. The local stock comparison accepted passes that led to different subsequent planning and reconstruction.

LinuxCNC TCP supports G2/G3 for supported fixed planes. This experiment emits linear chords. [LinuxCNC arc emitter](../../../../../../crates/chipwise-post/src/tcp/emit.rs)

## Production results

| Level | Cut chords | Posted cutting (s) | Tiny, unexcepted / all | Same-family crossings | Between-family crossings | Plan (s) | Residue (mm²) | Added / cleared cells |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket L0 | 9529 → 9323 | 224.951 → 224.951 | 30/30 → 30/30 | 9 → 9 | 46 → 46 | 10.446 → 25.400 | 8.7715 → 8.7715 | 0 / 0 |
| Bracket L1 | 9823 → 9624 | 245.935 → 245.785 | 33/33 → 31/31 | 8 → 8 | 52 → 50 | 12.728 → 24.436 | 8.7715 → 8.7715 | 0 / 0 |
| Bracket L2 | 4568 → 4568 | 88.525 → 88.525 | 33/33 → 33/33 | 18 → 18 | 25 → 25 | 6.312 → 11.029 | 8.7715 → 8.7715 | 0 / 0 |
| Bracket L3 | 2802 → 2525 | 78.524 → 77.613 | 4/4 → 6/6 | 1 → 0 | 3 → 8 | 2.796 → 5.954 | 0.0000 → 0.0000 | 0 / 0 |
| Bracket L4 | 2921 → 2696 | 85.186 → 85.186 | 5/5 → 5/5 | 1 → 1 | 3 → 3 | 2.801 → 5.499 | 0.0000 → 0.0000 | 0 / 0 |
| Bracket L5 | 2946 → 2721 | 79.818 → 79.818 | 3/3 → 3/3 | 1 → 1 | 5 → 5 | 6.296 → 10.948 | 0.0000 → 0.0000 | 0 / 0 |
| Bracket L6 | 1358 → 1358 | 36.518 → 36.518 | 0/0 → 0/0 | 0 → 0 | 0 → 0 | 0.558 → 1.554 | 0.0000 → 0.0000 | 0 / 0 |
| Bracket total | 33947 → 32815 | 839.457 → 838.396 | 108/108 → 108/108 | 38 → 37 | 134 → 137 | 41.937 → 84.819 | 26.3145 → 26.3145 | 0 / 0 |
| Manifold L6 | 4879 → 4470 | 151.913 → 152.013 | 230/230 → 230/230 | 0 → 0 | 35 → 35 | 127.888 → 98.499 | 189.8438 → 188.5693 | 17 / 162 |
| Manifold total | 40705 → 38063 | 1265.601 → 1265.753 | 1460/1460 → 1458/1458 | 58 → 59 | 286 → 272 | 610.445 → 656.326 | 1129.5439 → 1128.2695 | 17 / 162 |
| Mold L0 | 979 → 979 | 46.273 → 46.273 | 0/0 → 0/0 | 2295 → 2295 | 0 → 0 | 0.306 → 0.542 | 10.7139 → 10.7139 | 0 / 0 |
| Mold L1 | 1067 → 1066 | 52.796 → 52.796 | 14/14 → 14/14 | 4200 → 4200 | 1 → 1 | 0.918 → 2.182 | 9.7910 → 9.7910 | 0 / 0 |
| Mold L11 | 20287 → 19062 | 388.067 → 386.547 | 163/163 → 157/157 | 180 → 180 | 155 → 135 | 61.529 → 87.111 | 346.4473 → 346.4297 | 0 / 2 |
| Mold total | 76095 → 70696 | 1808.174 → 1794.399 | 443/443 → 431/431 | 6922 → 6920 | 1028 → 977 | 146.761 → 214.722 | 803.3379 → 803.3203 | 0 / 2 |

All six production receipts recorded zero wrong-direction cutting, fed-link stock contact, entry violations, rapid collisions, omitted cuts, omitted entries and unposted cuts. The independent replay recorded zero uncleared travel chords, failed rapid chords, illegal centre chords and protected-overlap chords for all three samples. Bracket and Mold passed production camcheck. The Manifold test failed its existing non-cutting assertion at 873.162 s, compared with 874.225 s for the wavefront baseline and 844.841 s for the kernel.

Bracket's final path had 1,132 fewer cutting chords. The production reconstruction merged 17,358 collinear cut chords at baseline and 16,218 in the candidate, accounting for most of the reduction in source chords. Posted Bracket cutting fell by 1.060 s to 838.396 s, against 376.201 s for the patched planner. [Bracket L0 machinist view](bracket-l0-machinist.png) · [Bracket L3 machinist view](bracket-l3-machinist.png)

## Coupon matrix

The baseline and candidate each planned and replayed all 152 variants, including all eight expected exact-fit refusals. The comparison found no regressions in residue, certified load or travel, crossings, reversals or unexcepted tiny moves. The 133 normalized twin comparisons added no gate failures.

| Coupon | Compared | Exact-fit refusals | Path / tag changes | Regressed |
| --- | ---: | ---: | ---: | --- |
| a-straight-band | 8/8 | 0 | 8 | — |
| b-convex-band | 8/8 | 0 | 0 | — |
| c-round-pocket | 8/8 | 0 | 2 | — |
| d-off-centre-rectangle | 8/8 | 0 | 7 | — |
| e-one-boss | 8/8 | 0 | 7 | — |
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

Five focused wavefront tests passed, including the longest-chord regression test. One existing deep-section test remained ignored. The repository fast check scoped to changes since 994c44f1 also passed. Raw receipts are under `/tmp/s5-run20s/base` and `/tmp/s5-run20s/section` on the NixOS host.
