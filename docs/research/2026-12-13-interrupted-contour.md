# Interrupting a native stock contour

The [index cancellation](2026-12-13-interrupted-index.md) check runs after
surface construction. On the packed baseline, an instrumented small-pocket
side edit requested cancellation 119.7 and 135.0 ms after the side draft.
The remaining time inside the token-aware nearest query's native mesh build
accounted for 52.1 of 52.7 and 38.6 of 39.1 ms until return. These two
observations motivated the change. They are separate from the pairs below.

## Rule

[StockModel::mesh_until](../../crates/chipwise-stockview/src/lib.rs) returns
a completed mesh answer or a distinct interruption. The default checks both
sides of the original call. The native provider checks around sampling and
at contour layer boundaries. A stopped slab cannot establish a triangle
limit, trigger fallback or publish incomplete slabs. A completed count,
mesh or index may survive a later stop. The interrupted nearest reader
invalidates its recording. StockView, the clearance threshold, the mesh
identity and release checks stay unchanged.

Each flag is one-way for the duration of its request. Ordinary readers
share one initializer. Token-aware readers outside Rayon share a separate
gate, polling their own flag while contended with a 1 ms sleep. This is
not a time bound. A Rayon worker could be executing work from the owner's
parallel contour, so it may build independently. Mixed ordinary and
token-aware builds may race too. The first complete result wins under the
existing immutable, deterministic snapshot assumption. The measurement
below covers ordinary OS threads, not worst-case nested parallelism.

## Paired supersession

Apple M4 Max, quick profile, two Rayon workers. Four AB/BA pairs of
1870ea4a3 and 828672c00. Each row gives independent medians in ms,
baseline / candidate. All intervals except actual timer start at the
request. Preview is the first replacement path. Release includes planning,
verification and post evaluation. These are simulations.

| Delay | Actual timer | Stop | Preview | Release |
| ---: | ---: | ---: | ---: | ---: |
| 10 | 11.2 / 13.6 | 2.6 / 59.4 | 24.1 / 80.9 | 235.3 / 291.8 |
| 25 | 35.1 / 35.1 | 98.4 / 99.9 | 120.0 / 121.4 | 331.2 / 332.6 |
| 48 | 58.1 / 58.0 | 74.3 / 75.0 | 96.1 / 97.0 | 308.1 / 309.6 |
| 75 | 84.4 / 84.8 | 7.3 / 7.5 | 28.7 / 29.0 | 241.1 / 240.3 |
| 95 | 98.7 / 103.7 | 1.1 / 2.2 | 22.8 / 23.8 | 237.2 / 237.0 |
| 110 | 113.6 / 116.8 | 1.1 / 5.0 | 22.6 / 26.5 | 239.1 / 241.4 |
| 125 | 135.1 / 134.0 | 43.9 / 2.0 | 65.6 / 23.9 | 279.3 / 238.4 |

The paired release deltas at 125 and 10 ms were −42.5 and +56.5 ms.
The other five stayed within 5%. At 10 ms, both builds stopped within
2.7 ms for actual delays through 12.3 ms. All requests firing between
14.8 and 15.2 ms waited 118–122 ms. That happened once on baseline
and twice on candidate. The early wait remains unresolved. A separate
trace saw alternative arrival searches continue after cancellation.
At 110 and 125 ms combined, the largest observed wait fell from 58.3
to 8.9 ms. Four pairs cannot establish a percentile or isolate the exact
stage for each timer. Sampling, counting, join, fallback and conversion
can still delay cancellation.

For each revision, take the [index_interrupt example](../../crates/chipwise/examples/index_interrupt.rs),
keep only small-pocket.step and use side delays 10, 25, 48, 75, 95, 110
and 125 in that order. Log the draft and cancellation instants to stderr
at tx.send and after the scoped join. Build once per revision and run
one round per process alternating order by pair. Set round to the pair
number when concatenating CSVs. Run the comparison for canceled_ms,
preview_ms and release_ms separately.

```sh
cargo build --locked --offline --profile quick -p chipwise --example index_interrupt
RAYON_NUM_THREADS=2 nice -n 15 target/quick/examples/index_interrupt 1
python3 scripts/bench_compare.py base.csv candidate.csv --key job,stage,delay_ms --round round --repeats 4 --metric release_ms
```

All 56 replacements passed independent fresh comparisons and rejected
stale verification and post evidence. An additional unmodified candidate
run passed all eight cases on pocket and tall block. The held-out block's
longest observed stop was 20.9 ms. Focused tests on M4 and NixOS passed
21 dexel and 26 stockview cases, including mid-slab retry, over-budget
interruption, default failure, empty stock and a racing reader.

## Contention and memory

Four alternating pairs per row, separate processes. Wall time includes
thread startup, cold mesh and nearest point. RSS is the process peak
including the index. Each side built one mesh in every row. A discarded
prototype without the gate built four for four flagged readers, raising
median peak RSS from 158 to 209 MiB in its own pairs.

| Readers | Token | Wall ms | Peak MiB |
| ---: | --- | ---: | ---: |
| 1 | No | 49.5 / 46.4 | 77.1 / 77.3 |
| 1 | Yes | 57.9 / 56.8 | 77.6 / 78.1 |
| 2 | No | 76.8 / 72.1 | 113.9 / 117.0 |
| 2 | Yes | 92.2 / 90.6 | 116.3 / 113.5 |
| 4 | No | 131.2 / 122.1 | 164.4 / 161.1 |
| 4 | Yes | 160.7 / 156.4 | 164.0 / 163.6 |

To reproduce, append the following test to [sample tests](../../crates/chipwise-stockview/src/section/samples/tests.rs)
on both revisions. Build the stockview library test with the quick profile.
Use READERS=1, 2 or 4, FLAG=yes or no, RAYON_NUM_THREADS=2 and
CHIPWISE_CAM_TIMINGS=1. Run each binary via macOS
`/usr/bin/time -l nice -n 15 "$binary" --ignored --nocapture contend_mesh`.
Count boundary mesh lines and divide maximum resident bytes by 2²⁰.

```rust
#[test]
#[ignore]
fn contend_mesh() {
    use chipwise_contact::{ContactBackend, DistanceSource};
    use std::sync::{Barrier, atomic::AtomicBool};
    let n: usize = std::env::var("READERS").unwrap().parse().unwrap();
    let flagged = std::env::var("FLAG").unwrap() == "yes";
    let stock = slot(&blank(), 4., 8.);
    let scenes = stock.clearance_scenes(ContactBackend::Scalar).unwrap();
    let barrier = Barrier::new(n);
    let now = std::time::Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..n {
            scope.spawn(|| {
                let q = p(10., 4., 9.);
                barrier.wait();
                let result = if flagged {
                    scenes
                        .source
                        .nearest_boundary_until(q, &AtomicBool::new(false))
                        .unwrap()
                } else {
                    scenes.source.nearest_boundary(q)
                };
                assert!(result.is_some());
            });
        }
    });
    eprintln!("WALL {:.3}", now.elapsed().as_secs_f64() * 1e3);
}
```

## Integration check for nested readers

A separate bounded reproducer exposed a pre-existing wait cycle in the
ordinary path. On both 1870ea4a3 and 828672c00 a one-worker Rayon pool
entered the first surface builder and started a second query but did not
return within four seconds. The first initializer could not finish until
the second query returned. The second was waiting for that initializer.

To reproduce outside the suite, use a deterministic StockModel whose
mesh method calls rayon::yield_now() before returning a box. Create one
cold source. On a one-worker pool, enter rayon::scope, spawn a query of
that source's mesh and then query it synchronously in the scope body.
Run the isolated test process with a timeout. Both calls omit the
cancellation flag. The yield runs the queued query on the first call's
stack. This reproduces reentry without requiring a particular steal
order on a busy machine.

The integration fix routes even unflagged pool workers through the
nonblocking path. The same probe finished with both readers on the fixed
build. Non-worker ordinary readers retain their single initializer.
Worker reentry may duplicate work. The preceding timing and RSS pairs
predate this correction and do not measure nested work. A separate
native sharing test stops an actual dexel provider after a shared miss,
both with and without concurrent publication. Retry must match an
independent contour and use the published allocation when present.
