# Comparing benchmark results

For a single saved job, the [toolpath quality report](../crates/chipwise/examples/cut_quality/README.md)
links travel, light cuts, contact and remaining material to their locations
in replay. Use it to inspect where time went. Events can overlap and may
be intentional, so their durations do not add up to potential savings.

## Posted toolpath quality

The full `scripts/check.sh` run compares a fresh set of saved jobs with the
[reviewed snapshot](../cam/acceptance/quality/baseline.json) in its CAM lane.
The [case list](../cam/acceptance/quality/cases.json) binds each name to a
STEP and saved job. The check uses a temporary output directory. The baseline
changes only through a reviewed file edit. Quality deltas are advisory.
Collection errors, mismatched inputs and incompatible report formats fail the
benchmark command. Each setup shows eligibility and which measurements could
be made. Setups with a broken stock chain, fallback motion or replay stock
contacts carry a reason and have no quality totals.

Indexed Bracket faces two sides of a sample and intentionally leaves the rest
of the stock for later operations. Its archived Workbench placement uses the
part center in XY with the side facing plane at model Y = 40 mm. The pocket
case clears and finishes one selected pocket floor. Read whole-setup excess in
the context of that intent.

Collect and compare from the project shell on the same workstation. From a Mac
pass the command to `python3 scripts/workstation.py --` and copy retained
artifacts out of the snapshot before its cleanup.

```sh
python scripts/quality_bench.py check
python scripts/quality_bench.py run --out /tmp/quality-candidate
python scripts/quality_bench.py compare cam/acceptance/quality/baseline.json \
  /tmp/quality-candidate/quality.json > /tmp/quality-scorecard.md
```

`run` requires a new directory and starts one process per case. The snapshot
records STEP and job digests, collector checkout, binary and Cargo lock digests,
profile, host and Rayon worker count. The default is the `ci` profile and two
workers. `--binary` uses an already built `cut_quality` example. Each setup
keeps its replay identity and timing model, stock pitch, tolerance, observation
coverage, operation measurements and witnesses. The Markdown scorecard reports
per-setup totals and names operations with changed evidence. Raw values retain full
precision and an unsupported measurement appears as `null` or is absent.

- **Coverage** comes from judged replay. Whole-setup excess and gouge use the
  native grid and replay tolerance. The final setup also reports excess next
  to selected Flat Finish and 2D Contour faces that resolve both allowances.
  This local measure adds the larger allowance and one grid pitch to the
  replay tolerance. It has no minimum region size. Face scopes can overlap.
  Stock outside the operation's intended target can contribute to whole-setup
  excess. A small voxel count or a zero depends on the grid and tolerance.
- **Air cuts** are lateral, fixed-axis linear Cut moves with zero attributed
  first removal and fully resolved probes that detect no contact. They have
  measured length and time even below the HTML report's display floor. The
  report keeps the fully sampled cut time beside all Cut time. Unsupported
  moves, partially resolved probe rows and exhausted budgets retain their
  coverage reasons. Sub-grid cuts can still resemble air.
- **Engagement** uses resolved contact probe angles on the same chronological
  replay. The mean weights by represented contact distance. Peak and mean
  are grouped separately for facing, clearing, explicit rest operations and
  finishing. Entries and fed links have separate move roles. The grouping
  follows operation intent. Cleanup inside a roughing operation contributes
  to that operation when there is no distinct pass role in the replay.
- **Continuity** uses one-sided tip tangents estimated at adjacent Cut block
  endpoints with the same tool and operation. A 60° turn is a sharp join and
  a 150° turn counts as a reversal. Geometric gaps and unmeasured tangents
  have separate counts. Continuous arcs can turn through large angles within
  their blocks without adding sharp joins. These are command-stream measures.
- **Cycle and cost** include setup-level decoded cycle time, explicitly
  non-cutting move time and fresh-process import, plan, verification, checked
  post and observation wall time. Each wall number is a single observation,
  sensitive to machine load and build profile. Use paired runs to measure
  speed changes.

For performance claims, run paired rounds with the existing benchmark runner.
Each command below uses the same collector and a separately built example.
The run directory includes the paired round in its name so raw evidence is
preserved. Adjust `--expected-rows` when using a different `--manifest`.

```sh
python scripts/bench_run.py \
  --base-cmd '["python", "scripts/quality_bench.py", "run", "--binary", "/tmp/base/cut_quality", "--out", "/tmp/quality-base-{round}", "--timing-csv"]' \
  --cand-cmd '["python", "scripts/quality_bench.py", "run", "--binary", "/tmp/candidate/cut_quality", "--out", "/tmp/quality-cand-{round}", "--timing-csv"]' \
  --rounds 4 --expected-rows 2 --key case --metric through=plan_s+verify_s+post_s \
  --require eligible=True --same programs --out /tmp/quality-pairs
```

An explicit `compare --allow-job-change` labels an experiment where the job
was edited against the same STEP. Use this to prove the report can see a lost
finish or a changed cut. The recurring comparison requires the same job bytes.
Before refreshing the baseline, inspect the complete candidate snapshot, the
operation deltas and any loss of measurement coverage.

The reviewed baseline was advanced manually to the verified facing candidate
`5dfc008f101e` (SHA-256 of the facing strategy source). On the same part-centered
G28 job it removed both redundant Bracket passes, taking sampled air travel from
291.60 mm to zero. Measured stock, per-operation removal, and eligibility matched
exactly. The pocket control also matched. The [historical Bracket study](research/stock-bounds/README.md)
describes the original two air passes.

## Comparing CSV results

`scripts/bench_compare.py` compares existing CSV results. It runs nothing and
has no dependencies beyond Python 3.

```
python3 scripts/bench_compare.py BASE.csv [CAND.csv] --key COLS --metric [NAME=]COL[+COL...] [options]
```

## Rules

- **Sides.** Two files give base and candidate. One file needs `--base PRED`
  and/or `--cand PRED` to pick each side's rows. `--where PRED` applies to both.
  A row picked by both sides is refused.
- **Identity.** `--key` names the case. Numeric keys compare by exact decimal
  value, so `0.5` matches `0.50` but `9007199254740993` never matches
  `9007199254740992`. With `--round COL`, pairs match on key plus round and
  each case reports the medians of each side and of the paired deltas, with
  `n`. `--repeats N` requires exactly `N` rounds per case on each side, which
  catches a round missing from both. Every other column, such as `position`,
  is ignored. Cases are never pooled. A blank or nonfinite key or round is
  invalid.
- **Metric.** Lower is better. `a+b+c` sums those columns on each row before
  pairing. A blank, non-numeric or nonfinite value, or a sum, median or delta
  that overflows, is invalid.
- **Qualification.** Every `--require` predicate must hold on both sides of
  every pair. Predicates are `COL=V` (`V` may be `a|b`), `COL!=V`, `COL<V`,
  `COL<=V`, `COL>V`, `COL>=V`. `True`/`true` compare equal and numbers compare
  by value. Nothing is evaluated as code.
- **Evidence.** `--same COLS` must be the identical text within each pair, so
  digest `00123` differs from `123`. Blank or nonfinite evidence is invalid.
  `--no-increase COLS` must not rise from base to candidate.
- **Judgement.** A case is slower or faster when its median paired delta is
  beyond `max(tolerance × base median, floor)` (`--tolerance 0.05`,
  `--floor 0`). If the base is zero, only `--floor` applies and the
  relative change shows as `base 0`.

A case with any invalid, ambiguous, unmatched or missing round, or that failed
qualification, differs in evidence or got worse, is reported by name and never
timed, so its remaining rounds cannot count as a speedup. The default output
gives counts, the worst and best `--top` cases (3), the first `--top` problems
of each kind and a verdict. `--json PATH` (`-` for stdout) writes every case,
pair, source row and reason.

| exit | verdict | cause |
| --- | --- | --- |
| 0 | OK | every case qualified, matched evidence and no case is slower |
| 1 | REGRESSION | slower, failed, differs or worse cases |
| 2 | BROKEN | bad arguments, missing columns, malformed rows, unmatched or ambiguous keys, missing repeats, invalid, nonfinite or overflowing values |

JSON output never contains `NaN` or `Infinity`.

## Roughing methods in one CSV

```
python3 scripts/bench_compare.py flank-layers.csv \
  --key part,machine,flute_mm,stepdown_mm --metric machine_s \
  --base method=zig-op-layer-levels --cand method=zig-op-layer-variable \
  --require status=screened --require released=True \
  --require gouge=0 --require collisions=0 --require excess=0 --require intrusion=0
```

The setup columns are keys, so methods are compared only with equal setups.
Use the status value that your producer writes for success, such as `status=screened`.
To stop the candidate claiming a speedup with more leftover material, add
`--no-increase intrusion,worst` if lower values of those columns are better.

## Finishing across two CSVs

```
python3 scripts/bench_compare.py prepared.csv walk.csv \
  --key region,degrees,pitch_mm --metric total_s \
  --base style=Blend --cand style=WalkBlend --where 'region=Hole|Neck' \
  --require qualified=True --require missed=0 \
  --same material,cuts,nc_prefix_sha256 --no-increase peak_um
```

The filter names the two regions present in both experiments. Remove it
to check the full corpus. The missing Lobe result will be reported as
unmatched. Use `--metric finish_s` to isolate the finishing operation.

## Interactive edits

For the full editor loop use the [browser benchmark](research/editor/README.md).
It times a saved job from input through incremental paths, simulation,
publication and verification, with operation switching and camera motion.

`crates/chipwise/examples/edit_latency.rs` writes one row per engine per edit.
The first argument is the session engine's section cache budget in bytes. The
`disabled` engine always uses the default, 0. The second argument requests
that many paired rounds, each alternating which engine runs first.

```
cargo run --release -p chipwise --example edit_latency -- 8388608 2 > edit.csv
python3 scripts/bench_compare.py edit.csv \
  --key part,edit --round round --repeats 2 --metric through=plan_ms+verify_ms+post_ms \
  --base engine=disabled --cand engine=session --same files
```

This measures the opt-in 8 MiB cache against no cache. `-- 0 5` runs two
identically configured engines to measure timing noise.

Across two builds, run the example on each and compare the session rows:

```
python3 scripts/bench_compare.py main-edit.csv cand-edit.csv \
  --key part,edit --round round --repeats 2 --metric through=plan_ms+verify_ms+post_ms \
  --where engine=session --same files
```

Timing does not show that a result is correct. The example asserts that each
warm result equals a fresh plan and that stale verification or posts are
refused. A failed assertion stops the run with a nonzero exit. Compare only
runs that finished successfully. A truncated file may show malformed,
unmatched or short rows, but a case missing from both inputs cannot be
detected.

## Paired runs with `scripts/bench_run.py`

`bench_run.py` runs a base and a candidate CSV producer in paired rounds and hands
the aggregated CSVs to the sibling `bench_compare.py`. The comparator's exit code is
the verdict, 0 for OK, 1 for a regression or disqualification and 2 for invalid input.
The runner has no judgement logic of its own.

For example, build the edit latency example in each checkout and run one internal
round per invocation. Give the outer rounds a separate column named `pair`.
For the 24-row workload, run the following from the project root.

```sh
python3 scripts/bench_run.py \
  --base-cmd '["../base/target/release/examples/edit_latency", "8388608", "1"]' \
  --cand-cmd '["target/release/examples/edit_latency", "8388608", "1"]' \
  --rounds 4 --expected-rows 24 --key part,edit --metric through=plan_ms+verify_ms+post_ms \
  --round pair --where engine=session --same files --out evidence/edits
```

- Round IDs are `r1` to `rN` and `--round-prefix` changes the `r`. Round 1 runs base
  then candidate, round 2 candidate then base, and so on. The tokens `{round}` and
  `{side}` in the argv and `BENCH_ROUND` and `BENCH_SIDE` in the environment tell the
  producer which run it is. Each command is a JSON array and no shell is used.
- Every run must exit 0 within `--timeout` and print a strictly valid CSV that ends in
  a newline, has the key and metric columns and has exactly `--expected-rows` data rows
  with no ragged records. The count covers all rows, including rows that `--where`,
  `--base` or `--cand` later leave out. A failed pair stops the runner before the
  comparator with exit 2, and `summary.txt` names the cause and the run's stderr log.
- Duplicate keys, missing or invalid metric values and repeat counts are judged by the
  comparator on the selected rows only, so the same key may appear once per engine and
  excluded rows may leave metrics empty.
- If the producer already prints the `--round` column it is kept and every value must
  equal the round ID. Otherwise the runner appends that column.
- `--base`, `--cand`, `--where` and `--require` may be repeated. `--metric`, `--same`,
  `--no-increase`, `--tolerance`, `--floor` and `--top` may be given once. All of them
  pass to the comparator unchanged.
- `--out` must not exist and nothing in it is overwritten. It holds
  `raw/NNN-ROUND-SIDE.stdout.csv` and `.stderr.log` per run in run order, `base.csv` and
  `cand.csv` with a `bench_wall_s` column holding each run's wall time, `compare.json`,
  the comparator's stdout and stderr logs, `manifest.json` with argv, order, timings and
  exit codes, and a short `summary.txt`. The runner checks that the `exit` field in
  `compare.json` equals the comparator's exit code.

Run the tests with `python3 -m unittest discover -s tests -p test_bench_run.py`.
`RealComparatorTests` need `scripts/bench_compare.py` next to the runner.
