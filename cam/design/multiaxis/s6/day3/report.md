# S6 polygon-flow day 3a

All 37 levels passed flow acceptance on planner commit `6a49b33b`.

The closed-pocket planner grows each ring from the swept floor lap or the latest committed cutter footprint. It clips the offset to the legal centre domain, rounds a pinched join where needed, and tries a smaller advance before splitting at the engagement limit. The split offers retain sustained climb stretches and bring them back to the same ring from the cleared side. Closed rings with an idle wall return can shorten that return when the skipped sweep contains negligible stock and the remaining contour is still at least three diameters long. Constant cut feed and per-point engagement samples are preserved.

A centre domain that vanishes when inset by one stepover and is longer than the cutter radius is a narrow-slot candidate. The two opposing wall rails are evaluated once in climb order against the stock left by the helix and by any preceding rail. An unsupported rail leaves an `engagement_limited_slot` region. A separate `no_legal_helix_in_centre_domain` region identifies an entry that cannot fit. A full-width centreline cut would approach 180° engagement, above the limit on these sections. The tight open-wall transitions use polynomial bends.

The open-front ordering uses the nearest climb-compatible start within a band. It trims a converging end inside a quarter stepover when the skipped sweep leaves negligible stock and the new arrival remains clear. Once the open wall relief needs an advance below a quarter stepover, the planner records the remaining reachable patch. The linker prefers a stock-checked floor return up to four diameters of fed travel. Longer returns use a minimum clearance lift and a rapid when the raised lateral sweep is clear.

## Pictures

- [Manifold L2](manifold-l2.svg) and [Manifold L5](manifold-l5.svg) show the lobes grown from their entries. The narrow L2 racetrack is recorded as an engagement-limited gap.
- [Mold L11](mold-l11.svg) shows the bay entry, the recorded slot residue and the open passes around the boss.
- [Bracket L0](bracket-l0.svg) and [Bracket L3](bracket-l3.svg) show the shared open-front and link changes. The plots show the cut geometry. Rapid counts come from posted-motion replay.

## Whole-sample comparison

Exact-stop time comes from production replay. Blended time, reachable residue, slivers and engagement come from the S5 evaluator. Non-cutting is fed links plus rapid motion, with axial entry reported separately. The short-pass row counts removing passes shorter than three tool diameters. Flow plan time sums the single-threaded level geometry calls. Kernel times are from the frozen dumps and tracker times are the archived 22L10 minima. [22L10 tracker results](../../s5/iter4/run22L10/whole.md)

## Bracket

| Metric | Kernel | 22L10 tracker, link choice on | Flow |
|---|---:|---:|---:|
| Exact-stop cutting, s | 718.956 | 307.420 | 608.068 |
| Exact-stop non-cutting, s | 622.367 | 135.125 | 97.863 |
| Blended cutting, s | 301.879 | 219.735 | 283.919 |
| Blended non-cutting, s | 526.470 | 112.019 | 78.890 |
| Reachable residue, mm² | 46.195 | 38.153 | 15.267 |
| Slivers | 0 | 7 | 15 |
| Cleanup passes | 150 | 4 | 45 |
| Removing passes under 3 diameters | 1,463 | 49 | 97 |
| Lifts | 424 | 84 | 52 |
| Engagement p50 / p95 / max, degrees | 38.5 / 44.5 / 49.5 | 43.5 / 47.5 / 56.0 | 42.0 / 47.0 / 56.5 |
| Plan wall time, s | 10.820 | 137.899 | 59.684 |
| Exact-stop axial entry, s | 1.213 | 0.000 | 0.000 |

## Manifold

| Metric | Kernel | 22L10 tracker, link choice on | Flow |
|---|---:|---:|---:|
| Exact-stop cutting, s | 1,339.354 | 1,330.964 | 2,086.046 |
| Exact-stop non-cutting, s | 844.841 | 415.429 | 162.342 |
| Blended cutting, s | 522.421 | 501.797 | 728.049 |
| Blended non-cutting, s | 765.271 | 405.314 | 193.726 |
| Reachable residue, mm² | 954.448 | 1,042.453 | 1,642.228 |
| Slivers | 125 | 528 | 242 |
| Cleanup passes | 461 | 46 | 2 |
| Removing passes under 3 diameters | 4,251 | 462 | 149 |
| Lifts | 340 | 143 | 22 |
| Engagement p50 / p95 / max, degrees | 28.5 / 43.5 / 51.0 | 26.5 / 43.5 / 56.5 | 20.0 / 45.5 / 57.0 |
| Plan wall time, s | 14.011 | 1,231.010 | 380.347 |
| Exact-stop axial entry, s | 417.401 | 143.426 | 227.524 |

## Mold

| Metric | Kernel | 22L10 tracker, link choice on | Flow |
|---|---:|---:|---:|
| Exact-stop cutting, s | 920.406 | 1,045.402 | 1,045.197 |
| Exact-stop non-cutting, s | 537.110 | 237.201 | 167.154 |
| Blended cutting, s | 380.092 | 388.425 | 385.253 |
| Blended non-cutting, s | 492.492 | 221.346 | 166.438 |
| Reachable residue, mm² | 350.271 | 904.342 | 1,271.391 |
| Slivers | 199 | 336 | 88 |
| Cleanup passes | 225 | 21 | 1 |
| Removing passes under 3 diameters | 1,737 | 194 | 187 |
| Lifts | 377 | 126 | 134 |
| Engagement p50 / p95 / max, degrees | 38.5 / 44.5 / 50.0 | 31.5 / 46.0 / 54.5 | 41.5 / 48.5 / 59.5 |
| Plan wall time, s | 21.684 | 187.678 | 42.727 |
| Exact-stop axial entry, s | 255.089 | 82.145 | 142.075 |

## Posted safety and entry time

The [flow acceptance wrapper](../../../../spikes/s6-flow/posting/flow_acceptance.py) runs the frozen Run 49 production post and replay. A scratch build adds a receipt observation to `section_dump.rs::replay_after` for the existing validation, gouge, holder and shank collision, rapid-stock and fidelity gates. The wrapper also requires zero engaged fed links, wrong-direction cuts, unsafe entries and linker omissions, full posted coverage, and non-cutting time at or below the kernel.

The wrapper accepts the frozen test's kernel ramp-endpoint and entry-budget diagnostics after replay produces a complete receipt. An absent frozen floor or entry scope requires a matching recorded planner gap on that level. Every entry the flow plan actually emits must post and pass the chronological stock checks. The per-level table reports decoded entry time.

| Sample | Coverage | Gouge, mm | Collisions | Rapid stock contacts | Engaged fed links | Wrong-direction moves | Unsafe entries | Linker omissions, cuts / entries |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Bracket | 13,740 / 13,740 | 0.000 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| Manifold | 49,750 / 49,750 | 0.000 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| Mold | 24,917 / 24,917 | 0.000 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |

| Level | Bracket entry, s | Manifold entry, s | Mold entry, s |
|---|---:|---:|---:|
| 0 | 0.000 | 22.507 | 7.047 |
| 1 | 0.000 | 7.468 | 3.315 |
| 2 | 0.000 | 44.477 | 3.315 |
| 3 | 0.000 | 55.616 | 21.601 |
| 4 | 0.000 | 42.449 | 3.315 |
| 5 | 0.000 | 21.665 | 3.315 |
| 6 | 0.000 | 21.665 | 0.000 |
| 7 | — | 11.675 | 3.315 |
| 8 | — | 0.000 | 3.195 |
| 9 | — | 0.000 | 2.736 |
| 10 | — | 0.000 | 2.337 |
| 11 | — | 0.000 | 37.120 |
| 12 | — | — | 0.000 |
| 13 | — | — | 20.657 |
| 14 | — | — | 30.808 |
| 15 | — | — | 0.000 |
| 16 | — | — | 0.000 |
| 17 | — | — | 0.000 |
| Total | 0.000 | 227.524 | 142.075 |

- Bracket passed the frozen comparison as well as flow acceptance.
- Manifold exited 101 under the frozen comparison. The wrapper accepted 16 kernel ramp-endpoint diagnostics, one entry-budget diagnostic and the absent floor scope on L4, which has a recorded slot gap.
- Mold exited 101 under the frozen comparison. The wrapper accepted 15 kernel ramp-endpoint diagnostics, one entry-budget diagnostic and the absent scopes on L14 and L15, which have recorded gaps.

## Remaining stock and engagement

| Section | Raw passes, day 2 → day 3 | Short removing passes, day 2 → day 3 | Slivers, day 2 → day 3 |
|---|---:|---:|---:|
| Manifold L2 | 703 → 115 | 674 → 17 | 106 → 13 |
| Manifold L5 | 440 → 115 | 430 → 23 | 73 → 11 |
| Mold L11 | 387 → 107 | 353 → 78 | 88 → 73 |

The Manifold lobe passes carry the ring around the preceding footprint. Trimming idle returns on L2 reduced the first continuous candidate's path from about 6,987 mm to 5,484 mm. About 3,169 mm of that final path has zero engagement in the plan samples. The retained low-load return arcs keep the rings continuous and raise cutting-feed time. Manifold's median positive engagement is 20.0° against a 45.6° aim. The same-level links between those rings stay down on L2 and L5.

Manifold records its long racetrack as engagement-limited on four levels, totaling about 877 mm² across those sections. Mold records four engagement-limited slot gaps, including L11, L13 and L14, and a no-fit helix on L15. The L11 and L12 open fronts also leave 131.069 and 95.852 mm² of reachable stock in the polygon model after stopping the narrow converging advances. Gap areas describe individual planar sections. The whole-sample evaluator counts the remaining reachable material, including the recorded gaps.

Mold's independent evaluator reaches 59.5° engagement against a 45.6° aim. It places 0.010% of its evaluated cutting distance above 1.25× the aim. The per-point records retain these excursions. The near-zero targets for short passes and slivers remain unmet. Across Manifold, short removing passes fell from 3,235 to 149 and slivers from 704 to 242. L0 and L1 account for 183 of those slivers. Reachable residue remains above the kernel on Manifold and Mold.

## Bracket bay returns

The following before-and-after figures use the Day 2 flow and the Day 3 flow in the same production replay. The rows for the full operation include inter-level and terminal transfers. The level-path rows use the chart trace.

| Metric | Day 2 | Day 3 |
|---|---:|---:|
| Full operation rapid commands | 226 | 220 |
| Full operation 3D rapid travel, mm | 9,998.034 | 9,740.419 |
| Level-path rapid moves | 208 | 202 |
| Level-path 3D rapid travel, mm | 9,225.276 | 8,967.662 |
| Level-path lateral rapid moves | 116 | 117 |
| Level-path lateral rapid travel, mm | 8,314.776 | 8,363.012 |
| Exact-stop non-cutting, s | 98.793 | 97.863 |
| Blended non-cutting, s | 79.217 | 78.890 |
| Exact-stop cutting, s | 592.362 | 608.068 |

The change reduces total rapid travel and non-cutting time. Lateral rapid travel still grows by 48.236 mm across the seven level paths. Some right-bay cuts have the same required climb direction and are longer than the four-diameter floor-return allowance. L0 lateral rapids increased from 23 to 25, with a 17.171 mm increase in XY travel. L3 kept 11 lateral rapids and reduced their XY travel by 0.451 mm. Bracket's reachable residue fell from 15.557 to 15.267 mm², short removing passes from 104 to 97, and lifts from 55 to 52. Slivers stayed at 15.

## Reproduction

The frozen section dumps and baselines are listed in the [day 2 report](../day2/report.md#reproduction-and-slot-handoff). This run used the project's cached Nix development environment with eight Cargo build jobs and single-threaded planning and replay. The completed receipts are under `/tmp/s6-flow-day3/v19`. Each sample has raw passes, linked paths, evaluator metrics, the posted program, decoded motion and the acceptance verdict.

- Build the spike with `CARGO_BUILD_JOBS=8 cargo build --release --offline --locked -j 8 --manifest-path cam/spikes/s6-flow/Cargo.toml` in the project development shell.
- Run `s6-flow RAW DUMPS/level-*.json`. Build the [scratch bridge](../../../../spikes/s6-flow/posting/build.py), then run `S5_LINK_CHOICE=1 s5 link-flow DUMPS RAW AFTER`.
- Run `S5_SLIVER_GATES=1 s5 compare DUMPS AFTER --levels LEVELS` with the 22L10 evaluator. Render the section and raw pass dump with [the engagement renderer](../../../../spikes/s6-flow/render_engagement.py).
- Build the receipt-only extension with `python flow_acceptance.py build PIN_SOURCE SCRATCH`. Use the Run 49 frozen production source at `/tmp/s5-run46v/pin-frozen`. Run `python flow_acceptance.py run PIN SAMPLE RAW AFTER RECEIPTS` using the resulting executable and a fresh receipt directory. [Acceptance wrapper](../../../../spikes/s6-flow/posting/flow_acceptance.py)

The slot adapter can keep the `LevelPlanner` and `Planned::from_path` contract. The sections, pass tags, leads and ordered helix entries have the same schema as day 2. The adapter can also forward the slot and open-front gap reasons to its diagnostics.
