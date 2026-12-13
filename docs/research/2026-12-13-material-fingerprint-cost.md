# Cost of material fingerprints on Apple silicon

Tested the dexel crate with sha2 0.11.2, already locked via quiddity
and specify-core. Other workspace consumers keep their original pin.
This changes the implementation of the same digest. No change to
material inputs, chunk boundaries, cache limits or stock interfaces.

[0.10.9 dispatch](https://raw.githubusercontent.com/RustCrypto/hashes/82c36a428f8d6f05f3bfccdedb243e9d1f85359d/sha2/src/sha256.rs)
uses its software implementation on AArch64 with our feature set.
[0.11.2 dispatch](https://raw.githubusercontent.com/RustCrypto/hashes/3ae6b7f0d93643ae33be3cd342556a847f9c8e15/sha2/src/sha256.rs)
can select SHA-2 instructions on this architecture. Both versions already
have hardware paths on x86-64. The results here are local to the M4 Max.

## Diagnosis

On d9688d296, temporary wall timers around the material key in the stock
section and boundary cache found 66.7 ms for above-plane keys, 13.2 ms for
near-plane keys and 5.1 ms for boundaries on the initial tall block.
Near sampling took 151.6 ms with the cache and 149.9 ms without it.
Packing and inserting near samples took 1.13 ms. Checking a reused path
after changing the top traversal still spent 79.7 ms getting the section
keys. Seventeen calls individually took between 3.9 and 5.1 ms. The
pocket spent 7.1 ms on section keys initially.

A discarded prototype buffered tag and coordinate fields in batches
of about 4 KiB before sending the same bytes to the old SHA-256. On
4,096 rays cycled from a cut box, 12 alternating rounds of 32 digests
took median 400 µs per leaf originally and 406 µs batched. The block's
two cold runs with the prototype still cost 116 and 98 ms more with
the section cache enabled. Keep the original serialization.

## Reproduce

From the project shell on 5a8b962ba with the new ignored measurement
test, compare the original manifest and lockfile with the dexel-only
pin. Use the same commands on each revision. On shared NixOS use the
build wrapper serially.

```sh
export RAYON_NUM_THREADS=2 CARGO_BUILD_JOBS=2
cargo test --locked --profile quick -p chipwise-dexel --lib -- stock::planning::tiles::tests material_fingerprint cutting_fingerprint stock::planning::cut_tiles::tests --include-ignored --nocapture --test-threads=1
cargo test --locked --profile quick -p chipwise --test slicer_client --test replay_traces -- --test-threads=1
```

The ignored measurement reports the median of 31 samples for each
input. It rebuilds the complete digest from the rays using the independent
chunk walk in [the tile tests](../../crates/chipwise-dexel/src/stock/planning/tiles/tests.rs)
and asks the same stock with warm chunk digests. Compare the printed digest
bytes across builds. A warm call still computes the root.

For the combined experiment use d9688d296 with each manifest variant
and run the following from the workspace root.

```sh
cargo run --locked --profile quick -p chipwise --example edit_latency -- 8388608 2
cargo test --locked --profile quick -p chipwise --test interactive_edits -- --include-ignored --test-threads=1
```

## Results

The 32 × 20 × 12 mm box at 0.08 mm spacing took 6.526 / 1.579 ms
for a full rebuild with 0.10.9 / 0.11.2. With warm chunks the same calls
took 3.96 / 1.17 µs. A smaller cut box took 114 / 39 µs to rebuild
and 667 / 250 ns with warm chunks. Both digests matched across builds.
The branched test refreshed 28 chunks and inherited 80 on each build.

Mean wall time through post evaluation in milliseconds, two paired
rounds per version. The old process ran first, then the new one.
Within each process, alternate first position between the default
engine and the one reserving 8 MiB from cut tiles. Each edited input
also ran independently fresh after the two warm sessions. STEP analysis,
screen rendering and machining are outside the measurement.

| Job and edit | Default old / new | Opt-in old / new | Fresh old / new |
| --- | ---: | ---: | ---: |
| Pocket initial | 558 / 553 | 596 / 577 | 558 / 550 |
| Pocket unchanged | 21 / 21 | 21 / 22 | 557 / 552 |
| Pocket traversal | 246 / 242 | 247 / 240 | 557 / 552 |
| Pocket index | 586 / 584 | 580 / 571 | 599 / 595 |
| Pocket undo | 34 / 33 | 33 / 33 | 556 / 549 |
| Pocket bottom | 880 / 881 | 678 / 684 | 1080 / 1078 |
| Block initial | 1711 / 1693 | 1806 / 1725 | 1702 / 1687 |
| Block unchanged | 23 / 24 | 23 / 23 | 1700 / 1683 |
| Block traversal | 665 / 653 | 540 / 465 | 1690 / 1686 |
| Block index | 1687 / 1682 | 1785 / 1714 | 1747 / 1727 |
| Block undo | 64 / 63 | 64 / 64 | 1683 / 1686 |
| Block bottom | 958 / 955 | 594 / 596 | 2110 / 2083 |

For block traversal the opt-in first path stayed at 19 ms and plan time
fell from 344 to 269 ms. The initial penalty versus default fell from
95 to 32 ms and the index penalty from 98 to 32 ms. Earlier separate
runs gave 94 to 28 and 83 to 13 ms respectively. No comparable win for
the bottom edit. The remaining cost argues for keeping the store opt-in.
Section charges stayed at the same peaks of 253,376 and 2,574,800 bytes.
These two pairs do not establish tail latency or a portable speed ratio.

The independent rough_finish_acceptance example with only the session
constructor set to 8 MiB passed all six comparisons per version. Aligned
allowance edit through release took 136 / 127 ms and turned took 139 / 130 ms.
The initial turned session still took 181 ms versus 138 ms fresh.

For a cross-build check a scratch copy of interactive_edits serialized
the published programs, setup and operation stock identities, final stock
identity, replay comparison values, emitted file names and contents, and
release decision debug text for each label. The ten files compared byte
for byte, including changed stock, tool, machine, order, geometry, refusal,
return and the different-history bottom edit. Both versions ran the
warm-versus-fresh and stale-evidence assertions independently as well.
No additional output from that probe is part of the application.

The standalone change on 5a8b962ba passed 13 focused dexel tests,
four replay trace tests and eight slicer client tests in the local
Nix shell. The two printed digest values agreed with the combined
experiment. The combined timings require the experimental section store.
An x86-64 comparison is still outstanding.
