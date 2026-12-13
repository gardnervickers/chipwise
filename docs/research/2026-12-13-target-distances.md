# Reusing exact target distances in verification

On 6cf6c5f17 a 90 degree top traversal edit hit 74 of 3,626 complete
verdict entries on the block and 7 of 538 on the pocket, including
surface probes. An instrumented M4 Max run spent 80.5 and 49.3 ms
classifying cells, then 26.1 and 7.4 ms grouping regions. Even with
all entries available on undo, grouping took 27.2 and 7.9 ms. These
times come from CHIPWISE_PREVIEW_PROFILE=1, the replay timing callback
and per-setup ReplayMemo::trace_stats differences. Clearance overlaps
stock replay. Do not sum their durations.

## Evidence boundary

A [distance entry](../../crates/chipwise-sim/src/verdict/distances.rs)
stores only unsigned f64 results of PartMesh::distance at explicitly
listed cell centres. Its separate SHA-256 domain includes the ordered
surface fingerprint, grid origin, pitch, dimensions, tile size and tile
origin. The part is already in the sampling frame. Grid::point uses the
origin and pitch with the same integer indices. This assumes deterministic
mesh construction and floating point evaluation in one process, immutable
inputs and no digest collisions.

A complete verdict still requires the original ordered stock evidence.
On a miss [classification](../../crates/chipwise-sim/src/verdict.rs)
rechecks material and contact, target parity, current authorization and
tolerance. Unknown samples go through the original distance query.
No f32 conversion precedes a tolerance comparison. Existing blocks are
immutable even if a new cut needs other cells. Concurrent misses may do
duplicate work and publish different sparse subsets. A subset can affect
future cost only. The worker stages results locally until the whole
judgement succeeds. A canceled judgement cannot turn a missing sample
into clearance.

In an initial diagnostic, rerunning the exact distance call on each hit
gave identical bits on all 129,372 pocket and 321,600 block samples on
the traversal edit. The index edit needed 60,720 and 171,600 new calls.
The final layout stores parallel arrays of u16 indices and f64 distances.
It charges ten payload bytes per sample plus the block header. Staging
is limited to 8 MiB of charged blocks and pending entries per judgement,
plus one tile of working samples per active worker (up to 4,096 pairs).
These estimates exclude allocator overhead and spare vector capacity.

## Capacity and complete hits

[The host](../../crates/chipwise/src/replay/tiles.rs) uses one shared
byte limit and a separate recency list per priority. The optional
VerdictBlock::is_opportunistic hint allows a host to keep distances
only in spare space. It adds no VerdictStore methods. A sample too large
for the spare space is refused before removing anything. Complete inserts
evict samples first. Complete lookups alone change complete recency.
For the same ordered full accesses, the same complete entries therefore
fit and are removed in the same order as without samples. The store
serializes accesses under its existing lock. Relative scheduling can
still change the order in concurrent runs.

A single unprioritized LRU under a temporary 36 MiB limit cut block
undo hits from 3,626 to 2,908. Verification rose from 43.3 to 70.5 ms.
A priority tuple in one tree restored all hits but still added 3.2 ms
in four paired M4 default-budget undo measurements. Two lists retained
the original integer recency keys. The final corresponding M4 medians
were 43.9 ms on both sides.

To reproduce pressure on e2052948d, vary VERDICT_BYTES in replay/tiles.rs,
and compare with the local Target in Simulation::classify forced to None.
Log total charged bytes and the sum of charges with is_opportunistic()
at each setup. Split successful verdict lookups by that same hint for
the diagnostic. The standard trace_stats counter aggregates both kinds.
Use the edit sequence below, including the index change between the
traversal edit and undo. One diagnostic sequence per setting on M4 gave
the following block results with samples off / on.

| Limit | Full undo hits | Undo verification ms | Sample MiB after traversal |
| --- | ---: | ---: | ---: |
| 256 MiB | 3626 / 3626 | 44.6 / 43.5 | 3.1 |
| 36 MiB | 3626 / 3626 | 44.4 / 43.2 | 1.8 |
| 8 MiB | 0 / 0 | 122.6 / 125.0 | 0 |

The pocket retained all 538 full undo hits under all three limits.
At the production 256 MiB limit neither job evicted anything. The
pocket sequence ended at 6.5 / 8.2 MiB and the block at 59.9 / 64.6
MiB including 1.7 and 4.8 MiB of samples. At 8 MiB a block replay
cannot retain even a single complete setup. Computing sample entries
there can cost time without any benefit.

## Paired measurements

Use 6cf6c5f17 and e2052948d, project quick profile, two Rayon workers,
separate processes alternating AB and BA. Save the edit_latency example
binary for each revision after building. The argument below sets the
planning section budget. It is separate from the verdict budget.

```sh
cargo build --locked --offline --profile quick -p chipwise --example edit_latency
RAYON_NUM_THREADS=2 nice -n 15 target/quick/examples/edit_latency 8388608
```

Apply the [paired round recipe](../benchmarks.md) to session rows,
matching part, edit and round. Require identical file counts, section
bytes, entries, hits, misses and evictions. Each process also checks
each result against its own fresh engine. Report median milliseconds
for verification and for the sum of plan, verification and post per
row. These are simulations, excluding STEP import, UI display and
physical machining.

Four pairs per host. Each cell gives verification, through release
for baseline / candidate.

| Job | Revision | M4 Max | Ryzen 5950X |
| --- | --- | ---: | ---: |
| Pocket | Initial | 110.5, 558.8 / 111.7, 556.4 | 226.5, 1014.9 / 251.6, 1076.4 |
| Pocket | Unchanged | 3.3, 19.6 / 3.3, 19.7 | 4.1, 25.0 / 5.3, 27.1 |
| Pocket | Traversal | 95.3, 221.8 / 55.3, 181.0 | 198.5, 403.2 / 95.1, 298.6 |
| Pocket | Index | 104.3, 530.4 / 85.8, 513.2 | 214.8, 954.0 / 167.3, 903.9 |
| Pocket | Undo | 14.9, 31.9 / 15.0, 31.8 | 26.1, 48.6 / 24.6, 47.2 |
| Pocket | Bottom | 24.5, 228.2 / 13.8, 215.7 | 49.7, 416.8 / 22.1, 388.2 |
| Block | Initial | 157.8, 1352.5 / 161.5, 1353.3 | 308.9, 2418.9 / 330.0, 2474.6 |
| Block | Unchanged | 6.1, 22.3 / 6.1, 22.6 | 9.8, 30.0 / 9.6, 30.3 |
| Block | Traversal | 141.4, 344.5 / 105.3, 309.7 | 283.6, 601.1 / 193.1, 493.6 |
| Block | Index | 160.7, 1321.9 / 141.8, 1318.4 | 314.6, 2486.0 / 258.5, 2395.1 |
| Block | Undo | 43.9, 60.7 / 43.9, 60.7 | 83.1, 105.1 / 78.3, 99.6 |
| Block | Bottom | 49.5, 224.3 / 42.7, 215.5 | 94.3, 401.5 / 76.6, 381.9 |

All traversal, index and bottom edits verified faster in every pair
on both hosts. Median paired traversal savings through release were
40.9 and 36.0 ms on M4 and 92.4 and 106.6 ms on Ryzen for pocket and
block respectively. Edited-operation preview stayed inside the harness
band in all 12 cases on each host. For traversal the candidate reached
that preview in 21.9 and 18.4 ms on M4 and 37.7 and 27.5 ms on Ryzen.

Cold verification was slower in every pair. Median paired penalties
were 0.9 and 3.0 ms on M4 and 18.6 and 22.4 ms on Ryzen. The Ryzen
harness flagged two through-release regressions, pocket initial
(+52.3 ms) and unchanged (+1.4 ms). Ryzen block initial rose by a
paired 117.9 ms (4.9%). Planning itself varied on the shared host.
In one Ryzen pocket cold pair planning rose from 770 to 931 ms before
verification began. The unchanged case hits whole replay traces and
does no distance work. These observations bound the measured tradeoff
on these jobs. They do not isolate load or establish a general speedup.

The tolerance test moves one f64 step across the 0.875 mm cavity
threshold, gets distance hits and changes the verdict. A smaller cavity
with identical mesh bounds and a translated grid each miss. Other tests
cover sparse gaps, exact endpoints, an interrupted hit, changed removal
authority, concurrent workers and full-entry recency under pressure.
Local interactive edits and replay traces passed with trace reuse enabled
and disabled. The independent rough_finish_acceptance example also
agreed with fresh engines across both orientations, allowance edits
and undo, including stale evidence refusal.

## Earlier negative result

Before the verification experiment a separate axial intersection
prototype on 6cf6c5f17 projected the moving cylinder caps at the two
extreme corners of each single hit interval. It retained the original
four-corner calculation for zero, subnormal or nonfinite results and
multiple hit intervals. Two alternating M4 pairs put pocket traversal
at 224.3 / 222.1 ms and block traversal at 351.1 / 343.6 ms through
release. All twelve cases were within 5%. The sweep change was dropped.
