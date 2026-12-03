# Integration lane

Implementation work lands on `main` in batches through one integrator, so the
full suite runs once per batch instead of once per branch.

## Workers

1. Review your own change and run `nix develop -c scripts/check.sh --fast` plus
   focused tests. Do not run the full suite.
2. Push to a side branch: `robo-git push origin HEAD:<branch>`. Never push `main`.
3. Report the branch name as ready. Keep it rebased or mergeable onto current
   `main`; a branch that conflicts is returned, not resolved by the integrator.

## Integrator

The integrator owns a dedicated worktree (on the NixOS box,
`~/src/github.com/gardnervickers/chipwise-wt/integration`) with `cam/vendor`
copied in from the main checkout. It keeps its Cargo target warm between runs.

```sh
scripts/integrate.sh --push <branch>...
```

The script:

- fetches `origin/main` and the named branches, and refuses to run if the
  checkout has tracked changes or another run holds the lock;
- merges each branch onto the latest `main` with `--no-ff` (skipping branches
  already on `main` and reporting those that conflict);
- runs the full `scripts/check.sh` once (`CARGO_BUILD_JOBS=8` and `RUST_TEST_THREADS=8` unless set), with
  logs under `../integration-logs/`, then runs `scripts/timing.sh`, which
  enforces the gate tier of the per-strategy plan budgets one test at a time
  with `CHIPWISE_ENFORCE_PLAN_BUDGET=1`. It runs at once, because load only
  slows a plan down. When a budget fails at a load of `TIMING_MAX_LOAD` (12)
  or more, `scripts/paired_timing.py` reruns each failed test alternately
  from main's saved binary and the candidate under the same load, and passes
  it when the candidate's median is within `TIMING_TOLERANCE` (15%) of main's.
  On a quiet host, or without a saved base, it waits for the load to drop
  (up to `TIMING_MAX_WAIT`, 1800 s) and retries the absolute budget once.
  After each green landing, run `scripts/timing.sh --save-base` on `main` to
  save the base binaries. Branches checked elsewhere still
  run `scripts/timing.sh` on this host before landing;
- on red, splits the set in halves and retries on top of whatever has already
  passed, until each failing branch is isolated;
- with `--push`, fast-forwards `origin/main` to the green result. The push is
  not forced, so a `main` that moved during the run rejects it; rerun.

It exits non-zero when any branch conflicted or failed, after landing the
green subset. Report each culprit branch with its log to the branch's owner.
`--no-check` only previews the merges and cannot be combined with `--push`.

Batch every 20 to 30 minutes, or sooner once two branches are ready. Hold at
most one full check at a time.

## Check tiers

`scripts/check.sh` is the gate. It runs its steps in lanes side by side (Rust
tests, Python, Node, CAM acceptance) and runs Rust tests through
`scripts/rust_tests.py`, which uses cargo-nextest from the dev shell: every
test is its own process and tests from all binaries share one pool of
`CHIPWISE_TEST_JOBS` slots (default `RUST_TEST_THREADS`, 8), each with
`RAYON_NUM_THREADS=2` unless set. Doctests follow with `cargo test --doc`.

The end-to-end sample tests listed in `scripts/slow-tests.txt` form the slow
tier. The gate skips them; `scripts/check.sh --slow` runs only them (4 at a
time, 4 rayon threads each). Run the slow tier on `main` after each batch
lands and report a red result to the owners of that batch, the same way as a
red gate. To shorten the slow tier, split it across hosts with nextest partitions:
`CHIPWISE_TEST_PARTITION=count:1/2 scripts/check.sh --slow` here and
`CHIPWISE_TEST_PARTITION=count:2/2 scripts/rust_tests.py --tier slow --workspace`
on the other host (the plan budgets stay on this host). A slow test moves back into the gate, by deleting its line, once it
takes under about 30 seconds. Add a test to the list only when it is slow for
a reason the test cannot avoid, and say so in the commit.
