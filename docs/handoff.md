# Chipwise engineering handoff

16 December 2026 · Reference build `56963863f` · [Kernel map](kernel.md) · [Replayable trials](trials/channel-trials.md) · [Research index](research/README.md)

Chipwise should let a small team build slicer-like CAM software for desktop mills. The library owns the machining semantics. A workbench, an embedded client and a research driver should be able to describe the same cut and obtain the same decisions. The STEP workbench is where we find out whether people can actually express that cut.

**Start with editor responsiveness.** The last two blind trials succeeded at selection and produced measurable wall and floor coverage. Editing a finished job still felt unreliable. The strongest next experiment is to separate delayed input, rendering, planning and replay on one saved job. The independent projects below can each start from this page.

## Decisions worth preserving

| Decision | What it means when making a change |
| --- | --- |
| [Axes are constraints](kernel.md#axes-are-constraints) | State the objective and the permitted orientations separately. Compare locked, indexed and moving solutions at equivalent finish and access. A strategy can specialize for a real geometric or physical advantage. A controller with TCP still needs a feasible, continuous path. |
| [Resolve intent once](machining-intent.md) | Keep the selected faces, directed chains, sides, depth references and allowances through planning. Resolve relative values in the setup frame. Preserve partial selections. A stale or impossible target needs an explanation instead of a wider cut. |
| Explicit authoring | Start blank. A cutter supplies a named Default recipe. The operator requests the calculator. Recognize simple geometry when needed to resolve a selected bore, pocket or chain. Keep broader feature inference and agent-driven authoring outside the core work. |
| [Shared motion and stock](kernel.md#where-a-decision-belongs) | Strategies propose passes. The shared pipeline links them against the real scene. Stock reads belong to the incoming snapshot in motion order. Reuse needs evidence for every input that affected the decision. Compare warm edits and retries with independent fresh plans. |
| [Release and inspection](kernel.md#local-stock-inspection) | A draft can be shown before linking. Verification and release apply to the current job and its emitted motion. A stock overlay describes material. Intentional leftovers do not block posting. Preserve danger holds, missing-program decisions, typed causes and affected entities. |
| Toolpath quality | Keep a specialized operation when it does a distinct job well. Prefer one coherent operation with explicit controls to several overlapping planners. Reject unsupported choices visibly. A modestly longer smooth cut can beat a shorter one with reversals, repeated entries or abrupt engagement. |

Adaptive Roughing uses the continuous planner. Wavefront comparisons in research are historical. **2D Contour** handles profile and wall work. **Flat finish** targets selected floors. Wall-first and floor-first orders are both legitimate. A trial's requested order is part of the job. For an example of two superficially similar controls with different geometric meanings, see [wall exits](trials/channel-trials.md#measure-the-posted-path).

## Independent projects

Each row gives a first experiment and a stopping condition. The evidence applies to the named cases. None of these projects requires taking over the whole kernel.

| Project | First experiment | Evidence to close the first investigation |
| --- | --- | --- |
| **Editor responsiveness** | Begin with saved Switchback. Change the first roughing stepover from 1.5 to 0.9 mm, then restore 1.5. While pending, switch tabs, select another operation and undo. Record input, next paint, request, first preview and verified completion separately. Compare cold and warm runs with a small coupon. | Explain or bound the stall with browser and service timings. Show no lost edits, displaced clicks or stale results, including a superseded edit. Compare saved and fresh outcomes. One screenshot timed out after 30 s. The duration of any UI freeze is unknown. [Browser tests](../cam/workbench/tests/browser/preview.browser.mjs) · [Edit tests](../crates/chipwise/tests/interactive_edits.rs) |
| **Stock inspection** | Pause at a Switchback island, rotate the camera, probe the same setup point and compare local sections across grid pitches. Repeat on an open wall. | Separate rendering changes, sampling error and actual uncut material. Compare with the nominal swept cutter. Keep the time, coordinates and uncertainty with the result. [Inspection tests](../crates/chipwise/src/replay/inspection/tests.rs) |
| **Roughing** | On Estuary, split time and distance by cutting, entry, in-plane links and retracts. Hold the recipe fixed for algorithm comparisons. Include a narrow channel, an open shoulder and a connected mixed part from the [breadth study](research/roughing-breadth/README.md). | Compare coverage, worst contact, re-entry count, abrupt turns, estimate and planning time. Report losses too. Separate gains from changing stepover. [Independent reordering](research/crossings/README.md) yielded little on Return. Test changes that affect the cut and its return together. |
| **Finishing and selection** | Give a fresh persona a different part with stacked edges, a through channel and an island. Reverse the requested wall/floor order midway. Include the [local corner experiment](research/2026-12-15-contour-corner.md). | Compare preview, committed selection and emitted side, depth and endpoints. Measure wall contact and residual floor area in both orders. Record short fragments and avoidable plunges separately from intended small arcs. |
| **Multi-axis** | Use one asymmetric part and change the allowed orientations. Include a locked interval and a rotary seam. Start with the [slicer client](../crates/chipwise/examples/slicer_client.rs) and [rotary audit](research/portfolio/rotary.md). | Account for each difference in reach, finish, winding, clearance and controller output. Check decoded motion against the selected solution and retain explicit refusals. |
| **Physical validation** | Select one simple coupon with known dimensions and a specific real machine, cutter and fixture. Prepare a review of gauge length, offsets, travel, grip, tool changes and inspection points. | Separate software evidence, operator review and measured results. A generic machine replay leaves real setup questions open. Machine activity requires separate operator authorization. |

## Baseline and limits

At the reference build the isolated Rust run passed 4,150 of 4,154 executed tests. Four failures also appeared in the preceding run. Recheck against the actual base before attributing a new failure. All four remain open diagnostics.

- `chipwise-cam` → `coupon_rotary_finish_eccentric_flat_end_mill`
- `chipwise-camcheck` → `posted::tests::blade_posted_cycle_and_winding`
- `chipwise-contact` → `move_limits_return_unknown_and_allow_a_certified_near_miss`
- `chipwise-gate` → `rotary::rotary_capability_matrix`

The fast CAM comparison had zero failing changes. The isolated Python run needed the native feeds binary in the checkout and Git revision metadata. Affected checks passed after restoring those prerequisites. See [validation](integration.md) and [paired timing comparisons](benchmarks.md). For independent work, a short report with the revision, changed layer, reproduced failure, counterexample, measurements and remaining uncertainty is enough to decide what comes next.
