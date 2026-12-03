# S5 run 19b · Bracket

Commit `4605c8c2`, release, one Rayon worker. The seven frozen Oracle section dumps were identical for both candidates. Patched is the executable default with no `--fronts` option. Both modes used the checked-in run 15d physical replay model and the same schedule inputs. The default differs from the historical explicit `harmonic-trial` run.

The cut and cycle times come from production `CycleSplit`. Non-cutting is fed links plus rapids. Entries count posted ramps and plunges. Rapid approaches are included in rapid time. Zero gates are posted fed-link contact moves / wrong-direction moves / rapid-stock collisions / omitted cut and entry chords including post losses. The kernel uses the original posted path, so there is no reconstruction omission count.

| Planner | Cycle s (cutting s, entries / entry s) | Non-cutting s | Reachable residue mm² | Zero gates | Plan s, min of 3 | Levels that stopped or gapped |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Kernel | 1342.299 (718.469, 1 / 1.213) | 622.617 | 46.195 | 0 / 0 / 0 / — | 3.475 | None; residual stock L0–L2 |
| Patched | 472.057 (376.201, 0 / 0.000) | 95.855 | 33.425 | 0 / 0 / 0 / 0 | 2.551 | L0–L2 notch residue; all levels posted |
| Wavefront | 1175.800 (1089.138, 0 / 0.000) | 86.662 | 901.494 | 0 / 0 / 0 / 0 | 29.226 | L0–L6 short residual fronts; all levels posted |

Kernel time is the production operation timer from three fresh section-dump runs. Candidate times sum the seven recorded plan times in each run, including recorded preparation, certification and retries. In run order the operation times were kernel 3.475 / 3.651 / 3.489 s, patched 2.575 / 2.551 / 2.672 s, wavefront 30.318 / 30.277 / 29.226 s. All three runs of each candidate emitted identical path, tags, transfers and gaps. Per-level kernel timing comes from the separately isolated level traversal through linking.

The triplets below are kernel / patched / wavefront. Tiny counts exclude tagged exceptions. X counts proper crossings between different passes in the same classified family. The final column records the largest wavefront planner gap in dump chart coordinates. Its raster differs from the independent reach raster, particularly after the L5 posted-stock retry.

| Level | Posted cycle s | Cutting s | Non-cutting s | Reachable mm² | Plan s, min of 3 | Tiny | X | Largest wavefront gap mm² at XY mm |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| L0 | 234.50 / 101.34 / 339.49 | 141.77 / 82.92 / 325.92 | 91.53 / 18.42 / 13.57 | 17.262 / 11.145 / 116.350 | 0.449 / 0.240 / 5.834 | 889 / 9 / 16 | 82 / 0 / 26 | 145.67 at (47.86, 1.64) |
| L1 | 249.01 / 108.81 / 373.93 | 143.11 / 82.92 / 358.01 | 105.90 / 25.88 / 15.92 | 14.959 / 11.145 / 107.675 | 0.491 / 0.233 / 5.635 | 940 / 10 / 16 | 72 / 0 / 15 | 137.06 at (47.20, 1.64) |
| L2 | 248.03 / 57.81 / 104.70 | 150.13 / 39.53 / 87.17 | 97.91 / 18.29 / 17.53 | 13.975 / 11.136 / 82.424 | 0.568 / 0.148 / 3.198 | 701 / 11 / 7 | 24 / 0 / 13 | 57.22 at (92.67, 42.05) |
| L3 | 167.19 / 53.81 / 101.82 | 74.15 / 43.82 / 92.05 | 93.04 / 9.99 / 9.77 | 0.000 / 0.000 / 145.872 | 0.474 / 0.118 / 3.475 | 696 / 0 / 10 | 74 / 0 / 4 | 179.78 at (1.64, 43.83) |
| L4 | 193.96 / 53.92 / 95.42 | 84.35 / 43.82 / 84.18 | 109.61 / 10.10 / 11.24 | 0.000 / 0.000 / 243.501 | 0.579 / 0.116 / 3.444 | 803 / 0 / 5 | 95 / 0 / 5 | 277.66 at (38.39, 82.36) |
| L5 | 159.73 / 53.65 / 115.23 | 78.56 / 43.82 / 103.14 | 81.17 / 9.83 / 12.09 | 0.000 / 0.000 / 21.691 | 0.547 / 1.567 / 5.734 | 430 / 0 / 9 | 21 / 0 / 10 | 196.58 at (1.64, 43.64) |
| L6 | 89.88 / 42.70 / 45.21 | 46.41 / 39.36 / 38.68 | 43.47 / 3.35 / 6.53 | 0.000 / 0.000 / 183.981 | 0.353 / 0.126 / 1.908 | 413 / 0 / 4 | 9 / 0 / 4 | 218.30 at (62.83, 82.36) |

The kernel’s sole posted entry was L0 (1.213 s). Both candidates had zero posted entries on every level. Both also had zero entries flagged for stock violations, zero omitted cut and entry chords and zero post coverage losses at every level.

Wavefront left 901.494 mm² reachable, 19.5× the kernel reference, even though its non-cutting time was 9.193 s shorter than patched. All seven levels hit the short-front branch after a Poisson candidate. The branch requires a certified exact-wall pass that clears every active centre, a continuing closed lap, or a successful tangent merge with the preceding pass when the candidate is shorter than three diameters (36 mm here).

The wavefront replay had zero legacy in-cut reversals and failed X on every level, with 77 same-family crossings in total. L3 also failed independent planar clearance on one chord at (116.398, −4.229) mm. The production posted stock-contact and collision counts were zero there.

## Spike gate misses

Legacy misses from the posted comparison use the frozen kernel timing and the recorded first plan. Orderliness includes tiny-motion and X gates. The kernel has no candidate-relative legacy verdict.

- **L0.** Patched legacy misses — none. Orderliness — pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, tiny moves, short family passes. Wavefront legacy misses — posted cycle, reachable residue, total residue, plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.
- **L1.** Patched legacy misses — none. Orderliness — pattern count, spacing uniformity, untagged passes, non-tangent leads, inconsistent lead radius, tiny moves, short family passes, fed air. Wavefront legacy misses — posted cycle, reachable residue, total residue, plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.
- **L2.** Patched legacy misses — none. Orderliness — pattern count, spacing uniformity, untagged passes, non-tangent leads, tiny moves, short family passes, fed air. Wavefront legacy misses — reachable residue, total residue, plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.
- **L3.** Patched legacy misses — none. Orderliness — spacing uniformity, order monotonicity, short family passes. Wavefront legacy misses — reachable residue, total residue, plan time, independent replay. Orderliness — pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.
- **L4.** Patched legacy misses — none. Orderliness — spacing uniformity, order monotonicity, short family passes. Wavefront legacy misses — reachable residue, total residue, plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.
- **L5.** Patched legacy misses — plan time. Orderliness — spacing uniformity, order monotonicity, short family passes, fed air. Wavefront legacy misses — reachable residue, total residue, plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes, fed air.
- **L6.** Patched legacy misses — none. Orderliness — spacing uniformity, order monotonicity. Wavefront legacy misses — reachable residue, total residue, lateral p95, plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.

## Pictures

- L0 shows the wavefront crossings after the exterior laps. Patched on the left and wavefront on the right. [Machinist views](bracket/l0-patched-wavefront.png)
- L4 shows the wavefront leaving the ends of the cuts short of the full wall lap. Patched on the left and wavefront on the right. [Machinist views](bracket/l4-patched-wavefront.png)
- L4 kernel on the left and wavefront on the right. Orange is residue in the independent replay. [Residue comparison](bracket/l4-kernel-wavefront-residue.png)

Local receipts, raw plans, kernel replay views and machinist PNGs for all seven candidate levels are in `target/run19w/bracket/{patched,wavefront}/`. Both `s5_after_camcheck` runs passed their production assertions.
