# Geometry-driven feed proposals on unfamiliar surfaces

11 December 2026 · #413 · Base 53eb3fb9 · [Per-job results](2026-12-11-geometry-search.csv)

All three diagonal wins occurred with the 3 mm ball at 5 µm. No tested geometry rule consistently beat the axial baseline across all jobs. Keeping both diagonals helped on tilted planes and lost useful starts elsewhere.

| Policy | Qualified / 32 | Exact / 32 | Diagonal wins found / 3 | Mean penalty | Worst penalty | Plans / checks | Median ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| Previous axial | 32 | 25 | 0 | 0.65% | 9.78% | 156 / 46 | 371 |
| Slope | 32 | 24 | 1 | 0.95% | 9.78% | 156 / 52 | 416 |
| Both diagonals when indicated | 31 | 21 | 3 | 0.67% | 7.26% | 158 / 56 | 452 |
| Six nominal starts | 32 | 27 | 3 | 0.14% | 4.27% | 228 / 53 | 622 |
| Exhaustive | 32 | 32 | 3 | 0% | 0% | 432 / 432 | 3254 |

Counts of plans and checks include all 36 jobs. All 12 paths failed the sampled screen on each of four crown jobs. The two-diagonal rule also returned no winner on the 3 mm, 5 µm trough despite a qualifying Y path. Its penalty numbers omit that miss.

| Part | Winning pass | Axial selection (s) | Slope selection (s) | Both diagonals (s) | Exhaustive (s) |
|---|---|---:|---:|---:|---:|
| Bank | −45° | 127.88 | 123.16 | 120.95 | 120.95 |
| Bevel | +45° | 133.79 | 132.27 | 132.27 | 132.27 |
| Incline | +45° | 132.51 | 132.51 | 120.70 | 120.70 |

Across the 12 jobs held out for both geometry rules, both-diagonal proposals found both diagonal winners. They matched the exact frame and spacing on 7/12, as did slope, versus 8/12 for axial. Mean cycle penalties were 1.22%, 2.01% and 0.91%, respectively. For example, the 6 mm bevel at 10 µm wanted X from the right, which both geometry rules dropped. Exact match counts also penalize near ties.

The six-start policy is a **post hoc comparison on these same nine parts**. Plan all six nominal frames in parallel and rank by feed time. Check the top two as needed, keeping an axial alternative if a diagonal leads. If neither passes, retry the retained pair with reserve spacing. This uses at most eight plans and four checks. Only the 6 mm skew at 5 µm lost more than 0.3%. Verify this result on fresh trim shapes before adopting a default. The results favor pruning expensive replays first and retaining more starts through planning.

## What was fixed before the runs

Commit b7c59408 froze the first rule and six new 10 × 10 mm STEP tops before running them. The trough, crown, ramp, bank, skew and channel vary the curvature, slope and direction of a quadratic or linear profile. The previous saddle result informed the budget. The new rule receives neither the name nor the analytic coefficients for scoring. The harness samples 81 normals by vertical projection. For a unit feed direction t it sums the squared directional slopes, using the gradient (−nx/nz, −ny/nz). A low score favors nearly level motion.

The slope policy keeps X and Y. When one diagonal is flatter than both, it also proposes that diagonal and a second start on the flatter axial direction. Otherwise it tries both starts on each axis. Each proposal uses the existing adaptive spacing, planner and estimate of time at programmed feed. First verify the lowest estimated time. If that fails the finish screen, try the geometric leader or the runner-up when those leaders agree. Retry those two frames with the 12% spacing reserve only as needed. This costs at most six plans and four checks. The [earlier axial policy](2026-12-11-direction-search.md) can spend six plans and three checks. The controls isolate the total policy effect, including the different retry rules.

The bank exposed an important counterexample. With a 3 mm ball and a 5 µm target the flatter +45° pass took 123.16 s. The −45° pass took 120.95 s. Commit 73699db5 then added a second policy that trades the extra axial start for the opposite diagonal whenever a diagonal leads on slope. The first six parts are exploratory for this second policy. Only bevel, incline and flute were held out for both. All nine share a square trim, so these are related synthetic tests, with no claim about industrial parts.

## Measurement

Each surface runs with the two ball diameters (3 and 6 mm) and two requested heights (5 and 10 µm). Every comparison uses the PM728VT profile and [same measured finish screen](2026-12-11-saddle-direction.md). Exhaustive means the fastest qualifying release among six direction/start combinations at two spacing settings. It is a discrete reference. Angle optimization over arbitrary directions could find a better path. Equal winners require both the same frame and the same spacing setting. Penalty is the percentage increase in simulated cycle time over that reference, averaged equally across jobs with a winner for both policies.

The crown deserves its own outcome category. Some axial traces measured peaks below target but less than half the classified length contributed to the statistic. For instance the first 3 mm, 5 µm X trial measured 4.87 µm over about 47% of classified length. A rejection on this screen cannot establish physical machining failure. Neither a passing sample nor agreement with exhaustive search establishes whole-surface compliance.

## Reproduce

```sh
for mode in geometry-axial geometry geometry-diverse geometry-six geometry-all
do
  nix develop -c cargo run --profile quick -p chipwise --example saddle -- --"$mode" > "$mode.jsonl"
done
python3 crates/chipwise/examples/saddle/compare_geometry.py > results.csv
```

Each command writes a record per job including unsuccessful trials. A null winner means the search did not find a qualifying candidate. In the CSV, a plus suffix denotes reserve spacing, Rising means +45° and Falling means −45°. The five policies ran separately on the development Mac. Single elapsed times in milliseconds are indicative and include geometry selection where applicable. Simulated machine time is in seconds. The generator in `cam/fixtures/coupons/make_inflection.py` writes exact Bernstein control nets. Tests project back to the faces and compare heights and normal Z components against independent formulas.

## Prior art

[PowerMill's raster documentation](https://help.autodesk.com/cloudhelp/2022/ENU/PWRM-ReferenceHelp/files/GUID-990B2F20-9119-4042-BBDE-F4EBF1B0C298.htm) describes automatic per-area angle selection. It does not disclose its scoring algorithm. [Preferred feed direction field](https://www.sciencedirect.com/science/article/pii/S0010448515000652) studies local direction fields for sculptured surfaces. [Vavruska et al.](https://doi.org/10.1007/s00170-025-16038-0) search for efficient cutting angles and orientations in 3+2 milling with a scallop target and a subsequent stepover adjustment. These establish precedent for the broader idea. The engineering question here is how often inexpensive STEP proposals, planned-feed ranking and a limited number of verified posts recover a larger search's result. This experiment makes no novelty claim.
