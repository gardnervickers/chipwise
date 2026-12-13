# Checking profile bands before projecting a stock triangle

A warm bottom pass-angle edit spends much of its link time projecting
mesh triangles onto the tool. On the pocket 90° edit, the 23 stock sweeps
over 200 µs took 515 ms in a diagnostic run. Forty stock candidate
visits took 510 ms of that, including only 16 ms finding triangle indices.
All 2.90 million candidate triangles were logged. The distance scan
processed 2.62 million, including 2.20 million horizontal in tool
coordinates. The block spent 394 ms on 29 sweeps and 11 ms finding the
indices for 2.04 million triangles. These are nested timings. To repeat,
time the Scenes branch of swept_stock_status, the lookup and visitor loop
in StockDistance::visit_candidates and the candidate loop in distance_impl.
Count triangles after the stop-at-witness check. Remove the timers before
comparing builds.

## Rule

The [distance scan](../../crates/chipwise-contact/src/clearance/narrow.rs)
already bounds the signed distance of its root cell using the union of
axial cylinders enclosing the profile. The candidate and its vertices are
in the same tool frame. The triangle's axial range and a radial support
line bound its gap to each cylinder. The smallest of these gaps, reduced
by the existing roundoff allowance, bounds the gap to the entire solid.
Only a strictly positive gap exceeding a retained witness can skip work.

For the generic multi-band path without spherical tip handling, the
original root cell would take the maximum of this bound and its other
bounds, prune without subdividing, and report at least this lower bound.
No point on the triangle improves the witness. The final lower bound
takes the minimum with that witness or a closer one. Thus the skip cannot
consume subdivision budget, replace a tie or loosen the reported result.
Ties and possible penetration still go through projection. The provider
sees the same ordered candidates. All stock logging, burial probes and
interior sweep checks remain in place. This uses no state across queries.

## Edit timings

Use the sweep edit driver and comparison procedure in
`docs/research/2026-12-13-sweep-endpoints.md` at 46252a363
with baseline 46252a363 and the band check as the sole source difference.
Quick profile, Apple M4 Max, two Rayon workers, default engine options,
four pairs in AB, BA, AB, BA order. Values are median milliseconds.
Through post includes planning, verification and release evaluation.
A separate comparison run matched fresh engines at all ten revisions.
The two binaries emitted byte-identical comparison output.

| Job | Revision | Plan before → after | Through post before → after |
| --- | --- | ---: | ---: |
| Pocket | Initial | 460 → 424 | 580 → 544 |
| | Bottom 90° | 562 → 215 | 595 → 248 |
| | Bottom 45° | 287 → 128 | 321 → 161 |
| | Bottom 60° | 145 → 81 | 178 → 114 |
| | Side −90° | 472 → 402 | 590 → 520 |
| Block | Initial | 1463 → 1405 | 1669 → 1612 |
| | Bottom 90° | 446 → 176 | 522 → 253 |
| | Bottom 45° | 78 → 64 | 156 → 142 |
| | Bottom 60° | 106 → 72 | 185 → 151 |
| | Side −90° | 1422 → 1366 | 1634 → 1577 |

The 90° through-post ranges were 591–595 → 243–250 ms and
516–528 → 251–256 ms. A near-contact workload can pay for a second
band test if the first cannot discard the triangle. Four pairs on two
coupons cannot establish throughput on arbitrary profiles or tail
latency. These are software checks only.

## Independent checks

The new unit comparison uses the original projection path for the same
generic solids, checks distance, witness and lower bound bits and remaining
subdivision budget, and requires a demonstrable skip. It covers exact
ties, adjacent floats, penetration, a shoulder, a rounded profile, seeded
triangles, degenerate edges and zero budget. Local tests include both
longer reference cases in clearance_pruning.

```sh
export RAYON_NUM_THREADS=2 RUST_TEST_THREADS=2
cargo test --locked --profile quick -p chipwise-contact --lib clearance::narrow::tests
cargo test --locked --profile quick -p chipwise-contact --test clearance_pose --test clearance_motion --test clearance_pruning --test clearance_oracle --test backend_equivalence
cargo test --locked --profile quick -p chipwise-contact --test clearance_pruning -- --ignored
```

The first two commands also passed on NixOS using the shared build
harness, applying only the narrow.rs change atop 5a8b962ba (42 tests).
The longer pose and sweep oracles ran on the Mac (44 tests in all).
The optional full-mold throughput test was not run.

## Interaction with incremental stock

Repeat the combined experiment from d52e9d9f1
(`docs/research/2026-12-13-planning-composition.md`) with the
narrow.rs change included. All 24 cross-build records still matched
5a8b962ba byte for byte. The independent rough_finish_acceptance example
passed at default settings, with the two allowance edits through post in
118 and 120 ms.

The combined driver turns the bottom passes after an upstream edit,
a side reversal and an undo. Means of two sessions through post, in ms.
The previous measurements are from the earlier experiment, so use
the alternating pairs above to estimate the isolated effect.

| Edit | Previous default | New default | Previous 8 MiB | New 8 MiB |
| --- | ---: | ---: | ---: | ---: |
| Pocket bottom | 767 | 439 | 574 | 237 |
| Block bottom | 880 | 608 | 519 | 247 |
| Block top | 619 | 632 | 428 | 455 |
| Block side | 1667 | 1571 | 1661 | 1602 |

The block side still took 420 ms to show a linked preview with the
reservation. The first pocket and block plans cost 18 and 38 ms more
with the reservation than without it. Keep the stock option off by default.
