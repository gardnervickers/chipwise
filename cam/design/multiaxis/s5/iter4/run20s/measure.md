# S5 run 20s timing baseline

Baseline `994c44f1`, release build, one Rayon thread, scalar wavefront. The patched planner is the `harmonic-trial` route used in run 15d. All three planners use the frozen section dumps and whole-operation schedules. Geometry comes from the finalized chart paths, with no rounding. The chord count and length percentiles use nonzero lateral cutting moves. Turn percentiles use consecutive cutting chords within the same tagged pass. The kernel dump exposes one generic cutting stream, so its turn statistics use contiguous cutting moves and its timing is reported together.

Posted seconds come from production camcheck's decoded blocks. The table uses its narrowest-pass-tag rule, with inter-pass approaches attributed to the upcoming family and a merged block charged to its first source chord. Wall contours inside a ring and reconstructed arrivals can therefore contribute to that ring's time. Replay seconds use the independent evaluator's full per-level velocity profile on the same cutting chords. Ramp and plunge time is excluded. The kernel row includes cutting leads in both timers.

Production camcheck times rounded G94 blocks from zero to zero speed using the commanded feed and per-axis limits of 300 mm/s and 1,000 mm/s². XYZ is rounded to 0.0001 mm, and blocks that round to zero displacement are dropped. There is no fixed G94 block-time floor.

Short blocks reach a triangular speed profile, so each stop and restart costs time proportional to the square root of chord length. Replay carries speed through shallow corners using 0.02 mm junction deviation and 2,000 mm/s², which explains the roughly 2.7× ratios on dense wavefront passes.

| Section | Planner | Pass family | Chords | Length p10 / p50 / p90 (mm) | Turn p50 / p90 (°) | Posted cut (s) | Replay cut (s) | Posted / replay |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket L0 | kernel | untagged kernel cut | 2570 | 0.091 / 0.436 / 1.745 | 0.521 / 8.334 | 141.766 | 59.756 | 2.37× |
| Bracket L0 | harmonic-trial | corner_peel | 117 | 0.366 / 0.411 / 0.521 | 4.147 / 12.409 | 4.636 | 1.303 | 3.56× |
| Bracket L0 | harmonic-trial | offset_ring | 5851 | 0.375 / 0.375 / 0.375 | 0.000 / 1.420 | 78.286 | 44.183 | 1.77× |
| Bracket L0 | wavefront | offset_ring | 1791 | 0.748 / 0.749 / 0.750 | 0.018 / 2.474 | 72.938 | 26.419 | 2.76× |
| Bracket L0 | wavefront | one_way_offset | 6832 | 0.047 / 0.047 / 0.747 | 0.000 / 0.889 | 130.733 | 41.081 | 3.18× |
| Bracket L0 | wavefront | wall_offset | 906 | 0.058 / 0.218 / 1.491 | 1.765 / 1.980 | 21.281 | 9.240 | 2.30× |
| Bracket L3 | kernel | untagged kernel cut | 1409 | 0.087 / 0.436 / 1.745 | 0.391 / 4.948 | 74.625 | 33.933 | 2.20× |
| Bracket L3 | harmonic-trial | offset_ring | 3040 | 0.375 / 0.375 / 0.375 | 0.000 / 1.876 | 43.824 | 22.941 | 1.91× |
| Bracket L3 | wavefront | offset_ring | 598 | 0.748 / 0.749 / 0.749 | 0.000 / 1.923 | 21.372 | 8.973 | 2.38× |
| Bracket L3 | wavefront | one_way_offset | 1504 | 0.047 / 0.746 / 0.750 | 0.000 / 0.854 | 40.142 | 14.520 | 2.76× |
| Bracket L3 | wavefront | wall_offset | 700 | 0.071 / 0.230 / 1.488 | 0.348 / 1.977 | 17.011 | 9.277 | 1.83× |
| Mold L11 | kernel | untagged kernel cut | 4813 | 0.087 / 0.436 / 1.745 | 1.969 / 7.025 | 225.280 | 86.927 | 2.59× |
| Mold L11 | harmonic-trial | corner_peel | 12 | 0.094 / 0.223 / 0.223 | 0.000 / 1.550 | 0.201 | 0.090 | 2.23× |
| Mold L11 | harmonic-trial | offset_ring | 11300 | 0.412 / 0.412 / 0.412 | 0.640 / 2.141 | 441.719 | 95.774 | 4.61× |
| Mold L11 | harmonic-trial | one_way_offset | 70 | 0.372 / 0.372 / 0.390 | 0.000 / 4.935 | 1.093 | 0.560 | 1.95× |
| Mold L11 | harmonic-trial | wall_offset | 1059 | 0.117 / 0.410 / 0.412 | 0.000 / 1.969 | 18.984 | 6.934 | 2.74× |
| Mold L11 | wavefront | one_way_offset | 19851 | 0.047 / 0.047 / 0.748 | 0.101 / 1.580 | 377.144 | 102.129 | 3.69× |
| Mold L11 | wavefront | wall_offset | 436 | 0.087 / 0.218 / 1.486 | 0.423 / 1.972 | 10.923 | 5.335 | 2.05× |

Sources for the timing rules are the [CycleSplit accumulator](../../../../../../crates/chipwise-camcheck/src/roughing.rs), [posted block timing](../../../../../../crates/chipwise-sim/src/motion.rs), [axis timing profile](../../../../../../crates/chipwise-kinematics/src/lower_timing.rs), [LinuxCNC dialect](../../../../../../crates/chipwise-post/src/tcp/dialect.rs), and [independent replay timing](../../../../../spikes/s5-front/src/eval/motion.rs).
