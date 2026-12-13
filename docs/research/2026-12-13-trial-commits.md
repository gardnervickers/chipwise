# Cost of replaying speculative stock commits

A traversal edit can preserve the material and change cutting history.
The planner still has to validate the answers each trial observed on its
own successor. I measured two ways to reduce the cost without changing
the provider contract. The experiments used d9688d296 with the dexel
SHA-256 update from 9cf983be9, Apple M4 Max, quick profile and two
Rayon workers. All figures describe software runs.

## Trial inputs

During the initial plan, count the encoded bytes in
[TrialInputs](../../crates/chipwise-cam/src/engine/stock_reads/inputs.rs)
and separately encode just the tool table for size. On the top traversal
edit, time decoding, the commit call and dropping the two decoded inputs
separately with Instant. Print after stopping the timers and sum intervals by edit.
These are one run with 8 MiB for sections. Bytes are payload lengths
before sealing the log, excluding allocator and record overhead.

| Job | Initial trials | Bytes | Tool bytes | Trials replayed | Decode ms | Commit ms | Drop ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Pocket | 117 | 363953 | 42822 | 115 | 1.10 | 45.95 | 0.12 |
| Block | 330 | 471970 | 129690 | 327 | 1.85 | 92.82 | 0.24 |

Each job used two distinct tool table digests. Every initial path and
tools pair had a distinct digest (first eight bytes of the exact input
key). Sharing tool tables could reduce payload bytes. Even removing all
decoding would save less than 2 ms in either run. The ten pocket and
seventeen block commits with payloads of at least 1,000 bytes took
43.75 ms and 76.84 ms respectively. This is a descriptive partition,
with no size threshold in the planner.

## Reusing native cut tiles in prepared trials

The prototype reserved a separate slice of the engine tile budget for
[CutTiles](../../crates/chipwise-dexel/src/stock/planning/cut_tiles.rs)
and passed it into prepared trial commits. An entry requires the grid,
sweep list digest, tile address and agreement of all its live ray inputs.
Reconstruction keeps the current stock's earlier removals. The planner
still commits every trial and rechecks the successor's answers.

One pair with 32 MiB for trial tiles saved 18 ms on the pocket traversal.
The block filled the store and missed all 17,042 lookups during
traversal. Total time went from 453 to 508 ms. To separate capacity from
hit cost, I reserved 448 MiB for two further alternating pairs. Each
cell below shows total milliseconds through verification and post
evaluation, rounded, control → trial tiles.

| Job | Revision | First pair | Second pair | Trial hits / lookups |
| --- | --- | ---: | ---: | ---: |
| Pocket | Initial | 531 → 581 | 537 → 536 | 0 / 1414 |
| | Traversal | 233 → 214 | 238 → 217 | 1414 / 1414 |
| | Index | 578 → 555 | 558 → 561 | 0 / 1552 |
| Block | Initial | 1685 → 1737 | 1697 → 1707 | 0 / 17042 |
| | Traversal | 464 → 508 | 467 → 497 | 17042 / 17042 |
| | Index | 1688 → 1703 | 1675 → 1710 | 0 / 20592 |

Even at a 100% hit rate the block's roughing progress-to-preview interval
went from 191 to 235 ms and from 194 to 226 ms. Hits still gather,
compare and rebuild rays. These measurements do not separate those costs.
The trial store charged 23.8 MiB on the pocket and 90.5 MiB on the block
through traversal, then 47.8 and 181.3 MiB after index. This uses
`CutTiles::bytes`, which charges input ray handles but does not separately
account for their backing allocations. Actual retained memory can differ.
The hit counts and bytes are incremental to the 8 MiB section reservation.
Keep this experiment out of the planner. Two pairs do not establish tail
latency or generalize to other machines.

## Reproduction

Use the [edit latency driver](../../crates/chipwise/examples/edit_latency.rs)
at the revisions above. For the input diagnostic run
`RAYON_NUM_THREADS=2 cargo run --locked --profile quick -p chipwise --example edit_latency -- 8388608 1`
with the input timers described above. For the tile experiment remove
those timers and make the following temporary changes.

1. Compare two engines with section reservations of 8 MiB plus the trial
   allowance and 8 MiB respectively. Keep the default 512 MiB engine
   stock limit, fresh engine, assertions and alternating order.
2. In `SectionStore::new`, split off the reservation above 8 MiB into
   an optional `CutTiles::new(extra)` field before sizing the section
   index. Report its `stats()` and `bytes()` alongside section stats.
3. In the native `StockModel::commit_prepared`, upgrade the weak section
   owner in `self.cache.sections` and pass its optional trial store by
   reference to `apply_with_replay` in the tiles argument. No other
   commit changes. Run the same command with arguments `41943040 1`
   and `478150656 2`. For an untimed control use `109051904 1` and
   `set_verify(true)` on the trial store to re-sweep hits independently.

Across the three tile experiments, 96 session results matched 48 fresh
references on paths, rotary indices, removed volume within the driver's
tolerance, finding identities, release decisions and posted files. Both
programs were emitted throughout. The driver checked the changed side,
undo and rejection of stale evidence. The independent ray comparison
passed on all 18,456 trial tile hits in the untimed control.
