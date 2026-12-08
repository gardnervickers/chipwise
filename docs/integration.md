# Integration lane

Implementation work lands on `main` in batches through one integrator, so the
full suite runs once per batch instead of once per branch.

This is the only way onto `main`. Three rules keep it fast (AGENTS.md
"Tests"):

- one shared build tree: every build and test on the NixOS box goes through
  `~/src/github.com/gardnervickers/chipwise-wt/bin/chipwise-build`, with the
  `ci` profile, so there is one warm cache instead of one per worktree;
- a handoff names its tests: the exact `cargo nextest run` command that covers
  the change, matching no test on the slow list;
- batches: the integrator gates every branch that is ready together and
  reports the suite's time against the 5 minute cap for each batch.

The test rules further down are checked by scripts on every landing, not left
to memory.

## Workers

1. Review your own change and run focused tests for what you changed, through
   `chipwise-build`. Do not run preflight or the full suite: the lane runs
   preflight with your targeted tests when it lands the branch. If a golden
   moved on purpose, `scripts/preflight.sh --bless` regenerates every golden in
   one go (Rust first, then the Node fixtures that read them) and lists what
   changed; review that diff before committing. Ratchet allowlists are never
   blessed.
2. Push to a side branch: `robo-git push origin HEAD:<branch>`. Never push `main`.
3. Report the branch name as ready, with the exact nextest command that covers
   the change: `cargo nextest run --cargo-profile ci -p <crate> -E 'test(<name>)
   | test(<name>)'`. It must match no test in `scripts/slow-tests.txt`; a module
   filter given to plain `cargo test` pulls slow tests in and stalls the lane.
   Keep the branch mergeable onto current `main`; a branch that conflicts is
   returned, not resolved by the integrator.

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
- runs `scripts/preflight.sh` and then the full `scripts/check.sh` once (`CARGO_BUILD_JOBS=8` and `RUST_TEST_THREADS=8` unless set), with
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

Merge continuously, like a merge queue: whenever the gate is free, gate every
branch that is ready at that moment together in one run, and let a red run
bisect. Do not wait for a batch to fill, and do not gate ready branches one at
a time. Preflight keeps batches from going red on cheap failures, so one
batched run costs about the same as one single-branch run. Hold at most one
full check at a time.

While the full gate is on hold (Gardner, 2026-12-07), the integrator lands
each ready branch on its own: it merges the branch onto `origin/main`, runs
`scripts/preflight.sh` and the branch's named command on the merged tree
through `chipwise-build`, and pushes only if both pass.

## Test rules the lane enforces

The numbers and checks are in `scripts/suite_rules.py`.

- **The slow list only shrinks.** `scripts/preflight.sh` fails a branch that
  adds a line to `scripts/slow-tests.txt`. The one way past it is an entry in
  `scripts/slow-tests.allow.json` with the reason and who approved it, and
  that approval is Gardner's.
- **Slow gate tests are named and capped.** After each gate,
  `scripts/rust_tests.py` names the gate tests over 5 s
  (`CHIPWISE_TEST_BUDGET`) and those over 60 s (`CHIPWISE_GATE_TEST_LIMIT`).
  A test over the limit goes back to its owner; it cannot be moved to the
  slow list. The gate fails on one once `TEST_LIMIT_ENFORCED` is set in
  `scripts/suite_rules.py` (or with `CHIPWISE_ENFORCE_TEST_LIMIT=1`).
- **The suite has a cap.** Each full `scripts/check.sh` ends with a line that
  starts `SUITE TIME`: its wall time against the 300 s cap and the number of
  tests still on the slow list. Report that line with every batch. Over the
  cap the check fails once `SUITE_CAP_ENFORCED` is set in
  `scripts/suite_rules.py` (or with `CHIPWISE_ENFORCE_SUITE_CAP=1`).

The two timed checks start as reports, because a check the suite does not yet
meet would stop every landing. Set each switch in the change that first shows
a quiet-host run meeting it, and do not unset it. Wall time rises with load on
a shared host, so even when on they are reported but not enforced while the
one-minute load is above the CPU count (`CHIPWISE_TIME_MAX_LOAD`). Rerun on
a quieter host before reading anything into a time taken under load.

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
on the other host (the plan budgets stay on this host). The slow tier is
being emptied ([#140](https://github.com/gardnervickers/chipwise/issues/140)):
a test leaves the list, by deleting its line, when its checks have moved to
coupons or into its sample's integration test, and no test is added to it.
