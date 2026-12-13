# Streaming sparse ray totals

A prepared cut still solves every sweep. Once changes are sorted by
axis and ray index, each ray has all the data needed to update volume
and collision records. Counted intervals depend only on the immutable
ray, source offset and remaining-volume mode. Capturing just those inputs
lets [account](../../crates/chipwise-dexel/src/stock/planning/sparse.rs)
charge each interval directly, in the same order as before. No change
to evidence, provider contracts, cache policy or dense replay is needed.

The previous parallel scan materialized a pair of live flags and an
iterator containing two inline slots and a tail for each changed ray.
On the M4 Max the tuple measured 192 bytes with Rust 1.98.1
(`size_of_val` on an equivalent tuple of the same field types).
The largest axis batches during block initialization and traversal
reuse had 68,203 and 19,810 rays. Streaming avoids 12.49 and 3.63 MiB
of staging payload respectively, excluding tails and allocation overhead.
These are temporary storage estimates. Changed rays still occupy memory.

## Attribution

For a diagnostic build, immediately before each sparse axis update,
clone the incoming replay totals and live count. Time the old and new
account functions on the same previous pages and change list with
Instant, alternating which goes first by axis call. Check live counts,
removed and remaining volume bits, reach maps and debug representations
of collisions after each axis. Keep the streamed result. Group by
edit_latency case and bracket ReadLog::answers for the reuse subset.

All 4,068 session axis updates agreed across 2,573,265 changed rays.
3,713 updates had no changes and took under 0.2 ms combined on either
path. Times below are summed milliseconds from one diagnostic sequence
per thread count, with possible cache warming from the paired calls.

| M4 Max | 2 threads staged / streamed | 8 threads staged / streamed |
| --- | ---: | ---: |
| Pocket traversal reuse | 3.77 / 1.78 | 3.66 / 1.96 |
| Block traversal reuse | 11.53 / 2.81 | 10.02 / 2.76 |
| All session updates | 102.55 / 30.25 | 89.89 / 31.92 |

The block traversal including new work took 21.69 / 5.24 ms in this
stage with two workers. Gathering changed rays remains separate.
The focused dense comparison includes four separated passes in one
continuation, partial tiles, retracing, holder contacts and empty changes.
Long fragmented histories might benefit more from parallel decoding.

## Public driver

Compare c2cff8be6 with 94b17a260. Both predate opt-in plane slice
reuse, so savings from the two experiments cannot be added. In the
project shell build each version separately and save each executable.
Run from the repository root in alternating AB and BA order.

```sh
cargo build --locked --offline --profile quick -p chipwise --example edit_latency
RAYON_NUM_THREADS=2 nice -n 15 target/quick/examples/edit_latency 8388608
```

Use the [paired round recipe](../benchmarks.md) with part and edit
as keys, assigning each pair the same round. Compare session rows with
matching file counts and sum plan, verification and post times per row.
The driver independently checks fresh plans. The table gives median
milliseconds through release evaluation. These simulations exclude UI
display and physical machining.

| Host and pairs | Pocket traversal | Block traversal | Block initial | Block index |
| --- | ---: | ---: | ---: | ---: |
| M4 Max, 2 workers, 4 | 226.3 / 221.5 | 396.9 / 369.8 | 1361.1 / 1351.2 | 1334.3 / 1340.0 |
| Ryzen 5950X, 4 workers, 4 | 286.9 / 270.3 | 539.6 / 497.0 | 1799.8 / 1766.9 | 1873.6 / 1720.3 |

M4 block traversal won all four pairs with a median paired saving of
25.5 ms. Its provisional path arrived at 18.9 / 18.4 ms. All eleven
other release comparisons and all provisional paths were within the
harness's 5% band. Ryzen block traversal paired differences were
−18.9, −128.2, +11.9 and +4.0 ms, median −7.5 ms. Treat this as
neutral. Verification and posting alone varied by 32 ms between builds
in pair two. Ryzen pocket traversal saved a paired 19.3 ms. Block no-op
feedback regressed by a paired 0.65 ms. Shared-host load affects these
small samples. No release comparison regressed beyond the band.

## Returning to the original check

Combine 31ce994a2 with the dexel delta from 94b17a260. On the M4 Max
run `RAYON_NUM_THREADS=2 edit_latency 8388608 2` with temporary Instant
timers around ReadLog::answers and each evidence match, accumulated
locally by variant. Both rounds checked all 327 block trials, 1,432
material or footprint records and 684 history replays. Each session was
warmed by the initial plan and a no-op before the 90 degree traversal edit.

| Median ms, two alternating rounds | Default store off | 8 MiB |
| --- | ---: | ---: |
| Block material and footprints | 132.1 | 36.1 |
| Block history replay | 132.8 | 16.5 |
| Block trial commits | 68.5 | 62.8 |
| Block entire reuse check including traversal | 339.0 | 120.0 |
| Block provisional edited path | 18.6 | 18.8 |
| Block through release | 562.0 | 343.7 |
| Pocket entire reuse check | 52.6 | 50.4 |
| Pocket through release | 225.3 | 223.2 |

The [original 724 ms observation](2026-12-12-edit-latency.md)
predates several changes. The matched
contrast here isolates the optional section store on the newer prototype.
Both modes include streaming. Timers perturb these measurements.
The pocket still spends about 44 ms checking its 115 trial commits.

## Fragmented stock stress check

On 31ce994a2 with the streaming delta, the
[wide clear test](../../crates/chipwise-dexel/src/stock/planning/sparse.rs)
removes the first half of every millimetre along X or Z. For timing,
increase the cube side from 8 to 32 mm at 0.25 mm pitch. Each of
16,384 axial rays keeps 32 live intervals. Each transverse grid keeps
8,192 live rays. Clearing all 16,384 remaining cubic millimetres leaves
zero live rays. As a second case replace the full clear with
`pass(side, 0.5, 1)`, which removes 512 cubic millimetres and leaves
32,256 live rays. Check the adjusted live counts, nonempty status and
remaining volume against dense replay. Both cases matched dense removed
volume bits, collision absence and every ray on both axes.

In a temporary quick-profile build retain the staged account from
31ce994a2 alongside the streamed one. Select once per axis via a
relaxed flag set before each call, with only this test running. Time
the complete sweep_prepared_with_cutting_inset call on the same
predecessor, excluding setup, validation and result destruction. Discard
one warmup pair and alternate order for ten pairs per axis. Run with
RAYON_NUM_THREADS set to each worker count. Compare paired milliseconds
by worker count and axis with scripts/bench_compare.py.

| Host | Workers | Full clear X staged / streamed | Full clear Z staged / streamed | One band X staged / streamed | One band Z staged / streamed |
| --- | ---: | ---: | ---: | ---: | ---: |
| M4 Max | 1 | 15.94 / 10.95 | 15.60 / 10.78 | 8.24 / 7.57 | 8.20 / 7.69 |
| M4 Max | 2 | 8.88 / 6.17 | 8.78 / 6.19 | 4.61 / 4.32 | 4.51 / 4.28 |
| M4 Max | 8 | 4.12 / 2.89 | 3.99 / 2.97 | 1.98 / 1.94 | 1.95 / 1.91 |
| Ryzen 5950X | 1 | 31.64 / 17.36 | 30.21 / 17.14 | 12.67 / 11.63 | 12.64 / 11.73 |
| Ryzen 5950X | 8 | 6.90 / 5.59 | 7.14 / 5.36 | 3.02 / 2.99 | 2.87 / 3.01 |

The Ryzen single-band Z cut at eight workers regressed by a paired
0.15 ms (5.2%). Repeating with 40 pairs per axis at eight, four and
eight workers gave X / Z paired penalties of 0.090 / 0.087 ms,
0.036 / 0.027 ms and 0.113 / 0.122 ms. The direction persisted at
eight workers, though the repeats were within 3–4.1%. This is a real
tradeoff when many old intervals survive a small change. The full
clear improved in all configurations. Neither stress case establishes
performance for arbitrarily long or uneven histories.
