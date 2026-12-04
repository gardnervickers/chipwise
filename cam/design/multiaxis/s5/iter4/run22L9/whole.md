# Whole-sample tracker comparison

| Sample | Arm | Exact-stop cut / non-cut s | Blended cut / non-cut s | Reachable residue mm² | Lifts | Slivers | Removing <3D | Wall excess length mm | Plan s | Sources decoded / intended |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | Tracker Auto | 319.259 / 152.383 | 219.725 / 147.065 | 38.153 | 123 | 7 | 49 | 1.042 | 51.625 | 19492 / 19492 |
| Bracket | Wavefront | 838.631 / 142.310 | 301.834 / 143.697 | 26.314 | 129 | 15 | 67 | 0.561 | 143.149 | 34274 / 34274 |
| Bracket | Kernel | 718.956 / 622.367 | 301.879 / 526.470 | 46.195 | 424 | 0 | 1463 | 1.235 | 1.818 | 13537 / 13537 |
| Mold | Tracker Auto | 581.881 / 243.334 | 284.628 / 255.447 | 4282.427 | 243 | 218 | 371 | 1233.553 | 58.691 | 20773 / 20773 |
| Mold | Wavefront | 1779.167 / 252.390 | 539.356 / 248.679 | 782.323 | 312 | 598 | 248 | 605.201 | 391.453 | 73389 / 73389 |
| Mold | Kernel | 920.406 / 537.110 | 380.092 / 492.492 | 350.271 | 377 | 199 | 1737 | 97.021 | 3.464 | 17641 / 17641 |
| Manifold | Tracker Auto | 462.614 / 145.167 | 228.282 / 147.445 | 8336.602 | 112 | 67 | 125 | 2543.611 | 34.166 | 16837 / 16837 |
| Manifold | Wavefront | 1281.863 / 889.246 | 439.769 / 833.079 | 1038.691 | 1237 | 477 | 1611 | 344.747 | 657.979 | 40213 / 40213 |
| Manifold | Kernel | 1339.354 / 844.841 | 522.421 / 765.271 | 954.448 | 340 | 125 | 4251 | 279.213 | 3.722 | 32144 / 32144 |

The level ledger includes entry seconds, the six gate measurements, residue, sliver and wall details, exact-posted source coverage and timing. The refusal ledger lists per-level causes and individual gap areas in chart coordinates. Use the final gap rows for residual area totals. Refusal counts describe attempted offers. [Levels](whole-levels.csv) · [Operations](whole-operation.csv) · [Refusals and gaps](whole-causes.csv)

## Production gates

- Tracker Auto recorded six zeros at every level.
  Strict posted coverage failed at Mold L4, Mold L5, Mold L7, Mold L8, Mold L10, Mold L14, Mold L15, Manifold L4.
  Kernel floor cutting was absent in the candidate at Mold L4, Mold L5, Mold L7, Mold L8, Mold L10, Mold L14, Manifold L4.
- Wavefront recorded six zeros at every level.
- Kernel recorded six zeros at every level.

The tracker camcheck returned 0 for Bracket and 101 for each operation with missing floor cuts. The wavefront Manifold control returned 101 because its exact-stop non-cutting time exceeded the kernel. Each of these camcheck assertions followed a completed production receipt.

## Configuration and measurement

The starting branch tip was `757cd309`. Its only difference from the brief's `027ebbb3` was an edit to the 22L8 report. The candidate uses `S5_LEVEL_TRACK=1 S5_LEVEL_FAMILY=auto S5_LEVEL_BRIDGES=1`, with posting mending enabled. The width rule compares the geometric band-width interval with the aim advance. The optional turn toward the cleared side is off. Its local route checks did not distinguish the Bracket case from the Mold case that gained slivers in 22L8. Direct and contour-following bridges retain their original certificates. The wavefront control uses the same release planner with the tracker flag unset. The native kernel runs through the production camcheck fixture. [Configuration change](../../../../../spikes/s5-front/src/plan/wavefront/level_track.rs)

Each planner saw the top-to-bottom operation, including all refinement sections and the empty legal-centre scope at Mold L16. The independent evaluator replays each resulting section and measures reachable stock, final slivers, wall excess and motion. Removing shorts have positive replayed removal and less than three tool diameters of cutting length. Exact-stop non-cutting sums posted fed-link and rapid seconds. Entry is a separate column. Blended non-cutting likewise sums replay link and rapid seconds. The level ledger distinguishes evaluator lifts, scheduled lifts and posted retract groups. Operation cycle totals use the native receipt and include any moves without level attribution.

Strict coverage on a cutting level requires a nonempty source plan, endpoint-matched NC for every nondegenerate source cut including any certified removal-free fed alias, and six clear safety gates. The six measurements are engaged fed links, wrong-direction cutting, rapid collisions, entry violations, omitted cuts and omitted entries. A floor can therefore miss all cutting despite six zeros. An empty centre domain and empty source path is an empty coverage scope. For the native control, posting coverage instead follows each native cut or lead and each native entry from its own source move to the independently decoded NC. Native cut and entry source counts are listed separately in the kernel ledger. [Kernel posting audit](kernel-coverage.csv) · [Scratch checker patch](kernel-coverage.patch)

Planning timings are minima of three release runs with `RAYON_NUM_THREADS=4`. The spike planner is single-threaded internally. Its plan number is the minimum of each whole run's sum of reported level timers. The operation ledger also shows the minimum CLI wall time when all three end-to-end clocks were available, including candidate retries and artifact output. The kernel operation timer covers native planning and excludes its separate replay and audit. Native per-level timers cover isolated levels. They are unavailable for the empty Mold L16. The measurements ran on the shared host alongside other work. [Measurement harness](measure_whole.py) · [Kernel timing receipts](kernel-timing.csv)

Focused release planner tests passed 44 cases with one pre-existing ignored fixture. The full check was skipped per the brief.

Manifold wavefront used two fresh runs and the 22M four-worker repeat, with level-timer sums of 657.979, 1715.959, 1836.187 s. The archived run was the 657.979 s minimum. Both fresh runs reproduced its full planning and posting payload. The exact-matching 22M native production camcheck supplied the Manifold wavefront receipt.
