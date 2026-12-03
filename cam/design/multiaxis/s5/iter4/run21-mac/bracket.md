# S5 run 21 · Bracket

Release at `f74945ad`, one Rayon worker, frozen Oracle dumps and the run 15d posted replay model. Patched is the default with no `--fronts` option. The wavefront column uses `--fronts wavefront`. Production `CycleSplit` supplies cycle, cutting, entry and non-cutting time. Non-cutting is fed links plus rapids. Reachable residue comes from the independent R/64 raster. Zero gates are posted fed-link contacts / wrong-direction moves / rapid-stock collisions / omitted source cut and entry chords plus post losses.

Replayed with the run 19b release camcheck executable. The root manifests, production crates, STEP inputs and posts are identical between `4605c8c2` and `f74945ad`. A fresh offline build was blocked by the missing vendored `haecceity` source. The current spike executable was built successfully through the Nix shell.

| Metric | Kernel | Patched | Wavefront | 19b wavefront |
| --- | ---: | ---: | ---: | ---: |
| Cycle s | 1342.299 | 472.057 | 1256.250 | 1175.800 |
| Cutting s | 718.469 | 376.201 | 1152.576 | 1089.138 |
| Entries / entry s | 1 / 1.213 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 |
| Non-cutting s | 622.617 | 95.855 | 103.675 | 86.662 |
| Reachable residue mm² | 46.195 | 33.425 | 253.573 | 901.494 |
| Zero gates | 0 / 0 / 0 / — | 0 / 0 / 0 / 0 | 0 / 0 / 0 / 3 | 0 / 0 / 0 / 0 |
| Plan s, min of 3 | 3.893 | 2.658 | 73.409 | 29.226 |
| Levels stopped or gapped | None. Residual stock L0–L2 | L0–L2 notch residue. All seven levels posted | L0–L2 residue. All seven levels returned. L6 lost three chords in posted motion | L0–L6 short residual fronts. All seven levels posted |

All seven levels returned on the extended run and both floor coverage and the zero gates were checked through production replay. The three exploratory attempts used 65-second bounds and emitted L0–L5. Their prefix plan sums were 30.403 / 26.691 / 26.067 s. Isolated L6 also exceeded the 45-second reproducer bound. The full timings below used a 180-second bound. The first full run also recorded the field trace.
Production camcheck wrote the full receipt and then asserted on three exported L6 cut chords missing from posted motion. Every kernel floor was present. The independent check also flagged four uncleared L6 links.

Kernel timing uses fresh production section-dump operation timers. Kernel per-level timing uses the separately isolated traversal through linking. Candidate timing sums the recorded level plans, including preparation, certification and retries. Times are listed in run order.
- Kernel — 4.016 / 3.950 / 3.893 s.
- Patched — 2.671 / 2.658 / 2.750 s.
- Wavefront — 79.383 / 86.215 / 73.409 s.
- 19b wavefront — 30.318 / 30.277 / 29.226 s.

The machine was shared, including the longer diagnostic runs. The one-minute load was 9.85–12.58 at the recorded boundaries. The initial 65-second attempts exited 124, 124, 124.

Per-level cells list kernel / patched / wavefront / 19b wavefront. Tiny counts exclude tagged exceptions. X counts proper crossings between passes in the same family. The final column reports each build’s largest reachable planner gap, in dump chart coordinates. The planner and independent replay use different rasters.

| Level | Posted cycle s | Cutting s | Non-cutting s | Reachable mm² | Plan s, min of 3 | Tiny | X | Largest wavefront gap mm² at XY mm (21 / 19b) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 234.50 / 101.34 / 354.08 / 339.49 | 141.77 / 82.92 / 335.15 / 325.92 | 91.53 / 18.42 / 18.93 / 13.57 | 17.262 / 11.145 / 92.083 / 116.350 | 0.477 / 0.242 / 5.595 / 5.834 | 889 / 9 / 34 / 16 | 82 / 0 / 53 / 26 | 53.89 at (92.67, 41.67) / 145.67 at (47.86, 1.64) |
| L1 | 249.01 / 108.81 / 391.43 / 373.93 | 143.11 / 82.92 / 364.90 / 358.01 | 105.90 / 25.88 / 26.53 / 15.92 | 14.959 / 11.145 / 87.838 / 107.675 | 0.532 / 0.238 / 5.386 / 5.635 | 940 / 10 / 53 / 16 | 72 / 0 / 38 / 15 | 50.37 at (92.67, 41.48) / 137.06 at (47.20, 1.64) |
| L2 | 248.03 / 57.81 / 111.80 / 104.70 | 150.13 / 39.53 / 90.38 / 87.17 | 97.91 / 18.29 / 21.42 / 17.53 | 13.975 / 11.136 / 73.652 / 82.424 | 0.613 / 0.156 / 3.200 / 3.198 | 701 / 11 / 17 / 7 | 24 / 0 / 21 / 13 | 57.16 at (92.67, 42.05) / 57.22 at (92.67, 42.05) |
| L3 | 167.19 / 53.81 / 110.33 / 101.82 | 74.15 / 43.82 / 101.64 / 92.05 | 93.04 / 9.99 / 8.68 / 9.77 | 0.000 / 0.000 / 0.000 / 145.872 | 0.513 / 0.117 / 2.999 / 3.475 | 696 / 0 / 8 / 10 | 74 / 0 / 3 / 4 | — / 179.78 at (1.64, 43.83) |
| L4 | 193.96 / 53.92 / 100.53 / 95.42 | 84.35 / 43.82 / 92.37 / 84.18 | 109.61 / 10.10 / 8.16 / 11.24 | 0.000 / 0.000 / 0.000 / 243.501 | 0.632 / 0.125 / 2.736 / 3.444 | 803 / 0 / 4 / 5 | 95 / 0 / 1 / 5 | — / 277.66 at (38.39, 82.36) |
| L5 | 159.73 / 53.65 / 112.27 / 115.23 | 78.56 / 43.82 / 103.29 / 103.14 | 81.17 / 9.83 / 8.98 / 12.09 | 0.000 / 0.000 / 0.000 / 21.691 | 0.586 / 1.629 / 4.928 / 5.734 | 430 / 0 / 3 / 9 | 21 / 0 / 2 / 10 | — / 196.58 at (1.64, 43.64) |
| L6 | 89.88 / 42.70 / 75.81 / 45.21 | 46.41 / 39.36 / 64.85 / 38.68 | 43.47 / 3.35 / 10.96 / 6.53 | 0.000 / 0.000 / 0.000 / 183.981 | 0.378 / 0.131 / 48.565 / 1.908 | 413 / 0 / 30 / 4 | 9 / 0 / 23 / 4 | — / 218.30 at (62.83, 82.36) |

Path, pass/lead/link tags, transfers and gaps matched across all three runs for patched and wavefront. Patched path data also matched 19b.

Wavefront reachable residue fell from 901.494 to 253.573 mm². L3–L6 reached zero. Same-family crossing pairs changed from 77 to 141. The old L3 independent uncleared-link count went from one to 0.

## Spike gate misses

- **L0.** Patched legacy — none. Orderliness — pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, tiny moves, short family passes. Wavefront legacy — posted cycle, reachable residue, total residue, plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.
- **L1.** Patched legacy — none. Orderliness — pattern count, spacing uniformity, untagged passes, non-tangent leads, inconsistent lead radius, tiny moves, short family passes, fed air. Wavefront legacy — posted cycle, reachable residue, total residue, plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.
- **L2.** Patched legacy — none. Orderliness — pattern count, spacing uniformity, untagged passes, non-tangent leads, tiny moves, short family passes, fed air. Wavefront legacy — reachable residue, total residue, plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, early region switches, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes, fed air.
- **L3.** Patched legacy — none. Orderliness — spacing uniformity, order monotonicity, short family passes. Wavefront legacy — plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.
- **L4.** Patched legacy — none. Orderliness — spacing uniformity, order monotonicity, short family passes. Wavefront legacy — plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.
- **L5.** Patched legacy — plan time. Orderliness — spacing uniformity, order monotonicity, short family passes, fed air. Wavefront legacy — plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes, fed air.
- **L6.** Patched legacy — none. Orderliness — spacing uniformity, order monotonicity. Wavefront legacy — posted cycle, lateral p95, plan time, independent replay. Orderliness — pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes, fed air.

[Bracket L4 comparison](bracket-l4-wavefront-19b-21.png). 19b is on the left and run 21 is on the right. Orange shows independently measured residue.


Raw receipts, run logs, metrics and images are in `target/run21/bracket/`.
