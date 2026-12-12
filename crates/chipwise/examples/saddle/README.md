# A short loop for finishing experiments

Start with a question about selection. How often is a third check worth doing before tightening the spacing? Edit [budgets.json](budgets.json) to compare rules without rebuilding. From the repository root run

```sh
d=crates/chipwise/examples/saddle
nix develop -c cargo run --profile quick -p chipwise --example saddle -- --study "$d/budgets.json" > study.json
```

The summary goes to stderr. The JSON report includes the configuration, recording hash, per-job choices and ordered checks. In recorded mode, counts describe the CAM work the rule would request. No toolpaths are planned or posted. The selector only sees estimated time until it spends a check. It can return no winner. The exhaustive reference is computed separately from all twelve outcomes.

## Inspect a single posted program

Use `--probe x`, `--probe y`, `--probe uniform` or `--probe scallop` for the
[stage comparison](../../../../docs/research/2026-12-11-saddle-stages.md).
These cases plan, verify and post one simulated job each. The JSON includes
the signed mesh and swept-ball errors at both grid extrema, run counts,
below-peak feed time by role and perpendicular crest measurements on axial
rasters. Probe measurements have no effect on the selection rules.

Use `--probe y6 0.005` for a 6 mm ball and a 5 µm nominal face mesh limit.
The optional second argument is in mm. It may only tighten STEP tessellation.
Both `x6` and `y6` use the corresponding adaptive raster. Choose a machine
with `--machine ID`, set vise grip in mm with `--grip N`, or specify one
fixed angle in degrees with `--index-a N`. Use `--swing` for a continuous
3° to 5° tilt in the part XZ plane instead of indexing. Inclined probes
reject sampled poses where the ball equator could enter the blank.
`--tolerance N` sets the job's finish tolerance in mm, which every planning
stage shares; the default is 0.1.

The [mesh and rotary study](../../../../docs/research/2026-12-11-saddle-refinement.md)
runs [refine.py](refine.py) on Linux. Each JSON line includes a subprocess
status and either an error or a measurement. The seven camcheck gates in
`measurement.probe.gates` apply the original finish screen to the finest
replay. A released simulation can fail the experiment. The probe records
the pre-link passes and the linked move responsible at each sampled
extremum. It refuses ambiguous observations from multiple successful
finishing chain calls in one operation.

## Rough and finish the lobe

`--lobe` roughs and finishes the eccentric lobe coupon in one job, then
posts, replays and measures it against the analytic lobe. Give the indexes
yourself with `--angles 0,90,180,270`; each index roughs what it sees and
scallop-finishes the slopes nearest its tool axis plus 5°. `--continuous`
uses a rotary rough and a full-turn rotary finish instead. The other
options are `--machine`, `--tool bm3|bm6`, `--mesh`, `--tolerance` and the
replay `--spacing` in mm. Each rung's `pass` is the saddle studies' strict
screen: no sampled penetration, excess within 10 µm and no area over 50 µm.
`screens.exploratory` reports a secondary screen that allows 10 µm of
penetration. Each process asks for 10, 5 and 2.5 µm cusps in turn and stops
at the first program that meets the screen named in `ladder_stop`, the
exploratory one. The reference sweeps every decoded cutter
pose with [camcheck's envelope](../../../chipwise-camcheck/src/envelope.rs)
and reads the first contact along rays from the lobe axis.
[lobe.py](lobe.py) runs the [lobe study](../../../../docs/research/2026-12-12-saddle-lobe.md)
on Linux.

## Run your own comparison

This study tests two different budgets on three coupons. The second rule allows an extra nominal check only if the first two failed.

```sh
cat > /tmp/directions.json <<'JSON'
{
  "parts": ["bank", "skew", "trough"],
  "rules": {
    "baseline": {"policy": "Six", "nominal": 2, "reserve": 2},
    "third-chance": {"policy": "Six", "nominal": 3, "reserve": 2}
  }
}
JSON
nix develop -c cargo run --profile quick -p chipwise --example saddle -- --study /tmp/directions.json > recorded.json
nix develop -c cargo run --profile quick -p chipwise --example saddle -- --live-study /tmp/directions.json > live.json
```

Live mode plans and verifies the selected candidates through the native engine. It checks the proposal, counts, checked frames, qualification, sampled peaks, times and winner against the recording. A discrepancy stops the comparison. Unchecked paths may still have changed. Rebuild the recording after a change to the candidate space, planner, tool catalog, post, machine, verification or measurement code. For a changed STEP file the stored digest must also match.

## Knobs

Omit `parts` to include all nine surfaces. Each runs with both ball diameters and both targets. Rule names are user-defined. Use one of these proposal policies.

| Policy | Nominal proposals |
|---|---|
| Axial | Four axial starts |
| Geometry | Use STEP slopes to swap in a diagonal when it leads |
| Diverse | Include both diagonals when one leads |
| Six | All six starts, with an axial backup when a diagonal leads |
| Custom | Supply an ordered `frames` array drawn from `X`, `Y`, `XFromRight`, `YFromLeft`, `Rising`, `Falling` |
| Exhaustive | All six at both spacings, requiring limits of 6 and 6 |

All nominal proposals are planned. `nominal` caps how many get verified. If no winner emerges, `reserve` retains up to that many frames for planning and checking at 88% of the requested spacing height. Zero disables the retry. Both rounds apply the original target to measurements. Normally a passing check ends the search. Set `best_of_round` to true to spend the full check budget in that round and keep the fastest passing candidate. Ties use proposal order. Exhaustive always checks both rounds.

The denominator for `eligible` is the set of jobs with a passing exhaustive candidate. `missed` counts eligible jobs without a selected path. `exact` includes both frame and spacing. Mean and maximum simulated cycle penalties include only jobs with a selected path and an exhaustive reference. Compare misses before penalties.

## Capture or extend

[recording.jsonl](recording.jsonl) contains 432 simulated outcomes for the [geometry study](../../../../docs/research/2026-12-11-geometry-search.md) on engine base c3b4ef3a. This recording assumes the PM728VT simulation and the original finish screen. The input geometry proposal and individual measurements are stored independently of the policies. The loader rejects missing cases, duplicate frames, unknown cases and stale STEP digests. Capture requires a complete matrix of successfully measured programs, including those missing the sampled finish target.

```sh
nix develop -c cargo run --profile quick -p chipwise --example saddle -- --capture > /tmp/candidates.jsonl
nix develop -c cargo run --profile quick -p chipwise --example saddle -- --study "$d/budgets.json" /tmp/candidates.jsonl > refreshed.json
```

For a new ranking function, change the ordering in [search.rs](search.rs). Both execution modes call the same selector. New measurement inputs require recapture. New surfaces need STEP geometry and an independent analytic reference in [geometry.rs](geometry.rs) and [comparison.rs](comparison.rs). This is an experimental client. Recorded results cannot authorize NC release.

## First experiment

The five existing rules reproduced the 180 selections and plan/check counts from the earlier study. Across 36 jobs, 32 had a qualifying candidate. The third-chance rule was also run live on every job.

| Six-start rule | Plans | Checks | Exact | Missed | Mean penalty | Worst penalty |
|---|---:|---:|---:|---:|---:|---:|
| First pass, two checks allowed | 228 | 53 | 27 | 0 | 0.143% | 4.270% |
| Best of two | 228 | 84 | 31 | 0 | 0.133% | 4.270% |
| Third chance | 226 | 58 | 28 | 0 | 0.010% | 0.298% |

The third check helped the skew case before it needed a denser retry. The extra policy was developed on these fixtures. Validate on new shapes before generalizing. Across 15 launches on the development Mac the compiled quick-profile binary took a median 17.5 ms to evaluate the seven recorded rules and emit JSON, excluding compilation and environment startup.
