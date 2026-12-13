# Recovering committed stock held by a caller

## Why a cache miss takes seconds

Use the full [bearing-block draft](../../cam/samples/bearing-block.job.json)
including settings, the chuck and cylindrical stock. Loading its embedded
engine job alone selects incompatible workholding. In one instrumented
M4 Max run at 053195373, two Rayon workers, quick profile and 8 MiB for
sections, the unchanged second plan took 8,134 ms. The 12 stock commits
accounted for 7,592 ms, including 5,141 ms for rotary finish. The previous
six cached entries charged 466,534,440 bytes. Adding the rotary result
raised that to 745,994,464 bytes before eviction. The 512 MiB snapshot
budget then held zero entries. Each remaining commit also left zero.
The caller already held the same committed states in the original plan.

## Rule

Only the existing exact StockKey authorizes a commit hit. This assumes
deterministic native planning sweeps and collision-resistant keyed inputs,
including the blank and builder, canonical motion chain, assemblies and
sweep options. Fixed planning feeds do not replace posted replay timing.
Equal material or matching output alone cannot authorize a hit.

When a plan takes a recording or final snapshot, index that completed
commit under its own key with a weak pointer to the view it returns.
Native fresh query views preserve the immutable state, removal sources,
history, clock and spindle while isolating query caches. Keep the commit
count and coarse pitch report inputs. No weak entry for blanks, unkeyed
commits or errors. A failed sweep leaves the last good key in effect.
Custom builders disable this index. No change to the provider contract.

Check strong entries first. Try live matches newest first. An upgrade
that races the last owner and fails takes the usual commit path. One
planner serializes its own requests. A caller can drop a plan at any
time, including during a new plan. No raw pointer identity or cross-engine
sharing is involved. The cache holds at most 96 weak records total.
Each charges its trace, the inline snapshot allocation and Arc counts.
Expired weak pointers can still pin that allocation. The landing revision
prunes expired owners before insertion and before trimming under strong
pressure. The timed prototype only removed them on lookup or eviction. Snapshot payloads
and query caches are not held strongly by this index. Only spare bytes
are available, with weak eviction after strong admission. Charges describe
entries and pinned storage, not allocator overhead or unused deque capacity.

The first prototype replaced an older owner on insertion. Dropping the
newer unchanged plan before the next edit lost all those hits. With
sections on, unchanged planning fell from 8,128 to 147 ms but the feed
edit still took 8,163 ms. Allowing several owners under the same total
cap reduced that edit to 202 ms. The clocks and programs still need
verification. The comparison below disables sections in both builds.

## Reproduction

Compare 539973a92 and a939cda75 with the same
[driver](../../crates/chipwise/examples/bearing_edit_latency.rs)
copied to both. The measured probe was named job_probe and had an
unused early exit after noop. The saved example validates mode and
setup count. Use the project shell and run from the workspace root.

```sh
cargo build --locked --offline --profile quick -p chipwise --example bearing_edit_latency
export RAYON_NUM_THREADS=2
for mode in record final neither both; do
  /usr/bin/time -l nice -n 15 target/quick/examples/bearing_edit_latency "$mode"
done
```

Use CHIPWISE_CAM_TIMINGS=1 and reserve 8388608 section bytes in the
driver to reproduce the eviction diagnostic. Inspect the second plan's
stock commit lines and charged entries. For small comparisons build the
edit_latency example in each checkout and run with argument 0, alternating
which binary goes first in each pair. Assign a distinct round column to
each pair and use the [comparison script](../benchmarks.md) with
part,edit as key, engine=session, equal files and metric
through=plan_ms+verify_ms+post_ms.

## What the comparison checks

Each process starts with a cold plan, replans it unchanged and drops the
newer of those plans. Edit the final stepped-shoulder operation's feed to
600 mm/min with the original plan live. Require a changed path and posted
file and refusal of both the stale plan and stale verification. Reimport
the STEP on an independent engine for the edited job with the same output
options. Check release of all work, toolpaths, rotary indices, volume at
the slicer driver's tolerance, finding identities, decisions, posted files,
region and collision data, move attribution and time bits. For each stock
requested compare material and cutting fingerprints, clock and spindle
bits and last commit. A separate coupon test verifies the live hit against
a fresh sweep, changes cutting history at fixed material, drops every
owner, and retries. The tests also cover replacement builders, expired
handles, zero and single-entry budgets, strong pressure and the entry cap.

On NixOS a separate candidate run using the saved driver and recorded
intermediates only gave 63.28 s cold planning and 312 ms unchanged
planning. The edited job took 439 ms to plan, 2,255 ms to verify and
559 ms to evaluate post. It matched a fresh import taking 65.69 s to
plan, with one program released. No Linux control run for this comparison.
The NixOS build used one shared slot. The benchmark ran outside the slot.
All numbers refer to software only, with no physical machining.

## M4 Max results

One pair per mode, quick profile, two Rayon workers, sections off.
Run control first for recorded only and neither. Run candidate first
for final only and both. Each pair uses separate processes. Milliseconds
below, baseline then candidate. No-op and feed columns are planning time.
Last preview measures the final edited operation. Through sums plan,
verification and post evaluation, including synchronous logging. Peak
RSS in MiB is the whole process including independent reimport and
comparisons. These are small samples on a shared host.

| Views requested | Cold through | No-op plan | Feed plan | Last preview | Feed through | Peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Recorded only | 43221 / 42158 | 8216 / 191 | 8457 / 245 | 8357 / 188 | 10343 / 2096 | 6273 / 6115 |
| Final only | 41810 / 44423 | 8216 / 8083 | 8275 / 8163 | 8181 / 8147 | 10098 / 10006 | 5970 / 6645 |
| Neither | 41805 / 41635 | 8150 / 8128 | 8246 / 8243 | 8152 / 8149 | 10111 / 10090 | 6069 / 6049 |
| Both | 41561 / 41553 | 8143 / 147 | 8264 / 204 | 8170 / 189 | 10081 / 2028 | 6112 / 6112 |

The intermediate records are decisive. The final snapshot cannot
stand in for a preceding operation. The first comparison reported four
faster cases and one regression at the default 5% tolerance across
sixteen pairs. Keep the final-only cold outlier. It overlapped other
local checks, and the last preview already took 37,361 vs 34,765 ms
before the final snapshot was registered. This does not isolate cause.

Repeat final-only in isolation with no concurrent local builds, ending
after the unchanged comparison by returning Ok(()) just after drop(noop).
Two pairs in AB/BA order gave cold through times of 41,532 / 41,587 and
41,560 / 41,538 ms. Peak RSS was 4,813 / 4,807 and 4,840 / 4,819 MiB.
Those peaks exclude the later feed and fresh runs and cannot be compared
directly to the full sequence. Neither the cold regression nor the RSS
difference repeated in this shorter comparison.

On small-pocket and tall-block, four alternating edit_latency pairs
gave 12 cases within 5% for each of linked preview, verification and
through. Pocket and block median cold through times were 558.7 / 558.9
and 1339.9 / 1348.7 ms. No-op through took 20.3 / 20.1 and 22.8 / 22.9 ms.
The driver compared 96 session results with fresh engines. No claim of
a general speedup on small jobs or when no prior owner remains.

NixOS passed 63 focused operation-cache and stock tests. Three live
record tests and both interactive edit tests including the dense case
passed with trace reuse enabled and disabled. M4 passed the three new
tests in both modes and the repository ratchets.
