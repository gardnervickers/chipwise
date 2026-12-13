# Reusing ordinary plane slices during trial validation

A trial has its own material and history. Only its native material
fingerprint, frame, resolved nonperiodic grid, query kind and cleanup
tolerance together authorize reuse of a plane slice. The native final
occupancy votes read the grid and the live, removed and absent runs
represented by the material fingerprint. This assumes deterministic
queries and no fingerprint collisions. A matching root alone cannot
certify any trial's successor. This extends only the opt-in per-engine
section store. The stock provider contract and defaults stay unchanged.

On a hit, rebuild each contour from its flat cleaned vertices, then
validate and construct the region as usual. No finished region or lazy
spatial index is retained. Above-plane projections keep raw loops, and
near-plane samples still need history proofs and live edge refinement.
A vertical slice through a slot has a notch even when stock behind it
fills the projection. Tests ask both questions in both orders, change
only history, then deepen the slot and compare against fresh sections.
Opposite tilts through one clipped window also give distinct slices
on identical stock. Each matches its fresh result on a miss and a hit.
Concurrent misses can compute the same slice twice before publication.
Distinct tolerances may clean the same lattice differently.

## Measured costs

On 1beecdb23 an instrumented 90 degree top traversal edit with 8 MiB
of section storage replayed 115 pocket and 327 block commits. All were
prepared. Their path and tool payloads had distinct hashes in each job.
Decoding took 1.0 and 1.6 ms. Native sweeps took 44 and 69 ms in that
run. A second diagnostic found 104 and 310 commits with no changed rays.
These still require checking. History and time can change even if no ray
does. Gathering affected ray results took about 38 and 49 ms overall.
The other opportunity was 25 ms across 12 ordinary plane queries on trial
successors in the block. Above-plane and near-plane reuse did not cover
them.

To repeat the diagnostic, run edit_latency with 8388608 and 1, with
CHIPWISE_CAM_TIMINGS=1. Bracket ReadLog::answers and the replay closure
in Recorder::ask_keyed, grouping calls by the recording site. Time
TrialInputs::commit decoding separately from the StockView call. Collect
StockTimingSummary around that call. Inside sparse::continue_rays count
the three change list lengths and time the three gathers together.
Timers and diagnostic output perturb the totals. The following comparisons
use ordinary builds without diagnostic timers.

## Why retain cleaned vertices

The first prototype retained raw loops for both slice and projection,
keyed by query kind before cleanup. On the M4 Max with 8 MiB it improved
block traversal through release from 398 to 368 ms over four alternating
pairs. Retained bytes at traversal rose from 1,341,096 to 1,936,120.
At 1 MiB two alternating pairs instead gave 430 to 593 ms. Evictions
by the end of the block sequence rose from 120 to 239. The compact
version stores the exact inputs to Contour2::from_bulges for slices
and adds the tolerance to their identity. A failed contour construction
publishes nothing. The same byte budget covers vertices, loop storage
and entry overhead.

## Compact results

Baseline c2cff8be6 and candidate 4351d360a, quick profile, two Rayon
workers, separate processes in alternating AB/BA order. Times are
medians in ms for the tall block traversal edit, baseline / candidate.
Preview is the first provisional path of the edited operation. Planning
includes preview. Release includes verification and post evaluation.
Delta is the median of paired release differences. All results are
software runs. STEP import, editing and display are outside the timers.

| Host | Budget | Pairs | Preview | Plan | Release | Delta |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| M4 Max | 8 MiB | 4 | 18.8 / 19.0 | 245 / 214 | 395 / 364 | −33.5 |
| M4 Max | 1 MiB | 2 | 18.5 / 19.1 | 285 / 256 | 434 / 405 | −29.0 |
| Ryzen 5950X | 8 MiB | 2 | 27.8 / 26.9 | 351 / 293 | 632 / 574 | −58.0 |

On both hosts with 8 MiB, the candidate used another 6,448 bytes at
traversal and 12,896 at peak across the block sequence. The traversal
had 11 more hits. Peak charged section bytes on M4 went from 2,574,800
to 2,587,696. Neither job evicted entries. At 1 MiB the block had
120 / 154 evictions by the end and used 1,040,320 / 1,043,792 bytes at
traversal. These are section store charges, excluding active scratch and
snapshot-local caches.

In the M4 runs all eleven other cases were within 5% through release.
At 8 MiB pocket traversal was 228 / 227 ms, block cold was 1363 / 1380
and block index was 1338 / 1354. With 1 MiB the pocket's initial preview
slowed from 31.3 to 33.2 ms. On NixOS the pocket no-op took 25.1 / 28.6
ms through release. Planning was 12.2 and 12.4 ms on baseline versus
11.9 and 12.4 on candidate. One candidate verification took 12.2 ms,
the other three observations were 4.1–4.3 ms. The cause is uncertain.
Ten other NixOS totals stayed inside 5%. This small sample does not
establish tail latency. Keep the store opt-in.

## Reproduce

Use the [edit driver](../../crates/chipwise/examples/edit_latency.rs)
and save each binary separately. The M4 sandbox denied the attempted
nice adjustment, so those binaries ran at ordinary priority. NixOS ran
with nice 15 through the shared build wrapper. For the small budget
pass 1048576 instead. Concatenate CSVs by build, setting round to the
pair number. For each focus and plan comparison substitute focus_ms or
plan_ms as the single metric.

```sh
cargo build --locked --offline --profile quick -p chipwise --example edit_latency
RAYON_NUM_THREADS=2 target/quick/examples/edit_latency 8388608
python3 scripts/bench_compare.py base.csv compact.csv --key part,edit --round round --repeats 4 --metric through=plan_ms+verify_ms+post_ms --where engine=session --same files
cargo test --locked --offline --profile quick -p chipwise-stockview --lib -- section::
cargo test --locked --offline --profile quick -p chipwise --test interactive_edits -- --include-ignored
```

Use two repeats for the smaller comparisons. Across the eight pairs,
192 warm/session observations agreed with independent default engines
on paths, physical indices, removed volume at the driver's tolerance,
finding identities, decisions and posted files. Both programs were
emitted. The driver also checks side stock, undo and stale evidence.
On M4 both interactive edit tests passed, including the dense two-setup
history case. Section tests passed on both hosts. A final additional
M4 test checks the precise vertex charge, failure and oversize retry.
