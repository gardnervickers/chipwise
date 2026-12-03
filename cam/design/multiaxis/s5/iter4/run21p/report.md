# S5 run 21p planning budget

The NixOS re-gate passed the six zero gates on Bracket, Manifold and Mold. The known Manifold non-cutting assertion remains open. The hard planning budgets remain open.

## Production re-gate

| Sample | Levels | Six zero gates | Scheduled lifts, merged / run 31 | Posted non-cutting s, merged / run 31 | Reachable residue mm², merged / run 31 |
| --- | ---: | --- | ---: | ---: | ---: |
| Bracket | 7 | 0 / 0 / 0 / 0 / 0 / 0 | 132 / 132 | 139.840 / 139.840 | 26.314 / 26.314 |
| Manifold | 12 | 0 / 0 / 0 / 0 / 0 / 0 | 1,247 / 1,252 | 888.501 / 891.302 | 1,033.189 / 1,031.616 |
| Mold | 18 | 0 / 0 / 0 / 0 / 0 / 0 | 330 / 340 | 253.379 / 255.232 | 782.323 / 781.102 |

The gate order is engaged fed link, wrong direction, rapid collision, entry violation, omitted cut chord and omitted entry chord. Bracket and Mold production camcheck exited 0. Manifold exited 101 on the single assertion that 888.501 s exceeds the kernel’s 844.841 s. Tagged compares exited 0 on all three samples. Run 31 assigns the 340-lift and 255.232-s row to Mold. [Run 31 production and residue reference](../run31-mac/closed.md)

The Mold residue delta is concentrated at L0 and L1 (+0.519 and +0.703 mm²). The Manifold residue delta is at L7 (+1.574 mm²). Those levels and the sample totals match the prior run 20c NixOS replay. Against the same NixOS inputs, the merged departure changes went from 138 to 132 lifts on Bracket, 1,723 to 1,247 on Manifold, and 382 to 330 on Mold. [Run 20c per-level comparisons](../run20c/levels.csv)

| Sample | Posted exact-stop total s | Replay blended total s | Replay blended non-cutting s |
| --- | ---: | ---: | ---: |
| Bracket | 972.650 | 441.413 | 140.790 |
| Manifold | 2,316.012 | 1,274.531 | 831.629 |
| Mold | 2,114.911 | 788.943 | 249.940 |

All 168 synthetic coupon variants completed planning and tagged replay, with the eight expected exact-fit refusals. Their motion and pass, lead and link tags matched the flag-off run 20c exports byte for byte. The 37 sample paths and 168 coupon paths from the merged build form the baseline. [Baseline motion and annotation hashes](baseline-paths.tsv)

## Result-preserving change

Commit 44ac6f92 replaces the duplicate index list and sort used by scheduled axial arrivals with a reusable sweep bitmap. Each set bit is enumerated in increasing chronological index order. The coverage proof receives the same swept capsules, in the same order, with the same stock at every query. The change uses memory proportional to the number of recorded sweeps. Unposted coupon planning does not construct scheduled columns.

The dedicated-CPU comparison measured Bracket at 124.231 → 102.976 s (17.1% lower) and Mold at 221.773 → 217.022 s (2.1% lower). The pooled Bracket minimum fell from 97.048 to 85.081 s over three runs on each build. Host contention varied across the pooled runs. The matched pair fixes the CPU allowance for the comparison.

A separate Bracket probe measured 169,690 axial queries and 153,547 coverage calls. Query preparation and cache work took 65.506 exclusive seconds and coverage took 61.968 in a 236.546-s instrumented run. This extra scope accounts for much of the work grouped into retries and other time in the five-workload profile. Its seven exported paths and non-timing annotations matched the baseline.

The focused clearance and wavefront test runs passed 23 tests with one existing ignored case. Stock count and repeated raster-stamp experiments stayed in scratch. Their observed gains were inconclusive across the workloads tried.

## Planning wall time

The release timing measures the full planning command, including discarded attempts, posted scheduling and JSON export. The last column sums the exported per-level plan timers for comparison with previous reports. The baseline has three Bracket runs and one run for each larger sample. Candidate minima use three runs with RAYON_NUM_THREADS=4. The standalone planner has one active worker. The scratch benchmark jobs shared an eight-CPU cap.

| Sample | Budget s | Merged baseline s | Candidate min of 3 s | Exported plan min of 3 s |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 3 | 97.048 | 85.081 | 73.545 |
| Manifold | 3 | 994.817 | 976.739 | 723.436 |
| Mold | 5 | 194.441 | 219.008 | 137.931 |

6 of 21 base coupons met the 1 s budget. Coupon e took 170.674 s at its minimum and coupon o took 326.591 s. The timing table includes three candidate repetitions for each base coupon and a candidate timing for every transformed variant. [All timing receipts](timings.tsv)

All 37 sample levels and 168 coupon variants reproduced the baseline after-path bytes and non-timing annotations. The comparison included pass, lead and link tags, incoming transfers, ending stations and certification receipts. The manifest preserves the serialized JSON motion values and the annotation digests after removing elapsed times.

## What should change next

1. **Compute wedge residue receipts where the result is consumed.** Several callers of the wedge prefix certificate use the trial and discard its `Leftover` calculation. In `wedge::recover_wall` and `closed::finish_pocket_walls`, defer computing the measurement until the existing choice of normal or allowance result has been made. Retain the original search for the first qualifying nonempty allowance gap and compute requested trace receipts in the same order. The measurement must see the same pre- or post-trial stock and sum the same cells in row order. Manifold’s recovered sample attributes 22.11% of cycles directly to the fold containing `wedge::measure`, excluding its separately sampled math calls. Removing half that measured fold cost projects about 110 s on a 995-s baseline if the sampled share holds. A scoped measurement should establish the contribution of the callers that discard the result.
2. **Shortlist exact residue and contour queries spatially.** In `wedge::measure`, index outward-rounded radius-expanded suffix-chord bounds and check the existing distance predicate for each selected chord. Preserve the suffix stop, original cell order and accumulation. In `closed::next`, index active component points to avoid comparing every point to every clipped contour edge. Preserve the original filter’s terminal predicate and contour order. Manifold’s `hypot` self share is 51.17% across all callers, or about 509 baseline-equivalent seconds. That is a ceiling across all improvements to those calls. The profile cannot assign that whole share to a single site.
3. **Reuse the independent verifier’s committed prefix on closed corner trials.** `arrival::planar_load` currently clones the draft planner, commits a proposed peel and replays the tagged path from the beginning. Retain an independent checkpoint for an exact immutable prefix and continue it across the proposed suffix. Track chart, motion and tags, swept material and recent analytic stamps, and finishing amounts and budget. Clear the checkpoint on a prefix edit, reordering, retagging or chart change. The e/o sampling windows place about 34% and 27% of cycles in independent replay and evaluator stamping combined. Those shares project ceilings of roughly 60 and 71 instrumented seconds if representative of each full run.
4. **Reuse certified chord prefixes with their proof state.** Manifold retried 80.3% of directed chord geometry, e retried 70.2%, and o retried 77.6%. Reuse requires identical incoming scheduled stock, prior chord and shape, finishing ceiling, and stamp sequence up to the shared point. Exact coordinates alone do not establish those conditions. Preserve the same ranking and early return. The measured trial and engagement rows are ceilings for the subset of that work that certification reuse can remove.
5. **Keep field work behind higher-cost fixes.** Bracket uses 0.032 s for 116 solves, Manifold 0.005 s for 149, and e/o use none. Even removing those solves entirely saves only those amounts directly. The existing distance field already performs dirty-tile updates. Incremental contour assembly would need to preserve ordering and boundary connectivity to maintain byte identity.

The useful result-preserving changes retain the same scheduled-stock chronology, stock and engagement checks, ranking and finishing allowance. The bin bitmap preserves an exact ordered set. The proposed spatial filters require outward-rounded bounds and the original final predicate. Candidate parallelism is available within immutable proof inputs with deterministic selection. Dependent levels carry stock and committed motion across the boundary.

For Mold, construct open ending candidates when their rank is first visited. The current code generates all tangent and roll-off routes before comparing ranks. Preserve the endpoint-clear fast path, the order of ties, and the full input needed by alternate approaches and trace modes. Eliminating half the measured departure scope would save up to 36 instrumented seconds if the work in this site accounted for that much of the scope. The stage total also includes posted departures.

### Choices that can change paths

- Try fewer closed advances, approach stations or finisher candidates. The current closed loop attempts 0.45, 0.25 and 0.10 times stepover and may exhaust a station search before selecting a pass. Stopping earlier may change coverage, lift counts or arrival. Halving the entire measured closed-region stage would save about 533 instrumented seconds on Manifold and 83 / 125 on e / o. That is a scenario for budgeting, since limiting candidate counts only saves the work tied to the omitted candidates.
- Seed the first whole-level attempt with verified scheduled arrivals, or use a separate policy for retrying a failed level. Bracket spent 19.2 exclusive seconds in the two retry scopes, plus work separately attributed to nested spans. A different first attempt or cutoff needs the production and coupon gates because its emitted path can change.
- A coarser field may reduce contour work and alter the geometric decisions. The measured Poisson contour work is under a second on Bracket and Manifold, and e/o take a different planning path. A coarser grid alone has little direct budget leverage.
- Manifold still spends 100.5 instrumented seconds outside the closed region. E and o spend 8.9 and 9.4 seconds outside it. Reducing the dominant proposer work and the remaining proof costs is necessary for the stated budgets. Even ideal 4× execution of existing work falls well short.

[Profile and method](profile.md)

## Reproduction

Build the standalone release planner with CARGO_BUILD_JOBS=8 and RUST_TEST_THREADS=8 in the project development shell.

    nix develop ~/src/github.com/gardnervickers/chipwise -c cargo build --manifest-path cam/spikes/s5-front/Cargo.toml --release --offline -j 8

Unset S5_TRAVEL_BAND, S5_WALL_LEADS and S5_VARIABLE_FRONT. Run s5 plan with the frozen section directory, an output directory and --fronts wavefront. Set S5_POST_MODEL to the matching run 15d after-camcheck.json for samples. Coupons use the frozen run 20w case and twin inputs without a posted model. The raw result trees and scripts are in /tmp/s5-run21p. The cached NixOS production camcheck executable used for re-gating has SHA-256 6646266137e4794091efdf276408bcd4247c32ef8977698b743992243cb4f8a4.
