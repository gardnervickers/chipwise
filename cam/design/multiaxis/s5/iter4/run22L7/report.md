# S5 run 22L7

**DROP.** Bracket L0 met the gate with 22 → 11 removing short passes and identical reachable coverage. Mold L11 went from 367 to 335 against a limit of 183. Its reachable coverage fell from 90.372% to 89.309%, with 50.792 mm² of additional residue. The experiment was removed from the planner. The stop rule ended the run at Step 1, before the L3 heading fix, held-out analysis and L6 span investigation. [Experiment patch](join-experiment.patch)

## What the baseline cuts did

The base was `9ed16433` on `s5-front`. `b8c10447` is an ancestor through merge `99c4bea1`. The traced baseline reproduced 22M's posted paths, pass tags, lead tags and gaps exactly. The gate counts a pass when the independent chronological section replay removes at least one new stock cell and the pass's cutting length is positive and below three tool diameters. Both cutters are 12 mm across. A certified fed connection contributes no cutting length. The ledgers also include the short tagged groups with zero removal, with the new-cell count recorded on every row. [Bracket L0 ledger](bracket-l0-short-baseline.csv) · [Mold L11 ledger](mold-l11-short-baseline.csv)

| Baseline case | Tagged groups | Removing groups | Removing < 3D | Zero-removal groups < 3D | Removing < 3D split from their source pass during posting |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket L0 | 46 | 45 | 22 | 1 | 0 |
| Mold L11 | 517 | 399 | 367 | 118 | 96 |

On Bracket L0, the tracker started six clear-bank wall arcs and four tangent approaches counted as short removing passes. Seven ended on the cleared bank, two reached the march budget, and one had no forward chord in its band. The terminal exact-wall schedule started the remaining 12 removing shorts. Eleven ended at wall dead ends and one ran out into clearance. Among the short wall tags near the slot mouth, transitions 37→38, 39→40→41 and 42→43 share an endpoint at cutting depth, with heading changes of 17–28°. The 35→36 transition also shares an endpoint and reverses direction. Five subsequent re-entries lifted and went back 2.8–3.6 mm to get to the start of the next arc. These are posted tag ordinals in the ledger.

Mold L11 had 295 tracked removing short groups. Their source starts were 144 clear-bank wall arcs, 94 extended exterior tangents and 57 exterior or clear-bank tangents. Seventy more groups came from bites, including 64 whose station was selected from a recorded leftover. Two came from exact-wall offers. Posting subdivided 96 removing short groups within their original planned passes. The remaining 271 match the source pass's start and end. [Per-pass source and posted trace](mold-l11-short-baseline.csv)

| Mold L11 source end | Removing short groups |
| --- | ---: |
| Tracker reaches cleared bank | 196 |
| Tracker has no forward chord in the band | 55 |
| Tracker sees left-side load in scheduled stock | 36 |
| Tracker reaches open stock edge | 6 |
| Tracker reaches march budget | 2 |
| Bite finds no sampled removal | 56 |
| Bite fails centre-domain or protected clearance | 11 |
| Bite fails to bracket a climb chord | 2 |
| Bite exceeds scheduled load allowance | 1 |
| Exact-wall run-out into clearance | 2 |

## Join experiment

At a Wall arc start, the experiment preferred a reachable on-floor offer and tried a priced bridge before fresh exterior access. At a tracker end it tried a short turn toward the cleared side when the straight bridge failed. Any restart still had to pass the original per-chord geometry, climb and load certificates. Bites considered already reachable stations before exterior access. Posting tried the direct route or certified vertices from the planner's existing transfer before departure, using the scheduled stock and the intrinsic section replay. A boundary-touching fed route required both a true-radius section proof and a prior cut retrace or swept-strip proof in scheduled stock. Routes used the existing four-diameter cap and exact-stop pricing. Across source tags, only accepted on-floor connections between cuts of the same family were allowed to extend the previous tag.

The posting-only experiment reduced Bracket L0's tagged groups from 46 to 35 at the same coverage. It had no effect on Mold L11 because the first version skipped bridge preservation on levels containing a reordered batch. Running the proofs against the actual emitted prefix and mapping by the original source IDs enabled the experiment on Mold. That cut Mold's scheduled lifts from 403 to 144, but removing short groups fell by only 32, or 8.7%. Mending posted transfers left most of the short cutting intervals in the plan. The baseline trace shows both genuine short tracker arcs and independent bite handoffs. The changed planner's lower coverage is a separate failure of the acceptance gate.

| Case | Removing passes < 3D | Reachable coverage % | Slivers | Cleanup passes | Wall over tolerance mm |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket L0 | 22 → 11 | 99.478 → 99.478 | 0 → 0 | 0 → 0 | 0.481 → 0.481 |
| Bracket L1 | 35 → 17 | 99.721 → 99.721 | 5 → 5 | 6 → 3 | 0.187 → 0.187 |
| Bracket L2 | 25 → 11 | 99.169 → 99.169 | 2 → 2 | 2 → 1 | 0.374 → 0.374 |
| Bracket L3 | 2 → 2 | 100 → 100 | 0 → 0 | 0 → 0 | 0 → 0 |
| Bracket L4 | 2 → 2 | 100 → 100 | 0 → 0 | 0 → 0 | 0 → 0 |
| Bracket L5 | 3 → 2 | 100 → 100 | 0 → 0 | 0 → 0 | 0 → 0 |
| Bracket L6 | 4 → 4 | 100 → 100 | 0 → 0 | 0 → 0 | 0 → 0 |
| Mold L11 | 367 → 335 | 90.372 → 89.309 | 59 → 65 | 1 → 2 | 145.444 → 163.295 |

Both plans passed the strict posted-coverage gate at all eight measured levels. The join experiment accounted for 26,587 source cutting chords, including 197 whose exact endpoints were verified in decoded NC as removal-free fed replays. Engaged links, wrong direction, rapid collisions, entry violations, omitted cuts and omitted entries all measured zero. This gate verifies that the post emitted the planned cuts. The coverage drop on Mold comes from the changed cut plan. [Per-level gates and timings](sample-gates.csv)

| Gate case | Posted exact-stop cut / non-cut s | Replay blended cut / non-cut s | Min. plan s |
| --- | ---: | ---: | ---: |
| Bracket L0 | 57.395 / 34.499 → 57.395 / 27.881 | 42.526 / 27.604 → 42.525 / 23.580 | 5.376 → 5.471 |
| Mold L11 | 326.071 / 205.139 → 309.517 / 134.777 | 106.895 / 185.626 → 99.232 / 135.956 | 23.181 → 22.842 |

## Reproduction

Use the chronological Bracket L0–L6 and Mold L0–L11 inputs with each sample's `posted-model.json`. Enable `S5_LEVEL_TRACK=1`, `S5_LEVEL_FAMILY=auto`, `S5_LEVEL_BRIDGES=1` and `S5_TRACE_CUT_COVERAGE=1`. Use `nix develop ~/src/github.com/gardnervickers/chipwise -c` with `CARGO_BUILD_JOBS=8`, `RUST_TEST_THREADS=8` and `RAYON_NUM_THREADS=4`. Build the spike with `cargo build --release --offline -j 8 --manifest-path cam/spikes/s5-front/Cargo.toml`. Run the baseline and the join patch from separate source copies. The reported plan timings are minima of three with deterministic paths, pass tags, leads and gaps across the candidate repeats.

Apply the trace patch to a disposable copy of the 22M source. Its planner hooks emit `TRACE_PASS` rows. Its evaluator hook emits `TRACE_REMOVAL` rows and can replay either binary's output. Plan with `s5 plan <input> <plan> --fronts wavefront`, run the 22M production `s5_after_camcheck` test and replay with `S5_SLIVER_GATES=1 s5 compare <scoped-input> <scoped-plans>`. Scope Mold's evaluator to L11 after planning and posting the full prefix. Pass the dump, posted plan, metrics and logs to `pass_ledger.py`. The whole-fixture Mold test retains 22M's pre-existing missing floor and tail assertions, so the comparison uses the production L11 receipt. The candidate's focused planner tests passed 44 tests with one existing ignore. [Trace patch](pass-trace.patch) · [Ledger script](pass_ledger.py) · [22M posted coverage procedure](../run22M/report.md)
