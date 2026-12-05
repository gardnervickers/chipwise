# Held-out CAM variants

A planner change must pass review on each original sample and one held-out
variant of each sample. Reject a change that improves an original while making
its variant worse. Keep the pool outside planner worktrees. The planner author
opens the selected variants during review.

Use Python 3.12 with build123d 0.13 and a baseline `chipwise-cam` binary built
from the commit used to seed the pool. From the repository root, with
`BASELINE_CAM` set to that executable:

```sh
python cam/samples/make_variants.py --round 0 --commit "$(git rev-parse origin/main)" \
  --out ../heldout --count 8 --cam "$BASELINE_CAM"
```

The seed is the unsigned big-endian integer formed from the SHA-256 digest of
the ASCII string `<decimal round>:<lowercase full Git SHA>`. Both commands use
that integer to initialize Python's `random.Random`. The generator draws a
`getrandbits(256)` sub-seed for each part in Bracket, Manifold, Mold order.
Generation also depends on the CAD and baseline app versions. The picker
samples the sorted eligible paths per part, so keep the qualified pool fixed
across review rounds.

Generation publishes the pool after the requested count per part qualifies.
The app analyzes the STEP and must produce a default-adaptive top roughing
toolpath with the emitted settings and with a 12 mm cutter. Candidates that
refuse or otherwise fail qualification are dropped and counted. The smallest
cutter is sampled on the shallower blanks. Each STEP
has a `.params.json` record and a native `.job.json` with the stock and
top roughing overrides. Load the job with
`chipwise-cam plan PART.step --job PART.job.json --out PLAN.json`.

In review, pick with the round number and the **candidate** commit:

```sh
python cam/samples/pick_variant.py --round "$ROUND" --commit "$CANDIDATE_SHA"
```

The command prints only the three STEP paths on stdout. The pool defaults to
`../heldout` relative to this checkout and can be set with `--pool`. To enforce
the experimental roughing gate, add
`--check-experimental-with "$CANDIDATE_CAM"` using the candidate app built with
`prepared-native`. This plans the same jobs with experimental adaptive and
fails the round if any selected operation refuses or fails to produce a
toolpath.
