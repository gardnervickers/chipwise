# Run 34b — committed bites

**Result.** Both Manifold L2 bridges cleared. Mold L11 cleared 71.701 of 83.259 mm². The flag-on candidate missed the coupon, whole-schedule production and stock-shape acceptance. The default path payload matched in all 64 coupons, four isolated levels and 37 whole-schedule levels. Both stock-shape replay payloads also matched on all 41 tested default sections.

Baseline is `bff91bf1` with `S5_BITES=1`. Default-parity comparisons use the same commit with the flag unset. Both candidate sides use the same release executable `14447b6a0670c1fea321ba945c9622a43d8bc1db4cb59b05eb1ef1ff627f4f97` and single-threaded planner processes. Separate gate jobs run concurrently, so planning seconds are elapsed measurements. The cached production camcheck has SHA-256 `c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3`. The production source, post, and frozen model scopes match the build used to cache that executable.

## Budget, certificate and cleanup

The focused wavefront checks passed 4 tests and the focused evaluator checks passed 26. Each group had one expected ignored fixture test.

- The heading allotment belongs to a connected leftover patch. Fine leftover cells determine the allotment, up to the same cap for every patch. The planner orders targets by size and geometric centroid, gives each bordering commit a ceiling-divided share, and leaves the unspent portion for the next border. A free-heading try reserves a full 144-probe turn at the two step lengths. The search records a work-limit stop when a full try is unavailable. The old normal budget was `3 * limit / 4`, which evaluated to zero when one probe remained and stalled 139 late calls. The candidate uses `limit - limit / 4` with a full sweep reservation, and records any unusable tail.
- The old bite check used the world-aligned stock replay for angular load. The independent evaluator uses a seam-attached R/64 frame, reflection-aware climb, floor clipping, a recent analytic-sweep queue, and angular refinement near the ceiling. The lattice and chronology phases can move actual stock samples across the chord or between angular bins. The planner now shares the evaluator's angular replay, explicitly keeps the exact chronological scheduled-stock check, and stamps accepted cuts before continuing. Posting repeats the shared proof against the emitted prefix. Ordinary cut checks retain their previous entry points.
- Old cleanup selected zero merges because proximity and a similar initial heading did not supply a legal connector turn. Of 792 adjacent posted bite pairs, 461 were at most a step apart, and 28 also passed the old initial-heading screen. Zero passed both actual R/4 connector turns. Candidate cleanup tries an actual connector against geometry and stock, considers longer cuts during re-planning, and keeps the result only if it covers the trial footprint within its fed length.
- The width rule uses R/4 for thin pieces, tries an ordinary widened cut before a recorded allowance, and tries a narrower cut when that would leave a full next bite. Local depth from 1.25 to 2 nominal bite widths guides the last two widths toward half the depth each. Stations sweep clearly tapered targets from the wider end. Local width sampling uses three cutter-relative rays. The connected check also replays the proposed strokes against live section stock near the touched path. A single-chord bite requires a load refusal at its continuation and carries the applicable limit in the receipt. Heading probes score incremental target counts and reuse certificate entries. The connected shape checks still traverse the sparse mask for shortlisted strokes, so their cost grows with the patch.
- Both missing coupons were present on the fetched branch. Only the two `wall_wedge` corpus entries and their shared generator were copied. The fetch went to a scratch mirror because the sandbox could read but could not write the worktree's shared Git directory.
- The scout is still necessary with the current commit interface. The actual stop locates the final leftover after the usable bordering pass may have left. A first-refusal trigger would suffice if it were still on that pass. For earlier borders, the smaller replacement for the full scout is a checkpoint at each candidate border and replay of the affected suffix after the first refusal. That would need access to the stock, path, and pass-queue state at that checkpoint.

### Archived certificate witnesses

| Witness | Old bite certificate | Shared evaluator-frame certificate |
| --- | ---: | --- |
| o rotate chord 6048 | 45.5° accepted | 52.0° at the normal check. Needs a recorded allowance. |
| o rotate chord 6383 | 43.5° accepted | Wrong direction, including at the allowance setting |
| Mold L11 pre-post 20204 | 50.0° accepted | 50.2890625° refined load. Refused at the 50.130295599° normal ceiling. |
| Mold L11 pre-post 22883 | 50.0° accepted | 50.16015625° refined load. Refused at the same ceiling. |

The Mold witnesses account for 0.062500002471 mm and 0.062500000862 mm in separate trials. Both were bite chords. Their reporting bins were still 50.0° in the evaluator frame. Normal-limit refinement is the check that would have prevented the old planning acceptance.

### Remaining orientation witness

The independently reconstructed e-rotate path measures 0.046908 → 0.650305 mm of wrong-direction cutting and 1.480337 → 2.139870 mm of unrecorded above-normal cutting. In the candidate, the bite chords contribute 0.468750 mm wrong and 0.700000 mm high. Changed ordinary chords contribute 0.181555 mm wrong and 0.140813 mm high. Existing ordinary edges account for the remaining 1.299057 mm high. The separate continuous swept-capsule probe confirms wrong-side stock on three bite chords and 51.0° on a fourth. The world-lattice replay computes the length figures with its own sampled and aged stock. Its capsule-stamped lattice is a corroboration, and the continuous probe is a separate measurement.

A scratch experiment required both frame certificates on every bite. On e rotate its residue was 16.479 mm², compared with 14.845 mm² residue in the frozen candidate and 93.568 mm² in the baseline. Its independent replay found zero bite violations, 0.160351 mm wrong and 1.361557 mm high overall. The remaining wrong-side samples were on changed ordinary chords. This experiment did not satisfy the before/after direction gate and is separate from the gated executable.

### Shared stepping entry point

```rust
Search::certified_step(
    &mut self,
    stock: &Stock,
    request: Request<'_>,
) -> Result<Offer, Refusal>
```

`bite_step.rs` owns the function, the request, and the typed outcome. `Search::new(level, limit)` binds the legal centre domain. The request supplies pose, a free or directed geometry-relative heading prior, aim, and allowance policy. The optional target scores stock removal and can be omitted by a field-guided caller. The function offers one certified chord and leaves stamping to the caller. `bites.rs` uses it for continuation and width changes. Its seed trials use the same core with a shortlist to compare predicted removal per fed length. Station order, chaining and retrace stay outside the shared function. A scratch build used the original direct shortlist selection at both new call sites. On e base it produced byte-identical serialized path fields with the opt-in plan containing 19 bite blocks and with the default plan containing none.

### Raw coupon link check

The unposted coupon evaluator checks all fed travel with an inflated disc. On e base all 569 reported inflated contacts were exact retraces of earlier cutting edges. The nominal-radius replay found zero live-stock contacts on those 569 chords. Across all 64 candidate paths, all 24,300 bite link chords repeated earlier cut edges. All 19,496 raw inflated warnings were on those retraces, including 25 also reported by the sampled nominal-radius raster. The raw counts are retained in the coupon tables. Whole schedules use production camcheck, with bite-block retrace validation against an earlier full-height swept edge.

### Hooks and source audit

- `plan/wavefront/mod.rs` registers the new shape module. The existing flag gate and commit call sites are unchanged.
- `plan/motion.rs::Planned::post_motion` has one gate for a tagged bite block. It passes the emitted prefix to the shared angular check while retaining the scheduled-stock check. Ordinary posting follows its existing branch.
- `plan/wavefront/arrival.rs::Replay::bite_state` supplies the current chronological replay to the bite driver. The evaluator reuses the angular verifier, the sweep cache, and the raster disc spans through `eval.rs`, `eval/angular.rs`, and `eval/grid.rs`. Focused parity tests live in `eval/tests.rs`.
- `bites.rs`, `bite_mask.rs`, `bite_step.rs`, and `bite_shape.rs` hold the planner changes. `coupons.rs` adds t and u. The production-source diff was empty. The split gate remains disabled.
- The planner and runtime evaluator diff has no fixture-name, level-index, dimension or patch-coordinate matches. The intentional test inputs and coupon geometry are excluded from the planner literal check.

## Fixed patch coverage

Areas are R/64 residue inside the frozen Run 33c masks. Removed area is the before-minus-after change.

| Scope | Patch | Before residue mm² | After residue mm² | Default residue mm² | Kernel residue mm² | Area removed mm² |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| isolation | Manifold L2 bridge 1 | 14.001 | 0.000 | 14.001 | 0.000 | 14.001 |
| isolation | Manifold L2 bridge 2 | 11.206 | 0.000 | 11.206 | 0.000 | 11.206 |
| isolation | Mold L11 pinch | 83.259 | 11.558 | 83.259 | 0.000 | 71.701 |
| whole | Manifold L2 bridge 1 | 14.001 | 0.000 | 14.001 | 0.000 | 14.001 |
| whole | Manifold L2 bridge 2 | 11.206 | 0.000 | 11.206 | 0.000 | 11.206 |
| whole | Mold L11 pinch | 83.259 | 11.558 | 83.259 | 0.000 | 71.701 |

### Isolation findings

Chronological R/64 replay attributes 12.902 and 10.652 mm² of the two Manifold bridge clearances directly to emitted bites. Later or ordinary cuts complete the remainder. For the Mold pinch, emitted bites remove 52.233 mm² and other cuts provide the remaining 19.468 mm² gain. All three comparisons reproduce the frozen residue receipts. The pinch still contains a 10.872 mm² connected remnant and another 0.686 mm² in smaller pieces. The relevant emitted blocks recorded 36 local strip refusals. The nearby gap records also include an exhausted patch allotment. Those receipts do not assign the entire remnant to one stop.

The Manifold L2 isolation increases independent unrecorded above-normal length by 0.070232376 mm. The witness is an ordinary chord at the same coordinates and load as in the flag-off path. The other above-normal chord already appears in the old flag-on path. The isolated Mold L11 and L12 paths have zero independent wrong-direction and unrecorded above-normal length. On Mold L4 the candidate falls back to the default path and leaves 66.823 mm², compared with zero in the old flag-on path.

### Whole-schedule findings

Bracket passed all six production checks with exit 0 and matched both independent angular lengths on seven levels. Its residue rose from 11.127 to 19.301 mm², with fewer tiny moves and less non-cutting time.

Mold matched both independent angular lengths on all 18 levels. Production camcheck exited 101 for 142 omitted cut chords, all on L12. The other five production checks were zero. The exact-sweep replay refused 73 bite cut chords at source 16132 (19.500 mm) because the preceding floor sweep was absent from the emitted path. It refused 64 at source 16346 (16.313 mm) because posting did not preserve the committed entry and return station. Five ordinary chords were also omitted: one failed the climb or engagement recheck and four lacked a certified arrival. Mold's fixed L11 pinch retains 11.558 mm².

Manifold matched the independent direction length on all 12 levels. On L2, the ordinary cut reappearing from the default plan adds 0.070232376 mm above normal compared with the old flag-on plan. The other 11 levels match both lengths. L6 drops three ordinary cuts (0.660367 mm) for lack of a certified arrival. All 24 L6 bite blocks post.

Manifold's production camcheck exited 101. Five production checks were zero, three cuts were omitted, and non-cutting time rose from 943.173 to 1,115.886 s against the kernel's 844.841 s. Its whole-schedule residue fell from 904.447 to 453.850 mm² against the kernel's 954.448 mm². The trial clears both fixed bridges while missing the schedule-level acceptance.

The opt-in paths still have nonzero sliver area, cleanup passes, and proud wall length. Bracket's final sliver area rose from 11.13 to 19.30 mm². Mold's rose from 124.15 to 199.03 mm², and proud wall length grew from 489.94 to 522.15 mm. Manifold's sliver area fell from 165.15 to 155.49 mm², with 44 more components. Its proud wall length fell from 265.92 to 204.30 mm. The report tables also show the kernel and default-path figures.

## Coupon summary

Both flag states ran all 64 cases. The default path payload was byte-identical in all cases. With the flag on, 40 of 64 residues held or improved and 16 of 64 passed all raw motion checks, down from 29 of 64. The independent length gate held on 59 of 64, with both measurements exactly equal in 58. Both lengths were zero on 57 cases, compared with 59 in the baseline. The same input bytes were used in all four plan sets.

| Case | Wrong-direction mm | Unrecorded above-normal mm |
| --- | ---: | ---: |
| e rotate | 0.046908 → 0.650305 | 1.480337 → 2.139870 |
| o rotate | 0.146682 → 0.146682 | 1.145967 → 1.677217 |
| u rotate | 0 → 0.187500 | 0 → 0.250000 |
| u mirror | 0 → 0.093750 | 0 → 0.156250 |
| r rotate | 0.208529 → 0.093750 | 0.523604 → 0.884338 |

There were 2,747 emitted single-chord bites on the flag-on coupons, compared with 1,612 before. Every emitted single chord carries its continuation engagement limit. Among 4,652 adjacent bite pairs, 2,985 were within one step, one passed the actual curvature test, and zero merged.

## Coupon gates

All rows use the same coupon transform inputs before and after. Cutting and non-cutting seconds use independent section timing on these unposted coupons. Crossings are telemetry. Gate changes show every nonzero independent motion check.

### e-one-boss

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | 116.587 | 62.692 → 18.369 | 118.190 → 116.639 | 79.603 → 80.564 | 570 → 648 | 21 → 21 | 0.2663 → 0.2720 | 89.149 → 63.944 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=298 → uncleared_link_chords=569 | match |
| rotate | 124.708 | 93.568 → 14.845 | 115.915 → 120.610 | 74.895 → 84.876 | 301 → 715 | 0 → 34 | 0.2731 → 0.3897 | 60.711 → 64.825 | 0.046907946 → 0.650304523 | 1.480337128 → 2.139870166 | zero → uncleared_link_chords=587 | match |
| shift | 94.808 | 62.692 → 18.369 | 118.190 → 116.639 | 79.603 → 80.564 | 570 → 648 | 21 → 21 | 0.2663 → 0.2720 | 89.208 → 63.842 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=298 → uncleared_link_chords=569 | match |
| mirror | 117.255 | 139.210 → 15.627 | 114.366 → 114.223 | 74.122 → 81.365 | 302 → 736 | 0 → 31 | 0.4320 → 0.6912 | 88.619 → 76.626 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=818 | match |
| double | 491.168 | 250.770 → 73.477 | 222.869 → 219.660 | 118.062 → 119.666 | 570 → 648 | 21 → 21 | 0.2663 → 0.2720 | 88.332 → 64.642 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=298 → uncleared_link_chords=569 | match |
| wall-plus | 104.880 | 133.146 → 15.724 | 117.009 → 121.018 | 76.291 → 87.062 | 309 → 811 | 0 → 36 | 0.2386 → 0.4226 | 88.421 → 98.755 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=872 | match |
| wall-minus | 775.969 | 113.062 → 100.617 | 96.313 → 96.362 | 66.321 → 67.766 | 571 → 467 | 34 → 12 | 0.2339 → 0.0722 | 30.520 → 30.099 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=444 → uncleared_link_chords=421 | match |
| dump | 845.991 | 138.278 → 25.339 | 97.446 → 97.407 | 59.108 → 65.766 | 216 → 684 | 0 → 22 | 0.2824 → 0.4952 | 23.270 → 21.887 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=673 | match |

### o-boss-bridge

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | 170.631 | 154.644 → 78.451 | 114.103 → 121.910 | 71.001 → 84.852 | 286 → 979 | 0 → 99 | 0.4944 → 0.5361 | 71.757 → 101.623 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=838 | match |
| rotate | 180.633 | 154.644 → 101.347 | 114.103 → 117.776 | 71.001 → 79.286 | 286 → 751 | 0 → 30 | 0.4944 → 0.5205 | 71.100 → 105.339 | 0.146681533 → 0.146681533 | 1.145966824 → 1.677216821 | zero → uncleared_link_chords=529 | match |
| shift | 178.506 | 154.644 → 78.451 | 114.103 → 121.910 | 71.001 → 84.852 | 286 → 979 | 0 → 99 | 0.4944 → 0.5361 | 72.085 → 101.331 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=838 | match |
| mirror | 144.483 | 122.062 → 56.013 | 114.362 → 120.042 | 74.458 → 85.873 | 528 → 1137 | 31 → 62 | 0.5064 → 0.6964 | 122.622 → 93.475 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=339 → uncleared_link_chords=1124 | match |
| double | 697.148 | 618.574 → 313.805 | 216.431 → 229.047 | 104.521 → 124.816 | 286 → 979 | 0 → 99 | 0.4944 → 0.5361 | 71.847 → 96.948 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=838 | match |
| wall-plus | 180.633 | 93.973 → 62.147 | 113.012 → 120.504 | 80.435 → 87.410 | 921 → 1165 | 79 → 97 | 0.6506 → 0.7605 | 118.803 → 93.335 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=754 → uncleared_link_chords=1076 | match |
| wall-minus | 170.692 | 194.142 → 123.407 | 108.429 → 113.851 | 66.798 → 75.788 | 274 → 683 | 0 → 25 | 0.2814 → 0.2980 | 78.251 → 100.236 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=532 | match |
| dump | 149.695 | 153.378 → 66.929 | 114.851 → 122.620 | 72.036 → 87.030 | 283 → 1197 | 0 → 139 | 0.6868 → 0.7068 | 68.262 → 89.283 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=989 | match |

### t-wall-wedge-30

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | — | 269.780 → 269.868 | 20.153 → 20.129 | 11.954 → 11.909 | 46 → 44 | 53 → 53 | 0.0000 → 0.0000 | 7.259 → 4.036 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=2 → zero | match |
| rotate | — | 269.780 → 269.868 | 20.153 → 20.129 | 11.954 → 11.909 | 46 → 44 | 53 → 53 | 0.0000 → 0.0000 | 7.246 → 4.391 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=2 → zero | match |
| shift | — | 269.780 → 269.868 | 20.153 → 20.129 | 11.954 → 11.909 | 46 → 44 | 53 → 53 | 0.0000 → 0.0000 | 7.242 → 4.086 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=2 → zero | match |
| mirror | — | 269.771 → 269.868 | 20.153 → 20.129 | 11.955 → 11.909 | 46 → 44 | 53 → 53 | 0.0000 → 0.0000 | 7.219 → 4.333 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=2 → zero | match |
| double | — | 1079.121 → 1079.473 | 38.565 → 38.521 | 17.172 → 17.106 | 46 → 44 | 53 → 53 | 0.0000 → 0.0000 | 7.788 → 4.252 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=2 → zero | match |
| wall-plus | — | 22.061 → 241.611 | 22.094 → 21.658 | 19.951 → 14.178 | 326 → 66 | 66 → 60 | 0.0000 → 0.1081 | 8.270 → 5.010 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=899 → uncleared_link_chords=75 | match |
| wall-minus | — | 210.094 → 217.512 | 27.692 → 25.257 | 16.699 → 15.432 | 63 → 61 | 85 → 75 | 0.0000 → 0.0642 | 13.856 → 7.061 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=23 | match |
| dump | — | 209.487 → 203.801 | 25.579 → 26.564 | 15.469 → 16.745 | 59 → 127 | 79 → 112 | 0.1253 → 0.1215 | 8.987 → 4.926 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=38 | match |

### u-wall-wedge-60

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | — | 105.363 → 48.032 | 45.284 → 50.940 | 21.363 → 25.825 | 55 → 112 | 56 → 88 | 0.0000 → 0.0000 | 5.086 → 5.665 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=22 → uncleared_link_chords=78 | match |
| rotate | — | 70.383 → 41.889 | 47.182 → 50.662 | 21.719 → 26.193 | 32 → 163 | 65 → 92 | 0.0000 → 0.0311 | 5.546 → 6.719 | 0.000000000 → 0.187499996 | 0.000000000 → 0.250000000 | zero → uncleared_link_chords=111 | match |
| shift | — | 105.363 → 48.032 | 45.284 → 50.940 | 21.363 → 25.825 | 55 → 112 | 56 → 88 | 0.0000 → 0.0000 | 4.970 → 5.662 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=22 → uncleared_link_chords=78 | match |
| mirror | — | 69.768 → 50.792 | 48.806 → 51.243 | 23.194 → 26.045 | 38 → 111 | 64 → 73 | 0.0000 → 0.0211 | 5.780 → 6.358 | 0.000000000 → 0.093749995 | 0.000000000 → 0.156250000 | zero → uncleared_link_chords=60 | match |
| double | — | 421.453 → 192.129 | 88.724 → 99.394 | 33.579 → 40.147 | 55 → 112 | 56 → 88 | 0.0000 → 0.0000 | 4.979 → 5.660 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=22 → uncleared_link_chords=78 | match |
| wall-plus | — | 6.636 → 52.541 | 41.590 → 47.554 | 21.983 → 25.534 | 98 → 223 | 28 → 51 | 0.0111 → 0.0649 | 4.559 → 5.701 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=536 → uncleared_link_chords=138 | match |
| wall-minus | — | 9.782 → 153.220 | 42.384 → 42.087 | 24.376 → 19.613 | 197 → 35 | 54 → 34 | 0.0335 → 0.0646 | 4.027 → 3.360 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=616 → uncleared_link_chords=7 | match |
| dump | — | 66.647 → 66.647 | 50.138 → 50.138 | 24.120 → 24.120 | 43 → 43 | 89 → 89 | 0.0394 → 0.0394 | 5.082 → 6.188 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → zero | match |

### p-island-funnel

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | — | 373.518 → 184.887 | 109.600 → 117.484 | 33.999 → 46.447 | 47 → 480 | 55 → 90 | 0.0000 → 0.1179 | 29.783 → 18.861 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=766 | match |
| rotate | — | 373.518 → 373.518 | 109.600 → 109.600 | 33.999 → 33.999 | 47 → 47 | 55 → 55 | 0.0000 → 0.0000 | 25.532 → 18.770 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → zero | match |
| shift | — | 373.518 → 184.887 | 109.600 → 117.484 | 33.999 → 46.447 | 47 → 480 | 55 → 90 | 0.0000 → 0.1179 | 25.546 → 18.282 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=766 | match |
| mirror | — | 350.499 → 339.258 | 114.092 → 112.432 | 36.990 → 40.069 | 56 → 75 | 70 → 74 | 0.0224 → 0.0184 | 21.143 → 13.929 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | over_finishing_limit_mm=0.181815 → uncleared_link_chords=584 | match |
| double | — | 1494.070 → 739.547 | 216.533 → 230.114 | 54.859 → 74.303 | 47 → 480 | 55 → 90 | 0.0000 → 0.1179 | 25.684 → 17.528 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=766 | match |
| wall-plus | — | 372.981 → 372.981 | 110.558 → 110.558 | 33.709 → 33.709 | 44 → 44 | 62 → 62 | 0.0000 → 0.0000 | 25.038 → 21.287 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → zero | match |
| wall-minus | — | 377.517 → 339.671 | 112.590 → 113.814 | 35.135 → 39.132 | 51 → 132 | 72 → 68 | 0.0224 → 0.0463 | 18.595 → 14.428 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=452 | match |
| dump | — | 342.703 → 268.989 | 115.169 → 116.187 | 37.513 → 39.510 | 62 → 115 | 90 → 85 | 0.0128 → 0.0200 | 23.941 → 17.565 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=104 | match |

### r-boss-wall-corner

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | 54.870 | 53.991 → 27.686 | 41.731 → 39.898 | 26.646 → 28.441 | 106 → 320 | 0 → 36 | 0.1186 → 0.5791 | 28.252 → 28.005 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=333 | match |
| rotate | 62.587 | 53.991 → 24.311 | 41.731 → 41.417 | 26.646 → 30.359 | 106 → 404 | 0 → 42 | 0.1186 → 0.5482 | 28.614 → 30.691 | 0.208528595 → 0.093749998 | 0.523604002 → 0.884337583 | zero → uncleared_link_chords=397 | match |
| shift | 71.191 | 53.991 → 27.686 | 41.731 → 39.898 | 26.646 → 28.441 | 106 → 320 | 0 → 36 | 0.1186 → 0.5791 | 28.422 → 29.020 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=333 | match |
| mirror | 87.003 | 13.720 → 22.157 | 38.006 → 37.647 | 32.523 → 27.678 | 733 → 420 | 292 → 36 | 0.6889 → 0.8752 | 14.863 → 16.684 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=730 → uncleared_link_chords=410 | match |
| double | 220.148 | 215.965 → 110.742 | 79.040 → 74.901 | 39.302 → 42.059 | 106 → 320 | 0 → 36 | 0.1186 → 0.5791 | 28.136 → 29.690 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=333 | match |
| wall-plus | 75.568 | 20.786 → 23.177 | 47.227 → 54.526 | 35.379 → 39.106 | 536 → 451 | 99 → 58 | 0.4702 → 0.2942 | 81.508 → 91.996 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=421 → uncleared_link_chords=287 | match |
| wall-minus | 48.401 | 28.942 → 34.620 | 41.586 → 45.436 | 29.257 → 29.519 | 406 → 228 | 38 → 5 | 0.6373 → 0.5881 | 52.975 → 59.684 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=335 → uncleared_link_chords=134 | match |
| dump | 51.812 | 46.397 → 27.044 | 49.772 → 55.713 | 34.478 → 39.095 | 290 → 391 | 103 → 26 | 0.2819 → 0.3864 | 86.344 → 101.288 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=141 → uncleared_link_chords=250 | match |

### f-two-bosses

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | 43.945 | 17.394 → 19.433 | 80.233 → 80.948 | 50.380 → 48.738 | 323 → 233 | 65 → 18 | 0.2747 → 0.3170 | 25.040 → 27.794 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=223 → uncleared_link_chords=120 | match |
| rotate | 46.397 | 25.866 → 19.433 | 81.115 → 80.948 | 48.581 → 48.738 | 167 → 233 | 0 → 18 | 0.2994 → 0.3170 | 20.023 → 28.004 | 0.000000000 → 0.000000000 | 0.378672911 → 0.373535999 | zero → uncleared_link_chords=120 | match |
| shift | 46.301 | 17.394 → 19.433 | 80.233 → 80.948 | 50.380 → 48.738 | 323 → 233 | 65 → 18 | 0.2747 → 0.3170 | 24.859 → 27.670 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=223 → uncleared_link_chords=120 | match |
| mirror | 52.330 | 18.923 → 19.767 | 79.752 → 81.815 | 50.242 → 49.848 | 321 → 250 | 72 → 15 | 0.2461 → 0.3207 | 24.963 → 26.444 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=214 → uncleared_link_chords=122 | match |
| double | 215.262 | 69.574 → 77.730 | 152.879 → 154.344 | 75.480 → 72.713 | 323 → 233 | 65 → 18 | 0.2747 → 0.3170 | 24.881 → 24.869 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=223 → uncleared_link_chords=120 | match |
| wall-plus | 43.444 | 18.193 → 19.178 | 80.770 → 83.659 | 49.874 → 50.547 | 341 → 249 | 50 → 14 | 0.2854 → 0.3559 | 25.611 → 27.056 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=202 → uncleared_link_chords=116 | match |
| wall-minus | 42.891 | 33.170 → 29.602 | 83.802 → 83.595 | 48.269 → 49.266 | 171 → 209 | 0 → 4 | 0.1809 → 0.2356 | 20.787 → 32.075 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → uncleared_link_chords=88 | match |
| dump | 39.243 | 21.226 → 18.475 | 77.878 → 80.690 | 46.689 → 48.454 | 321 → 292 | 55 → 18 | 0.3115 → 0.3838 | 20.900 → 25.030 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=212 → uncleared_link_chords=247 | match |

### d-off-centre-rectangle

| Variant | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Motion before → after | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| base | 6.553 | 0.598 → 1.230 | 55.469 → 54.265 | 29.534 → 27.639 | 92 → 82 | 2 → 0 | 0.3864 → 0.3908 | 6.716 → 5.731 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=22 → zero | match |
| rotate | 6.553 | 0.598 → 1.230 | 55.469 → 54.265 | 29.536 → 27.639 | 92 → 82 | 2 → 0 | 0.3829 → 0.3908 | 6.770 → 5.932 | 0.000000000 → 0.000000000 | 0.274261400 → 0.274261400 | uncleared_link_chords=22 → zero | match |
| shift | 6.553 | 0.598 → 1.230 | 55.469 → 54.265 | 29.534 → 27.639 | 92 → 82 | 2 → 0 | 0.3864 → 0.3908 | 6.659 → 5.737 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=22 → zero | match |
| mirror | 6.553 | 0.598 → 1.230 | 55.814 → 54.610 | 29.633 → 27.738 | 94 → 84 | 2 → 0 | 0.3421 → 0.3456 | 6.959 → 6.129 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=22 → zero | match |
| double | 26.214 | 2.391 → 4.922 | 106.731 → 104.467 | 44.722 → 41.401 | 92 → 82 | 2 → 0 | 0.3864 → 0.3908 | 6.740 → 5.951 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=22 → zero | match |
| wall-plus | 6.553 | 0.668 → 1.266 | 54.433 → 53.229 | 29.249 → 27.354 | 93 → 83 | 2 → 0 | 0.4236 → 0.4290 | 6.397 → 5.530 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=22 → zero | match |
| wall-minus | 6.553 | 1.863 → 1.863 | 58.601 → 58.601 | 30.270 → 30.270 | 89 → 89 | 0 → 0 | 0.0356 → 0.0356 | 7.341 → 6.986 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | zero → zero | match |
| dump | 6.553 | 0.598 → 1.556 | 54.446 → 52.240 | 30.695 → 26.950 | 97 → 83 | 3 → 0 | 0.3052 → 0.3156 | 5.876 → 5.369 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | uncleared_link_chords=33 → zero | match |

| Coupon | Candidate measured | Motion held | Residue no worse | Flag-off canonical parity | Flag-on canonical parity | Independent angular held |
| --- | --- | --- | --- | --- | --- | --- |
| e-one-boss | 8/8 | 1/8 | 8/8 | 8/8 | 0/8 | 7/8 |
| o-boss-bridge | 8/8 | 0/8 | 8/8 | 8/8 | 0/8 | 7/8 |
| t-wall-wedge-30 | 8/8 | 6/8 | 1/8 | 8/8 | 0/8 | 8/8 |
| u-wall-wedge-60 | 8/8 | 3/8 | 6/8 | 8/8 | 1/8 | 6/8 |
| p-island-funnel | 8/8 | 2/8 | 8/8 | 8/8 | 2/8 | 8/8 |
| r-boss-wall-corner | 8/8 | 3/8 | 5/8 | 8/8 | 0/8 | 7/8 |
| f-two-bosses | 8/8 | 5/8 | 3/8 | 8/8 | 0/8 | 8/8 |
| d-off-centre-rectangle | 8/8 | 8/8 | 1/8 | 8/8 | 1/8 | 8/8 |

## Isolated floors

Posted zero checks are engaged link, wrong-direction, rapid collisions, entry violations, omitted cuts, and omitted entries. Posted schedule timing comes from production camcheck. For isolation without a posted result, timing uses the receipt’s per-level evaluation. The independent residue values come from the R/64 comparison receipts. Allowance share sums recorded length over lateral cut length.

| Case | Residue mm² | Cut s | Kernel cut s | Non-cut s | Kernel non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Posted gates | Camcheck exit | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| manifold-l2 | 217.811 → 98.385 | 50.272 → 62.323 | — | 93.035 → 122.757 | — | 466 → 1543 | 32 → 143 | 0.3870 → 0.5278 | 91.527 → 134.168 | — → — | — → — | 1/1 |
| mold-l11 | 344.962 → 155.188 | 102.502 → 110.879 | — | 69.183 → 88.248 | — | 120 → 941 | 195 → 277 | 0.0130 → 0.0361 | 42.963 → 82.129 | — → — | — → — | 1/1 |
| mold-l12 | 143.016 → 117.729 | 84.446 → 85.002 | — | 78.629 → 82.521 | — | 308 → 490 | 180 → 156 | 0.0212 → 0.0536 | 36.803 → 57.265 | — → — | — → — | 1/1 |
| mold-l4 | 0.000 → 66.823 | 2.158 → 0.937 | — | 2.079 → 1.042 | — | 1 → 4 | 0 → 0 | 0.0000 → 0.0000 | 0.497 → 4.408 | — → — | — → — | 1/1 |

### manifold-l2

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 2 | 184.535 | 217.811 → 98.385 | 50.272 → 62.323 | 93.035 → 122.757 | 466 → 1543 | 32 → 143 | 0.3870 → 0.5278 | 91.527 → 134.168 | 0.000000000 → 0.000000000 | 0.088260300 → 0.158492676 | changed | uncleared_link_chords=202, over_normal_unrecorded_mm=0.0882603 → uncleared_link_chords=1505, over_normal_unrecorded_mm=0.158493 |

### mold-l11

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 11 | 170.886 | 344.962 → 155.188 | 102.502 → 110.879 | 69.183 → 88.248 | 120 → 941 | 195 → 277 | 0.0130 → 0.0361 | 42.963 → 82.129 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=6 → uncleared_link_chords=1147 |

### mold-l12

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 12 | 122.625 | 143.016 → 117.729 | 84.446 → 85.002 | 78.629 → 82.521 | 308 → 490 | 180 → 156 | 0.0212 → 0.0536 | 36.803 → 57.265 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=421 → uncleared_link_chords=567 |

### mold-l4

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 4 | 0.000 | 0.000 → 66.823 | 2.158 → 0.937 | 2.079 → 1.042 | 1 → 4 | 0 → 0 | 0.0000 → 0.0000 | 0.497 → 4.408 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=35 → zero |

## Whole schedules

Posted zero checks are engaged link, wrong-direction, rapid collisions, entry violations, omitted cuts, and omitted entries. Posted schedule timing comes from production camcheck. For isolation without a posted result, timing uses the receipt’s per-level evaluation. The independent residue values come from the R/64 comparison receipts. Allowance share sums recorded length over lateral cut length.

| Case | Residue mm² | Cut s | Kernel cut s | Non-cut s | Kernel non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Posted gates | Camcheck exit | Flag-off parity |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| bracket | 11.127 → 19.301 | 836.114 → 830.668 | 718.469 | 154.424 → 139.844 | 622.617 | 601 → 151 | 237 → 42 | 0.1151 → 0.1242 | 52.107 → 58.280 | zero → zero | 0 → 0 | 7/7 |
| mold | 645.829 → 437.950 | 1820.692 → 1842.948 | 922.710 | 286.795 → 330.051 | 542.651 | 594 → 1733 | 12279 → 12344 | 0.0057 → 0.0185 | 107.088 → 155.606 | zero → omitted cuts=142 | 0 → 101 | 18/18 |
| manifold | 904.447 → 453.850 | 1302.943 → 1368.436 | 1339.354 | 943.173 → 1115.886 | 844.841 | 3817 → 7182 | 228 → 596 | 0.2656 → 0.3350 | 432.793 → 507.063 | zero → omitted cuts=3 | 101 → 101 | 12/12 |

### bracket

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 17.262 | 3.709 → 6.434 | 223.998 → 222.182 | 31.829 → 27.198 | 194 → 44 | 75 → 10 | 0.1406 → 0.1530 | 18.394 → 20.141 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=152 → uncleared_link_chords=33 |
| 1 | 14.959 | 3.709 → 6.434 | 244.464 → 242.648 | 43.208 → 38.287 | 197 → 47 | 75 → 10 | 0.1292 → 0.1405 | 12.681 → 12.967 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=152 → uncleared_link_chords=33 |
| 2 | 13.975 | 3.709 → 6.434 | 88.456 → 86.641 | 29.033 → 24.003 | 201 → 51 | 84 → 19 | 0.3396 → 0.3754 | 5.216 → 6.618 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=153 → uncleared_link_chords=34 |
| 3 | 0.000 | 0.000 → 0.000 | 78.244 → 78.244 | 16.272 → 16.275 | 3 → 3 | 1 → 1 | 0.0000 → 0.0000 | 0.932 → 1.168 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 4 | 0.000 | 0.000 → 0.000 | 84.883 → 84.883 | 17.573 → 17.573 | 4 → 4 | 1 → 1 | 0.0000 → 0.0000 | 0.932 → 1.097 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 5 | 0.000 | 0.000 → 0.000 | 79.552 → 79.552 | 15.021 → 15.021 | 2 → 2 | 1 → 1 | 0.0000 → 0.0000 | 13.801 → 16.139 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 6 | 0.000 | 0.000 → 0.000 | 36.518 → 36.518 | 1.487 → 1.487 | 0 → 0 | 0 → 0 | 0.2392 → 0.2392 | 0.150 → 0.150 | 0.000000000 → 0.000000000 | 0.072682341 → 0.072682341 | match | over_normal_unrecorded_mm=0.0726823 → over_normal_unrecorded_mm=0.0726823 |

### mold

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 0.000 | 10.195 → 10.195 | 48.917 → 48.917 | 1.895 → 1.895 | 0 → 0 | 2796 → 2796 | 0.0000 → 0.0000 | 0.101 → 0.100 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 1 | 0.000 | 9.088 → 9.088 | 77.484 → 77.484 | 2.902 → 2.902 | 5 → 5 | 9027 → 9027 | 0.0000 → 0.0000 | 0.157 → 0.157 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 2 | 0.000 | 0.000 → 0.000 | 12.346 → 12.346 | 0.645 → 0.645 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0.038 → 0.038 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 3 | 47.294 | 100.037 → 38.171 | 471.179 → 475.939 | 43.127 → 56.502 | 29 → 248 | 58 → 73 | 0.0000 → 0.0138 | 16.489 → 19.796 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=4 → uncleared_link_chords=275 |
| 4 | 0.000 | 0.000 → 66.823 | 6.815 → 2.027 | 6.555 → 1.596 | 1 → 4 | 0 → 0 | 0.0000 → 0.0000 | 0.496 → 3.974 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=35 → zero |
| 5 | 0.000 | 13.482 → 13.482 | 3.940 → 3.940 | 1.590 → 1.447 | 7 → 7 | 0 → 0 | 0.0000 → 0.0000 | 0.055 → 0.086 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=2 → uncleared_link_chords=2 |
| 6 | 0.000 | 0.000 → 0.000 | 433.715 → 433.715 | 41.340 → 41.340 | 4 → 4 | 15 → 15 | 0.0000 → 0.0000 | 9.489 → 10.935 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 7 | 0.000 | 12.639 → 12.639 | 1.883 → 1.883 | 0.879 → 0.879 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0.024 → 0.024 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 8 | 0.000 | 0.000 → 0.000 | 5.085 → 5.085 | 0.600 → 0.600 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0.036 → 0.038 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 9 | 0.009 | 0.000 → 0.000 | 2.296 → 2.296 | 0.655 → 0.655 | 1 → 1 | 0 → 0 | 0.0000 → 0.0000 | 0.022 → 0.023 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 10 | 0.009 | 2.707 → 2.707 | 1.096 → 1.096 | 0.429 → 0.429 | 1 → 1 | 0 → 0 | 0.0000 → 0.0000 | 0.017 → 0.017 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 11 | 170.886 | 344.962 → 155.188 | 386.074 → 409.368 | 70.031 → 113.813 | 120 → 941 | 195 → 277 | 0.0130 → 0.0361 | 42.319 → 70.759 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=6 → uncleared_link_chords=1147 |
| 12 | 122.625 | 143.016 → 117.729 | 319.675 → 318.597 | 86.942 → 91.341 | 308 → 490 | 180 → 156 | 0.0212 → 0.0536 | 35.505 → 44.509 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=421 → uncleared_link_chords=567 |
| 13 | 5.335 | 5.124 → 7.348 | 13.543 → 13.612 | 17.672 → 4.691 | 100 → 14 | 8 → 0 | 0.0000 → 0.0000 | 1.904 → 4.667 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=212 → uncleared_link_chords=3 |
| 14 | 3.322 | 3.788 → 3.788 | 3.565 → 3.565 | 2.428 → 2.413 | 8 → 8 | 0 → 0 | 0.0000 → 0.0000 | 0.044 → 0.045 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 15 | 0.791 | 0.791 → 0.791 | 2.804 → 2.804 | 2.522 → 2.320 | 9 → 9 | 0 → 0 | 0.0000 → 0.0000 | 0.025 → 0.026 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 16 | 0.000 | 0.000 → 0.000 | 0.000 → 0.000 | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.0000 → 0.0000 | 0.010 → 0.010 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | zero → zero |
| 17 | 0.000 | 0.000 → 0.000 | 30.274 → 30.274 | 6.581 → 6.581 | 1 → 1 | 0 → 0 | 0.0000 → 0.0000 | 0.356 → 0.401 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=1 → uncleared_link_chords=1 |

### manifold

| Level | Kernel mm² | Residue mm² | Cut s | Non-cut s | Tiny moves | Same-family crossings | Allowance % | Plan s | Wrong-side mm | Over-normal unrecorded mm | Separate replay | Evaluation motion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 40.289 | 24.469 → 19.714 | 228.796 → 225.265 | 78.982 → 74.341 | 615 → 247 | 38 → 33 | 0.1727 → 0.1851 | 10.839 → 12.885 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=216 → uncleared_link_chords=189 |
| 1 | 2.549 | 0.000 → 0.000 | 195.041 → 195.041 | 63.698 → 63.699 | 121 → 121 | 18 → 18 | 0.2395 → 0.2395 | 9.637 → 10.166 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=1 → uncleared_link_chords=1 |
| 2 | 184.535 | 217.811 → 98.385 | 160.829 → 184.374 | 110.839 → 164.528 | 466 → 1543 | 32 → 143 | 0.3870 → 0.5278 | 92.921 → 104.327 | 0.000000000 → 0.000000000 | 0.088260300 → 0.158492676 | changed | uncleared_link_chords=202, over_normal_unrecorded_mm=0.0882603 → uncleared_link_chords=1505, over_normal_unrecorded_mm=0.158493 |
| 3 | 190.696 | 204.662 → 118.248 | 156.981 → 169.322 | 135.777 → 166.934 | 618 → 1263 | 41 → 107 | 0.3848 → 0.5653 | 91.130 → 105.614 | 0.000000000 → 0.000000000 | 0.180836744 → 0.180836744 | match | uncleared_link_chords=418, over_normal_unrecorded_mm=0.180837, over_finishing_limit_mm=0.0878086 → uncleared_link_chords=1247, over_normal_unrecorded_mm=0.180837, over_finishing_limit_mm=0.0878086 |
| 4 | 22.931 | 26.367 → 26.367 | 6.461 → 6.461 | 5.999 → 5.768 | 21 → 21 | 3 → 3 | 0.0000 → 0.0000 | 0.075 → 0.077 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=1 → uncleared_link_chords=1 |
| 5 | 154.793 | 98.798 → 76.280 | 166.127 → 170.647 | 181.704 → 191.526 | 1069 → 1169 | 89 → 67 | 0.4048 → 0.4513 | 66.032 → 87.337 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=1110 → uncleared_link_chords=1289 |
| 6 | 188.288 | 168.390 → 58.992 | 155.363 → 168.843 | 158.363 → 200.845 | 436 → 1460 | 0 → 148 | 0.3520 → 0.5386 | 80.232 → 93.228 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=364 → uncleared_link_chords=1540 |
| 7 | 170.367 | 163.775 → 55.688 | 148.460 → 163.597 | 167.745 → 208.061 | 448 → 1335 | 0 → 70 | 0.3805 → 0.3974 | 81.341 → 92.813 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=453 → uncleared_link_chords=1563 |
| 8 | 0.000 | 0.044 → 0.044 | 21.239 → 21.239 | 9.265 → 9.385 | 5 → 5 | 1 → 1 | 0.0000 → 0.0000 | 0.125 → 0.138 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=2 → uncleared_link_chords=2 |
| 9 | 0.000 | 0.044 → 0.044 | 21.216 → 21.216 | 9.928 → 9.928 | 6 → 6 | 2 → 2 | 0.0000 → 0.0000 | 0.154 → 0.167 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=2 → uncleared_link_chords=2 |
| 10 | 0.000 | 0.044 → 0.044 | 21.216 → 21.216 | 10.170 → 10.170 | 6 → 6 | 2 → 2 | 0.0000 → 0.0000 | 0.154 → 0.157 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=3 → uncleared_link_chords=3 |
| 11 | 0.000 | 0.044 → 0.044 | 21.216 → 21.216 | 10.700 → 10.700 | 6 → 6 | 2 → 2 | 0.0000 → 0.0000 | 0.153 → 0.152 | 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 | match | uncleared_link_chords=3 → uncleared_link_chords=3 |

## Bite receipts

| Scope | Case | Level | Committed patches | Bites | Posted blocks | Removed cells | Short cut runs | Merged pairs | Patch planning s | Posting refusals |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| isolation | manifold-l2 | 2 | 26 | 443 | 26 | 13335 | 443 → 443 | 0 | 11.074 | — |
| isolation | mold-l11 | 11 | 10 | 309 | 10 | 19145 | 309 → 309 | 0 | 12.603 | — |
| isolation | mold-l12 | 12 | 7 | 203 | 5 | 13846 | 203 → 203 | 0 | 9.725 | bite no longer starts and ends at its committed station × 1, bite travel has no previously emitted exact floor sweep × 1 |
| samples | bracket | 0 | 1 | 12 | 1 | 271 | 12 → 12 | 0 | 0.406 | — |
| samples | bracket | 1 | 1 | 12 | 1 | 271 | 12 → 12 | 0 | 0.500 | — |
| samples | bracket | 2 | 1 | 12 | 1 | 271 | 12 → 12 | 0 | 0.562 | — |
| samples | mold | 3 | 3 | 72 | 3 | 7001 | 72 → 72 | 0 | 2.012 | — |
| samples | mold | 11 | 10 | 309 | 10 | 19145 | 309 → 309 | 0 | 11.880 | — |
| samples | mold | 12 | 7 | 203 | 5 | 13846 | 203 → 203 | 0 | 8.042 | bite no longer starts and ends at its committed station × 1, bite travel has no previously emitted exact floor sweep × 1 |
| samples | mold | 13 | 2 | 2 | 2 | 86 | 2 → 2 | 0 | 3.287 | — |
| samples | manifold | 0 | 2 | 41 | 2 | 3211 | 41 → 41 | 0 | 1.286 | — |
| samples | manifold | 2 | 26 | 443 | 26 | 13335 | 443 → 443 | 0 | 9.678 | — |
| samples | manifold | 3 | 24 | 333 | 24 | 11966 | 333 → 333 | 0 | 8.510 | — |
| samples | manifold | 5 | 21 | 299 | 21 | 9844 | 299 → 299 | 0 | 7.381 | — |
| samples | manifold | 6 | 24 | 399 | 24 | 12138 | 399 → 399 | 0 | 11.596 | — |
| samples | manifold | 7 | 25 | 356 | 25 | 11567 | 356 → 356 | 0 | 10.364 | — |

## Slivers, cleanup passes and wall skin

The report replay uses the shared `eval/slivers.rs` from `14058f33` byte for byte. It runs from scratch with the supporting row-span, pass-checkpoint and compare wiring from `b253108e`. Applying that implementation to the worktree would also require changing `eval/grid.rs`, `eval/orderliness.rs` and `compare.rs`, so the planner and its default evaluator are independent of this report. Frozen wavefront and production kernel paths are replayed independently, on each original frozen section, at R/64. These measurements describe the emitted planner paths. Production camcheck decides acceptance of the posted moves, including any omissions.

Path labels use `baseline` and `baseline-off` for bff91bf1 with bites enabled and disabled. `flag-on` and `flag-off` are the matching Run 34b modes. `kernel` is the frozen production adaptive kernel.

The sliver gate measures four-connected reachable stock components thinner than R/4. It captures the count and area after each tagged wavefront pass or detected kernel pass and again at level end. The peak count and peak area are independent maxima across the pass checkpoints. Whole-schedule rows sum final counts and areas across levels. The per-pass table includes the original chord range, removal area, sliver area, pass length and time. Reported sliver counts are raw. Gap records carry point and area data, so the report does not subtract whole raster components on the basis of a point hit.

The shared cleanup gate counts short or low-removal passes that remove slivers exclusively. The separate all short/low-removal column applies the requested thresholds to every positive-length cut pass. Short means less than three tool diameters. Low removal means area per length below 20% of the aim stepover, calculated as `0.2 R × (1 − cos(aim))`. Times are the evaluator's blended cutting times for those spans.

The fetched tip has no wall-skin implementation. The report samples every closed frozen wall polyline at intervals no greater than one R/64 cell. Reachability uses the distance to the legal centre domain, with half a cell diagonal of raster resolution. The normal points into the removable side of the classified edge. Thickness measures contiguous remaining true-radius replay stock along that normal from the frozen protected boundary and adds the configured 0.300 mm wall allowance. Proud length exceeds the allowance by more than max(0.05 mm, one cell), which is 0.09375 mm with these cutters. Percentiles are weighted by sampled wall length. Unreachable wall length is reported separately. The frozen sections give the conservatively offset roughing wall as their reference surface. The nominal CAD shadow and construction reserve are not available independently in the dumps, so the reported thickness is relative to that roughing reference and can understate stock relative to the CAD surface by the geometry reserve.

### Isolated gate levels

| Section | Path | Final slivers count / mm² | Pass ends with slivers | Peak count / mm² | Shared cleanup count / mm / s | All short/low-removal count / mm / s | Wall skin p50 / p95 / max mm | Proud / reachable / unreachable wall mm |
|---|---|---|---|---|---|---|---|---|
| manifold-l2 | kernel | 13 / 33.27 | 924/983 | 20 / 48.78 | 77 / 283.6 / 7.09 | 980 / 2208.1 / 61.76 | 0.300 / 0.792 / 12.042 | 47.68 / 566.16 / 93.75 |
| manifold-l2 | baseline | 89 / 52.21 | 327/327 | 103 / 64.33 | 23 / 21.0 / 0.70 | 326 / 1814.9 / 41.09 | 0.300 / 0.933 / 12.394 | 77.54 / 566.16 / 93.75 |
| manifold-l2 | baseline-off | 89 / 58.20 | 292/292 | 89 / 72.88 | 6 / 29.2 / 0.69 | 291 / 1837.9 / 41.22 | 0.300 / 0.933 / 12.394 | 80.59 / 566.16 / 93.75 |
| manifold-l2 | flag-on | 144 / 49.86 | 734/734 | 146 / 66.03 | 11 / 31.9 / 0.81 | 733 / 2139.5 / 53.14 | 0.300 / 0.933 / 1.448 | 59.80 / 566.16 / 93.75 |
| manifold-l2 | flag-off | 89 / 58.20 | 292/292 | 89 / 72.88 | 6 / 29.2 / 0.69 | 291 / 1837.9 / 41.22 | 0.300 / 0.933 / 12.394 | 80.59 / 566.16 / 93.75 |
| mold-l4 | kernel | 0 / 0.00 | 17/26 | 134 / 2.97 | 0 / 0.0 / 0.00 | 25 / 57.0 / 1.51 | 0.300 / 0.370 / 0.394 | 0.00 / 66.20 / 352.62 |
| mold-l4 | baseline | 0 / 0.00 | 1/3 | 1 / 68.83 | 0 / 0.0 / 0.00 | 2 / 27.4 / 0.57 | 0.300 / 0.300 / 0.370 | 0.00 / 66.20 / 352.62 |
| mold-l4 | baseline-off | 1 / 66.82 | 5/5 | 1 / 68.83 | 4 / 3.4 / 0.13 | 5 / 24.5 / 0.56 | 1.378 / 1.683 / 1.777 | 66.20 / 66.20 / 352.62 |
| mold-l4 | flag-on | 1 / 66.82 | 5/5 | 1 / 68.83 | 4 / 3.4 / 0.13 | 5 / 24.5 / 0.56 | 1.378 / 1.683 / 1.777 | 66.20 / 66.20 / 352.62 |
| mold-l4 | flag-off | 1 / 66.82 | 5/5 | 1 / 68.83 | 4 / 3.4 / 0.13 | 5 / 24.5 / 0.56 | 1.378 / 1.683 / 1.777 | 66.20 / 66.20 / 352.62 |
| mold-l11 | kernel | 28 / 27.67 | 810/810 | 21 / 37.08 | 37 / 87.2 / 2.31 | 783 / 1489.0 / 42.83 | 0.300 / 2.480 / 13.284 | 49.64 / 448.50 / 36.10 |
| mold-l11 | baseline | 81 / 61.29 | 133/133 | 107 / 63.40 | 7 / 18.8 / 0.48 | 100 / 908.1 / 19.78 | 0.300 / 12.722 / 15.534 | 143.01 / 448.50 / 36.10 |
| mold-l11 | baseline-off | 81 / 61.29 | 133/133 | 107 / 63.40 | 7 / 18.8 / 0.48 | 100 / 908.1 / 19.78 | 0.300 / 12.722 / 15.534 | 143.01 / 448.50 / 36.10 |
| mold-l11 | flag-on | 83 / 61.63 | 452/452 | 128 / 64.50 | 8 / 24.3 / 0.59 | 419 / 1118.8 / 28.16 | 0.300 / 1.331 / 13.284 | 119.96 / 448.50 / 36.10 |
| mold-l11 | flag-off | 81 / 61.29 | 133/133 | 107 / 63.40 | 7 / 18.8 / 0.48 | 100 / 908.1 / 19.78 | 0.300 / 12.722 / 15.534 | 143.01 / 448.50 / 36.10 |
| mold-l12 | kernel | 3 / 0.03 | 563/574 | 5 / 1.65 | 8 / 12.6 / 0.38 | 555 / 1865.1 / 46.77 | 0.300 / 0.300 / 12.066 | 12.93 / 353.96 / 101.35 |
| mold-l12 | baseline | 3 / 0.41 | 170/204 | 43 / 3.37 | 9 / 73.8 / 1.63 | 177 / 946.2 / 21.25 | 0.300 / 0.441 / 13.941 | 24.07 / 353.96 / 101.35 |
| mold-l12 | baseline-off | 10 / 0.48 | 95/129 | 43 / 3.38 | 8 / 60.8 / 1.35 | 102 / 878.9 / 19.02 | 0.300 / 1.191 / 13.941 | 28.20 / 353.96 / 101.35 |
| mold-l12 | flag-on | 8 / 0.78 | 233/267 | 43 / 4.73 | 11 / 66.7 / 1.51 | 240 / 927.3 / 21.81 | 0.300 / 0.441 / 12.816 | 27.17 / 353.96 / 101.35 |
| mold-l12 | flag-off | 10 / 0.48 | 95/129 | 43 / 3.38 | 8 / 60.8 / 1.35 | 102 / 878.9 / 19.02 | 0.300 / 1.191 / 13.941 | 28.20 / 353.96 / 101.35 |

### Whole schedules

| Section | Path | Final slivers count / mm² | Pass ends with slivers | Peak count / mm² | Shared cleanup count / mm / s | All short/low-removal count / mm / s | Wall skin p50 / p95 / max mm | Proud / reachable / unreachable wall mm |
|---|---|---|---|---|---|---|---|---|
| bracket | kernel | 0 / 0.00 | 2159/2600 | 31 / 61.23 | 137 / 645.1 / 15.67 | 2525 / 5854.5 / 151.93 | 0.300 / 0.370 / 0.511 | 0.68 / 2487.82 / 302.31 |
| bracket | baseline | 30 / 11.13 | 194/344 | 10 / 87.57 | 171 / 70.1 / 3.43 | 252 / 3286.4 / 69.04 | 0.300 / 0.300 / 0.370 | 0.00 / 2487.82 / 302.31 |
| bracket | baseline-off | 15 / 26.31 | 41/191 | 5 / 87.57 | 18 / 44.7 / 1.18 | 99 / 3261.0 / 66.79 | 0.300 / 0.300 / 0.370 | 0.00 / 2487.82 / 302.31 |
| bracket | flag-on | 12 / 19.30 | 62/212 | 4 / 87.57 | 39 / 26.2 / 1.07 | 120 / 3242.5 / 66.68 | 0.300 / 0.300 / 0.417 | 0.30 / 2487.82 / 302.31 |
| bracket | flag-off | 15 / 26.31 | 41/191 | 5 / 87.57 | 18 / 44.7 / 1.18 | 99 / 3261.0 / 66.79 | 0.300 / 0.300 / 0.370 | 0.00 / 2487.82 / 302.31 |
| mold | kernel | 199 / 37.16 | 2553/2878 | 134 / 59.54 | 208 / 360.1 / 9.92 | 2777 / 7466.4 / 189.49 | 0.300 / 0.370 / 13.284 | 86.78 / 2894.53 / 5275.09 |
| mold | baseline | 640 / 124.15 | 489/589 | 157 / 214.73 | 80 / 1975.2 / 40.37 | 483 / 12772.4 / 262.04 | 0.300 / 1.027 / 15.534 | 489.94 / 2894.53 / 5275.09 |
| mold | baseline-off | 634 / 193.36 | 386/484 | 157 / 214.73 | 76 / 1950.7 / 39.83 | 379 / 12685.4 / 258.99 | 0.300 / 1.378 / 15.534 | 577.57 / 2894.53 / 5275.09 |
| mold | flag-on | 642 / 199.03 | 916/1014 | 157 / 214.73 | 89 / 1968.6 / 40.35 | 909 / 13004.9 / 272.34 | 0.300 / 1.027 / 13.284 | 522.15 / 2894.53 / 5275.09 |
| mold | flag-off | 634 / 193.36 | 386/484 | 157 / 214.73 | 76 / 1950.7 / 39.83 | 379 / 12685.4 / 258.99 | 0.300 / 1.378 / 15.534 | 577.57 / 2894.53 / 5275.09 |
| manifold | kernel | 125 / 176.71 | 5612/5862 | 46 / 55.79 | 461 / 1355.8 / 35.73 | 5826 / 14009.2 / 381.86 | 0.300 / 0.417 / 12.206 | 246.31 / 4742.81 / 1558.77 |
| manifold | baseline | 605 / 165.15 | 2188/2315 | 133 / 177.21 | 283 / 614.5 / 16.27 | 2264 / 13848.5 / 309.77 | 0.300 / 0.511 / 12.394 | 265.92 / 4742.81 / 1558.77 |
| manifold | baseline-off | 534 / 203.56 | 1659/1786 | 133 / 177.21 | 86 / 550.1 / 12.07 | 1735 / 13673.7 / 299.51 | 0.300 / 0.863 / 12.675 | 320.85 / 4742.81 / 1558.77 |
| manifold | flag-on | 649 / 155.49 | 3503/3630 | 146 / 177.21 | 145 / 609.8 / 14.13 | 3579 / 14601.6 / 342.20 | 0.300 / 0.370 / 2.972 | 204.30 / 4742.81 / 1558.77 |
| manifold | flag-off | 534 / 203.56 | 1659/1786 | 133 / 177.21 | 86 / 550.1 / 12.07 | 1735 / 13673.7 / 299.51 | 0.300 / 0.863 / 12.675 | 320.85 / 4742.81 / 1558.77 |

### Whole-schedule levels

| Section | Path | Final slivers count / mm² | Pass ends with slivers | Peak count / mm² | Shared cleanup count / mm / s | All short/low-removal count / mm / s | Wall skin p50 / p95 / max mm | Proud / reachable / unreachable wall mm |
|---|---|---|---|---|---|---|---|---|
| bracket L0 | kernel | 0 / 0.00 | 452/488 | 25 / 25.58 | 27 / 108.6 / 2.71 | 468 / 704.6 / 20.53 | 0.300 / 0.370 / 0.511 | 0.29 / 324.54 / 157.41 |
| bracket L0 | baseline | 10 / 3.71 | 63/102 | 10 / 55.41 | 57 / 23.4 / 1.14 | 77 / 967.4 / 20.29 | 0.300 / 0.300 / 0.347 | 0.00 / 324.54 / 157.41 |
| bracket L1 | kernel | 0 / 0.00 | 416/502 | 25 / 25.58 | 26 / 108.2 / 2.69 | 482 / 718.8 / 21.15 | 0.300 / 0.370 / 0.417 | 0.19 / 324.53 / 72.45 |
| bracket L1 | baseline | 10 / 3.71 | 61/102 | 10 / 11.21 | 57 / 23.4 / 1.14 | 76 / 956.8 / 19.99 | 0.300 / 0.300 / 0.370 | 0.00 / 324.53 / 72.45 |
| bracket L2 | kernel | 0 / 0.00 | 138/361 | 2 / 3.30 | 0 / 0.0 / 0.00 | 350 / 1815.2 / 41.80 | 0.300 / 0.300 / 0.417 | 0.19 / 324.53 / 72.45 |
| bracket L2 | baseline | 10 / 3.71 | 63/96 | 10 / 87.57 | 57 / 23.4 / 1.14 | 83 / 116.4 / 3.29 | 0.300 / 0.300 / 0.300 | 0.00 / 324.53 / 72.45 |
| bracket L3 | kernel | 0 / 0.00 | 378/379 | 19 / 21.67 | 21 / 93.3 / 2.27 | 371 / 543.4 / 15.27 | 0.300 / 0.370 / 0.370 | 0.00 / 375.27 / 0.00 |
| bracket L3 | baseline | 0 / 0.00 | 3/15 | 3 / 0.04 | 0 / 0.0 / 0.00 | 5 / 36.1 / 0.90 | 0.300 / 0.300 / 0.347 | 0.00 / 375.27 / 0.00 |
| bracket L4 | kernel | 0 / 0.00 | 390/422 | 23 / 48.46 | 17 / 161.2 / 3.55 | 414 / 661.8 / 18.23 | 0.300 / 0.370 / 0.370 | 0.00 / 375.27 / 0.00 |
| bracket L4 | baseline | 0 / 0.00 | 4/14 | 2 / 33.81 | 0 / 0.0 / 0.00 | 3 / 32.8 / 0.83 | 0.300 / 0.300 / 0.323 | 0.00 / 375.27 / 0.00 |
| bracket L5 | kernel | 0 / 0.00 | 173/231 | 4 / 7.82 | 3 / 23.0 / 0.54 | 225 / 971.1 / 22.53 | 0.300 / 0.370 / 0.370 | 0.00 / 375.27 / 0.00 |
| bracket L5 | baseline | 0 / 0.00 | 0/13 | 0 / 0.00 | 0 / 0.0 / 0.00 | 8 / 1176.9 / 23.74 | 0.300 / 0.300 / 0.300 | 0.00 / 375.27 / 0.00 |
| bracket L6 | kernel | 0 / 0.00 | 212/217 | 31 / 61.23 | 43 / 150.7 / 3.89 | 215 / 439.5 / 12.41 | 0.370 / 0.370 / 0.394 | 0.00 / 388.40 / 0.00 |
| bracket L6 | baseline | 0 / 0.00 | 0/2 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.300 / 0.347 | 0.00 / 388.40 / 0.00 |
| bracket L0 | baseline-off | 5 / 8.77 | 12/51 | 5 / 55.41 | 6 / 14.9 / 0.39 | 26 / 959.0 / 19.54 | 0.300 / 0.300 / 0.347 | 0.00 / 324.54 / 157.41 |
| bracket L1 | baseline-off | 5 / 8.77 | 10/51 | 5 / 11.21 | 6 / 14.9 / 0.39 | 25 / 948.3 / 19.24 | 0.300 / 0.300 / 0.370 | 0.00 / 324.53 / 72.45 |
| bracket L2 | baseline-off | 5 / 8.77 | 12/45 | 5 / 87.57 | 6 / 14.9 / 0.39 | 32 / 107.9 / 2.54 | 0.300 / 0.300 / 0.300 | 0.00 / 324.53 / 72.45 |
| bracket L3 | baseline-off | 0 / 0.00 | 3/15 | 3 / 0.04 | 0 / 0.0 / 0.00 | 5 / 36.1 / 0.90 | 0.300 / 0.300 / 0.347 | 0.00 / 375.27 / 0.00 |
| bracket L4 | baseline-off | 0 / 0.00 | 4/14 | 2 / 33.81 | 0 / 0.0 / 0.00 | 3 / 32.8 / 0.83 | 0.300 / 0.300 / 0.323 | 0.00 / 375.27 / 0.00 |
| bracket L5 | baseline-off | 0 / 0.00 | 0/13 | 0 / 0.00 | 0 / 0.0 / 0.00 | 8 / 1176.9 / 23.74 | 0.300 / 0.300 / 0.300 | 0.00 / 375.27 / 0.00 |
| bracket L6 | baseline-off | 0 / 0.00 | 0/2 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.300 / 0.347 | 0.00 / 388.40 / 0.00 |
| bracket L0 | flag-on | 4 / 6.43 | 19/58 | 4 / 55.41 | 13 / 8.7 / 0.36 | 33 / 952.8 / 19.50 | 0.300 / 0.300 / 0.417 | 0.10 / 324.54 / 157.41 |
| bracket L1 | flag-on | 4 / 6.43 | 17/58 | 4 / 11.21 | 13 / 8.7 / 0.36 | 32 / 942.2 / 19.20 | 0.300 / 0.300 / 0.417 | 0.10 / 324.53 / 72.45 |
| bracket L2 | flag-on | 4 / 6.43 | 19/52 | 4 / 87.57 | 13 / 8.7 / 0.36 | 39 / 101.7 / 2.51 | 0.300 / 0.300 / 0.417 | 0.10 / 324.53 / 72.45 |
| bracket L3 | flag-on | 0 / 0.00 | 3/15 | 3 / 0.04 | 0 / 0.0 / 0.00 | 5 / 36.1 / 0.90 | 0.300 / 0.300 / 0.347 | 0.00 / 375.27 / 0.00 |
| bracket L4 | flag-on | 0 / 0.00 | 4/14 | 2 / 33.81 | 0 / 0.0 / 0.00 | 3 / 32.8 / 0.83 | 0.300 / 0.300 / 0.323 | 0.00 / 375.27 / 0.00 |
| bracket L5 | flag-on | 0 / 0.00 | 0/13 | 0 / 0.00 | 0 / 0.0 / 0.00 | 8 / 1176.9 / 23.74 | 0.300 / 0.300 / 0.300 | 0.00 / 375.27 / 0.00 |
| bracket L6 | flag-on | 0 / 0.00 | 0/2 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.300 / 0.347 | 0.00 / 388.40 / 0.00 |
| bracket L0 | flag-off | 5 / 8.77 | 12/51 | 5 / 55.41 | 6 / 14.9 / 0.39 | 26 / 959.0 / 19.54 | 0.300 / 0.300 / 0.347 | 0.00 / 324.54 / 157.41 |
| bracket L1 | flag-off | 5 / 8.77 | 10/51 | 5 / 11.21 | 6 / 14.9 / 0.39 | 25 / 948.3 / 19.24 | 0.300 / 0.300 / 0.370 | 0.00 / 324.53 / 72.45 |
| bracket L2 | flag-off | 5 / 8.77 | 12/45 | 5 / 87.57 | 6 / 14.9 / 0.39 | 32 / 107.9 / 2.54 | 0.300 / 0.300 / 0.300 | 0.00 / 324.53 / 72.45 |
| bracket L3 | flag-off | 0 / 0.00 | 3/15 | 3 / 0.04 | 0 / 0.0 / 0.00 | 5 / 36.1 / 0.90 | 0.300 / 0.300 / 0.347 | 0.00 / 375.27 / 0.00 |
| bracket L4 | flag-off | 0 / 0.00 | 4/14 | 2 / 33.81 | 0 / 0.0 / 0.00 | 3 / 32.8 / 0.83 | 0.300 / 0.300 / 0.323 | 0.00 / 375.27 / 0.00 |
| bracket L5 | flag-off | 0 / 0.00 | 0/13 | 0 / 0.00 | 0 / 0.0 / 0.00 | 8 / 1176.9 / 23.74 | 0.300 / 0.300 / 0.300 | 0.00 / 375.27 / 0.00 |
| bracket L6 | flag-off | 0 / 0.00 | 0/2 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.300 / 0.347 | 0.00 / 388.40 / 0.00 |
| mold L0 | kernel | 0 / 0.00 | 23/33 | 81 / 1.24 | 0 / 0.0 / 0.00 | 32 / 48.2 / 1.33 | 0.300 / 0.370 / 0.394 | 0.00 / 76.01 / 354.74 |
| mold L0 | baseline | 157 / 10.20 | 16/19 | 157 / 70.78 | 14 / 521.1 / 10.53 | 18 / 625.4 / 12.61 | 0.464 / 0.628 / 0.698 | 65.89 / 76.01 / 354.74 |
| mold L1 | kernel | 0 / 0.00 | 17/26 | 68 / 2.20 | 0 / 0.0 / 0.00 | 25 / 37.6 / 1.01 | 0.300 / 0.370 / 0.370 | 0.00 / 74.01 / 354.21 |
| mold L1 | baseline | 105 / 9.09 | 29/32 | 105 / 68.78 | 28 / 975.2 / 19.69 | 32 / 1076.3 / 21.72 | 0.464 / 0.581 / 0.652 | 62.99 / 74.01 / 354.21 |
| mold L2 | kernel | 0 / 0.00 | 20/30 | 68 / 1.79 | 0 / 0.0 / 0.00 | 29 / 37.1 / 1.07 | 0.300 / 0.347 / 0.394 | 0.00 / 71.71 / 353.68 |
| mold L2 | baseline | 0 / 0.00 | 2/5 | 1 / 64.95 | 1 / 30.3 / 0.61 | 4 / 102.6 / 2.05 | 0.300 / 0.300 / 0.370 | 0.00 / 71.71 / 353.68 |
| mold L3 | kernel | 0 / 0.00 | 329/406 | 73 / 7.53 | 10 / 48.8 / 1.11 | 368 / 887.9 / 22.47 | 0.300 / 0.370 / 1.894 | 16.14 / 386.98 / 35.25 |
| mold L3 | baseline | 6 / 4.64 | 77/78 | 48 / 100.42 | 4 / 184.5 / 3.75 | 41 / 1302.6 / 26.59 | 0.300 / 1.519 / 1.894 | 93.38 / 386.98 / 35.25 |
| mold L4 | kernel | 0 / 0.00 | 17/26 | 134 / 2.97 | 0 / 0.0 / 0.00 | 25 / 57.0 / 1.51 | 0.300 / 0.370 / 0.394 | 0.00 / 66.20 / 352.62 |
| mold L4 | baseline | 0 / 0.00 | 1/3 | 1 / 68.83 | 0 / 0.0 / 0.00 | 2 / 27.4 / 0.57 | 0.300 / 0.300 / 0.370 | 0.00 / 66.20 / 352.62 |
| mold L5 | kernel | 0 / 0.00 | 33/45 | 23 / 56.84 | 10 / 8.2 / 0.28 | 44 / 26.3 / 1.04 | 0.300 / 0.370 / 0.394 | 0.00 / 63.01 / 352.09 |
| mold L5 | baseline | 11 / 13.48 | 6/6 | 12 / 37.61 | 5 / 23.9 / 0.55 | 6 / 41.1 / 1.00 | 0.300 / 1.191 / 1.284 | 24.46 / 63.01 / 352.09 |
| mold L6 | kernel | 0 / 0.00 | 2/59 | 1 / 3.88 | 1 / 56.6 / 1.15 | 51 / 2372.9 / 48.48 | 0.300 / 0.300 / 0.300 | 0.00 / 272.10 / 140.24 |
| mold L6 | baseline | 0 / 0.00 | 1/52 | 1 / 9.26 | 1 / 97.6 / 1.97 | 52 / 7203.8 / 144.68 | 0.300 / 0.300 / 0.300 | 0.00 / 272.10 / 140.24 |
| mold L7 | kernel | 0 / 0.00 | 56/59 | 60 / 27.14 | 14 / 9.2 / 0.33 | 59 / 47.4 / 1.77 | 0.300 / 0.370 / 0.417 | 0.09 / 59.37 / 419.58 |
| mold L7 | baseline | 41 / 12.64 | 1/1 | 41 / 12.64 | 0 / 0.0 / 0.00 | 1 / 19.8 / 0.41 | 0.558 / 0.839 / 0.909 | 45.19 / 59.37 / 419.58 |
| mold L8 | kernel | 0 / 0.00 | 149/237 | 32 / 20.38 | 47 / 12.1 / 0.65 | 237 / 53.8 / 3.30 | 0.300 / 0.347 / 0.394 | 0.00 / 55.30 / 434.62 |
| mold L8 | baseline | 0 / 0.00 | 1/2 | 1 / 13.32 | 1 / 15.7 / 0.31 | 2 / 37.4 / 0.90 | 0.300 / 0.300 / 0.370 | 0.00 / 55.30 / 434.62 |
| mold L9 | kernel | 1 / 0.01 | 153/153 | 52 / 13.66 | 40 / 12.8 / 0.79 | 153 / 41.3 / 2.67 | 0.300 / 0.370 / 0.394 | 0.00 / 50.57 / 440.06 |
| mold L9 | baseline | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 1 / 15.3 / 0.45 | 0.300 / 0.347 / 0.394 | 0.00 / 50.57 / 440.06 |
| mold L10 | kernel | 1 / 0.01 | 57/57 | 80 / 6.50 | 8 / 3.8 / 0.18 | 57 / 20.9 / 1.01 | 0.300 / 0.370 / 0.417 | 0.09 / 45.18 / 443.55 |
| mold L10 | baseline | 78 / 2.71 | 1/1 | 78 / 2.71 | 0 / 0.0 / 0.00 | 1 / 6.7 / 0.15 | 0.394 / 0.511 / 0.558 | 20.21 / 45.18 / 443.55 |
| mold L11 | kernel | 28 / 27.67 | 810/810 | 21 / 37.08 | 37 / 87.2 / 2.31 | 783 / 1489.0 / 42.83 | 0.300 / 2.480 / 13.284 | 49.64 / 448.50 / 36.10 |
| mold L11 | baseline | 81 / 61.29 | 133/133 | 107 / 63.40 | 7 / 18.8 / 0.48 | 100 / 908.1 / 19.78 | 0.300 / 12.722 / 15.534 | 143.01 / 448.50 / 36.10 |
| mold L12 | kernel | 3 / 0.03 | 563/574 | 5 / 1.65 | 8 / 12.6 / 0.38 | 555 / 1865.1 / 46.77 | 0.300 / 0.300 / 12.066 | 12.93 / 353.96 / 101.35 |
| mold L12 | baseline | 3 / 0.41 | 170/204 | 43 / 3.37 | 9 / 73.8 / 1.63 | 177 / 946.2 / 21.25 | 0.300 / 0.441 / 13.941 | 24.07 / 353.96 / 101.35 |
| mold L13 | kernel | 10 / 5.33 | 284/322 | 11 / 59.54 | 27 / 89.4 / 2.27 | 319 / 413.2 / 12.33 | 0.300 / 0.370 / 0.511 | 5.20 / 418.18 / 37.38 |
| mold L13 | baseline | 16 / 5.12 | 37/37 | 16 / 8.85 | 7 / 15.0 / 0.40 | 36 / 37.0 / 1.29 | 0.300 / 0.300 / 0.511 | 4.83 / 418.18 / 37.38 |
| mold L14 | kernel | 67 / 3.32 | 40/40 | 67 / 5.11 | 6 / 19.4 / 0.48 | 40 / 68.9 / 1.90 | 0.300 / 0.441 / 0.464 | 2.70 / 35.98 / 419.22 |
| mold L14 | baseline | 53 / 3.79 | 3/3 | 54 / 4.10 | 3 / 19.4 / 0.44 | 3 / 19.4 / 0.44 | 0.347 / 0.441 / 0.464 | 5.76 / 35.98 / 419.22 |
| mold L15 | kernel | 89 / 0.79 | 0/0 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.347 / 0.394 / 0.394 | 0.00 / 35.37 / 419.40 |
| mold L15 | baseline | 89 / 0.79 | 3/3 | 89 / 0.79 | 0 / 0.0 / 0.00 | 3 / 13.6 / 0.32 | 0.300 / 0.394 / 0.394 | 0.00 / 35.37 / 419.40 |
| mold L16 | kernel | 0 / 0.00 | 0/0 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | — / — / — | 0.00 / 0.00 / 448.97 |
| mold L16 | baseline | 0 / 0.00 | 0/0 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | — / — / — | 0.00 / 0.00 / 448.97 |
| mold L17 | kernel | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.370 / 0.370 / 0.370 | 0.00 / 382.11 / 132.03 |
| mold L17 | baseline | 0 / 0.00 | 8/9 | 1 / 214.73 | 0 / 0.0 / 0.00 | 4 / 389.7 / 7.82 | 0.300 / 0.300 / 0.417 | 0.14 / 382.11 / 132.03 |
| mold L0 | baseline-off | 157 / 10.20 | 16/19 | 157 / 70.78 | 14 / 521.1 / 10.53 | 18 / 625.4 / 12.61 | 0.464 / 0.628 / 0.698 | 65.89 / 76.01 / 354.74 |
| mold L1 | baseline-off | 105 / 9.09 | 29/32 | 105 / 68.78 | 28 / 975.2 / 19.69 | 32 / 1076.3 / 21.72 | 0.464 / 0.581 / 0.652 | 62.99 / 74.01 / 354.21 |
| mold L2 | baseline-off | 0 / 0.00 | 2/5 | 1 / 64.95 | 1 / 30.3 / 0.61 | 4 / 102.6 / 2.05 | 0.300 / 0.300 / 0.370 | 0.00 / 71.71 / 353.68 |
| mold L3 | baseline-off | 6 / 4.64 | 77/78 | 48 / 100.42 | 4 / 184.5 / 3.75 | 41 / 1302.6 / 26.59 | 0.300 / 1.519 / 1.894 | 93.38 / 386.98 / 35.25 |
| mold L4 | baseline-off | 1 / 66.82 | 5/5 | 1 / 68.83 | 4 / 3.4 / 0.13 | 5 / 24.5 / 0.56 | 1.378 / 1.683 / 1.777 | 66.20 / 66.20 / 352.62 |
| mold L5 | baseline-off | 11 / 13.48 | 6/6 | 12 / 37.61 | 5 / 23.9 / 0.55 | 6 / 41.1 / 1.00 | 0.300 / 1.191 / 1.284 | 24.46 / 63.01 / 352.09 |
| mold L6 | baseline-off | 0 / 0.00 | 1/52 | 1 / 9.26 | 1 / 97.6 / 1.97 | 52 / 7203.8 / 144.68 | 0.300 / 0.300 / 0.300 | 0.00 / 272.10 / 140.24 |
| mold L7 | baseline-off | 41 / 12.64 | 1/1 | 41 / 12.64 | 0 / 0.0 / 0.00 | 1 / 19.8 / 0.41 | 0.558 / 0.839 / 0.909 | 45.19 / 59.37 / 419.58 |
| mold L8 | baseline-off | 0 / 0.00 | 1/2 | 1 / 13.32 | 1 / 15.7 / 0.31 | 2 / 37.4 / 0.90 | 0.300 / 0.300 / 0.370 | 0.00 / 55.30 / 434.62 |
| mold L9 | baseline-off | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 1 / 15.3 / 0.45 | 0.300 / 0.347 / 0.394 | 0.00 / 50.57 / 440.06 |
| mold L10 | baseline-off | 78 / 2.71 | 1/1 | 78 / 2.71 | 0 / 0.0 / 0.00 | 1 / 6.7 / 0.15 | 0.394 / 0.511 / 0.558 | 20.21 / 45.18 / 443.55 |
| mold L11 | baseline-off | 81 / 61.29 | 133/133 | 107 / 63.40 | 7 / 18.8 / 0.48 | 100 / 908.1 / 19.78 | 0.300 / 12.722 / 15.534 | 143.01 / 448.50 / 36.10 |
| mold L12 | baseline-off | 10 / 0.48 | 95/129 | 43 / 3.38 | 8 / 60.8 / 1.35 | 102 / 878.9 / 19.02 | 0.300 / 1.191 / 13.941 | 28.20 / 353.96 / 101.35 |
| mold L13 | baseline-off | 2 / 7.44 | 5/5 | 2 / 8.85 | 0 / 0.0 / 0.00 | 4 / 20.2 / 0.48 | 0.300 / 0.417 / 0.511 | 22.14 / 418.18 / 37.38 |
| mold L14 | baseline-off | 53 / 3.79 | 3/3 | 54 / 4.10 | 3 / 19.4 / 0.44 | 3 / 19.4 / 0.44 | 0.347 / 0.441 / 0.464 | 5.76 / 35.98 / 419.22 |
| mold L15 | baseline-off | 89 / 0.79 | 3/3 | 89 / 0.79 | 0 / 0.0 / 0.00 | 3 / 13.6 / 0.32 | 0.300 / 0.394 / 0.394 | 0.00 / 35.37 / 419.40 |
| mold L16 | baseline-off | 0 / 0.00 | 0/0 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | — / — / — | 0.00 / 0.00 / 448.97 |
| mold L17 | baseline-off | 0 / 0.00 | 8/9 | 1 / 214.73 | 0 / 0.0 / 0.00 | 4 / 389.7 / 7.82 | 0.300 / 0.300 / 0.417 | 0.14 / 382.11 / 132.03 |
| mold L0 | flag-on | 157 / 10.20 | 16/19 | 157 / 70.78 | 14 / 521.1 / 10.53 | 18 / 625.4 / 12.61 | 0.464 / 0.628 / 0.698 | 65.89 / 76.01 / 354.74 |
| mold L1 | flag-on | 105 / 9.09 | 29/32 | 105 / 68.78 | 28 / 975.2 / 19.69 | 32 / 1076.3 / 21.72 | 0.464 / 0.581 / 0.652 | 62.99 / 74.01 / 354.21 |
| mold L2 | flag-on | 0 / 0.00 | 2/5 | 1 / 64.95 | 1 / 30.3 / 0.61 | 4 / 102.6 / 2.05 | 0.300 / 0.300 / 0.370 | 0.00 / 71.71 / 353.68 |
| mold L3 | flag-on | 11 / 9.76 | 147/148 | 48 / 100.42 | 12 / 190.7 / 3.98 | 111 / 1353.8 / 28.55 | 0.300 / 0.464 / 1.894 | 62.05 / 386.98 / 35.25 |
| mold L4 | flag-on | 1 / 66.82 | 5/5 | 1 / 68.83 | 4 / 3.4 / 0.13 | 5 / 24.5 / 0.56 | 1.378 / 1.683 / 1.777 | 66.20 / 66.20 / 352.62 |
| mold L5 | flag-on | 11 / 13.48 | 6/6 | 12 / 37.61 | 5 / 23.9 / 0.55 | 6 / 41.1 / 1.00 | 0.300 / 1.191 / 1.284 | 24.46 / 63.01 / 352.09 |
| mold L6 | flag-on | 0 / 0.00 | 1/52 | 1 / 9.26 | 1 / 97.6 / 1.97 | 52 / 7203.8 / 144.68 | 0.300 / 0.300 / 0.300 | 0.00 / 272.10 / 140.24 |
| mold L7 | flag-on | 41 / 12.64 | 1/1 | 41 / 12.64 | 0 / 0.0 / 0.00 | 1 / 19.8 / 0.41 | 0.558 / 0.839 / 0.909 | 45.19 / 59.37 / 419.58 |
| mold L8 | flag-on | 0 / 0.00 | 1/2 | 1 / 13.32 | 1 / 15.7 / 0.31 | 2 / 37.4 / 0.90 | 0.300 / 0.300 / 0.370 | 0.00 / 55.30 / 434.62 |
| mold L9 | flag-on | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 1 / 15.3 / 0.45 | 0.300 / 0.347 / 0.394 | 0.00 / 50.57 / 440.06 |
| mold L10 | flag-on | 78 / 2.71 | 1/1 | 78 / 2.71 | 0 / 0.0 / 0.00 | 1 / 6.7 / 0.15 | 0.394 / 0.511 / 0.558 | 20.21 / 45.18 / 443.55 |
| mold L11 | flag-on | 83 / 61.63 | 452/452 | 128 / 64.50 | 8 / 24.3 / 0.59 | 419 / 1118.8 / 28.16 | 0.300 / 1.331 / 13.284 | 119.96 / 448.50 / 36.10 |
| mold L12 | flag-on | 8 / 0.78 | 233/267 | 43 / 4.73 | 11 / 66.7 / 1.51 | 240 / 927.3 / 21.81 | 0.300 / 0.441 / 12.816 | 27.17 / 353.96 / 101.35 |
| mold L13 | flag-on | 5 / 7.35 | 8/8 | 5 / 8.85 | 1 / 0.2 / 0.02 | 7 / 29.4 / 0.70 | 0.300 / 0.417 / 0.511 | 22.14 / 418.18 / 37.38 |
| mold L14 | flag-on | 53 / 3.79 | 3/3 | 54 / 4.10 | 3 / 19.4 / 0.44 | 3 / 19.4 / 0.44 | 0.347 / 0.441 / 0.464 | 5.76 / 35.98 / 419.22 |
| mold L15 | flag-on | 89 / 0.79 | 3/3 | 89 / 0.79 | 0 / 0.0 / 0.00 | 3 / 13.6 / 0.32 | 0.300 / 0.394 / 0.394 | 0.00 / 35.37 / 419.40 |
| mold L16 | flag-on | 0 / 0.00 | 0/0 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | — / — / — | 0.00 / 0.00 / 448.97 |
| mold L17 | flag-on | 0 / 0.00 | 8/9 | 1 / 214.73 | 0 / 0.0 / 0.00 | 4 / 389.7 / 7.82 | 0.300 / 0.300 / 0.417 | 0.14 / 382.11 / 132.03 |
| mold L0 | flag-off | 157 / 10.20 | 16/19 | 157 / 70.78 | 14 / 521.1 / 10.53 | 18 / 625.4 / 12.61 | 0.464 / 0.628 / 0.698 | 65.89 / 76.01 / 354.74 |
| mold L1 | flag-off | 105 / 9.09 | 29/32 | 105 / 68.78 | 28 / 975.2 / 19.69 | 32 / 1076.3 / 21.72 | 0.464 / 0.581 / 0.652 | 62.99 / 74.01 / 354.21 |
| mold L2 | flag-off | 0 / 0.00 | 2/5 | 1 / 64.95 | 1 / 30.3 / 0.61 | 4 / 102.6 / 2.05 | 0.300 / 0.300 / 0.370 | 0.00 / 71.71 / 353.68 |
| mold L3 | flag-off | 6 / 4.64 | 77/78 | 48 / 100.42 | 4 / 184.5 / 3.75 | 41 / 1302.6 / 26.59 | 0.300 / 1.519 / 1.894 | 93.38 / 386.98 / 35.25 |
| mold L4 | flag-off | 1 / 66.82 | 5/5 | 1 / 68.83 | 4 / 3.4 / 0.13 | 5 / 24.5 / 0.56 | 1.378 / 1.683 / 1.777 | 66.20 / 66.20 / 352.62 |
| mold L5 | flag-off | 11 / 13.48 | 6/6 | 12 / 37.61 | 5 / 23.9 / 0.55 | 6 / 41.1 / 1.00 | 0.300 / 1.191 / 1.284 | 24.46 / 63.01 / 352.09 |
| mold L6 | flag-off | 0 / 0.00 | 1/52 | 1 / 9.26 | 1 / 97.6 / 1.97 | 52 / 7203.8 / 144.68 | 0.300 / 0.300 / 0.300 | 0.00 / 272.10 / 140.24 |
| mold L7 | flag-off | 41 / 12.64 | 1/1 | 41 / 12.64 | 0 / 0.0 / 0.00 | 1 / 19.8 / 0.41 | 0.558 / 0.839 / 0.909 | 45.19 / 59.37 / 419.58 |
| mold L8 | flag-off | 0 / 0.00 | 1/2 | 1 / 13.32 | 1 / 15.7 / 0.31 | 2 / 37.4 / 0.90 | 0.300 / 0.300 / 0.370 | 0.00 / 55.30 / 434.62 |
| mold L9 | flag-off | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 1 / 15.3 / 0.45 | 0.300 / 0.347 / 0.394 | 0.00 / 50.57 / 440.06 |
| mold L10 | flag-off | 78 / 2.71 | 1/1 | 78 / 2.71 | 0 / 0.0 / 0.00 | 1 / 6.7 / 0.15 | 0.394 / 0.511 / 0.558 | 20.21 / 45.18 / 443.55 |
| mold L11 | flag-off | 81 / 61.29 | 133/133 | 107 / 63.40 | 7 / 18.8 / 0.48 | 100 / 908.1 / 19.78 | 0.300 / 12.722 / 15.534 | 143.01 / 448.50 / 36.10 |
| mold L12 | flag-off | 10 / 0.48 | 95/129 | 43 / 3.38 | 8 / 60.8 / 1.35 | 102 / 878.9 / 19.02 | 0.300 / 1.191 / 13.941 | 28.20 / 353.96 / 101.35 |
| mold L13 | flag-off | 2 / 7.44 | 5/5 | 2 / 8.85 | 0 / 0.0 / 0.00 | 4 / 20.2 / 0.48 | 0.300 / 0.417 / 0.511 | 22.14 / 418.18 / 37.38 |
| mold L14 | flag-off | 53 / 3.79 | 3/3 | 54 / 4.10 | 3 / 19.4 / 0.44 | 3 / 19.4 / 0.44 | 0.347 / 0.441 / 0.464 | 5.76 / 35.98 / 419.22 |
| mold L15 | flag-off | 89 / 0.79 | 3/3 | 89 / 0.79 | 0 / 0.0 / 0.00 | 3 / 13.6 / 0.32 | 0.300 / 0.394 / 0.394 | 0.00 / 35.37 / 419.40 |
| mold L16 | flag-off | 0 / 0.00 | 0/0 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | — / — / — | 0.00 / 0.00 / 448.97 |
| mold L17 | flag-off | 0 / 0.00 | 8/9 | 1 / 214.73 | 0 / 0.0 / 0.00 | 4 / 389.7 / 7.82 | 0.300 / 0.300 / 0.417 | 0.14 / 382.11 / 132.03 |
| manifold L0 | kernel | 29 / 40.29 | 910/910 | 33 / 55.79 | 119 / 208.3 / 6.35 | 901 / 1704.2 / 48.32 | 0.300 / 0.394 / 1.120 | 21.64 / 509.88 / 98.05 |
| manifold L0 | baseline | 120 / 24.47 | 286/298 | 133 / 85.02 | 171 / 175.6 / 6.18 | 278 / 2079.8 / 45.99 | 0.300 / 0.300 / 1.120 | 10.48 / 509.88 / 98.05 |
| manifold L1 | kernel | 45 / 2.55 | 449/451 | 46 / 9.98 | 45 / 37.0 / 1.63 | 445 / 1964.2 / 45.93 | 0.300 / 0.300 / 0.745 | 1.74 / 465.37 / 142.56 |
| manifold L1 | baseline | 0 / 0.00 | 37/134 | 38 / 18.64 | 6 / 135.6 / 2.74 | 127 / 2367.1 / 49.16 | 0.300 / 0.300 / 0.417 | 0.06 / 465.37 / 142.56 |
| manifold L2 | kernel | 13 / 33.27 | 924/983 | 20 / 48.78 | 77 / 283.6 / 7.09 | 980 / 2208.1 / 61.76 | 0.300 / 0.792 / 12.042 | 47.68 / 566.16 / 93.75 |
| manifold L2 | baseline | 89 / 52.21 | 327/327 | 103 / 64.33 | 23 / 21.0 / 0.70 | 326 / 1814.9 / 41.09 | 0.300 / 0.933 / 12.394 | 77.54 / 566.16 / 93.75 |
| manifold L3 | kernel | 11 / 37.68 | 858/917 | 20 / 53.19 | 67 / 279.6 / 6.78 | 913 / 2147.9 / 59.18 | 0.300 / 0.792 / 12.019 | 49.01 / 566.08 / 93.82 |
| manifold L3 | baseline | 89 / 52.21 | 368/368 | 98 / 64.37 | 23 / 21.0 / 0.70 | 367 / 1764.1 / 40.56 | 0.300 / 0.933 / 12.253 | 76.78 / 566.08 / 93.82 |
| manifold L4 | kernel | 2 / 22.93 | 41/41 | 2 / 38.54 | 17 / 42.2 / 1.09 | 41 / 62.9 / 1.75 | 0.300 / 0.956 / 1.120 | 11.27 / 44.51 / 615.38 |
| manifold L4 | baseline | 2 / 26.37 | 9/9 | 2 / 36.17 | 7 / 84.7 / 1.86 | 9 / 100.8 / 2.21 | 0.300 / 0.956 / 1.120 | 13.79 / 44.51 / 615.38 |
| manifold L5 | kernel | 10 / 14.10 | 837/896 | 20 / 22.63 | 55 / 240.8 / 5.93 | 892 / 2117.2 / 58.67 | 0.300 / 0.581 / 4.519 | 36.15 / 521.53 / 57.69 |
| manifold L5 | baseline | 96 / 3.33 | 548/553 | 98 / 21.31 | 18 / 60.3 / 1.43 | 552 / 1894.5 / 45.28 | 0.300 / 0.370 / 12.253 | 21.49 / 521.53 / 57.69 |
| manifold L6 | kernel | 8 / 13.77 | 850/909 | 20 / 22.63 | 56 / 247.6 / 6.08 | 905 / 2021.8 / 56.95 | 0.300 / 0.792 / 12.206 | 41.79 / 521.52 / 57.69 |
| manifold L6 | baseline | 71 / 5.04 | 282/287 | 72 / 21.61 | 7 / 33.0 / 0.76 | 286 / 1813.2 / 40.48 | 0.300 / 0.605 / 12.136 | 33.27 / 521.52 / 57.69 |
| manifold L7 | kernel | 7 / 12.13 | 743/751 | 15 / 24.70 | 25 / 16.8 / 0.78 | 749 / 1782.9 / 49.31 | 0.300 / 2.105 / 12.042 | 37.03 / 179.38 / 399.83 |
| manifold L7 | baseline | 126 / 1.35 | 288/293 | 127 / 21.58 | 5 / 16.0 / 0.39 | 293 / 1945.8 / 43.42 | 0.300 / 2.128 / 12.136 | 31.46 / 179.38 / 399.83 |
| manifold L8 | kernel | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.370 / 0.370 | 0.00 / 342.10 / 0.00 |
| manifold L8 | baseline | 3 / 0.04 | 10/10 | 3 / 144.96 | 5 / 13.8 / 0.31 | 5 / 13.8 / 0.31 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L9 | kernel | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.370 / 0.370 | 0.00 / 342.10 / 0.00 |
| manifold L9 | baseline | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L10 | kernel | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.370 / 0.370 | 0.00 / 342.10 / 0.00 |
| manifold L10 | baseline | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L11 | kernel | 0 / 0.00 | 0/1 | 0 / 0.00 | 0 / 0.0 / 0.00 | 0 / 0.0 / 0.00 | 0.300 / 0.370 / 0.370 | 0.00 / 342.10 / 0.00 |
| manifold L11 | baseline | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L0 | baseline-off | 119 / 47.04 | 131/143 | 133 / 85.02 | 19 / 110.6 / 2.48 | 123 / 1999.3 / 41.96 | 0.300 / 0.886 / 1.120 | 44.75 / 509.88 / 98.05 |
| manifold L1 | baseline-off | 0 / 0.00 | 37/134 | 38 / 18.64 | 6 / 135.6 / 2.74 | 127 / 2367.1 / 49.16 | 0.300 / 0.300 / 0.417 | 0.06 / 465.37 / 142.56 |
| manifold L2 | baseline-off | 89 / 58.20 | 292/292 | 89 / 72.88 | 6 / 29.2 / 0.69 | 291 / 1837.9 / 41.22 | 0.300 / 0.933 / 12.394 | 80.59 / 566.16 / 93.75 |
| manifold L3 | baseline-off | 45 / 60.36 | 283/283 | 45 / 72.88 | 5 / 16.1 / 0.40 | 282 / 1732.9 / 38.93 | 0.300 / 0.956 / 12.675 | 82.95 / 566.08 / 93.82 |
| manifold L4 | baseline-off | 2 / 26.37 | 9/9 | 2 / 36.17 | 7 / 84.7 / 1.86 | 9 / 100.8 / 2.21 | 0.300 / 0.956 / 1.120 | 13.79 / 44.51 / 615.38 |
| manifold L5 | baseline-off | 70 / 5.03 | 294/299 | 72 / 21.62 | 8 / 57.4 / 1.25 | 298 / 1808.4 / 40.56 | 0.300 / 0.581 / 12.253 | 32.93 / 521.53 / 57.69 |
| manifold L6 | baseline-off | 71 / 5.04 | 282/287 | 72 / 21.61 | 7 / 33.0 / 0.75 | 286 / 1813.2 / 40.48 | 0.300 / 0.605 / 12.136 | 33.27 / 521.52 / 57.69 |
| manifold L7 | baseline-off | 126 / 1.35 | 288/293 | 127 / 21.58 | 5 / 16.0 / 0.39 | 293 / 1945.8 / 43.42 | 0.300 / 2.128 / 12.136 | 31.46 / 179.38 / 399.83 |
| manifold L8 | baseline-off | 3 / 0.04 | 10/10 | 3 / 144.96 | 5 / 13.8 / 0.31 | 5 / 13.8 / 0.31 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L9 | baseline-off | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L10 | baseline-off | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L11 | baseline-off | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L0 | flag-on | 120 / 19.71 | 167/179 | 133 / 85.02 | 50 / 134.8 / 3.38 | 159 / 2036.7 / 43.21 | 0.300 / 0.300 / 1.050 | 10.39 / 509.88 / 98.05 |
| manifold L1 | flag-on | 0 / 0.00 | 37/134 | 38 / 18.64 | 6 / 135.6 / 2.74 | 127 / 2367.1 / 49.16 | 0.300 / 0.300 / 0.417 | 0.06 / 465.37 / 142.56 |
| manifold L2 | flag-on | 144 / 49.86 | 734/734 | 146 / 66.03 | 11 / 31.9 / 0.81 | 733 / 2139.5 / 53.14 | 0.300 / 0.933 / 1.448 | 59.80 / 566.16 / 93.75 |
| manifold L3 | flag-on | 83 / 51.30 | 607/607 | 83 / 66.23 | 12 / 19.5 / 0.56 | 606 / 1902.7 / 46.55 | 0.300 / 0.933 / 2.362 | 64.63 / 566.08 / 93.82 |
| manifold L4 | flag-on | 2 / 26.37 | 9/9 | 2 / 36.17 | 7 / 84.7 / 1.86 | 9 / 100.8 / 2.21 | 0.300 / 0.956 / 1.120 | 13.79 / 44.51 / 615.38 |
| manifold L5 | flag-on | 76 / 3.36 | 589/594 | 80 / 22.46 | 13 / 61.0 / 1.41 | 593 / 1964.6 / 47.61 | 0.300 / 0.300 / 2.972 | 20.52 / 521.53 / 57.69 |
| manifold L6 | flag-on | 84 / 3.30 | 680/685 | 84 / 24.35 | 17 / 57.6 / 1.42 | 684 / 1917.6 / 47.64 | 0.300 / 0.300 / 1.425 | 17.79 / 521.52 / 57.69 |
| manifold L7 | flag-on | 128 / 1.41 | 637/642 | 135 / 21.58 | 6 / 17.3 / 0.43 | 642 / 2104.3 / 51.11 | 0.300 / 0.628 / 1.613 | 16.28 / 179.38 / 399.83 |
| manifold L8 | flag-on | 3 / 0.04 | 10/10 | 3 / 144.96 | 5 / 13.8 / 0.31 | 5 / 13.8 / 0.31 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L9 | flag-on | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L10 | flag-on | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L11 | flag-on | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L0 | flag-off | 119 / 47.04 | 131/143 | 133 / 85.02 | 19 / 110.6 / 2.48 | 123 / 1999.3 / 41.96 | 0.300 / 0.886 / 1.120 | 44.75 / 509.88 / 98.05 |
| manifold L1 | flag-off | 0 / 0.00 | 37/134 | 38 / 18.64 | 6 / 135.6 / 2.74 | 127 / 2367.1 / 49.16 | 0.300 / 0.300 / 0.417 | 0.06 / 465.37 / 142.56 |
| manifold L2 | flag-off | 89 / 58.20 | 292/292 | 89 / 72.88 | 6 / 29.2 / 0.69 | 291 / 1837.9 / 41.22 | 0.300 / 0.933 / 12.394 | 80.59 / 566.16 / 93.75 |
| manifold L3 | flag-off | 45 / 60.36 | 283/283 | 45 / 72.88 | 5 / 16.1 / 0.40 | 282 / 1732.9 / 38.93 | 0.300 / 0.956 / 12.675 | 82.95 / 566.08 / 93.82 |
| manifold L4 | flag-off | 2 / 26.37 | 9/9 | 2 / 36.17 | 7 / 84.7 / 1.86 | 9 / 100.8 / 2.21 | 0.300 / 0.956 / 1.120 | 13.79 / 44.51 / 615.38 |
| manifold L5 | flag-off | 70 / 5.03 | 294/299 | 72 / 21.62 | 8 / 57.4 / 1.25 | 298 / 1808.4 / 40.56 | 0.300 / 0.581 / 12.253 | 32.93 / 521.53 / 57.69 |
| manifold L6 | flag-off | 71 / 5.04 | 282/287 | 72 / 21.61 | 7 / 33.0 / 0.75 | 286 / 1813.2 / 40.48 | 0.300 / 0.605 / 12.136 | 33.27 / 521.52 / 57.69 |
| manifold L7 | flag-off | 126 / 1.35 | 288/293 | 127 / 21.58 | 5 / 16.0 / 0.39 | 293 / 1945.8 / 43.42 | 0.300 / 2.128 / 12.136 | 31.46 / 179.38 / 399.83 |
| manifold L8 | flag-off | 3 / 0.04 | 10/10 | 3 / 144.96 | 5 / 13.8 / 0.31 | 5 / 13.8 / 0.31 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L9 | flag-off | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L10 | flag-off | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |
| manifold L11 | flag-off | 3 / 0.04 | 11/12 | 3 / 177.21 | 6 / 17.9 / 0.40 | 7 / 18.2 / 0.42 | 0.300 / 0.300 / 0.441 | 0.26 / 342.10 / 0.00 |

## Pass and stroke receipts

- [After-pass stock gates](after-pass-gates.tsv.gz) contains 30,002 pass checkpoints with count, area, pass length, removal and cleanup data. The table labels identify the old flag-on and flag-off paths, both candidate modes, and the kernel.
- [Single-chord bite limits](single-chord-bites.tsv) lists the scope, case, level, chord, endpoints, length and recorded engagement limit for each emitted single. All 4,621 candidate singles carry a matching limit, up from 2,426 old singles. Of those candidate singles, 4,568 are recorded at 50.13030° and 53 at 56.96624°. The breakdown is 2,747 coupon, 494 isolated and 1,380 whole-schedule singles. Zero pairs merged in the gated candidate.
