# How early can a host show the new cuts?

On the pocket's 90° bottom edit, the shared linker had the ordered
cutting passes at **16 ms**. Its linked preview arrived at **602 ms**.
A separate, optional display event could let an author see pass direction
and spacing while entry and connector checks continue. This experiment
measured availability inside the kernel. It did not measure rendering or
change the provider contract.

## Measurements

Medians of four processes in milliseconds, Apple M4 Max, quick profile,
two Rayon workers, 5a8b962ba with diagnostic instrumentation only.
Times start at the plan call. The linked column uses the existing
[PlanControl preview](../../crates/chipwise/src/plan.rs) for the edited
operation. Total includes planning, verification and post evaluation.
The initial row measures the bottom operation after its predecessors.
The index row measures the edited side operation, with other operations
still to come. Each process starts one engine per coupon.

| Job | Operation and edit | Scheduled cuts | Linked | Total |
| --- | --- | ---: | ---: | ---: |
| Pocket | Bottom, initial | 208 | 451 | 586 |
| | Bottom 90° | 16 | 602 | 651 |
| | Bottom 45° | 24 | 283 | 333 |
| | Bottom 60° | 19 | 139 | 188 |
| | Side −90° | 25 | 29 | 602 |
| Block | Bottom, initial | 1068 | 1459 | 1680 |
| | Bottom 90° | 27 | 474 | 564 |
| | Bottom 45° | 23 | 60 | 157 |
| | Bottom 60° | 23 | 89 | 186 |
| | Side −90° | 46 | 452 | 1655 |

The measured passes had 14–40 samples per event. Median time to copy
the focused schedule, reversing pieces where requested, was at most
3 µs per row. This does not bound large surfaces. The pocket side edit
leaves little time to benefit. The roughing operation produced no such
event. Resolving earlier operations still delays cold bottom geometry.

## Reproduce the diagnostic

1. Use [slicer_client](../../crates/chipwise/examples/slicer_client.rs)
   to load small-pocket.step on pm728vt and tall-block.step on xyza-table
   from cam/fixtures/coupons. Use Choices::new and default engine options.
   Plan with record_stock and keep_final_stock, verify and evaluate post as
   in run. Retain the preceding result and require the next plan to reject
   its verification. After the initial call edit FACE_BOTTOM pass_angle_deg
   to 90, 45 and 60 in turn, then set_index on FACE_SIDE to −90.
2. In [StandardLinker::link_pieces](../../crates/chipwise-camcore/src/link/mod.rs)
   record an Instant after audit_cuts succeeds, before the first link_once.
   Save the operation ID and the pieces at schedule indices in order,
   using reverse_piece for reversed entries and cloning the rest.
   Record a second Instant after copying. Collect all attempts in this
   single-request diagnostic. Clear the trace before each plan. Take the
   first timestamp for the focused operation. Record the existing preview
   timestamp only when a path is present. Use the same monotonic clock.
3. In a separate comparison run, plan every revision on a new engine
   sharing the analyzed part. Check differences, then compare the scheduled
   and final cuts independently. For these jobs every observed piece
   had implicit lines. Compare the serialized ordered tuples of tool axis,
   start tip, end tip and pass ID from consecutive samples with the
   constant-axis Cut moves of the returned plan for that operation.
   Exclude entry and connector moves. All 185 segments across 16 events
   matched. All ten revisions agreed with their fresh references. These
   checks do not establish equality on arcs, variable axes or retries.
4. With the same trace, run the fixture and unsupported-index cases in
   [slicer_client tests](../../crates/chipwise/tests/slicer_client.rs)
   individually. A top stop allowed eight proposed top passes and a linked
   path but no rotary program. The unreachable side had no proposed passes
   and was refused. Absence of an event carries no machining decision.

## Proposed boundary for design review

**Correctness.** A separate opt-in PlanControl callback would borrow
part-frame cutting geometry, operation and setup identity and planning
pass for the duration of the call. Preserve analytic curves, sample axes,
piece boundaries and direction. Never join separate pieces for display.
The event carries no entry, transfer, checked path, release evidence or
machine clearance claim. Linking can omit, replace or refuse pieces.
Keep PlanBuilt and all authority with the existing plan, verification and
post APIs. Neither reading a preview nor declining one may change reuse.

**Availability.** Start with actual scheduled attempts in the standard
linker. Exclude probes and speculative searches. Cached paths, other
chains, early failures and cancellation can yield no event. A host
should still handle ordinary linked previews and the final result.

**Concurrency and misuse.** Borrow a request-local observer through
the planner and shared chain. Invoke synchronously under the same lock
as the linked preview, with no reentry or waiting on the same planner.
Discard drafts on supersession, pass change, cancellation or failure.
Replace an operation's draft on another attempt, linked event or refusal.
Replace the entire preview with the returned plan on success. Guard
callback release during unwinding. Keep callbacks out of stored recipes,
traces and serialized options. No global listener, UI or stock API change.
