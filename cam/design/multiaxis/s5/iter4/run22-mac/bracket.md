# S5 run 22 · Bracket

Release at `7ec23b57` with planner source matching `65c661f6`, one Rayon worker, frozen Oracle Bracket dumps and the run 15d posted replay model. Patched uses the default planner and wavefront uses `--fronts wavefront`. Production `CycleSplit` supplies cycle, cutting, entry and non-cutting time. Non-cutting is fed links plus rapids. Reachable residue uses the independent R/64 raster.

The spike executable was rebuilt in the Nix shell. Production replay and the kernel timers use the cached run 19b release camcheck executable from run 21. The production source, manifests, STEP inputs and posts match the camcheck build at `4605c8c2`.

## Schedule

The run 21 prefix column uses the original posted L0–L5 receipt and the three 65-second attempts. Its zero gates cover those six emitted levels. In order, the zero gates count posted fed-link contacts, wrong-direction moves, rapid-stock collisions and omitted source cut or entry chords plus post losses.

| Metric | Kernel | Patched | Wavefront 22 | Wavefront 21 (prefix) | Wavefront 19b |
| --- | --- | --- | --- | --- | --- |
| Cycle s | 1342.299 | 472.057 | 810.399 | 1180.709 | 1175.800 |
| Cutting s | 718.469 | 376.201 | 663.088 | 1087.729 | 1089.138 |
| Entries / entry s | 1 / 1.213 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 |
| Non-cutting s | 622.617 | 95.855 | 147.311 | 92.980 | 86.662 |
| Reachable residue mm² | 46.195 | 33.425 | 73.371 | 253.573 | 901.494 |
| Zero gates | 0 / 0 / 0 / — | 0 / 0 / 0 / 0 | 0 / 0 / 0 / 2 | 0 / 0 / 0 / 0 | 0 / 0 / 0 / 0 |
| Plan s, min of 3 | 3.424 | 2.463 | 17.224 | 26.067 | 29.226 |
| Levels stopped or gapped | All seven posted. Residual stock L0–L2 | All seven posted. Gaps L0–L2 | All seven posted. Gaps L0–L2, L6. Post losses L6 (2) | 65 s timeout at L6. Posted L0–L5. Gaps L0–L2 | All seven posted. Gaps L0–L6 |

All three wavefront 22 attempts exited 0 under the 180-second driver timeout. The first pass recorded the field trace, as in run 21. The shared machine's one-minute load ranged from 4.10 to 11.45 at the six run boundaries.

Kernel operation times come from fresh production section dumps. Kernel level times measure isolated traversal through linking. Candidate totals sum the level wall times, including preparation, certification and retries. Per-level minima are taken independently. Legacy plan-time gates use the first candidate plan and the frozen kernel level timing.

- Kernel — 3.424 / 3.698 / 4.018 s.
- Patched — 2.463 / 2.662 / 3.007 s.
- Wavefront 22 — 17.224 / 18.856 / 20.771 s.
- Wavefront 21 (prefix) — 30.403 / 26.691 / 26.067 s.
- Wavefront 19b — 30.318 / 30.277 / 29.226 s.

Production camcheck assertions by candidate.

- Patched passed.
- Wavefront 22 wrote the receipt and exited 101. L6 omitted two exported cut chords from posted motion.
- The independent wavefront 22 replay detected uncleared link chords on L1 (1), L6 (1).

## Per level

Cells list kernel / patched / wavefront 22 / wavefront 21 prefix. Tiny counts exclude tagged exceptions. X counts proper crossings between passes in the same family. The final column shows the largest reachable planner gap for 22 / 21 in dump chart coordinates. The planner and independent replay use different rasters.

| Level | Posted cycle s | Cutting s | Non-cutting s | Reachable mm² | Plan s, min of 3 | Tiny | X | Largest wavefront gap mm² at XY mm (22 / 21) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| L0 | 234.50 / 101.34 / 223.61 / 354.08 | 141.77 / 82.92 / 193.12 / 335.15 | 91.53 / 18.42 / 30.49 / 18.93 | 17.262 / 11.145 / 24.662 / 92.083 | 0.437 / 0.230 / 4.852 / 5.346 | 889 / 9 / 33 / 34 | 82 / 0 / 24 / 53 | 27.18 at (3.80, 40.17) / 53.89 at (92.67, 41.67) |
| L1 | 249.01 / 108.81 / 236.86 / 391.43 | 143.11 / 82.92 / 196.62 / 364.90 | 105.90 / 25.88 / 40.24 / 26.53 | 14.959 / 11.145 / 24.653 / 87.838 | 0.488 / 0.222 / 4.948 / 5.453 | 940 / 10 / 50 / 53 | 72 / 0 / 32 / 38 | 27.18 at (3.80, 40.17) / 50.37 at (92.67, 41.48) |
| L2 | 248.03 / 57.81 / 103.67 / 111.80 | 150.13 / 39.53 / 83.34 / 90.38 | 97.91 / 18.29 / 20.33 / 21.42 | 13.975 / 11.136 / 23.994 / 73.652 | 0.561 / 0.140 / 1.358 / 3.351 | 701 / 11 / 13 / 17 | 24 / 0 / 20 / 21 | 23.99 at (3.98, 42.05) / 57.16 at (92.67, 42.05) |
| L3 | 167.19 / 53.81 / 70.87 / 110.33 | 74.15 / 43.82 / 57.14 / 101.64 | 93.04 / 9.99 / 13.73 / 8.68 | 0.000 / 0.000 / 0.000 / 0.000 | 0.471 / 0.109 / 0.972 / 3.131 | 696 / 0 / 14 / 8 | 74 / 0 / 2 / 3 | — / — |
| L4 | 193.96 / 53.92 / 72.76 / 100.53 | 84.35 / 43.82 / 56.19 / 92.37 | 109.61 / 10.10 / 16.57 / 8.16 | 0.000 / 0.000 / 0.000 / 0.000 | 0.576 / 0.110 / 1.134 / 2.902 | 803 / 0 / 16 / 4 | 95 / 0 / 2 / 1 | — / — |
| L5 | 159.73 / 53.65 / 72.02 / 112.54 | 78.56 / 43.82 / 55.76 / 103.29 | 81.17 / 9.83 / 16.26 / 9.25 | 0.000 / 0.000 / 0.000 / 0.000 | 0.541 / 1.535 / 2.759 / 5.305 | 430 / 0 / 15 / 3 | 21 / 0 / 2 / 2 | — / — |
| L6 | 89.88 / 42.70 / 30.62 / — | 46.41 / 39.36 / 20.93 / — | 43.47 / 3.35 / 9.69 / — | 0.000 / 0.000 / 0.062 / — | 0.352 / 0.118 / 1.201 / — | 413 / 0 / 22 / — | 9 / 0 / 8 / — | 0.04 at (122.17, 75.80) / — |

### Level wall times

Each cell lists runs 1 / 2 / 3 in seconds.

| Level | Kernel | Patched | Wavefront 22 |
| --- | --- | --- | --- |
| L0 | 0.437 / 0.459 / 0.531 | 0.230 / 0.248 / 0.261 | 4.852 / 5.253 / 5.902 |
| L1 | 0.488 / 0.526 / 0.574 | 0.222 / 0.238 / 0.241 | 4.948 / 5.422 / 6.089 |
| L2 | 0.561 / 0.631 / 0.727 | 0.140 / 0.152 / 0.151 | 1.358 / 1.468 / 1.531 |
| L3 | 0.471 / 0.527 / 0.571 | 0.109 / 0.116 / 0.121 | 0.972 / 1.071 / 1.169 |
| L4 | 0.576 / 0.645 / 0.695 | 0.110 / 0.121 / 0.119 | 1.134 / 1.274 / 1.474 |
| L5 | 0.541 / 0.605 / 0.734 | 1.535 / 1.660 / 1.973 | 2.759 / 3.064 / 3.188 |
| L6 | 0.352 / 0.393 / 0.428 | 0.118 / 0.127 / 0.141 | 1.201 / 1.304 / 1.418 |

- Patched paths, pass/lead/link tags, transfers and gaps matched across all three runs.
- Wavefront 22 paths, pass/lead/link tags, transfers and gaps matched across all three runs.
- Patched path data also matched run 21.

## Spike gate misses

- **L0.** Patched legacy — none. Orderliness — pattern count, spacing uniformity, order monotonicity, untagged passes, non-tangent leads, inconsistent lead radius, tiny moves, short family passes. Wavefront 22 legacy — posted cycle, reachable residue, total residue, plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.
- **L1.** Patched legacy — none. Orderliness — pattern count, spacing uniformity, untagged passes, non-tangent leads, inconsistent lead radius, tiny moves, short family passes, fed air. Wavefront 22 legacy — posted cycle, reachable residue, total residue, plan time, independent replay. Orderliness — pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.
- **L2.** Patched legacy — none. Orderliness — pattern count, spacing uniformity, untagged passes, non-tangent leads, tiny moves, short family passes, fed air. Wavefront 22 legacy — reachable residue, total residue, plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, early region switches, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes.
- **L3.** Patched legacy — none. Orderliness — spacing uniformity, order monotonicity, short family passes. Wavefront 22 legacy — plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes, fed air.
- **L4.** Patched legacy — none. Orderliness — spacing uniformity, order monotonicity, short family passes. Wavefront 22 legacy — plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes, fed air.
- **L5.** Patched legacy — plan time. Orderliness — spacing uniformity, order monotonicity, short family passes, fed air. Wavefront 22 legacy — plan time. Orderliness — pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes, fed air.
- **L6.** Patched legacy — none. Orderliness — spacing uniformity, order monotonicity. Wavefront 22 legacy — reachable residue, plan time, independent replay. Orderliness — pattern count, neighbour parallelism, spacing uniformity, order monotonicity, untagged passes, cut heading jumps, same-family cut crossings, tiny moves, short family passes, fed air.

## Pictures

- Patched is on the left and wavefront 22 is on the right. [L0 machinist views](bracket-l0-patched-wavefront.png) · [L4 machinist views](bracket-l4-patched-wavefront.png)
- Kernel is on the left and wavefront 22 is on the right. Both measured 0.000 mm² of reachable residue at L4. The orange overlay marks reachable residue in the independent replay. [L4 residue comparison](bracket-l4-kernel-wavefront-residue.png)

Raw receipts, run logs, metrics and individual views are in `target/run22/bracket/`.
