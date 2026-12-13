# Avoiding native contours that exceed the triangle budget

A side index edit changes the stock seen by later operations. On the
indexed block the planner built two large native boundaries, rejected
both, then used the existing coarser contour. The new test predicts
the same budget result from the actual lattice samples before building
vertex maps. It requires no agreement between histories.

## Where time went

One instrumented M4 Max run on 95c2fecb5, two Rayon threads, quick
profile. The side edit comes last in the sweep edit sequence below.
Times in ms. These stages occur within the plan.

| Boundary | Native attempt | Retained slices | Coarse samples | Coarse slabs and join | Triangle geometry and incidence | BVH |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Block side | 142 | 2 | 3 | 31 | 31 | 120 |
| Block bottom | 151 | 5 | 3 | 29 | 30 | 120 |
| Pocket bottom | 40 | — | — | — | 28 | 110 |

Time the native branch of mesh_within, retained_samples, coarse_classes,
contour_in_slabs through join, TriMesh::new from geometry allocation through
vertex_incidence, and BvhData::build. The block's 283 × 241 × 227 native
lattice exceeded two million triangles both times. The fallback produced
730,296 and 712,664 triangles. The pocket's 170 × 156 × 57 grid fit on
the first try with 660,148 triangles. The BVH cost remains.

## Rule and limits

[Mesh traversal](../../crates/chipwise-dexel/src/stock/mesh.rs) slides
four sample classes forward in X. The right four corners become the
next cell's left four. This assumes an immutable lattice throughout the
call, including when the simulator supplies a function. The same empty
padding, corner order, crossing colors and first-encounter order apply.
Cancellation remains checked at each layer during contouring.

The [native patch builder](../../crates/chipwise-dexel/src/stock/planning/boundary/patches.rs)
already holds immutable class bytes for each missing run, including any
shared plane. A table derived from the six tetrahedra counts triangles
for every eight-bit solidity mask. Each tetrahedron emits zero, one,
two, one or zero triangles for zero through four solid corners. The sum
is independent of edge sharing and floating-point coordinates. Skip
the count if even the maximum can fit. Otherwise reject only above
the remaining budget. Concurrent slab construction and the final join
retain their original checks. Unseen later patches may still exhaust
the budget. No new retained data, change to sampling or new fallback.

An early prototype added a count pass without reusing neighboring
samples during emission. It cost 20 ms extra on a synthetic successful
283 × 241 × 227 grid. With shared columns, count and emission took
about 68 ms together versus 123 ms for the original emission alone.
To reproduce this diagnostic in the mesh module, fill the low half of
each axis simultaneously with STOCK and the rest with AIR, then time
layers_fit and contour_bounded separately on the same array, limit
2,000,000. Take medians of three calls, two threads. This grid emits
739,616 triangles. The extra count still costs time on successful runs.

## Edited jobs

Use the driver in docs/research/2026-12-13-sweep-endpoints.md at
46252a363. Compare 95c2fecb5 to that revision plus only the two dexel
file changes. Run the binaries on the same host as above, four pairs
ordered AB, BA, AB, BA. The table gives medians in ms. Total includes
planning, verification and release evaluation. These are software
measurements with default options, excluding import and display.

| Job | Revision | Plan before → after | Total before → after |
| --- | --- | ---: | ---: |
| Pocket | Initial | 425 → 425 | 545 → 545 |
| | Bottom 90° | 211 → 211 | 244 → 244 |
| | Side −90° | 400 → 399 | 517 → 515 |
| Block | Initial | 1412 → 1220 | 1620 → 1426 |
| | Bottom 90° | 175 → 177 | 251 → 254 |
| | Side −90° | 1368 → 1188 | 1581 → 1403 |

The block index ranges through post were 1568–1589 and 1390–1419 ms.
The block bottom edit used an existing boundary. The pocket index edit
built a boundary that fit. The first count-only prototype measured 1365 ms
on the block index in a separate series. The final version retains the
rolling columns to address the successful-grid overhead. The timings
cannot isolate differences of a few milliseconds or bound worst cases.

## Checks

Separate COMPARE=1 runs gave byte-identical comparison output across
builds, including the two additional 45° and 60° edits on each part.
Every revision matched a new engine and rejected stale verification on
the next edit. On NixOS, applying only the dexel change to 5a8b962ba
and using the shared build harness passed 16 mesh and boundary tests
and two simulation tests.

```sh
cargo test --locked --profile quick -p chipwise-dexel --lib -- stock::mesh:: stock::planning::boundary::
cargo test --locked --profile quick -p chipwise-sim --lib -- mesh_stock_keeps encoded_classes_match
```

Tests compare the rolling samples to eight independent corner lookups
and check the predicted limit against actual emission on all 256 cube
masks, the exterior layers, mixed classes and thin grids. Existing tests
exercise partial patch retention, coarse containment and the dense and
encoded simulation meshes.

## Process memory

Separate AB and BA runs of the same binaries under macOS
`/usr/bin/time -l`, COMPARE unset, two Rayon threads, reported maximum
resident set sizes of 947 and 988 MiB before and 911 and 936 MiB after.
Peak memory footprints were 412 and 410 MiB before and 393 and 386 MiB
after. These include both jobs and all active caches. They do not measure
the allocation cost of a single contour. The count uses a static 256-byte
table and per-worker scalars, with no second class lattice.

## Combined candidate

Repeat the d52e9d9f1 experiment in docs/research/2026-12-13-planning-composition.md
with the 95c2fecb5 clearance change and this contour change. All 24
records of motion, stock fingerprints, replay fields, decisions and
programs matched 5a8b962ba byte for byte. The independent
rough_finish_acceptance edits passed through post in 117 and 121 ms
in the two orientations. Means of two sessions follow. The prior
combined numbers use a separate run before the contour change.

| Block side edit | Linked preview (ms) | Through post (ms) |
| --- | ---: | ---: |
| Default | 417 → 326 | 1571 → 1400 |
| 8 MiB reservation | 420 → 329 | 1602 → 1424 |

With the reservation, block top and bottom edits took 436 and 249 ms
through post. Without it, 631 and 511 ms. The reservation remains
opt-in. Neither path changes the provider contract or release checks.
