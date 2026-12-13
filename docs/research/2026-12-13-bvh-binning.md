# One-pass BVH binning experiment

Keep the existing per-axis builder. One-pass binning reduced index-edit
latency on the M4 Max and increased it on the x86-64 Ryzen 9 5950X. The
experimental code remains at `bcac209cf1a6a13e5c67cded48d368bb719ba96b`
on `codex/interactive-bvh-build`. To reproduce it on the landed
contour change (`1eaeed1bc1`), apply this delta in an isolated checkout.

```sh
git diff bcac209cf1^ bcac209cf1 -- crates/chipwise-geom/src/bvh/build.rs | git apply
```

A side index edit rebuilds two [block boundaries](2026-12-13-contour-budget.md).
The old surface area heuristic scanned the same primitive slice separately
for each varying axis at each split. Accumulate three independent histograms
in one pass, then score them in the original order. Each bin still receives
exactly the same bounds in the same order. The same first minimum wins.
A partition swap can be omitted only when its two indices coincide. The
median fallback, depth guard, parallel joins and traversal remain unchanged.

This work is local to [building the index](../../crates/chipwise-geom/src/bvh/build.rs).
It adds two twelve-bin arrays of temporary storage (1,344 bytes on the
test host) and two axis descriptors. The tree holds no new data. It neither
changes stock dependencies nor makes reuse or release decisions.

## M4 Max isolated builder

Apple M4 Max, quick profile, two Rayon threads, baseline aaedd5811. From
the side edit in the [sweep driver](2026-12-13-sweep-endpoints.md), save
each primitive's min and max XYZ as little-endian f64 before BvhData::build
calls build_node. Restore centers with bounds.center() and triangle IDs
by enumeration. Reset the input slice and clear the node vector outside
each timer. Call build_node with start and depth zero, leaf size four and
parallel enabled. Medians of five warm runs after one discarded run in ms.

| Input | Triangles | Before | After |
| --- | ---: | ---: | ---: |
| Block side | 730,296 | 112.9 | 86.4 |
| Block bottom | 712,664 | 109.6 | 84.3 |
| Pocket bottom | 660,148 | 103.9 | 78.8 |
| Scattered boxes | 160,000 | 25.9 | 27.2 |

For the scattered case start a wrapping u64 at 123456789. Advance by
multiplying by 6364136223846793005 and adding one before each sample.
Divide the upper 53 bits by 2⁵³. Take three samples for the minimum
and add the next three times 0.01 for the maximum. This synthetic input
slowed by 5%. Switching to separate scans below 32 or 256 primitives
still cost 27.4 or 26.9 ms and reduced the stock gains. Computing only
scalar suffix costs gave little further benefit on stock and slowed
scattered boxes to 28.1 ms with fused binning. Neither variant is included.

## M4 Max complete edits

Same host and profile, default options. Use the sweep driver at 46252a363
on aaedd5811 before and after the builder change. Run each binary once with
COMPARE=1, compare stdout with cmp, then run without COMPARE in AB, BA,
AB, BA order. Each process owns a fresh engine per part and edits it in
sequence. Medians in ms. Total includes planning, verification and posting.
It excludes STEP loading, authoring and comparisons. No preview timing
was collected here.

| Part | Edit | Plan | Total |
| --- | --- | ---: | ---: |
| Pocket | Initial | 427 → 403 | 547 → 522 |
| | Bottom 90° | 216 → 215 | 248 → 248 |
| | Bottom 45° | 128 → 128 | 161 → 161 |
| | Bottom 60° | 81 → 81 | 114 → 114 |
| | Side −90° | 400 → 374 | 517 → 490 |
| Block | Initial | 1,224 → 1,170 | 1,431 → 1,378 |
| | Bottom 90° | 177 → 177 | 254 → 253 |
| | Bottom 45° | 65 → 65 | 143 → 143 |
| | Bottom 60° | 73 → 74 | 152 → 152 |
| | Side −90° | 1,186 → 1,133 | 1,399 → 1,344 |

Side totals ranged from 516–522 to 489–492 ms and 1,395–1,400 to
1,343–1,355 ms respectively. Bottom edits keep the incoming boundary.
Four runs on one host give limited precision.

For a separate differential check, compile the old build.rs inside a
test module. Build each of the four isolated inputs serially there and
in parallel with the change. All 1,422,352 nodes matched by bounds bits
and child or leaf offsets and counts. Primitive order and bounds bits
matched throughout. The edit driver compared each revision to an
independent fresh engine, refused stale evidence and produced identical
comparison output across builds. These are software checks only.

The held-out rough_finish_acceptance example passed in both orientations.
The allowance edits produced first useful linked motion in 71 and 70 ms
and reached release in 119 and 120 ms respectively (single run). These
are candidate timings only. The example also checked undo against fresh.

## x86-64 verification

NixOS on an AMD Ryzen 9 5950X, quick profile, two Rayon threads and
default engine options. The shared build wrapper ran one low-priority
job at a time for this experiment. The baseline was landed
`1eaeed1bc1`. The candidate applied the same builder change described
above. Run the same sweep driver for one comparison of each build
against its own fresh engines. Check baseline and candidate output with
`cmp`. Then run six timing pairs alternating AB and BA. All ten edit
comparisons matched byte for byte across builds, and posting with stale
verification was rejected after edits.

| Part | Edit | Plan (ms) | Through post (ms) |
| --- | --- | ---: | ---: |
| Pocket | Initial | 725.4 → 739.9 | 969.6 → 999.0 |
| | Bottom 90° | 384.3 → 390.7 | 445.9 → 454.1 |
| | Bottom 45° | 229.4 → 229.4 | 291.3 → 293.2 |
| | Bottom 60° | 139.9 → 140.9 | 202.3 → 204.1 |
| | Side −90° | 686.6 → 692.9 | 916.5 → 932.9 |
| Block | Initial | 2,107.3 → 2,128.3 | 2,495.4 → 2,516.7 |
| | Bottom 90° | 296.9 → 301.4 | 431.2 → 435.9 |
| | Bottom 45° | 99.3 → 102.3 | 239.9 → 246.2 |
| | Bottom 60° | 114.4 → 115.9 | 258.6 → 259.8 |
| | Side −90° | 2,113.4 → 2,139.8 | 2,516.5 → 2,558.5 |

These are medians by build and edit. Side-edit release took longer in
five of six pairs on both coupons. The shared host ran other jobs
during some trials. Small changes on edits that keep the boundary were
within the observed run-to-run variation.

Compile the original builder as a test module alongside the candidate.
Use the same three stock fixtures and the 160,000 scattered boxes above,
resetting input and node storage outside the timer. Time both builders
with parallel construction enabled for one discarded warmup pair and
eight measured pairs alternating order. Medians follow.

| Input | Before (ms) | After (ms) |
| --- | ---: | ---: |
| Block side | 134.6 | 142.5 |
| Block bottom | 138.1 | 143.1 |
| Pocket bottom | 125.0 | 131.2 |
| Scattered boxes | 41.5 | 44.0 |

The candidate was slower in every isolated pair on all four inputs.
An additional serial build with the original code matched all 1,422,352
nodes from the parallel candidate, including bounds bits, child or leaf
offsets, primitive order and center and bound bits. The x86-64 timing
regression on the same stock workloads that improved on the M4 Max
leaves the per-axis builder in place.
