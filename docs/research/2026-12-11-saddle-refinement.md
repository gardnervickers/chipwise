# Saddle refinement and rotary motion

Of 23 simulations, 22 produced a posted program and 14 passed the sampled finish screen. With the 6 mm ball, reducing nominal mesh deflection from 14.70 to 5 µm brought both adaptive rasters under the 10 µm crest target. Scallop missed that target at all three resolutions. Further refinement to 2 µm introduced a sampled 8.780 µm penetration on a Scallop entry ramp.

## Reproduction

Run inside the project Nix shell on Linux. These measurements used engine base `43c3448c`, the changes for [#378](https://github.com/gardnervickers/chipwise/issues/378), and the shared-edge tessellation from [#285](https://github.com/gardnervickers/chipwise/issues/285). Reproducing the table requires both changes. The previous importer gives different triangles at the same nominal deflections.

```sh
export RAYON_NUM_THREADS=2
cargo build --locked --profile quick -p chipwise --example saddle
python3 crates/chipwise/examples/saddle/refine.py > saddle.jsonl
```

Each of 23 fresh processes imports the same [trimmed two-patch saddle](../../cam/fixtures/coupons/saddle.step), plans a single finish, renames the STEP reference, replans and runs the usual verification and post checks. The probe observes the checked passes handed to linking. It registers an uncached strategy for every case, including the built-in Scallop delegate. The rest of the engine can reuse earlier work. Cold and edit times measure only the two plan calls. Peak Linux RSS covers the entire process. Single timings from a shared NixOS host vary with load.

The top frame is the part frame. The blank matches the part bounding box. The ball diameters are 3 and 6 mm with the fixed simulation inputs for each cutter from the [curvature study](2026-12-11-curvature-finishing.md). The nominal crest target is 10 µm. The independent design surface is `z = 0.04xy` in mm. The adaptive X and Y guides use STEP evaluations for normal offsets and spacing. The mesh locator sets their heights. Scallop uses the mesh throughout. A mesh limit controls nominal tessellation and the planning allowances derived from it. It does not bound the final part error.

For each program, sample the decoded ball envelope at replay spacings of 0.500, 0.250 and 0.125 mm. Each spacing gets two 100 × 100 grids over the full 10 × 10 mm face, at offsets 0.50 and 0.25 cell along both axes. Signed error is height minus design. Positive volume integrates only positive errors. The two-phase 0.1 mm radius narrow-gouge control penetrates by 40 µm at the origin. A regression test requires a located camcheck failure on both grids.

The benchmark applies the [direction study](2026-12-11-saddle-direction.md) screen at 0.125 mm. Both phases must show zero sampled penetration and zero area over 50 µm excess. The pooled interior traces require crest relief at most 10 µm, at least half the classified length in valid brackets, and complete sampled sweep coverage. The seven camcheck decisions stay in the experiment output. They do not change job findings or release policy. The [perpendicular traces](2026-12-11-saddle-stages.md) are a separate check on axial rasters.

## Accuracy at the finest replay spacing

Default, 5 µm and 2 µm mesh limits produced 128, 488 and 1,312 triangles respectively. Cases `x` and `y` use a 3 mm ball. Cases `x6`, `y6` and `scallop` use a 6 mm ball. The first fifteen jobs use the simulated PM728VT without workholding. The remaining rows change one factor from `y6 0.005` or its corresponding machine control. Vise numbers give grip in mm. A0 and A5 specify one fixed index in degrees. Trunnion and Head mean `generic-tcp-trunnion` and `xyzbc-head-head`. Swing requests continuous rotary motion.

Gouge is the maximum sampled penetration over both phases. High, area over 50 µm and excess volume use the shifted phase. The bracket fraction is measured on pooled traces. The screen uses both grid phases.

| Case | Triangles | Crest µm | Bracket fraction | Gouge µm | High µm | Area mm² | Excess mm³ | Screen |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| scallop | 128 | 19.441 | 0.516 | 0.000 | 42.140 | 0.00 | 1.856 | Fail |
| scallop | 488 | 20.992 | 0.621 | 0.000 | 56.099 | 0.06 | 0.894 | Fail |
| scallop | 1312 | 23.032 | 0.767 | 8.780 | 41.868 | 0.00 | 0.586 | Fail |
| x6 | 128 | 10.231 | 0.550 | 0.000 | 35.852 | 0.00 | 1.870 | Fail |
| x6 | 488 | 9.766 | 0.610 | 0.000 | 16.878 | 0.00 | 0.856 | Pass |
| x6 | 1312 | 9.633 | 0.740 | 0.000 | 18.887 | 0.00 | 0.550 | Pass |
| y6 | 128 | 10.363 | 0.589 | 0.000 | 34.991 | 0.00 | 1.859 | Fail |
| y6 | 488 | 9.746 | 0.596 | 0.000 | 16.732 | 0.00 | 0.856 | Pass |
| y6 | 1312 | 9.631 | 0.759 | 0.000 | 14.745 | 0.00 | 0.548 | Pass |
| x | 128 | 9.518 | 0.571 | 0.000 | 35.532 | 0.00 | 1.837 | Pass |
| x | 488 | 9.529 | 0.565 | 0.000 | 17.177 | 0.00 | 0.848 | Pass |
| x | 1312 | 9.517 | 0.571 | 0.000 | 12.590 | 0.00 | 0.544 | Pass |
| y | 128 | 9.549 | 0.558 | 0.000 | 35.603 | 0.00 | 1.840 | Pass |
| y | 488 | 9.538 | 0.529 | 0.000 | 16.955 | 0.00 | 0.849 | Pass |
| y | 1312 | 9.508 | 0.709 | 0.000 | 12.589 | 0.00 | 0.544 | Pass |
| Vise 1 | 488 | 9.746 | 0.596 | 0.000 | 16.732 | 0.00 | 0.856 | Pass |
| Vise 2 | 488 | 9.746 | 0.596 | 0.000 | 156.459 | 0.92 | 0.953 | Fail |
| A0 | 488 | 9.746 | 0.596 | 0.000 | 16.732 | 0.00 | 0.856 | Pass |
| A5 | 488 | 9.751 | 0.657 | 0.000 | 53.517 | 0.04 | 0.907 | Fail |
| Trunnion | 488 | 9.746 | 0.596 | 0.000 | 16.732 | 0.00 | 0.856 | Pass |
| Head | 488 | 9.746 | 0.596 | 0.000 | 16.732 | 0.00 | 0.856 | Pass |
| Head swing | 488 | 17.317 | 0.586 | 4.319 | 49.775 | 0.00 | 0.923 | Fail |

## Where errors first appear

At the shifted-grid extremum, the following values are signed heights in µm relative to the design at the same XY. Resolved means the checked, unlinked pass pieces. The linked column includes entries and exits. The final column identifies the linked move that produced that value. A ramp has no corresponding cut on the unlinked path.

| Case | XY mm | Mesh | Resolved | Linked | Lowered | Decoded | Linked source |
|---|---|---:|---:|---:|---:|---:|---|
| Scallop default, low | −4.975, −1.575 | +1.158 | +26.553 | +3.779 | +3.741 | +3.748 | Ramp, pass 1 |
| Scallop 5 µm, high | +0.025, −0.075 | −0.446 | +56.073 | +56.073 | +56.073 | +56.099 | Cut, pass 11 |
| Scallop 2 µm, low | +4.825, +1.625 | +0.229 | +3.134 | −8.790 | −8.819 | −8.780 | Ramp, pass 0 |
| Vise 2, high | −4.975, +4.925 | −0.889 | +156.434 | +156.434 | +156.434 | +156.459 | Lead, pass 19 |
| A5, high | −4.675, −4.975 | +1.166 | +53.450 | +53.450 | +53.450 | +53.517 | Lead, pass 20 |
| Head swing, low | −2.275, −4.975 | −1.006 | +5.819 | −4.145 | −4.145 | −4.132 | Ramp, pass 16 |

On the previous importer, the [earlier Scallop low](2026-12-11-saddle-stages.md) at (−1.675, −4.775) mm was +9.889 µm on resolved passes and −3.827 µm after linking. The new default mesh had no sampled penetration. On the new 2 µm mesh, the shifted Scallop penetration was 8.741, 8.741 and 8.780 µm as replay spacing decreased. The centered phase gave 8.603, 8.603 and 8.626 µm. The low appeared after linking on both grids. Mesh height at the probe XY does not identify the actual cutter contact.

The 2 mm grip left 0.84 and 0.92 mm² above the 50 µm threshold on the two grids. Both grip depths had 9.746 µm perpendicular crest relief and complete cross-feed bracket coverage. Measuring the interior alone would have missed the gap. The A5 index left 0.01 and 0.04 mm² above threshold. Its guide generator uses the same XY offsets as the vertical case. It does not compensate those offsets for tilted projection.

The continuous trial interpolates the part-frame tool direction in XZ from 3° to 5° over the first 10 mm of each guide. The head-head program contained 1,283 decoded rotary blocks with attributed removal. The trunnion control passed, but the continuous trunnion case failed with `This motion needs more steps than lowering allows`. It has no released measurement and is retained as an error row by the driver.

## Continuity and cost

A run is a sequence of tool-bearing cutting moves including entries. Lowered and decoded run counts matched for these cases. Machine time uses the available jerk-limited estimate. Replay time uses the decoded motion clock. Missing machine estimates stay blank in the comparison.

| Case | Triangles | Runs | Machine s | Replay s | Cold ms | Edit ms | Peak RSS KiB |
|---|---:|---:|---:|---:|---:|---:|---:|
| scallop | 128 | 11 | 168.01 | 166.75 | 677 | 398 | 63656 |
| scallop | 488 | 19 | 227.45 | 220.84 | 938 | 584 | 71204 |
| scallop | 1312 | 10 | 160.60 | 155.56 | 1386 | 1047 | 71948 |
| x6 | 128 | 1 | 30.81 | 41.77 | 422 | 127 | 66376 |
| x6 | 488 | 1 | 30.89 | 41.83 | 600 | 282 | 67488 |
| x6 | 1312 | 1 | 30.86 | 41.77 | 910 | 589 | 70672 |
| y6 | 128 | 1 | 30.64 | 41.54 | 432 | 129 | 67116 |
| y6 | 488 | 1 | 30.63 | 41.51 | 596 | 280 | 68904 |
| y6 | 1312 | 1 | 30.63 | 41.54 | 867 | 551 | 70244 |
| x | 128 | 1 | 90.96 | 97.84 | 294 | 128 | 69644 |
| x | 488 | 1 | 91.27 | 98.18 | 432 | 261 | 70116 |
| x | 1312 | 1 | 91.33 | 98.23 | 727 | 532 | 71400 |
| y | 128 | 1 | 88.87 | 95.77 | 316 | 144 | 68832 |
| y | 488 | 1 | 88.85 | 95.75 | 473 | 293 | 70160 |
| y | 1312 | 1 | 88.84 | 95.73 | 743 | 558 | 72176 |
| Vise 1 | 488 | 1 | 30.63 | 41.51 | 625 | 291 | 68124 |
| Vise 2 | 488 | 2 | 37.65 | 47.96 | 651 | 334 | 68248 |
| A0 | 488 | 1 | — | 28.34 | 580 | 284 | 68436 |
| A5 | 488 | 1 | — | 29.01 | 738 | 367 | 68596 |
| Trunnion | 488 | 1 | — | 52.33 | 580 | 273 | 67096 |
| Head | 488 | 1 | 30.63 | 41.51 | 599 | 319 | 68036 |
| Head swing | 488 | 27 | 270.67 | 282.32 | 810 | 444 | 76144 |

For matched sampled finish on the 488-triangle mesh, X6 and Y6 each had one run with complete perpendicular bracket coverage. Y6 took 30.63 simulated machine seconds and X6 took 30.89. Y6 on 1,312 triangles reduced shifted excess volume from 0.856 to 0.548 mm³ while edit latency rose from 280 to 551 ms. A failed case cannot win by finishing sooner. The 3 mm cutter uses a different feed schedule, so its cycle time does not isolate diameter.

## Limits

Measurements use ball centres, with each sphere translated to its equivalent vertical tip. Inclined samples are rejected if the equator could reach the blank. The tip chord tolerance is 0.5 µm. Motion between sampled rotary poses and finite grid offsets can hide extrema. The screen is a benchmark criterion, and the observations do not establish a tolerance violation or physical machining acceptance.

The remaining [#378](https://github.com/gardnervickers/chipwise/issues/378) comparison needs an indexed lobe with roughing and finishing under one finish criterion. The present client requires one ball and a single finish operation. Extending it to the lobe requires separating cutters in the decoded sweep and preserving the roughing stock for finishing. The trunnion lowering refusal also remains unresolved.
