# Combining incremental planning changes

## What was compared

The baseline is 5a8b962ba. On that tree apply the Cargo.lock and crates
changes from each of these branches, each relative to the same baseline,
in order. Keep both additions where two branches append tests at EOF.

| Tip | Changes |
| --- | --- |
| d9688d296 | Opt-in native sections and live fallback boundaries |
| 46252a363 | ARM fingerprint dispatch and equal endpoints within a sweep |
| 718b94257 | Equal adjacent sparse ray histories within a tile |
| 4b5f4d381 | Cancellation between stock reads |
| 75f42b87f | Draft geometry for direct standard submissions |

The combined tree is a private experiment, separate from integration.
The ordinary preview is on in the timing driver. There is no draft
listener or cancellation during timing. Only the 8 MiB column reserves
section storage from the engine's cut tiles. No change to the stock
provider or the verification standard is needed.

## Results

Apple M4 Max, quick profile, two Rayon workers. Arithmetic means of
two sessions per configuration, in milliseconds. Each cell shows
**linked preview / plan / through post** measured from the start of the
request. Preview is for the edited operation (top for initial and no-op).
Through post includes verification and release evaluation. These timings
exclude display. Values are independently rounded.

| Job and revision | Main | Combined default | Combined 8 MiB |
| --- | ---: | ---: | ---: |
| Pocket initial | 32.0 / 475 / 595 | 25.0 / 424 / 545 | 28.5 / 446 / 568 |
| Pocket no-op | 6.0 / 9 / 20 | 5.9 / 9 / 20 | 6.2 / 9 / 20 |
| Pocket top 90° | 23.4 / 135 / 242 | 22.3 / 129 / 235 | 22.0 / 128 / 235 |
| Pocket side −90° | 30.8 / 480 / 593 | 26.7 / 458 / 573 | 23.9 / 447 / 561 |
| Pocket undo index | 6.2 / 9 / 33 | 6.3 / 9 / 32 | 6.1 / 9 / 32 |
| Pocket bottom 90° | 821.2 / 837 / 870 | 719.9 / 734 / 767 | 532.7 / 540 / 574 |
| Block initial | 24.6 / 1496 / 1708 | 18.0 / 1455 / 1667 | 21.8 / 1460 / 1670 |
| Block no-op | 6.5 / 10 / 23 | 6.2 / 9 / 23 | 6.2 / 9 / 23 |
| Block top 90° | 19.0 / 478 / 670 | 18.7 / 429 / 619 | 18.9 / 237 / 428 |
| Block side −90° | 464.5 / 1479 / 1691 | 463.5 / 1453 / 1667 | 457.7 / 1450 / 1661 |
| Block undo index | 6.8 / 9 / 63 | 6.3 / 9 / 62 | 6.7 / 10 / 63 |
| Block bottom 90° | 841.3 / 856 / 934 | 790.4 / 802 / 880 | 429.4 / 441 / 519 |

On the block top edit, roughing was reused. The interval from its progress
callback to its linked preview fell from 388 ms to 358 ms at the combined
default and 166 ms with the reservation. This includes settling the
preceding stock. It is a later build and a different machine from the
original 724 ms read check. The reservation added 67 hits in each round.
Verification alone still took 184 ms. With the reservation, release took
427 and 429 ms against 671 and 668 ms on baseline.

Bottom edits still exceed 500 ms through post. Linking dominates both.
The side edit changed upstream stock and added only one hit on the
block. Both downstream jobs stayed below two seconds. The pocket cold
start cost an extra 23 ms with the reservation relative to the combined
default. At the end of each round the store reported 253,376 bytes on
the pocket and 2,574,800 on the block without eviction. These are charged
bytes, excluding scratch space and allocator overhead. Two sessions
cannot establish tails or attribute small differences to the code.
Keep the reservation opt-in.


## How to repeat

Use the edit_latency example at d9688d296 in both workspaces. On baseline
use default EngineOptions, remove the assignment to section_cache_bytes,
replace engine.section_cache_stats() with None::<()>, and print zeros
for the five stats fields. This keeps the same workload and timing scopes.
Build in the project shell with the quick profile and locked dependencies.
Save separate executables as baseline and combined. Run from the repo root.

```sh
export RAYON_NUM_THREADS=2
./baseline 0 > before.csv
./combined 8388608 2 > both.csv
./baseline 0 > after.csv
```

Each round starts new engines. After initial planning, request the same
job again, rotate the top passes 90°, reverse the side index, undo the
index edit, then turn the bottom passes 90°. Keep earlier edits in place.
The combined process alternates which configuration goes first by step
and round. Both sessions compare to the same fresh default engine per
revision. Analyzed STEP geometry is shared. Import, edits, stale checks
and output comparison are outside the timer. Each session requires two
released programs, changed pre-rough stock on index reversal, restoration
on undo and rejection of the previous verification for the new plan.

## Independent cross-build check

The within-build check cannot detect errors common to warm and fresh
planning. In separate runs of baseline 0 and combined 8388608, add this
diagnostic just after `let t = out.timing;` and set EVIDENCE=1.
Filter stderr to lines beginning with `["` and compare with cmp.
All 24 records (session and fresh, six requests on each of two jobs)
were byte identical between builds. Comparing the decoded fields of
each result with its baseline fresh reference also found no differences.
The fingerprints cover native stock by the existing fingerprint contract.
The replay comparison covers the listed fields, without claiming
independent physical validation.

```rust
if std::env::var_os("EVIDENCE").is_some() {
    let stock = |s: &std::sync::Arc<dyn chipwise_stockview::StockSnapshot>| {
        (s.material_fingerprint(), s.cutting_fingerprint())
    };
    let planned = out.plan.planned();
    let before = planned
        .programs
        .iter()
        .flat_map(|p| p.stock_before.iter().map(|(id, s)| (id, stock(s))))
        .collect::<std::collections::BTreeMap<_, _>>();
    let replay = out
        .verification
        .setups()
        .iter()
        .map(|setup| {
            let r = setup.replay();
            serde_json::json!([
                setup.setup(),
                setup.stock_chain_complete(),
                r.program_findings,
                r.stock_findings,
                r.stock.summary,
                r.stock.regions,
                r.stock.collisions,
                r.motion.findings,
                r.motion
                    .moves
                    .iter()
                    .map(|m| (m.to, m.source))
                    .collect::<Vec<_>>()
            ])
        })
        .collect::<Vec<_>>();
    eprintln!(
        "{} {:?}",
        serde_json::json!([
            name,
            label,
            mode,
            planned.programs,
            before,
            planned.committed_stock().map(stock),
            replay,
            out.posted
                .files
                .iter()
                .map(|f| (&f.setup, &f.name, &f.text))
                .collect::<Vec<_>>()
        ]),
        out.posted.decisions
    );
}
```

The held-out rough_finish_acceptance example ran once per build with
default options. Released times on allowance edits were 128 → 123 ms
aligned and 131 → 126 ms turned. Undo took 11–12 ms in both. This checks
fresh replay, program identity and stale evidence in two orientations.
One pair is insufficient to infer a speedup.

## Combined checks on NixOS

The shared build harness ran the following focused selections on the
combined tree with two test threads and two Rayon workers. All 18 tests
passed. The interactive matrix includes a changed part, stock extent,
tool, operation order, machine profile, unsupported rotary setup, return
to the original document and a dense changed-history case. It compares
session results with independent engines and rejects stale evidence.

```sh
cargo test --profile quick --locked --offline -p chipwise --test plan_preview --test replay_traces --test interactive_edits -- --include-ignored
cargo test --profile quick --locked --offline -p chipwise-cam --lib -- native_sections_reserve_only_tile_bytes interrupted_read_check cancellation_between_trial_reads
```
