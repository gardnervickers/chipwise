# Counting 64 contour cells together

An indexed block edit spent 121 ms on the first boundary mesh in a
diagnostic M4 Max run. Of that, 88 ms went into creating the contour,
including 22 ms sampling the native lattice and 38 ms checking the native
triangle budget. The native surface did not fit. The check saves the
cost of emitting a mesh that will be discarded, but takes time on the
critical path of a superseded request.

In the corresponding packed trace, the budget check took 4.8 ms and the
whole mesh took 87 ms. Sampling took 21.5 ms, the coarse fallback took
25.3 ms and mesh conversion and validation together took 32.6 ms.
These are nested wall timers in one diagnostic run per version around
layers_fit, sampled_classes, coarse_bound, boundary::mesh and the stock
model's mesh call during the block's 25 ms case. Timed pairs below used
uninstrumented binaries.

## Exact count

In the [six-tetrahedron decomposition](../../crates/chipwise-dexel/src/stock/mesh.rs)
each tetrahedron contains corners 0 and 7 and an edge of the six other
corners in cyclic order. A tetrahedron with 0, 1, 2, 3 or 4 solid vertices
emits 0, 1, 2, 1 or 0 triangles. Let D be the solidity difference between
each ring vertex and corner 0.

* If 0 and 7 agree, each set D contributes two triangles across its two
  incident tetrahedra.
* If 0 and 7 disagree, each tetrahedron emits one triangle plus one
  more where the ring changes solidity. A closed ring has as many
  rises as falls. Count twice the set D bits followed by an unset bit.

The same expression handles 64 independent cubes per word. Rows carry
one X neighbour across word boundaries. The closing air sample is needed
even when the width is an exact multiple of 64. Use the same solid
classes, immutable sampled patch, limits and exterior padding as emission.
The comparison remains inclusive. No additional lattice buffer or
retained data. This changes only the count before slab allocation.

The existing test compares budget decisions with emitted triangles
across all 256 one-cube masks and slab boundaries. New tests compare
counts and the exact limit and limit minus one on widths 63–65 and
127–129, using partial planes and all five class labels.

## Measurements

Compare 565a2b1c5 with d56c862ce using the
[sweep driver and fresh checks](2026-12-13-sweep-endpoints.md#reproduce).
Quick profile, two Rayon threads, four paired processes per host in
AB, BA, AB, BA order. The table gives medians in ms through release
evaluation and the median paired change. The shared NixOS host had
variable load. In particular the four Ryzen block side changes were
−458, −80, −43 and −100 ms. The difference of medians overstates the
typical saving there.

| Host | Input | Before | After | Paired change |
| --- | --- | ---: | ---: | ---: |
| M4 Max | Block initial | 1410.7 | 1345.7 | −66.0 |
| M4 Max | Block side index | 1372.5 | 1317.2 | −53.1 |
| M4 Max | Pocket initial | 561.6 | 560.3 | −0.6 |
| M4 Max | Pocket side index | 532.3 | 532.2 | −0.5 |
| Ryzen 5950X | Block initial | 2452.9 | 2339.2 | −104.7 |
| Ryzen 5950X | Block side index | 2584.8 | 2336.1 | −90.0 |
| Ryzen 5950X | Pocket initial | 1009.5 | 990.7 | −12.8 |
| Ryzen 5950X | Pocket side index | 940.5 | 923.2 | −20.9 |

All ten cases per host including the three bottom edits on each job
fell within the [5% neutral band](../benchmarks.md) for total time.
The block initial and side edits improved in every pair on both hosts.
The pocket fits its native budget and is a neutral control. On each
host the two comparison streams matched byte for byte, all ten jobs per
build matched a fresh engine, and posting refused stale verification
after every edit. These are simulation results only.

For isolated counting, use the [successful box diagnostic](2026-12-13-contour-budget.md)
with the scalar sum and layer_triangles in one binary, alternating first
position each call. Discard one pair and take the median of five pairs.
Both counted 739,616 triangles. M4 Max time went from 17.4 to 4.7 ms.
An earlier version stored the entire packed lattice and ran in 2.7 ms,
at a cost of 2,188,280 temporary bytes on that grid. The rolling version
uses only the current and previous row words per worker.

## Supersession

[Replacement edits](2026-12-13-interrupted-index.md#reproduce) used the
same M4 Max builds and four alternating process pairs. Every replacement
matched a fresh engine and rejected stale evidence. For the 25 ms block
case, median time from cancellation to first replacement path changed
from 122.6 to 83.4 ms and through release evaluation from 687.7 to
641.5 ms. The timer actually fired 28.1 versus 35.0 ms after the
draft, so part of the smaller wait came from a later request.
At 100 ms, preview changed from 44.1 to 30.5 ms.

The pocket's early wait stayed near 98 ms, with preview at 120 ms.
At 100 ms its median preview regressed from 22.9 to 24.6 ms, including
one 82.6 ms observation after a 61.6 ms cancellation wait. Fixed delays
can fall on different sides of a stage transition. The cause of that
outlier is unconfirmed. Across the eight cases the paired comparison
classified three previews as faster, four neutral and one slower.
No release case regressed beyond the 5% band. Four pairs do not
establish a bound or a reliable percentile.
