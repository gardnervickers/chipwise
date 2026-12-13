# Finishing adjacent rays once in sparse planning

A speculative commit can change hundreds of thousands of rays across
its three grids. Even after the cut is solved, each changed ray has to
merge live and removed intervals, sort, build an archive and look for an
equal archive in the tile. Nearby rays often have identical inputs to
that last sequence.

[Grouping](../../crates/chipwise-dexel/src/stock.rs) applies only within
one tile of a sparse sweep with interning enabled. Compare the cached
material envelope, all live runs and the ordered removal list, with exact
endpoint bits and every first-removal source. The compact mode is constant
within the tile. Finish and intern the first ray of an equal run, then
emit that same handle for every index in order. Every ray still contributes
individually to volume and collision accounting. This keeps no additional
data between commits and makes no assumptions about another snapshot.

## Where the cost was

On the top traversal edit, temporary timers in
[continue_rays](../../crates/chipwise-dexel/src/stock/planning/sparse.rs)
covered the three-axis gather together, then accounting and page updates
separately. In a run testing reuse only for tiles with one sweep, the
block took 122, 22 and 5 ms respectively. These intervals cover sparse
work during the entire plan, including new operations. They exclude
verification. Counters perturb timing. The single-sweep approach could
skip only 31,490 of 590,298 changed rays on the block and 280 of 107,508
on the pocket. I dropped it. Counting additional members of equal runs
in the multi-sweep path instead gave 364,514 and 40,358 skipped archive
constructions. The block's gather took 93 ms in that diagnostic.

## Reproduction

Focused dexel tests used base 5a8b962ba on NixOS. For the public edit
driver use d9688d296 plus the change in 9cf983be9 on both sides, then
apply only the two dexel source changes on the candidate. Those revisions
include the section store, the driver and faster ARM fingerprinting.
Build both executables with the project shell. On the M4 Max run four
pairs of separate processes in AB, BA, AB, BA order with timers removed.

```sh
export RAYON_NUM_THREADS=2
cargo run --locked --profile quick -p chipwise --example edit_latency -- 8388608
cargo test --locked --profile quick -p chipwise --test interactive_edits -- --include-ignored
cargo test --locked --profile quick -p chipwise-dexel --lib -- stock::planning::sparse stock::planning::cut_tiles stock::tests stock::pose::tests::turns_replay_the_same_densely_and_sparsely
```

Take the median session row for each measure in milliseconds. Preview
is the first provisional path for the operation in focus. Total sums
planning, verification and post evaluation per row before taking the
median. Each revision also runs on a fresh default engine. Import and
document edits are outside the timer. The first job uses small-pocket.step
on pm728vt, the second tall-block.step on xyza-table.

| Job | Edit | Preview | Plan | Total |
| --- | --- | ---: | ---: | ---: |
| Pocket | Initial | 31.6 → 32.2 | 465.2 → 453.8 | 585.0 → 573.7 |
| | Unchanged | 5.9 → 5.9 | 8.9 → 9.0 | 20.0 → 19.9 |
| | Traversal | 23.3 → 23.4 | 128.1 → 124.9 | 233.1 → 228.7 |
| | Index | 29.2 → 29.0 | 471.5 → 462.0 | 586.1 → 576.0 |
| | Undo | 6.1 → 6.3 | 8.9 → 9.1 | 31.7 → 32.1 |
| | Bottom | 626.6 → 623.9 | 635.5 → 631.6 | 668.4 → 664.6 |
| Block | Initial | 24.8 → 24.4 | 1488.5 → 1439.2 | 1696.0 → 1647.4 |
| | Unchanged | 6.2 → 5.9 | 9.3 → 9.3 | 22.9 → 23.0 |
| | Traversal | 19.2 → 19.2 | 272.3 → 245.0 | 463.8 → 435.9 |
| | Index | 456.5 → 447.5 | 1460.7 → 1423.1 | 1672.0 → 1635.3 |
| | Undo | 6.5 → 6.7 | 9.2 → 9.3 | 61.4 → 62.1 |
| | Bottom | 494.2 → 493.7 | 507.9 → 505.2 | 584.5 → 582.6 |

Block traversal totals ranged from 460 to 465 ms before and 429 to
442 ms after. Its roughing progress-to-preview interval fell from 194.7
to 175.2 ms. The initial plan and index also improved. Bottom previews
remain slow. Four pairs give limited precision for small differences,
particularly on unchanged requests and undo.

The driver checked 96 session results against new engines, including
the index side change and stale verification rejection. In a separate
run I serialized the programs, entry and per-operation stock identities,
final stock identity, replay comparisons, posted files and decisions from
the interactive edits test. All ten records matched the baseline byte
for byte, including changed history and bottom traversal. The focused
dexel tests compare dense and sparse intervals, collisions and volume,
exercise a partial edge tile and reject state equality across different
source IDs, signed zeros and envelopes. These software tests cover
neither display latency nor physical machining.
