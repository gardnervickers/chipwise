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
