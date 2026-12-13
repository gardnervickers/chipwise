# Native boundary reuse across edited stock histories

Private experiment based on 920153138 with the clearance lifetime fix
from 9d84a32e7. No strategy, stock provider, UI or default budget changes.

## The observed miss

The [edit driver](../../crates/chipwise/examples/edit_latency.rs) changes
top traversal by 90°, reverses the index, undoes that change and then
changes bottom traversal. On both jobs the bottom edit reused the first
three paths but spent about 1.55 s in the changed operation. Profiling
the warm plan at 499 Hz with Linux perf on shared NixOS found 893 pocket
and 1,000 block user CPU samples. The top frame included chipwise_contact
in 49% and 35%, chipwise_geom in 20% and 19%, and chipwise_dexel in 8%
and 31%. Generic symbols may contain multiple crate names. These are
sampling clues, not wall-time fractions.

The bottom operation still had a different input snapshot after the top
edit even though the material fingerprint at bottom entry matched its
original value. The cutting history changed. In a diagnostic that edited
the bottom immediately after the top, the stock boundary took 152 ms on
the pocket and 456 ms on the block, before building its spatial index.
Changing the side index also changed the material. Editing only the
bottom repeatedly kept the snapshot and already shared its mesh.

## Rule and limits

The native contour uses grid coordinates and the three ray votes at each
sample. [The material fingerprint](../../crates/chipwise-dexel/src/stock/planning.rs)
names the grid, stock flags, envelopes and ordered live and removed ranges.
Joining adjacent runs of one kind preserves the vote including at a common
endpoint. Under deterministic contouring and collision-resistant keys
this suffices for the native mesh and triangle order. Only a successfully
built native contour can publish a weak handle. The native branch precedes
compression and coarse fallback. Equal keys therefore select the same
native branch on a hit. Exclude analytic, empty and faced boxes, budget
failures, compressed contours and coarse meshes. Keep all history, scenes,
occupancy, bounds, source logs and clearance answers local to the view.

The index shares the engine's existing opt-in section LRU, charging the
weak entry and the inline Arc allocation it can keep after expiry. Strong
references belong to live views. Concurrent misses can compute twice.
Expired entries miss and allow replacement. Tests compare exact vertex
bits and triangle order to a separate build and check the current floor
answer for incompatible histories, two owners, parallel readers, missing
owners and failure. No persistent geometry store is created.

## Negative result

The first prototype asked for the native triangle count after building
the mesh. The block had no usable native entry. Rechecking the budget
could contour the same stock again. With internal timing on, two paired
rounds gave the following mean times through release evaluation in ms.

| Edit | Default | First prototype |
| --- | ---: | ---: |
| Pocket bottom | 1814 | 1379 |
| Block bottom | 1699 | 1980 |
| Block initial | 2967 | 3443 |
| Block index | 3008 | 3550 |

The [patch store](../../crates/chipwise-dexel/src/stock/planning/boundary/patches.rs)
now records the count or exhausted native budget after parallel contouring,
even if it retained no slabs. Every successor starts without that fact.
A simultaneous count and mesh may do redundant work. Recording a result
does not wait for other contour tasks.

## Corrected comparison

From the workspace root in the project shell, run commands serially
through `../bin/chipwise-build` on shared NixOS.

```sh
export RAYON_NUM_THREADS=2
cargo test --locked --profile quick -p chipwise-dexel --lib -- stock::planning::boundary --test-threads=1
cargo test --locked --profile quick -p chipwise-stockview --lib -- section::samples clearance::lazy_tests --include-ignored --nocapture --test-threads=1
cargo test --locked --profile quick -p chipwise --test interactive_edits -- --test-threads=1
cargo run --locked --profile quick -p chipwise --example edit_latency -- 8388608 2
```

Shared host, two alternating rounds, internal timing off. Means in ms.
Each pair compares default / 8 MiB reserved from cut tiles for sections
and weak handles. Preview is the first provisional path for the operation
of interest. Total includes planning, verification and release evaluation.
Fresh uses an independent default engine with the analyzed STEP part.
Import, engine construction, display and machining are outside the timing.

| Job and edit | Preview | Plan | Total | Fresh total |
| --- | ---: | ---: | ---: | ---: |
| Pocket initial | 40 / 44 | 696 / 738 | 938 / 978 | 942 |
| Pocket unchanged | 8 / 8 | 12 / 12 | 24 / 24 | 937 |
| Pocket angle | 36 / 37 | 201 / 198 | 405 / 403 | 951 |
| Pocket index | 44 / 41 | 780 / 766 | 999 / 984 | 1017 |
| Pocket undo | 9 / 9 | 13 / 13 | 46 / 45 | 938 |
| Pocket bottom | 1551 / 1237 | 1576 / 1250 | 1636 / 1310 | 2032 |
| Block initial | 25 / 29 | 2394 / 2413 | 2773 / 2794 | 2827 |
| Block unchanged | 7 / 7 | 11 / 11 | 29 / 29 | 2841 |
| Block angle | 27 / 29 | 756 / 400 | 1117 / 752 | 2871 |
| Block index | 789 / 782 | 2543 / 2578 | 2926 / 2967 | 3063 |
| Block undo | 8 / 8 | 12 / 12 | 101 / 101 | 2955 |
| Block bottom | 1583 / 1562 | 1604 / 1582 | 1739 / 1721 | 3774 |

Pocket bottom saved 332 and 318 ms through release. The earlier
section-only comparison on 920153138 saved 27 and 4 ms in separate runs.
The combined run cannot attribute every millisecond to geometry sharing.
The block angle win already existed with sections alone. Block bottom
saved only 10 and 25 ms. Block index cost 9 and 72 ms more and the
pocket initial run cost 68 and 12 ms more. Keep the feature opt-in.
Peak index plus payload charges were 253,064 bytes on the pocket and
2,573,272 on the block. These numbers exclude geometry owned by live views.

The isolated boundary test alternates six times among an uncached view,
an unavailable weak entry and a live owner. Median times for a nearest
boundary query on a slotted box were 74.28, 73.80 and 0.038 ms respectively.
The material fingerprint and slab cache are warm on repeated reads.
Each request receives a fresh view. The test checks mesh equality and
pointer identity. These measurements establish no speedup for a cold mesh.

All 13 dexel boundary tests and 17 focused stock-view tests passed, as
did the edit matrix. Each of 48 session results was checked against one
of 24 fresh results, including stock side, path, release, posted files and
refusal of stale evidence. The comparison measures simulation only.
