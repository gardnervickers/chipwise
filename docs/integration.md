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
  enforces every per-strategy plan budget serially with
  `CHIPWISE_ENFORCE_PLAN_BUDGET=1` once the one-minute load average is below
  `TIMING_MAX_LOAD` (12 by default; it waits up to `TIMING_MAX_WAIT`, 1800 s). Branches checked elsewhere still run
  `scripts/timing.sh` on this host before landing;
- on red, splits the set in halves and retries on top of whatever has already
  passed, until each failing branch is isolated;
- with `--push`, fast-forwards `origin/main` to the green result. The push is
  not forced, so a `main` that moved during the run rejects it; rerun.

It exits non-zero when any branch conflicted or failed, after landing the
green subset. Report each culprit branch with its log to the branch's owner.
`--no-check` only previews the merges and cannot be combined with `--push`.

Batch every 20 to 30 minutes, or sooner once two branches are ready. Hold at
most one full check at a time.
