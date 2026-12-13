# Canceling a stock boundary index build

During an indexed side edit, a new request waits for the old planner to
release the engine. In a traced M4 Max run on the block, one stock question
built a mesh in 117 ms and then a BVH in 117 ms. Both finished before
the planner noticed cancellation. The longest mesh stage observed in the
trace took 133 ms. The pocket also had a roughly 100 ms wait with no cold
index build during that interval.

## Where the stop applies

[Link checks](../../crates/chipwise-camcore/src/link/check.rs) pass the
request flag through a mesh sweep to its initial nearest boundary query.
[DistanceSource](../../crates/chipwise-contact/src/clearance/scene.rs)
defaults to checking once before the ordinary call. Empty means no
boundary. An observed stop returns a distinct error. Existing unknown
and budget failures retain their behavior. The stock adapter invalidates
the interrupted source log. The planner checks the flag before using the
result. No box proof, margin, stock key or release rule changes.

The [index](../../crates/chipwise-geom/src/bvh.rs) belongs to one immutable
mesh. Each cancelable cold caller can build independently. Poll before
construction, at recursive nodes spanning at least 1,024 triangles and
before publishing. Both branches must finish successfully. The shared slot
accepts only a complete tree. An ordinary serial builder takes a separate
mutex so a cancelable caller never waits on a full build inside the
publication slot. Racing builders can temporarily duplicate memory and
work. They can never cancel another request. A completed mesh survives
an interrupted build. Mesh creation and waits on its initializer remain
uninterruptible. No wall time bound follows from the polling interval.

## Replacement edits

The [example](../../crates/chipwise/examples/index_interrupt.rs) primes
an engine, changes the side index and takes the first side draft as time
zero. After a delay it cancels that request and submits a top traversal
edit with the same revision number. Each time below starts at the
cancellation request. Preview is the replacement top path. Release includes
planning, verification and post evaluation, including any holds.

M4 Max, quick profile, two Rayon threads, four alternating process pairs,
baseline 0c30e01a9, before the separate replay speedup. Medians in ms.
Each pair is baseline / candidate. The requested 25, 100 and 200 ms sleeps
actually ended around 35, 110 and 210 ms after the draft. The zero case
cancels inside the draft callback.

| Job | Delay | Old plan returns | Preview | Release |
| --- | ---: | ---: | ---: | ---: |
| Pocket | 0 | 0.6 / 0.5 | 21.8 / 22.0 | 232 / 231 |
| Pocket | 25 | 99.1 / 99.1 | 121.5 / 120.8 | 334 / 334 |
| Pocket | 100 | 1.4 / 2.6 | 22.9 / 24.3 | 237 / 239 |
| Pocket | 200 | 77.9 / 2.5 | 99.6 / 24.1 | 314 / 238 |
| Block | 0 | 1.8 / 1.8 | 17.0 / 16.8 | 618 / 615 |
| Block | 25 | 221.5 / 99.6 | 237.2 / 114.8 | 840 / 714 |
| Block | 100 | 143.2 / 25.7 | 158.9 / 41.4 | 753 / 641 |
| Block | 200 | 40.7 / 3.4 | 56.3 / 18.9 | 652 / 620 |

Worst observed candidate wait for the old request was 108.3 ms. At the
5% paired threshold the pocket 100 ms stop regressed, with actual request
times differing by 2 ms. Preview and release improved in four cases each,
with four neutral. Four pairs cannot establish tail latency. The phase
hit by a fixed delay depends on machine speed and load.

All 64 replacement results matched independent fresh engines on setup
order, toolpaths, rotary indices, replay volume within the example's
relative tolerance, finding identities, release decisions and file bytes.
The driver requires cancellation and rejects both a mismatched plan and
stale verification. After moving the candidate onto f68154b24, a separate
eight-case run passed the same checks. The early block case reached
preview in 112 ms and release evaluation in 669 ms. This last run has
no paired control. All results are simulation evidence.

## Reproduce

Use the same example on both revisions. Save each executable separately
after building in its project shell. From the repository root run each
binary once per pair, reversing order every pair.

```sh
cargo build --locked --offline --profile quick -p chipwise --example index_interrupt
RAYON_NUM_THREADS=2 target/quick/examples/index_interrupt 1 > run.csv
```

Number the round column from 1 through 4 when concatenating each side.
Repeat for canceled_ms and release_ms.

```sh
python3 scripts/bench_compare.py base.csv candidate.csv --key job,stage,delay_ms \
  --round round --repeats 4 --metric preview_ms --json preview.json
```

For no-token cost, repeat the [isolated builder protocol](2026-12-13-bvh-binning.md)
with the original and candidate builders in separate modules of the
same test binary. Pass a constant false poll to the candidate. All 16
pairs matched hashes of triangle order, node bounds bits and children.
Median paired changes were −1.3% for block side, −1.5% for block bottom,
−2.0% for pocket bottom and −2.7% for scattered boxes. All were within
5%. This excludes cache contention, mesh construction and ordinary
end-to-end planning.
