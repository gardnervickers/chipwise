# S5 run 47 · Planning CPU and tracker pass costs

## Baselines and overlay

The Mac wavefront source is `b88f805a`. The Box tracker source is `081f4bba`. Their merge base is `d77638bb`, merged into the Box line at `bac3c209`. The scratch copy under `/private/tmp/s5-run47/tracker-overlay` contains the tracked standalone spike at the Box tip. A separate Mac snapshot lives in its `mac-wavefront` subdirectory. The tracker worktree and the worktree's planner source were left alone.

The attempted overlay consisted of the spike changes from `16231d4a` (Run 39), `93e22dce` (Run 44), `06d54ba0` (Run 45) and `b88f805a` (Run 46). That patch covers bite module moves and the new bite API, continuous cut proof, the entry and link updates, closed/wedge changes and the stock bitmap changes. The other intervening commits contribute reports or a section-dump guard outside the standalone spike. `git apply --check` failed on `src/plan/material.rs` at the Box's rectangular residue query and on `src/plan/wavefront/mod.rs` where the Mac patch adds continuous certification to the non-enclosed branch and the Box has split region and tracker control flow. **No Mac files were overlaid onto the Box tip.** In particular, the tracker does not include the Run 45 or Run 46 speedups. [Exact attempted file list](/private/tmp/s5-run47/overlay-files.tsv) · [Hunks](/private/tmp/s5-run47/mac-overlay.patch) · [Conflict output](/private/tmp/s5-run47/overlay-check.log)

All timing runs were serial, under `nice -n 15`, with one Rayon thread. The binaries were built with Cargo `-j 4` and `RUST_TEST_THREADS=4`. Whole-schedule commands used the same frozen levels and posted-stock models as Run 46, with cut-coverage receipts enabled. Tracker uses `S5_LEVEL_TRACK=1 S5_LEVEL_FAMILY=auto S5_LEVEL_BRIDGES=1 S5_LINK_CHOICE=1`. Geometry and residue-cause tracing are off. The focused tracker rows replay the same schedule from L0 with more granular wall-offer scopes. Bracket is replayed whole, Mold through L11 and Manifold through L3. These prefixes build their own chronological stock. The detailed runs were compared against the corresponding levels from the whole schedules.

## 1. Planning and other work

CPU clocks are thread CPU, with disjoint exclusive timers for stage totals. Process CPU is user plus system time. The core column includes field setup, pass generation and the certificates needed to choose a cut. Post synthesis is the directly timed part of ordering, link choice, bridge and approach recovery after a source plan exists. Axial access is shown separately because its certificate is used to choose or validate a landing. Post cut verification/replay covers cut checking and chronological stock stamps during posting. Other posting includes the remaining replay loop, stock preparation for that loop, cut coverage accounting and emitted-path remapping. Some post work constructs moves or is needed to prepare the next level. The separate columns make that boundary explicit.

Evaluation metrics here are the in-planner residue diagnostic. The independent evaluators, image rendering, sliver and cleanup gates belong to `eval` or `compare`. They account for **0 s** inside these `plan` calls. Input decoding and receipt formatting are measured separately.

| Sample | Planner | Process CPU s | Core planning | Post synthesis | Post axial access | Post cut verification/replay | Other posting | Fine residue metrics | Receipt/JSON | Input + setup + inter-level | Process residual |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Bracket | Wavefront | 47.769 | 10.406 | 0.717 | 34.563 | 0.953 | 0.984 | 0.022 | 0.070 | 0.039 | 0.014 |
| Mold | Wavefront | 68.481 | 57.646 | 0.577 | 6.890 | 1.039 | 2.015 | 0.053 | 0.162 | 0.084 | 0.015 |
| Manifold | Wavefront | 75.674 | 71.524 | 0.259 | 2.465 | 0.328 | 0.887 | 0.046 | 0.088 | 0.068 | 0.009 |
| Bracket | Tracker Auto + links | 12.650 | 11.659 | 0.384 | 0.132 | 0.169 | 0.192 | 0.029 | 0.039 | 0.036 | 0.010 |
| Mold | Tracker Auto + links | 34.107 | 28.581 | 2.720 | 1.139 | 0.417 | 1.015 | 0.045 | 0.109 | 0.071 | 0.010 |
| Manifold | Tracker Auto + links | 197.849 | 192.860 | 3.235 | 0.591 | 0.329 | 0.613 | 0.053 | 0.089 | 0.067 | 0.012 |

Publish core planning separately from posting. For the cost of building executable motion, count ordering, approach recovery, link selection and the axial access proofs those operations require. Report re-verification of chosen cut chords, stock replay and artifact work separately. The existing spike receipt adds posting wall time to `plan_wall_ms`. Process residual includes startup, output of the diagnostic counters and timer accounting.

Wavefront Bracket alone spent 34.563 s in axial access during posting, 72.4% of command CPU. That explains most of the gap between its whole-command and core clocks.

## 2. Tracker stages by level

The tracker stage columns cover tracker visits, including a bite handoff when one was tried. Bracketing includes its geometric lookahead. A visit can emit a pass, make no progress, or hand stock to a fallback. Bracket is listed by level, and as a whole schedule. Time in bracketing and proof calls is inclusive. The march column excludes separately timed proof and floor-clearance calls and includes tracker chord-offer geometry. Arrival CPU uses exclusive scopes for start search, access and emission. Post link-choice calls include retries and calls that did not replace the existing connection.

| Sample | Level | Tracker visits | Bracket calls / probes / s | March steps / s | Arrival calls / s | Tracker proofs / emitted cuts / multiple | Same chord and stock repeats | Proof CPU s | Post chooser calls / s | Bites handoffs / s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Bracket | 0 | 35 | 30 / 189 / 0.029 | 2,322 / 0.049 | 58 / 0.013 | 2,330 / 2,271 / 1.03× | 0 | 0.124 | 36 / 0.042 | 2 / 0.000 |
| Bracket | 1 | 42 | 37 / 238 / 0.034 | 2,840 / 0.054 | 74 / 0.014 | 2,588 / 2,546 / 1.02× | 1 | 0.137 | 37 / 0.055 | 6 / 0.007 |
| Bracket | 2 | 44 | 39 / 252 / 0.037 | 2,583 / 0.056 | 78 / 0.017 | 2,650 / 2,531 / 1.05× | 0 | 0.138 | 94 / 0.172 | 6 / 0.008 |
| Bracket | 3 | 11 | 10 / 62 / 0.022 | 1,638 / 0.033 | 20 / 0.017 | 1,631 / 1,340 / 1.22× | 135 | 0.077 | 11 / 0.022 | 0 / 0.000 |
| Bracket | 4 | 12 | 11 / 68 / 0.022 | 1,344 / 0.030 | 22 / 0.017 | 1,428 / 1,324 / 1.08× | 0 | 0.077 | 11 / 0.026 | 1 / 0.000 |
| Bracket | 5 | 10 | 10 / 65 / 0.011 | 2,556 / 0.035 | 20 / 0.014 | 1,990 / 1,468 / 1.36× | 0 | 0.078 | 11 / 0.027 | 0 / 0.000 |
| Bracket | 6 | 5 | 4 / 24 / 0.003 | 75 / 0.002 | 8 / 0.015 | 76 / 76 / 1.00× | 0 | 0.003 | 4 / 0.011 | 0 / 0.000 |
| Bracket | all | 159 | 141 / 898 / 0.158 | 13,358 / 0.258 | 280 / 0.107 | 12,693 / 11,556 / 1.10× | 136 | 0.633 | 204 / 0.355 | 15 / 0.016 |
| Mold | 11 | 71 | 71 / 431 / 0.151 | 2,739 / 0.096 | 145 / 0.115 | 4,374 / 3,403 / 1.29× | 57 | 0.243 | 129 / 1.113 | 7 / 0.446 |
| Manifold | 2 | 18 | 17 / 115 / 0.006 | 131 / 0.007 | 31 / 0.008 | 3,981 / 37 / 107.59× | 475 | 0.019 | 55 / 0.432 | 7 / 0.002 |
| Manifold | 3 | 18 | 17 / 115 / 0.006 | 130 / 0.007 | 31 / 0.007 | 3,981 / 37 / 107.59× | 475 | 0.018 | 47 / 0.451 | 7 / 0.002 |

The denominator above is cutting chords emitted from measured tracker visits before posting, across all attempts. The expected-work table also gives the multiple per tracker source chord preserved by posting. The table below reports all final posted cuts, including fallback. Wall offers have their own rows even when they precede a tracker visit. Ordinary tracker counts include the bite handoff when it ran inside the visit. Separate posted replay has its own clock. A repeated call has bit-identical directed endpoints, an unchanged recorded material revision and the same limit or finishing mode. Rollbacks restore the revision. A stamp can conservatively advance it when occupancy is unchanged, so the count is a lower bound. Geometric certificate inputs such as approach mode, preceding tangent and crossing history can still differ. A repeat is evidence of duplicated stock work and does not alone establish a reusable verdict.

### Fallback and post handoffs

| Sample | Level | Final posted cuts | Retained regional switches | Regional default visits / s | Wall offer and finisher visits / s (finisher s) | Whole-level default calls / s | Fallback share, core / command | Fallback proofs / repeats | Traced proofs / final cut | Post approaches calls / s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Bracket | 0 | 3,094 | 0 | 0 / 0.000 | 28 / 1.616 (0.000) | 0 / 0.000 | 80.5% / 76.1% | 36,122 / 10,404 | 12.43× | 31 / 0.000 |
| Bracket | 1 | 3,359 | 0 | 0 / 0.000 | 40 / 0.966 (0.000) | 0 / 0.000 | 70.3% / 64.4% | 44,263 / 18,921 | 13.95× | 30 / 0.000 |
| Bracket | 2 | 3,345 | 0 | 26 / 1.800 | 60 / 2.901 (0.000) | 0 / 0.000 | 90.8% / 83.5% | 121,496 / 38,547 | 37.11× | 76 / 0.056 |
| Bracket | 3 | 3,286 | 0 | 0 / 0.000 | 4 / 1.258 (0.000) | 0 / 0.000 | 85.9% / 82.2% | 48,136 / 42 | 15.15× | 10 / 0.000 |
| Bracket | 4 | 3,233 | 0 | 0 / 0.000 | 4 / 1.270 (0.000) | 0 / 0.000 | 86.4% / 82.5% | 47,815 / 46 | 15.23× | 9 / 0.000 |
| Bracket | 5 | 1,955 | 0 | 0 / 0.000 | 5 / 0.233 (0.000) | 0 / 0.000 | 52.0% / 42.7% | 5,600 / 25 | 3.88× | 6 / 0.000 |
| Bracket | 6 | 1,029 | 0 | 0 / 0.000 | 1 / 0.054 (0.000) | 0 / 0.000 | 52.0% / 41.6% | 960 / 0 | 1.01× | 3 / 0.000 |
| Bracket | all | 19,301 | 0 | 26 / 1.800 | 142 / 8.298 (0.000) | 0 / 0.000 | 83.8% / 77.7% | 304,392 / 67,985 | 16.43× | 165 / 0.056 |
| Mold | 11 | 21,003 | 2 | 152 / 11.491 | 5 / 0.958 (0.000) | 0 / 0.000 | 86.8% / 76.5% | 311,937 / 11,541 | 15.06× | 117 / 0.017 |
| Manifold | 2 | 4,747 | 6 | 183 / 7.265 | 24 / 28.736 (28.212) | 0 / 0.000 | 99.4% / 97.7% | 216,331 / 4,790 | 46.41× | 51 / 0.000 |
| Manifold | 3 | 4,772 | 6 | 188 / 7.317 | 25 / 34.625 (34.286) | 0 / 0.000 | 99.5% / 98.0% | 219,571 / 11,320 | 46.85× | 44 / 0.000 |

Fallback is the union of default regional visits, scheduled wall offers outside those visits, wall-only rounds, the final wall finisher and whole-level default replans. Traced proofs per final cut combine the pre-post tracker and fallback proof calls, including discarded attempts, over the retained schedule. Post approach CPU is inclusive and can contain a link chooser call. The source-chord table attaches post work to the next tagged pass when the source mapping is available. It retains unmapped work in the level totals. A wall finish batch can commit several tags, so it is reported as an explicit batch. Times are from the actual attempts, including discarded and no-cut attempts.

| Sample / level | Most active owned code inside regional and wall fallback, exclusive CPU s |
|---|---|
| Bracket L0 | `wedge::recover_wall` 1.063, `wedge::measure` 0.220, `wavefront wall arrival` 0.042, `wedge::scheduled_wall` 0.003 |
| Bracket L1 | `wedge::recover_wall` 0.354, `wedge::measure` 0.237, `wavefront wall arrival` 0.062, `wedge::scheduled_wall` 0.000 |
| Bracket L2 | `wedge::recover_wall` 1.162, `wedge::measure` 0.530, `wavefront wall arrival` 0.131, `wedge::scheduled_wall` 0.094, `closed::next` 0.000 |
| Bracket L3 | `wedge::scheduled_wall` 0.053, `wavefront wall arrival` 0.007, `wedge::recover_wall` 0.003, `wedge::measure` 0.000 |
| Bracket L4 | `wedge::scheduled_wall` 0.054, `wavefront wall arrival` 0.008, `wedge::recover_wall` 0.003, `wedge::measure` 0.000 |
| Bracket L5 | `wedge::scheduled_wall` 0.042, `wavefront wall arrival` 0.001, `wedge::recover_wall` 0.000, `wedge::measure` 0.000 |
| Bracket L6 | `wavefront wall arrival` 0.001, `wedge::scheduled_wall` 0.000 |
| Mold L11 | `wedge::recover_wall` 0.581, `wedge::scheduled_wall` 0.531, `closed::next` 0.136, `closed::prepare_spans` 0.013, `wavefront wall arrival` 0.004, `wavefront arrival` 0.000, `wedge::measure` 0.000 |
| Manifold L2 | `wedge::measure` 25.030, `closed::next` 2.606, `closed::prepare_spans` 2.275, `closed::finish_walls` 0.921, `wavefront wall arrival` 0.693, `wedge::certify` 0.675, `wedge::recover_wall` 0.235, `wavefront arrival` 0.029, `wedge::scheduled_wall` 0.018 |
| Manifold L3 | `wedge::measure` 30.168, `closed::next` 2.585, `closed::prepare_spans` 2.296, `closed::finish_walls` 1.129, `wavefront wall arrival` 1.034, `wedge::certify` 0.793, `wedge::recover_wall` 0.102, `wavefront arrival` 0.032, `wedge::scheduled_wall` 0.024 |

### Worst attempts and passes

Ranked by planning CPU in each requested scope. Source intervals and tag counts distinguish a pass from a failed attempt or a wall-finish batch. Attached link CPU uses the posting source mapping and is shown separately.

| Scope | Level / visit | Method | Source chords | Tags | Planning s | Bracket s | March s | Proofs / emitted / repeats | Arrival s | Link calls / s |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| Bracket | L3 / 10 | wall offer | 858–970 | 1 | 1.057 | 0.000 | 0.000 | 39,702 / 109 / 0 | 0.006 | 1 / 0.004 |
| Bracket | L4 / 10 | wall offer | 858–972 | 1 | 1.055 | 0.000 | 0.000 | 39,569 / 111 / 0 | 0.006 | 1 / 0.005 |
| Bracket | L2 / 29 | wall only | 4894–5411 | 1 | 0.549 | 0.000 | 0.000 | 6,794 / 515 / 35 | 0.000 | 1 / 0.001 |
| Mold | L11 / 228 | wall only | 25372–25372 | 0 | 0.585 | 0.000 | 0.000 | 1,400 / 0 / 11 | 0.000 | 0 / 0.000 |
| Mold | L11 / 76 | wavefront region | 8086–8773 | 1 | 0.376 | 0.000 | 0.000 | 2,605 / 684 / 7 | 0.000 | 1 / 0.007 |
| Mold | L11 / 77 | wavefront region | 8773–9489 | 1 | 0.370 | 0.000 | 0.000 | 2,654 / 713 / 7 | 0.000 | 1 / 0.008 |
| Manifold | L2 / 225 | wall finisher | 5518–6551 | 75 | 28.212 | 0.000 | 0.000 | 119,704 / 777 / 2,189 | 0.690 | 26 / 0.232 |
| Manifold | L2 / 224 | wall only | 5518–5518 | 0 | 0.151 | 0.000 | 0.000 | 12,434 / 0 / 1,206 | 0.000 | 0 / 0.000 |
| Manifold | L2 / 44 | wavefront region | 2363–2388 | 1 | 0.103 | 0.000 | 0.000 | 732 / 22 / 0 | 0.000 | 0 / 0.000 |
| Manifold | L3 / 231 | wall finisher | 5938–7011 | 81 | 34.286 | 0.000 | 0.000 | 143,342 / 803 / 10,673 | 1.026 | 20 / 0.212 |
| Manifold | L3 / 44 | wavefront region | 2771–2796 | 1 | 0.104 | 0.000 | 0.000 | 732 / 22 / 0 | 0.000 | 0 / 0.000 |
| Manifold | L3 / 47 | wavefront region | 2845–2867 | 1 | 0.091 | 0.000 | 0.000 | 581 / 19 / 0 | 0.000 | 0 / 0.000 |

[All attempts and passes with source mappings](/private/tmp/s5-run47/per-pass.csv) · [Level totals and unmapped posting work](/private/tmp/s5-run47/per-level.json) · [Whole-schedule split data](/private/tmp/s5-run47/whole-split.json)

## 3. Expected work per stage

The expected column describes a healthy step-by-step path. The measured column counts all requested tracker scopes, including Bracket's seven levels.

| Stage | Expected | Measured |
|---|---|---|
| Level bracketing | One bracket per attempted tracker pass. Six bisections plus initial and lookahead probes when needed. | 0.92× brackets/visit, 6.34× probes/bracket. |
| Marching | About one advance per emitted chord, plus non-cutting crossings and terminal attempts. | 1.09× march steps/emitted cut, 1.43× ordinary chord offers/emitted cut. |
| Certification | About one forward certificate per kept cut. | 1.66× proofs/emitted cut, 1.69× per preserved tracker source cut, 1,143 same-chord/stock/limit repeats. |
| Arrival and approach | One start search per pass needing a new start. | 1.10× searches/emitting tracker visit, 15.25× access calls per search across tracker visits. |
| Link choice | About one chooser call per source transfer, plus failures and retries. | 1.05× calls/distinct source station per posting attempt, 1.07× calls/final posted pass tag, 242 choice replacements in the final posted schedules. |
| Fallback | Exceptional handoffs, with zero as the steady-state target. | 14 regional switches and 2 terminal wall-finisher notices. Regional and wall offers took 100.492 s, 95.9% of measured core planning. |

### Highest CPU targets in the detailed scopes

Fallback internals ranked by exclusive CPU among measured call sites.

- 56.185 s · `wedge::measure` across 85,598 calls
- 8.657 s · `wavefront certificate` across 1,052,034 calls
- 5.326 s · `closed::next` across 548 calls
- 4.585 s · `closed::prepare_spans` across 1,337 calls
- 3.504 s · `wedge::recover_wall` across 1,728 calls
- 2.050 s · `closed::finish_walls` across 2 calls
- 1.468 s · `wedge::certify` across 98,721 calls
- 0.820 s · `wedge::scheduled_wall` across 166 calls

Stage totals for comparison.

- 100.492 s · Regional and wall fallback including whole-level default replans
- 2.351 s · Post link choice
- 0.914 s · Tracker-side chord proofs
- 0.368 s · Tracker march and geometric offers
- 0.321 s · Tracker bracketing
- 0.236 s · Tracker-side arrival/approach
- 0.011 s · Other post approach recovery, exclusive of nested work

Use the exclusive phase split for additive command totals. The wall columns distinguish speculative offers and fallback branches from the terminal finisher portion.

## Readback

All 18 targeted non-timing hashes match. The eight wavefront comparisons cover four levels against both the first timing pass and the Run 46 whole-schedule artifacts. The ten detailed tracker comparisons match the same levels from the whole tracker run. [Hashes](/private/tmp/s5-run47/path-checks.json)
