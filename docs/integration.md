# Integration lane

Implementation work lands on `main` in batches through one integrator, so the
full suite runs once per batch instead of once per branch.

This is the only way onto `main`. Three rules keep it fast (AGENTS.md
"Tests"):

- one shared build tree: every build and test on the NixOS box goes through
  `~/src/github.com/gardnervickers/chipwise-wt/bin/chipwise-build`, workers
  with the incremental `quick` profile and the lane with `ci`, so there is one
  warm cache per profile instead of one per worktree;
- a handoff names its tests: the exact `cargo nextest run` command that covers
  the change, matching no test on the slow list;
- batches: the integrator gates every branch that is ready together and
  reports the suite's time against the 5 minute cap for each batch.

The test rules further down are checked by scripts on every landing, not left
to memory.

## Workers

1. Review your own change and run focused tests for what you changed, through
   `chipwise-build`, with `--cargo-profile quick` (incremental; seconds per
   rebuild where `ci` takes minutes). Do not run preflight or the full suite: the lane runs
   preflight with your targeted tests when it lands the branch. If a golden
   moves on purpose, name it in the handoff; the lane re-blesses goldens on
   every landing. Ratchet allowlists are never blessed.
2. Run `scripts/ratchets.sh` through `chipwise-build` (it builds with `quick`;
   the lane sets `CHIPWISE_CARGO_PROFILE=ci`). It builds only the
   allowance ratchets (kind and setting literals, trig calls, stock names,
   private stock types) and the Node ones, and takes seconds once your
   focused tests have built the crates. Most red landings were these.
3. Push to a side branch: `robo-git push origin HEAD:<branch>`. Never push `main`.
4. Queue it with the exact focused command that covers the change, for
   example `cargo nextest run --cargo-profile ci -p <crate> -E
   'test(<name>) | test(<name>)'`. On the lane host run
   `~/src/github.com/gardnervickers/chipwise-wt/bin/lane-enqueue <branch> <sha>
   "<command>"`; from anywhere else comment `lane-handoff: <branch> <sha> --
   <command>` on the issue and add the label `lane:ready`
   (`bin/lane-github` polls every two minutes and answers on the issue).
   Both check that the SHA is the branch head and that the command is one of
   the allowed focused forms (ci nextest with `-p`, `cargo test --no-run`,
   `node --test`, `tsc -p`, `python -m pytest -q`, `scripts/ratchets.sh`), and
   the lane subtracts the slow list from every nextest filter.
   Keep the branch mergeable onto current `main`; a branch that conflicts is
   returned unless the conflict is a trivial union (see Integrator).

## Coordination watcher

`bin/lane-coord` runs beside the poller as the `chipwise-lane-coord` user unit
(AGENTS.md "Coordination" has the comment lines). Every two minutes it reads
new `lane-claim:`, `lane-ask:`, `lane-answer:`, `lane-reserve:` and
`lane-release:` lines from lane authors, fetches the claimed branches into
`refs/coord/*` of the integration repository, comments on new overlaps,
releases idle claims and rewrites the Board issue. Its state is
`integration-logs/lane-coord.json` and its log `lane-coord.out`;
`lane-coord status` prints the Board from the saved state.

On the lane host the same actions are local commands (`lane-coord claim`,
`reserve`, `release`, `ask`, `answer`) that answer at once and mirror to the
issue. They and the poller change the state file only under
`integration-logs/lane-coord.lock`. `chipwise-build` runs `lane-coord notices`
for the caller's branch before it queues, which is how an overlap, a
reservation or a waiting question reaches an agent with nobody watching;
`lane-enqueue` says when a handoff is held by a reservation.

The runner asks it one thing: in the pick loop, `lane-coord held NAME SHA`
with the entry's files on stdin exits 0 and prints the reserving issue's
number when an open reservation covers one of those files. The reserving
issue's own branch and entries queued before the reservation opened are never
held. It reads only the state file and exits 1 on any error, so a broken
watcher never holds the lane.

## Integrator

The integrator owns a dedicated worktree on the NixOS box,
`~/src/github.com/gardnervickers/chipwise-wt/integration`, with `cam/vendor`
copied in from the main checkout. Its own `ci` target stays warm between
landings, so landings do not wait for a shared `chipwise-build` slot.

Since 7 December 2026 the full gate is on hold (Gardner: land on targeted
tests). Branches land through `integration-logs/land-batch.sh`, run as the
`chipwise-land` systemd user unit:

- the queue is `integration-logs/land-queue.txt`, one branch per line:
  `name|sha|targeted command`. Every edit holds `land-queue.lock`; entries
  arrive through `bin/lane-enqueue`, which pins each as `lane/<name>` on
  origin and records any issue in `lane-issues.tsv` so `bin/lane-github` can
  report the result there. Test-speed branches go at the top;
- each round takes the queued branches in order, skipping any that shares a
  file with one already picked, and merges them onto the latest `main` with
  `--no-ff`. A branch that does not merge cleanly moves to
  `land-conflict.txt` and goes back to its owner. A trivial union, such as two
  tests appended at the same place or two imports, may be merged on a
  lane branch instead;
- it runs one scoped `scripts/preflight.sh` (measured against the
  pre-merge `origin/main`) and then every picked branch's command, and pushes
  `main` if all pass. The push is not forced;
- on red with several branches, they go back to the front of the queue and
  the next round takes half as many (`land-max`), until the failing branch is
  alone; a branch that fails alone moves to `land-red.txt` and its log goes to
  its owner. Results are in `integration-logs/land.log`, one log per round.

After a branch lands, the slow tier runs on the newest `main`: the Rust slow
tier on the shop Mac and the plan budgets on this box (`slow-runner6.sh`,
results in `integration-logs/slow.log`).

`scripts/integrate.sh --push <branch>...` is the full gate (preflight, the
full `scripts/check.sh` and `scripts/timing.sh`, bisecting on red). It is not
used while the gate is on hold.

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

After the slow list, the slow tier runs the release oracles in
`scripts/release-oracles.txt`: the full-count versions of seeded tests whose
spread runs in the gate, marked `#[ignore = "release oracle: ..."]` in their
crates. `scripts/rust_tests.py --tier slow` runs them with
`--run-ignored ignored-only`, so a host that already runs the slow tier needs
no change.
