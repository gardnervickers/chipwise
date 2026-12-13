# Sharing live stock boundaries after the native contour exceeds its budget

Follow-up to [the native-only experiment](2026-12-13-boundary-reuse.md)
on 17b097f34. The section store remains opt-in. No change to stock
providers, strategy code, collision tests, cut resolution or release.

## Why the block missed

On shared NixOS a temporary timer around the build closure in
[NativeSections::boundary](../../crates/chipwise-stockview/src/commit.rs)
reported 438 ms building 711,532 triangles initially and 439 ms for
the bottom traversal edit after changing top traversal, reversing the
index and undoing the index change. The incoming states had the same
material fingerprint. Both returned no native triangle count. The old
policy only published native contours. The pocket's 658,692-triangle
boundary did have a native count and hit on the last edit. These times
exclude building the mesh's lazy spatial index.

## Equivalence rule

Share a successful live boundary only inside one engine, for a solid
box blank cut on the same grid with the same full material fingerprint.
The [fingerprint](../../crates/chipwise-dexel/src/stock/planning.rs)
covers grid, stock flags, ray envelopes and ordered runs of present and
removed material. This assumes collision resistance and deterministic
contouring within the process. It does not depend on matching output
meshes to decide whether to reuse.

* A box starts with one live interval per ray. Subtracting positive
  lengths never creates touching live runs. This matters because the
  hash joins touching runs of one kind and the faced-box test inspects
  individual live intervals. Bypass mesh seeds, including those whose
  enclosing grid is a box. Cylinders are outside this proof too.
* In [boundary selection](../../crates/chipwise-dexel/src/stock/planning/boundary.rs),
  splitting a removed run between different cutters preserves sample
  votes, including a tie at their shared endpoint. Compression retains
  slices according to the union of removed intervals covering sample
  centres and their transverse coordinates. Coarse votes use only live
  ranges. The selected lattice, its classes and cell order determine
  vertices and triangle order.
* The inherited compression hint can skip a failed attempt. Removed
  intervals persist through later cuts on the same grid. The set of
  changed slices and their neighbours can only grow. If all slices were
  retained or the retained lattice exceeded the budget, that remains
  true. Concurrent attempts can repeat work. A hit need not populate
  that hint or cache contour patches.
* A weak handle cannot retain the geometry after the last view drops.
  Errors stay local. The candidate still needs its own snapshot, scenes,
  cutting history, occupancy and stock read proofs. A shared fallback
  never establishes a native boundary tile proof.

## Checks

Run from the project shell, serially through the shared build wrapper on NixOS.

```sh
export RAYON_NUM_THREADS=2 CARGO_BUILD_JOBS=2
cargo test --locked --profile quick -p chipwise-dexel --lib stock::planning::boundary -- --test-threads=1
cargo test --locked --profile quick -p chipwise-stockview --lib section::samples -- --include-ignored --test-threads=1
cargo test --locked --profile quick -p chipwise --test interactive_edits -- --include-ignored --test-threads=1
cargo run --locked --profile quick -p chipwise --example edit_latency -- 8388608 2
```

## Results on Apple M4 Max

The local project shell used the quick profile and two Rayon threads.
The earlier NixOS diagnostic measured the miss only. None of its timings
enter this comparison. Two alternating rounds switched first position
between a default and an 8 MiB session for each edit. Both were compared
against a new default engine for the same edited document each round.
These are means in milliseconds, default / opt-in. Path is the first
provisional path for the edited operation. Total includes verification
and evaluation of release. Fresh uses the analyzed part. STEP import,
screen rendering and physical machining are outside the comparison.

| Job and edit | Path | Plan | Total | Fresh total |
| --- | ---: | ---: | ---: | ---: |
| Pocket initial | 25 / 31 | 444 / 481 | 573 / 609 | 575 |
| Pocket unchanged | 6 / 7 | 10 / 10 | 22 / 22 | 568 |
| Pocket top traversal | 24 / 24 | 140 / 142 | 251 / 255 | 579 |
| Pocket index | 28 / 25 | 484 / 478 | 604 / 598 | 614 |
| Pocket undo | 6 / 7 | 9 / 9 | 34 / 35 | 573 |
| Pocket bottom | 820 / 616 | 836 / 626 | 871 / 660 | 1107 |
| Block initial | 19 / 22 | 1567 / 1654 | 1788 / 1882 | 1773 |
| Block unchanged | 6 / 6 | 9 / 10 | 24 / 25 | 1760 |
| Block top traversal | 20 / 20 | 491 / 354 | 701 / 557 | 1775 |
| Block index | 483 / 488 | 1543 / 1630 | 1772 / 1855 | 1806 |
| Block undo | 7 / 7 | 9 / 9 | 65 / 66 | 1741 |
| Block bottom | 864 / 486 | 879 / 501 | 960 / 582 | 2174 |

The bottom edit saved 375 and 381 ms through release on the block,
208 and 213 ms on the pocket. The block's initial run cost 134 and
53 ms more and its index edit cost 45 and 122 ms more. Keep this opt-in.
Peak charges to the shared budget were 253,376 and 2,574,800 bytes
respectively for pocket and block. Charges exclude live view geometry,
scratch and allocator overhead. Process peak is unavailable on macOS.

Both sets of 14 focused unit tests and both interactive edit tests passed.
The scaled contour test exercises both sides of the compression threshold
and different inherited hints. The dense test checks triangle order and
vertex bits against an independent uncached mesh, and rejects a native
tile proof on the fallback. A combined top and bottom edit preserved the
incoming material, changed cutting history, agreed with an independent
plan through replay and post, and refused the original verification.
All 48 session outcomes in the table matched their fresh references.

## Native-only control

A separate process ran the same two-pair command on the same Mac with
the production file restored to 17b097f34. The native-only block bottom
edit took 969 / 950 ms through release, saving 12 and 26 ms. The pocket
took 855 / 660 ms. The native-only block initial and index edits took
1,773 / 1,878 and 1,735 / 1,817 ms. Both already carried a penalty.
These separate runs cannot assign the entire difference to one function
or establish tail latency. On the block bottom edit, the native-only
session recorded one store hit and one miss. The box variant recorded
two hits and no misses. Index and payload charges on the block increased
by 1,520 bytes at peak relative to the native-only version.

## Independent roughing and finishing check

Run a scratch copy of [rough_finish_acceptance](../../crates/chipwise/examples/rough_finish_acceptance.rs)
with only the session constructor in main given an 8 MiB section budget.
Leave the fresh constructor in revision unchanged. Original, allowance
edit and undo passed in both mount orientations. Through release, session
versus fresh took 210 / 140, 138 / 132 and 12 / 140 ms aligned, then
196 / 142, 141 / 134 and 12 / 144 ms turned. This is a single sequence
with session first. It confirms agreement and shows the overhead deserves
attention even on small jobs.
