# Proving interior stock in replay

[Verification](../../crates/chipwise-sim/src/verdict.rs) spends most
of the indexed block's replay time classifying cells. In a diagnostic
M4 Max run after changing the top tool, single-setup timers measured
106 and 52 ms in classification including grouping out of 196 ms in
verification. The rotary setup reused 216 of 383 sweep tiles but just
74 of 1,813 verdict entries including surface tiles. The vise reused
none after the transfer changed. The ordered ray keys remain intact.

## Rule

A missing verdict block can emit stock runs directly if both tests pass.

1. Every X and Y ray crossing the block has an uncut interval owning
   its first cell centre and reaching at least the last. Grid centres
   are monotone and the interval to the left owns a shared endpoint.
   Both votes therefore give stock at every centre regardless of Z.
2. Every vertical target crossing list has even length. The count
   through the first Z centre is odd and identical to the count through
   the last. This proves closed-line inside parity throughout. Checking
   just the parity at the two ends could miss a cavity.

For example, crossings at 0, 1, 2 and 3 put centres 0 and 2 inside
but centre 1 outside. A separate enumeration used all sorted lists of
zero, two, four and six crossings drawn with repetition from those values.
Across endpoint pairs on the half-unit lattice from −1 through 4, all
664 accepted spans had inside parity at every intervening sample.

Under the existing immutable ray and sorted crossing contracts, the
ordinary classifier then returns stock at zero distance without measuring
deviation or consulting removal authorization. A whole X run preserves
the first maximum and its multiplicity. Any uncertainty uses the full
cell loop. The precheck is bounded by two sets of 16 × 16 rays and one
set of 16 × 16 column searches. Cancellation remains checked per block
and Z slice. No extra retained data, changed keys or new provider calls.
Surface gouges, collisions and region grouping still run independently.

## Measurements

Quick profile, two Rayon threads, baseline 1eaeed1bc, default options.
Each cell shows median elapsed ms for **verification / through post**.
Total includes planning. Earlier edits stay in effect. Preview and
display are outside the experiment.

| Job | Edit | M4 before | M4 after | Ryzen before | Ryzen after |
| --- | --- | ---: | ---: | ---: | ---: |
| Pocket | Initial | 111.3 / 539 | 110.4 / 531 | 231.8 / 947 | 229.9 / 973 |
|  | Unchanged | 3.2 / 20 | 3.3 / 20 | 4.2 / 24 | 5.1 / 26 |
|  | Bottom 90° | 25.2 / 243 | 24.4 / 241 | 53.6 / 444 | 51.6 / 458 |
|  | Side −90° | 108.1 / 622 | 106.7 / 612 | 220.6 / 1127 | 225.8 / 1144 |
|  | Top 90° | 93.4 / 227 | 92.3 / 226 | 191.5 / 404 | 192.4 / 408 |
|  | Top tool em6 | 94.6 / 207 | 93.2 / 206 | 191.9 / 361 | 202.9 / 380 |
| Block | Initial | 199.0 / 1398 | 159.2 / 1349 | 370.1 / 2459 | 321.0 / 2567 |
|  | Unchanged | 6.1 / 23 | 6.1 / 23 | 10.1 / 29 | 10.4 / 32 |
|  | Bottom 90° | 69.0 / 247 | 50.0 / 228 | 122.3 / 425 | 91.2 / 413 |
|  | Side −90° | 204.0 / 1495 | 162.2 / 1431 | 399.6 / 2774 | 314.2 / 2677 |
|  | Top 90° | 188.2 / 613 | 147.2 / 569 | 379.1 / 1134 | 294.3 / 1039 |
|  | Top tool em6 | 193.7 / 629 | 150.7 / 584 | 383.9 / 1122 | 335.2 / 1117 |

Four M4 Max process pairs and two shared NixOS Ryzen 5950X pairs
alternated baseline-first and candidate-first order. Block verification
fell in every pair for the initial job and all actual edits. The top
traversal saved 39–43 ms on M4 and 85 ms on Ryzen. Unchanged requests
bypass this work. The smaller pocket has much less interior stock.
Changes there were small on M4 and mixed on Ryzen, including an 11 ms
increase in median tool edit verification. The Ryzen block cold total
rose by 248 ms in one pair and fell by 33 in the other. Planning time
varied even though only verification code changed. These short, shared
runs support the block verification gain and leave smaller effects and
full-job variability unresolved.

An earlier prototype checked individual ray interiors against cached
uncut bounds. A single instrumented M4 block tool edit saved about
19 ms in verification and the pocket barely moved. It was dropped in
favour of the block proof. The two changes were measured separately.

On both machines the stock edits were checked against new engines.
The baseline and candidate comparison streams matched byte for byte
within each platform for motion, removed volume, finding IDs, decisions
and posted files. On M4 the held-out rough_finish_acceptance example
passed including undo and stale evidence checks. In this single run the
aligned and turned allowance edits reached first linked motion in 70 and
74 ms and release in 116 and 123 ms. The optimization runs after planning.

## Reproduction and checks

Use the [sweep edit driver](2026-12-13-sweep-endpoints.md) as a temporary
example. Replace its angle loop with the sequence below. Keep the old
comparison and stale checks after each request. Use the same commands,
two Rayon threads and COMPARE=1 in a separate process for each build.

```rust
for n in [0, 0, 90, -90, -1, -2] {
    if n > 0 {
        doc.edit(|job| {
            job.operations.iter_mut().find(|o| o.id == FACE_BOTTOM).unwrap()
                .overrides.insert("pass_angle_deg".into(), n.into());
        });
    }
    if n == -90 {
        doc.edit(|job| set_index(job, FACE_SIDE, -90.));
    }
    if n == -1 {
        doc.edit(|job| set_top_pass_angle(job, 90.));
    }
    if n == -2 {
        doc.edit(|job| {
            job.operations[0].overrides.insert("tool".into(), serde_json::json!("em6"));
        });
    }
    // Continue with the original run and comparison.
}
```

For the diagnostic timings enable the existing ReplayInput timing callback
in verify.rs and time Simulation::classify within judge_keeping. Compare
ReplayMemo::trace_stats before and after each setup. Clearance and sweep
overlap, so their durations cannot be added. For a separate audit invoke
classify_cell for every accepted centre with its actual column and
tolerance and check the label and distance bits against STOCK and +0.0.
The audit accepted 936 of 1,430 candidate blocks in each block setup,
and 21 and 40 of 168 on the pocket. All 8,708 accepted blocks across
both sequences matched at every centre. The unchanged requests reused
complete simulations and classified no blocks.

The simulation tests cover a cavity between interior endpoints, open
lines, exact crossing ownership, a cut, changed authorization and transfer.
The tile comparison checks cached replay against independent uncached
classification on one and four workers. These are software checks only.

```sh
cargo test --locked --profile quick -p chipwise-sim --lib -- verdict:: joint::tests::tiles
cargo test --locked --profile quick -p chipwise --test interactive_edits --test replay_traces -- --include-ignored --test-threads=1
cargo run --locked --profile quick -p chipwise --example rough_finish_acceptance
```
