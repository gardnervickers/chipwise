# Edit latency and the cost of checking a reused path

On 5a8b962ba with the opt-in native section store (920153138), a top
traversal edit on the indexed block reached verified release evaluation
in **733 ms versus 1,113 ms**. The first preview still arrived at about
28 ms. A pocket edit gained little and its initial plan cost 52 ms more.
Keep this opt-in. These are shared-host simulations, with no physical
machining or display timing.

## What can be reused

A reused operation reports zero strategy time. Its stock read checks
still run. Before #594 a block check took 724 ms. In a separate 750 ms
diagnostic run, timers around [read log entries](../../crates/chipwise-cam/src/engine/stock_reads.rs)
attributed 340 ms to material questions, 271 ms to history and replay
(including 240 ms in 33 near-plane queries), and 130 ms to 327 trial
commits. Traversal and timer overhead account for the remaining 9 ms.
The pocket spent 79 of 105 ms on trial commits. The figures below use
wall intervals on the later revision, without those diagnostic timers.

Each trial still runs. A section can reuse samples only with the actual
native state's material fingerprint, frame, resolved grid and query kind,
including the near band. This relies on deterministic queries and the
existing fingerprint covering grid and ray material without collisions.
Above-plane entries hold raw boundary points before pitch-dependent
cleanup. Near-plane entries hold packed candidate centres. Each snapshot
rechecks floor and hull coverage and refines edges against its own history.
A root material match alone says nothing about a trial's answers.

[EngineOptions](../../crates/chipwise/src/plan.rs) reserves
`section_cache_bytes` from **cut tiles alone**. The snapshot limit stays
intact. The default is zero. Custom builders and the trace bypass get no
store. The [store](../../crates/chipwise-stockview/src/section/samples.rs)
charges its owner, reserved index, payload headers, loop descriptors,
points and packed bits. It keeps no finished regions with lazy indices.
Views hold weak references. Concurrent misses can compute twice but publish
once. Eviction, insufficient space or owner loss falls back to sampling.

## Two interleaved rounds

Run from the repository root in the project environment. On shared
NixOS run each command through `../bin/chipwise-build`, one at a time.

```sh
env RAYON_NUM_THREADS=2 cargo run --locked --profile quick -p chipwise --example edit_latency -- 8388608 2
env RAYON_NUM_THREADS=2 cargo test --locked --profile quick -p chipwise --test interactive_edits -- --test-threads=1
env RAYON_NUM_THREADS=2 cargo test --locked --profile quick -p chipwise-stockview --lib section::samples -- --include-ignored --test-threads=1
env RAYON_NUM_THREADS=2 cargo run --locked --profile quick -p chipwise --example rough_finish_acceptance
```

[edit_latency](../../crates/chipwise/examples/edit_latency.rs) creates
two session engines per round and alternates which goes first by edit
and round. Only the requested 8 MiB reservation differs. Each edit also
runs on a new default engine sharing the analyzed STEP part. The jobs use
small-pocket.step on pm728vt and tall-block.step on xyza-table. Change top
traversal by 90°, reverse the side index, undo that index change, then
change bottom traversal by 90°. Earlier edits stay in effect.

Means in ms, rounded independently. Each pair is disabled / enabled.
Preview measures time to the first provisional path of the edited
operation, or top for initial and unchanged requests. Plan includes
preview. Total includes planning, posted verification and release
evaluation. Fresh is the independent engine's total. Import, editing
and engine construction are outside the timer.

| Job and edit | Preview | Plan | Total | Fresh |
| --- | ---: | ---: | ---: | ---: |
| Pocket initial | 40 / 48 | 712 / 764 | 953 / 1007 | 950 |
| Pocket unchanged | 8 / 8 | 12 / 12 | 25 / 25 | 942 |
| Pocket traversal | 37 / 37 | 206 / 201 | 416 / 409 | 953 |
| Pocket index | 45 / 42 | 793 / 772 | 1017 / 993 | 1043 |
| Pocket undo | 9 / 9 | 13 / 13 | 45 / 48 | 965 |
| Pocket bottom | 1576 / 1557 | 1601 / 1583 | 1662 / 1646 | 2145 |
| Block initial | 25 / 34 | 2532 / 2535 | 2926 / 2923 | 2955 |
| Block unchanged | 7 / 7 | 12 / 12 | 30 / 30 | 2865 |
| Block traversal | 27 / 28 | 758 / 377 | 1113 / 733 | 2872 |
| Block index | 778 / 764 | 2527 / 2524 | 2904 / 2902 | 2968 |
| Block undo | 8 / 8 | 12 / 12 | 96 / 99 | 2869 |
| Block bottom | 1547 / 1510 | 1569 / 1529 | 1708 / 1661 | 3724 |

Block traversal added 67 hits. The roughing progress-to-preview interval
(`0/3` in the CSV, including settlement of prior stock) fell from 646 to
263 ms. Plan savings were 380 and 382 ms. Index changed downstream stock
and added no hits. An earlier separate-process comparison showed a 969 ms
index slowdown amid changing load. After #594 the interleaved deltas were
−1 and −5 ms. Pocket cold penalties were 88 and 14 ms. Two pairs cannot
establish tail latency or isolate the cause of each small difference.

The pocket retained 252,456 bytes and the block 2,573,272 bytes with no
evictions. These exclude allocator overhead, scratch buffers and existing
snapshot data. Process peak was 1,860,792 KiB across all engines and
outcomes. It cannot isolate the store's cost.

All 48 session results matched 24 fresh references on paths, index,
sampled pre-rough stock, removal volume within the client's tolerance,
findings, decisions and files. The [edit matrix](../../crates/chipwise/tests/interactive_edits.rs)
also checks stock and cutting fingerprints, programs and replay across
stock, tool, order, machine, refused index, geometry and return edits.
Stale evidence was rejected. Section tests include incompatible concurrent
histories, changed material, tilted frames, eviction and owner teardown.

## Independent allowance edit

Run [rough_finish_acceptance](../../crates/chipwise/examples/rough_finish_acceptance.rs)
as shipped, then in a temporary copy set only the session engine in
`main` to an 8 MiB section reservation. Keep the fresh engine in
`revision` at defaults. Both runs passed all six aligned and rotated
original, edit and undo comparisons. For the allowance change, aligned
release was 204 / 204 ms and turned release was 212 / 205 ms. Enabled
first cutting previews took 128 and 126 ms. Each orientation saw eight
hits and retained under 320,000 bytes. This single comparison supports
neutral behavior on this job.
