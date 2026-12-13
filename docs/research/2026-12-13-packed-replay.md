# Oversized compiled replay paths

The [bearing edit](2026-12-13-live-commits.md) exposed a second cost
after planning. In a separate M4 Max trace on 0bba6b8f1, 823 of 829 ms
compiling the edited program came from one 752,843-record rotary path.
Eight smaller paths hit. At 283,068,968 bytes the rotary path could
never enter the 64 MiB compiled store. No-op verification skipped this
compile. The planned paths, simulated stock and posted text are distinct
products. Faster compilation affects verification, not draft delivery.

## Reuse rule

Keep the same machine-path, tool-layer and grid digest. Only a successful
build can be packed. Preserve every in-grid translation in order, with
its exact start, delta and normalized axis, local motion index, both
fractions by bit pattern, component, collision and rotary flags. Rebuild
through the same translation constructor with the matching axial limits,
radius and bit-identical envelope. A rotary move can generate many such
translations. Analytic turn records are ineligible. A hit checks the whole
batch against the sweep limit before appending, rebases motion indices,
and uses this invocation's clock, source, lines and operations.

The compiler limits a candidate to 64 MiB, 64 tool layers across the
table for linear matching, 65,536 distinct fraction pairs and u32 local
indices. Any representation miss leaves the freshly computed records
intact. Each attempt allocates one shift array (80 bytes per sweep here),
a layer copy, up to 1 MiB of fraction pairs and a temporary hash table
with at most 65,536 entries. This is per concurrent compiler. The host
only admits packed paths in spare compiled bytes, evicts them first and
keeps LRU order within each class. The storage hint carries no authority.
A rejected candidate still pays the packing cost. Ordinary entry accounting
includes the larger enum header (48 instead of 16 bytes here).

## Measurement

Follow the [driver instructions](2026-12-13-live-commits.md#reproduction)
in mode `both` with sections disabled, two Rayon threads, quick profile,
`CHIPWISE_PREVIEW_PROFILE=1` and `/usr/bin/time -l`. The control was the
clean driver binary from 034cc0086 before expired-owner pruning. The
candidate was b4e4c4cb6 with temporary admission logging. For the pressure
run only, set the compiled store in replay/tiles.rs to 58 MiB. At insertion
log the proposed charge, ordinary bytes, total stored bytes and key presence
under the store lock. Keep the compiler cap unchanged. Compare DONE rows
with [bench_compare](../benchmarks.md) keyed by edit, requiring equal
emitted file counts and summing plan, verify and post. The driver checks
fresh and warm results independently, including stock and stale evidence.

Single runs in milliseconds, rounded. Process peaks include two engines.
Other local work overlapped the pressure run, including ratchets.

| Measure | Control | 64 MiB | 58 MiB |
| --- | ---: | ---: | ---: |
| Initial compile | 835 | 902 | 1011 |
| Initial verification | 6468 | 6547 | 6845 |
| No-op through post | 778 | 779 | 787 |
| Feed compile | 812 | 57 | 889 |
| Feed plan | 199 | 203 | 204 |
| Feed verification | 1357 | 600 | 1442 |
| Feed post | 463 | 458 | 464 |
| Feed through post | 2019 | 1261 | 2110 |
| Fresh edited compile | 851 | 902 | 909 |
| Fresh edited verification | 6585 | 6551 | 6572 |
| Maximum RSS, MiB | 6266 | 6270 | 6417 |
| Peak footprint, MiB | 3978 | 4215 | 4253 |

The 60,229,296-byte entry raised the cache from 2,109,976 to 62,339,272
bytes at admission. At 58 MiB it fit alone but was refused on both builds
and the edit. The edit retained all 2,319,928 ordinary bytes. The pressure
run regressed 7.2% through initial post, including 2.59 seconds more
planning before the cache ran. The feed edit lost 91 ms through post.
These are single observations. Neither process peak isolates transient
allocation or establishes steady memory usage. The first prototype used
allocating geometry comparisons and cost 1189 ms on cold compilation.
Comparing layer fields and reconstructed bounds directly reduced that cost.

The kernel test checks bitwise replay equivalence for linear, spherical
and circular radii, signed zero, different components and bounds, exact
batch capacity and overflow without partial append. The host uses a real
180,000-span path, new clock and motion base, a fresh uncached sweep,
then deliberately fills a small store to test rejection and eviction
order. No provider method, release rule or physical validation is involved.

## Matched parent rerun

Compared exact parent 0bba6b8f1 and 80b40fad3, candidate first, one
pair. Both binaries used the settings above and the same extra print of
the result of retained_bytes and posted text length on a replay posting
miss. No admission logging or store size change in either binary. Both
measured 88,438,221 bytes for the edited post with 3,249,401 bytes of
text, and both reported MATCH. The separate admission probe above showed
64,998,888 bytes free after ordinary entries at admission, leaving
4,769,592 after packing. The 58 MiB pressure control had 58,707,432 free.

| Milliseconds | Parent | Packed |
| --- | ---: | ---: |
| Initial compile | 837 | 910 |
| Feed compile | 817 | 55 |
| Feed plan | 202 | 204 |
| Feed verification | 1370 | 606 |
| Feed post | 453 | 465 |
| Feed through post | 2024 | 1275 |
| Fresh edited compile | 840 | 911 |

Through post the feed edit saved 749 ms in this pair. Initial and fresh
through post cost 210 and 79 ms more respectively. No-op cost 16 ms more.
Maximum resident bytes were 6,530,695,168 and 6,624,542,720. No claim
of a general cold or no-op improvement. The landing checks also exercise
analytic turns, u32 local motion overflow and dictionary exhaustion
through the actual compiler, preserving all original records on refusal.
