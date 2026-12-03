# S5 run 22L8

**DROP.** Rate reached 28 removing passes below three tool diameters on Mold L11 against a limit of 183. Reachable coverage was 87.867%, below the 89.9% floor. Step 3 triggered the stop rule. `f0d23fd6` restored the width selector for `auto`. The posting repair and cleared-side turn stay enabled in the tracker.

## Join kept in the tracker

The posting repair tries a direct floor link and then routes through floor points from the original transfer. It prices each route against the lifted transfer using exact-stop seconds and checks it against the actual emitted prefix. A boundary-touching route needs the true-radius section proof and a scheduled-stock retrace or swept-strip proof. The tracker can also turn toward the cleared side before restarting, using the four-diameter bridge cap and the existing restart certificates. Same-family tags can join across the accepted floor connection. These changes are active with the tracker by default. The experiment leaves out the L7 changes that reordered Wall starts and bite offers. [22L7 experiment](../run22L7/join-experiment.patch)

The posted Bracket cut edges matched the L7 baseline in order at all seven levels. Reachable coverage and slivers also matched. The join reduced the L0–L2 removing shorts from 22/35/25 to 11/17/11. L3–L6 measured 2/2/2/4. All seven production receipts accounted for every source cut and passed the strict gate. [Bracket join receipt](step0-posting-turn.csv) · [L7 baseline](../run22L7/sample-gates.csv)

Posting alone preserved Mold L11's 8,319 cut edges, 90.372% reachable coverage and 59 slivers. It reduced scheduled lifts from 403 to 167, retaining 236 of the 259 lift savings measured in the full L7 experiment. Removing shorts fell from 367 to 345 and exact-stop non-cutting fell from 205.139 s to 145.557 s. The L11 production receipt passed the strict gate. The full L7 experiment reached 144 lifts alongside 89.309% coverage. The measured posting change separates most of that lift reduction from the change to the cutting plan. [Posting-only Mold receipt](step0-posting-only.csv) · [Full L7 experiment](../run22L7/report.md)

With the turn enabled, Mold L11 measured 169 lifts, 338 removing shorts and 90.721% coverage. The strict receipt decoded all 8,391 source cuts. Sliver count rose from 59 to 81 and sliver area fell from 59.282 to 58.755 mm². The turn changed the Mold L11 cutting plan, while the posting-only experiment isolated the lift savings on the original cuts. [Kept join receipts](step0-posting-turn.csv)

## Rate candidate

For each tracked component visit with a cleared bank, the selector brackets each available field against cheap angular load samples. The lookahead can take the remaining band, divide it evenly, or veto an offer when it sees a narrow remainder and neither correction fits. The competing previews use sampled access and follow one connected lane in the intrinsic chart. Their section engagement estimates radial advance. The scheduled engagement estimate penalizes chords expected to need lowering. Each preview divides the integrated width × distance estimate by its exact-stop cutting and access time. The access estimate includes the run-in and the floor link or retract, rapid and plunge. Wall wins a positive tie. A visit with neither offer priced goes to the existing bite path when a Poisson field is available.

A preview reads the current stock without stamping it. The selected level goes through the original certified start, march and departure. Angular-probe counts include bracketing and preview load probes. The denominator is the tracker's emitted cut chords. Exact-wall offers and bites bypass the selector. `sampled_area` uses the intrinsic chart's square units.

| Rate level | Wall / Poisson / no priced offer | Cheap load probes per emitted tracker chord |
| --- | ---: | ---: |
| Bracket L0 | 19 / 3 / 5 | 9.385 |
| Bracket L1 | 18 / 2 / 2 | 8.839 |
| Bracket L2 | 29 / 6 / 2 | 7.746 |
| Bracket L3 | 5 / 1 / 0 | 7.697 |
| Bracket L4 | 5 / 1 / 0 | 7.712 |
| Bracket L5 | 3 / 4 / 2 | 4.910 |
| Bracket L6 | 1 / 1 / 0 | 4.446 |
| Mold L11 | 44 / 48 / 14 | 3.422 |

A priced choice can still hand off to bites after a certified refusal. The decision ledger carries the component seed, active site count, both scores and the execution outcome for each visit. [Production decisions](sample-family-decisions.csv) · [Coupon decisions](coupon-rate-decisions.csv)

## Held-out trace

Coupon `f` is the two-boss fixture. The trace includes its base, mirror and wall-plus. Mirror was the larger historical coverage failure and wall-plus was the larger pass-count failure. The wedge and funnel pairs use their base and the historical worst variant. Pass totals are posted tags. The ledger reports removing tags separately, together with leftover counts and area by cause. The independent raster intersection measures how much of Rate's residue both pure arms also leave. It also identifies cells cleared by either pure arm, which can distinguish a selector loss from residue shared by both families. [Per-arm trace](held-out-trace.csv) · [Leftover causes](held-out-causes.csv) · [Per-region choices](held-out-decisions.csv) · [Residual overlap](held-out-residue-overlap.csv)

On the 30° wedge wall-minus, the Wall preview found no removal and Rate tried Poisson, whose certified execution removed nothing. Wall alone reached 34.681% coverage. The two pure arms also shared 414.193 mm² of the Rate residue, while Wall alone cleared another 219.920 mm². The 60° wedge base had 591.530 mm² of Rate residue Wall could clear and just 64.731 mm² shared by all arms. These losses have both a choice component and residue shared by both pure layouts. On two-boss wall-plus, Rate covered 84.290% against Wall's 77.272%, and its 226 tags exceeded Wall's 184. Wall still cleared 178.119 mm² that Rate missed at different positions around the bosses. [30° wedge](wedge-30-wall-minus-comparison.png) · [Two-boss wall-plus](two-boss-wall-plus-comparison.png)

The joined Wall run for `p/dump` reached its 660 s deadline. The trace uses the archived 22L6 isolated Wall plan for this pair. It reached 93.183% coverage with four slivers and 702 tags. Current Poisson reached 80.266% with nine slivers and 58 tags. Current Rate reached 88.750% with five slivers and 229 tags. Rate recorded 141 productive Wall and 29 productive Poisson marches. The three paths shared 258.750 mm² of Rate residue, and the archived Wall path cleared 168.240 mm² that Rate left. The archived Wall plan supplies its final gaps and reachable residue. It has no three-repeat timing or skipped-stretch cause labels. [Held-out arm provenance](held-out-trace.csv)

## Production acceptance

Mold L11 accounted for all 8,207 source cuts in decoded NC. The strict receipt recorded zero engaged links, wrong-way cutting, rapid collisions, entry violations, omitted cuts and omitted entries. The complete fixture still returned 101 for the established missing floor and tail assertions. The independent L11 replay found 579.727 mm² of reachable residue and 107 final slivers. It measured 61 scheduled lifts, 39.460% light cutting, 391.049/66.934 s exact-stop cut/non-cut and 119.015/66.510 s blended cut/non-cut. The minimum plan time was 30.400 s. [Production matrix](production-matrix.csv)

Rate failed the Bracket stock gate on L0–L2. L0 added two slivers and L2 added three despite higher reachable coverage. L1 fell from 99.721% to 99.478% and wall length over tolerance rose from 0.187 to 0.481 mm. L3–L6 retained 100% reachable coverage and zero final slivers. Bracket camcheck exited 0, and all seven strict source-to-NC receipts passed. The two samples accounted for all 25,750 candidate source cuts, including 175 certified removal-free fed aliases. [Production matrix and 22L6 references](production-matrix.csv)

Mold's major remaining gap is a bite handoff. The planner's largest gap record, 523.775 mm², says the stepper found no reachable station with a certified removing step. A further 55.934 mm² had no adjoining cleared face. The former component's final 77 active sites retired after 55 visits. These are planner gap attributions. The chronological evaluator supplies the independent stock area for acceptance. The L3 wobble and L6 transfer investigation stop with this gate.

## Coupon matrix

All 168 Rate cases have three deterministic isolated-section plans. With the fixed 22L6 pure-arm references and the original gate, Rate passed 111 and failed 57, compared with Auto's 115 passes and 53 failures. Rate exceeded the allowed coverage deficit on 43 cases, added slivers on nine and exceeded the pass allowance on 12. The categories overlap. The run also measured 139 current Wall and 142 current Poisson rows. The 139 collected current three-arm comparisons yielded 90 passes and 49 failures. The `p/dump` Wall archive substitution appears in the held-out trace and the fixed-reference comparison. Collection of the remaining supplementary pure controls stopped at the Mold gate. [Coupon metrics](coupon-matrix.csv) · [Fixed 22L6 reference](coupon-gates-22l6-reference.csv) · [Collected three-arm comparisons](coupon-gates.csv)

In the separate synthetic posted-model audit, Rate passed 136 of 168 strict NC coverage checks. Thirty-one plans emitted zero source cuts. Native lowering refused one short travel line on `p/mirror`. Scheduling mapped all 182,965 source cuts and reported zero cut or entry omissions. The passing cases decoded all 176,348 of their sources, including 1,051 certified removal-free fed aliases. The largest decoded endpoint error was 0.0000707 mm. [Posted coupon audit](coupon-posted.csv)

## Reproduce

Use `nix develop ~/src/github.com/gardnervickers/chipwise -c` with `CARGO_BUILD_JOBS=8`, `RUST_TEST_THREADS=8` and `RAYON_NUM_THREADS=4`. Build `cam/spikes/s5-front/Cargo.toml` with `cargo build --release --offline -j 8`. Use `0725bef1` with `S5_LEVEL_TRACK=1`, `S5_LEVEL_FAMILY=auto` and `S5_LEVEL_BRIDGES=1` for the join comparison. The posting-only build removes the tracker-turn hunk from that source. Use `d60136bf` with `S5_LEVEL_FAMILY=rate` for the candidate. `auto` was an alias for `rate` in that candidate. The pure comparison binaries use the join source with `poisson` and `wall`.

The sample harness uses the chronological Bracket L0–L6 and Mold L0–L11 prefixes, per-sample `posted-model.json`, and the production `s5_after_camcheck` test. It compares the decoded sources and fed aliases with strict coverage and replays the posted section with `S5_SLIVER_GATES=1`. The full Mold fixture receives empty tail paths so the production receipt can be checked at L11. Sample and isolated coupon plan times are minima of three repeats. Each process used four Rayon threads while independent cases ran concurrently. [Sample harness](measure_samples.py) · [Coupon harness](coupon_matrix.py) · [Independent removal trace](../run22L7/pass-trace.patch) · [Production coverage procedure](../run22M/report.md)

Focused release checks passed 44 planner tests and 28 evaluator tests, with one existing ignore in each filter. The full suite was skipped per the brief.
