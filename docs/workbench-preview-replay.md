# Workbench preview replay profile

Measured the unmodified Bracket and Mold workbench sample defaults from `cam/samples/` through the local HTTP router. The baseline build uses `d7bfb8e8` with timing probes applied. The first enabled cut on each default sample is facing. Its preview is the L3 oracle at the default 0.18 mm requested pitch. Background verification and playback share a lowered, whole-setup replay with a separate grid and motion model.

The workbench HTTP route checks one operation. A companion oracle run exercises the first two cutting paths of each default plan with a face-set checkpoint on face 0 and a 0.2 mm allowance on the second operation. It uses the workbench oracle adapter for the case inputs. The defaults and the scoped companion ran once on each build in the `ci` profile with line-level debug information, Rayon set to eight threads, and CPU affinity 4–11 on an AMD Ryzen 9 5950X. Other host workloads and sibling SMT threads were active. Time columns are elapsed milliseconds and child phases are included in their parent rows.

## Default workbench job and playback

| Phase | Bracket before | Bracket after | Mold before | Mold after |
| --- | ---: | ---: | ---: | ---: |
| STEP import and plan publication | 2,972.68 | 3,191.79 | 39,517.14 | 46,401.76 |
| Background verification and playback manifest | 1,061.19 | 563.49 | 1,554.21 | 1,528.31 |
| Lower to setup motion | 115.27 | 125.50 | 38.27 | 33.06 |
| Lowered stock replay | 933.42 | 428.78 | 1,469.48 | 1,454.01 |
| Sweep grids | 113.48 | 98.30 | 899.78 | 930.67 |
| Part crossings | 13.52 | 9.43 | 21.98 | 20.82 |
| Part classification | 249.29 | 222.27 | 356.60 | 327.48 |
| Region grouping | 549.74 | 90.66 | 80.78 | 76.52 |
| Verification report formatting | 0.88 | 0.25 | 0.29 | 0.19 |
| Playback manifest serialization | 0.48 | 0.27 | 11.60 | 8.68 |
| Texture export, longest side 192 | 375.42 | 36.96 | 234.79 | 265.23 |
| Texture export, longest side 384 | 934.58 | 215.47 | 918.74 | 565.81 |
| Deviation mesh export | 444.38 | 584.63 | 622.27 | 655.54 |

## First operation preview

| Phase | Bracket before | Bracket after | Mold before | Mold after |
| --- | ---: | ---: | ---: | ---: |
| Cold HTTP preview | 17,670.17 | 8,685.15 | 18,137.96 | 9,074.31 |
| Oracle replay and fixture checks | 9,478.06 | 8,434.50 | 10,649.77 | 8,663.91 |
| Sweep grids | 83.67 | 54.31 | 75.48 | 64.18 |
| Part crossings | 150.18 | 81.78 | 82.99 | 113.35 |
| Part classification | 6,540.72 | 5,041.25 | 8,386.24 | 6,570.56 |
| Region grouping | 2,664.32 | 3,251.13 | 2,087.82 | 1,910.92 |
| Whole-stock voxel deviation pass | 7,364.13 | — | 7,121.22 | — |
| Surface height metrics | 744.40 | 208.93 | 335.50 | 372.12 |
| Oracle report quantization and serialization | 0.52 | 0.52 | 0.14 | 0.18 |
| HTTP preview serialization | 0.28 | 0.07 | 0.04 | 0.06 |
| Repeat HTTP preview | 14,971.78 | 0.09 | 20,877.83 | 0.09 |

## Scoped and historical oracle

| Phase | Bracket before | Bracket after | Mold before | Mold after |
| --- | ---: | ---: | ---: | ---: |
| Scoped history and gates total | 63,984.07 | 17,153.04 | 93,685.91 | 21,593.30 |
| Reference replay and fixture checks | 9,261.72 | 6,855.92 | 11,881.31 | 9,843.84 |
| Sweep grids across replays | 425.59 | 61.25 | 9,688.97 | 3,414.63 |
| Part crossings across replays | 515.51 | 72.02 | 336.37 | 153.57 |
| Part classification across replays | 10,884.23 | 3,800.74 | 11,574.36 | 4,441.26 |
| Region grouping across replays | 4,495.73 | 2,920.71 | 7,324.53 | 1,641.21 |
| Final whole-stock voxel deviations | 3,216.70 | — | 2,815.26 | — |
| Final face-set voxel deviations | 4,651.21 | — | 2,258.19 | — |
| First operation whole-stock voxel deviations | 10,462.17 | — | 19,700.03 | — |
| Second operation face-set voxel deviations | 6,371.22 | — | 9,473.37 | — |
| Second operation whole-stock voxel deviations | 7,082.14 | — | 8,252.81 | — |
| Batched voxel deviations | — | 4,637.85 | — | 7,856.91 |
| Final surface heights, both scopes | 447.21 | 396.64 | 968.87 | 824.52 |
| First operation surface heights | 18.35 | 14.03 | 491.06 | 111.38 |
| Second operation surface heights, both scopes | 285.98 | 359.60 | 1,996.42 | 542.28 |
| Final face-set leftover review | 4,967.52 | — | 3,395.76 | — |
| Second operation face-set allowance review | 3,646.89 | — | 5,016.56 | — |
| Second operation whole-stock allowance review | 6,367.37 | 4,868.36 | 9,309.77 | 2,276.40 |
| Leftover review classification, all scopes | 12,581.90 | 3,579.82 | 12,928.48 | 2,232.25 |
| Leftover review grouping, all scopes | 2,399.74 | 1,288.49 | 4,792.48 | 43.83 |
| Oracle report quantization and serialization | 0.09 | 0.09 | 26.23 | 15.77 |

A dash marks a phase with no independent pass. The cold preview obtains whole-stock voxel deviation during replay classification. The scoped run computes voxel deviations in one batched pass. This pass also supplies a unique deepest witness when one exists. The grouping fallback resolves ties using connected regions.

## CPU samples

`perf record` sampled `cycles:u` at 97 Hz with DWARF call graphs. The following self-cycle shares cover the window from plan publication through scoped report completion. This includes the repeat preview and the exports. Cycle counts are estimates from sampling. The phase timers and the cycle totals can vary independently under host contention.

| Part | Build | Samples | Estimated user cycles | Lost samples | Top self-cycle symbols |
| --- | --- | ---: | ---: | ---: | --- |
| Bracket | baseline | 50K | 1,982.8 B | 0 | `PartMesh::nearest` 58.11%, `Triangle::distance_squared` 29.21%, `chipwise_kinematics::math::scale` 2.46% |
| Bracket | candidate | 13K | 516.7 B | 0 | `PartMesh::nearest` 50.62%, `Triangle::distance_squared` 25.86%, `Simulation::ray_intervals` 4.59% |
| Mold | baseline | 42K | 1,643.4 B | 0 | `PartMesh::nearest` 52.64%, `Triangle::distance_squared` 20.02%, `Simulation::material` 8.71% |
| Mold | candidate | 14K | 529.7 B | 0 | `PartMesh::nearest` 43.13%, `Triangle::distance_squared` 18.89%, `Simulation::material` 12.90% |

| Profile interval, billion estimated user cycles | Bracket before | Bracket after | Mold before | Mold after |
| --- | ---: | ---: | ---: | ---: |
| Background verification and manifest | 8.7 | 7.3 | 13.8 | 12.6 |
| Cold L3 operation preview | 271.6 | 138.1 | 360.5 | 165.6 |
| Scoped historical metrics and gates | 1,423.5 | 363.3 | 893.8 | 337.9 |

## Byte regression

Both samples matched the frozen checksums for the serialized operation preview, verification metrics and problems, both texture exports, the deviation mesh, and scoped historical metrics and gates. The repeated operation preview also matched its first response byte for byte. The verification comparison omits the random job links. [Regression source](../crates/chipwise-cam-server/src/next/tests/workbench_preview.rs)

| Part | Operation preview SHA-256 | Scoped metrics and gates SHA-256 |
| --- | --- | --- |
| Bracket | `f2aaf49d8d383f7e5042ed204814e7b32f6873c3f37f4027d5ec1e5cab0c1c90` | `33856a283fb0504c7f179bf2c61d17c13e4d819cfb1003b598d417a56f4ecb49` |
| Mold | `78e92d5023c919904111da8710b91163964c06994fc76378299781d9d11ef1f0` | `a6e4bd6028f9ff0f408a07b3809174a0b49f15cbe966b22a52a54068c22f9ce4` |

Run the report-only regression from the worktree. Set `CARGO_PROFILE_CI_DEBUG=1` before building to include line-level symbols for `perf`.

```sh
nix develop ~/src/github.com/gardnervickers/chipwise -c env \
  CHIPWISE_CAM_TIMINGS=1 CHIPWISE_PREVIEW_PROFILE=1 RAYON_NUM_THREADS=8 \
  cargo test --locked --profile ci -p chipwise-cam-server --lib workbench_preview -- \
  --ignored --nocapture --test-threads=1
```
