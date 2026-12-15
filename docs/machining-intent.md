# Resolved machining intent

**Define what material the machinist intends to remove independently of how the toolpath removes it.**

An operation binds a selection to a setup, a tool and the stock left by its predecessors. Resolve that binding once for a planning attempt. Give the same typed objective to the generator, the host inspecting the attempt and the resulting plan. An operator can ask for a rough surface, a partial wall or work from both ends of a hole. Completing the CAD model is never an implicit goal.

## Who decides what

1. **The author** selects geometry, process, direction and limits. Preserve source identity, connected components, open ends and intentional offsets. A missing reference and an explicitly empty selection are distinct from whole-part scope.
2. **The resolver** converts the picks, settings and relevant stock facts into physical targets. Resolve heights in the operation frame. Bind each feature's own mouth, floor or datum before applying relative limits. Treat incoming skin, final stock, tool clearance, numerical reserve and access limits as separate quantities. Refuse a contradictory request or report the limiting surface. A tool mounting estimate made before preceding cuts are known can only size the assembly.
3. **The generator** accepts the typed target and the process controls. It can choose passes, sample a surface, try entries, change ordering where allowed and inspect chronological stock. Repeated trials see the same objective. A tried path that cannot be linked does not redefine that objective.
4. **The chain** owns contact, admissibility, authorization, routing, stock transitions and publication. Its decisions can produce omissions or a held preview. Compare actual cuts to the target independently in experiments. A target conveys no evidence of an achieved finish, permission to remove modeled material or authority to post.

## Geometry by family

All lengths are millimetres. A plane maps local chart coordinates into the part. A cylinder also needs an axis, seam and reference radius. A datum on a tilted setup is meaningful in that frame even when the cutter later tilts away from its nominal direction.

| Objective | Resolve before making passes | Leave to generation and the chain |
| --- | --- | --- |
| Spot, drill, ream, helical bore, counterbore, grouped holes | Each mouth and axis, stage diameter and depth, selected stop, point compensation, backing, breakthrough and final offsets. Keep a counterbore seat separate from its pilot | Cycle expansion, helical orbits, pilot and stock checks, approach planes |
| Tap and thread mill | Pilot, major diameter, pitch, hand, full form and lead travel | Synchronized motion, radial infeed and spring laps |
| Wall finish | Each open or closed guide, clear side, axial interval, incoming radial skin, finish line, floor clearance, direction and spring request | Radial and axial subdivision, seams, lead trials and actual reachable spans |
| Facing, flat finish and slot | Top, selected plane or slot endpoints, boundaries, end conditions, retained wall and floor stock | Coverage, row ordering, passes, entry and island navigation |
| Profile, chamfer and trace | Contours, side, edge section or stroke depth, depth reference, stock offsets and bridges | Compensation, pass subdivision, approach and collision trimming |
| Parallel, waterline, steep and shallow, scallop and swarf | Contact surfaces, containment, slope and depth band, normal or flank offset and quality objective | Contact sampling, step adaptation, guide construction, tilt and joins |
| Roughing | Depth-dependent removal footprint and stops, protected surfaces, keep-outs, retained stock and access constraints | Wavefront, traversal, successive level stock, reachability and revisits |
| Rest roughing, rest finishing and pencil | Selected domain, reference cutter or stock basis, residual thresholds and final allowance | Which uncut regions qualify at each stage, contact and engagement |
| Wrapped pocket and trace, rotary roughing and finishing | Cylinder, axial and angular extent, selected contours or surfaces, radius or depth bounds and allowance | Periodic seams, run-off, entries, live stock and rotary solutions |

A different strategy may solve an existing target through the shared chain. A future objective such as variable-axis flank work can instead carry paired guides, a contact interval and a surface tolerance. Define a new target when that geometric contract changes. Axis count alone changes neither the contract nor the strategy family.

## Lifetime and evidence

Resolution runs inside the operation's recorded setting and stock reads. An edit to an upstream cut can change a downstream exit or residue even when the selected faces are unchanged. Keep the objective with the candidate whose path is retained, including an empty result when the stock is already clear. A cache hit restores the pair. Output-only changes such as a stamped spindle speed do not belong in a geometric target.

A host can inspect an objective synchronously before generation. The host must scope provisional observations to the request and replace them on retries, cancellation or a new plan. Failure can leave a provisional objective with no retained result. The returned plan is the source for subsequent inspection. A custom provider that does its own resolution may have no built-in target.

## Inspecting and replacing a generator

In the STEP workbench, expand **Machining target** below the toolpath settings.
For a bore, compare the modeled exit, stock exit and tip travel. Disabling a
counterbore in an earlier setup can change the latter two while the modeled
exit stays fixed. The [local API](../cam/API.md) supplies the same measurements
on the provisional event and the current plan's operation readout. Use the
toolpath and replay to inspect what was cut.

In the Rust client, `PlanControl::intent` observes proposals during planning and
`Plan::intent(setup, operation)` reads the retained target. For example, the
following reports the modeled stage, the selected stop and the distance the
tool point should travel, even on a job with several mouth elevations.

```rust
use chipwise::{Plan, intent::Target};

fn describe_holes(plan: &Plan, setup: &str, operation: &str) {
    let Some(intent) = plan.intent(setup, operation) else { return };
    let Target::Holes(group) = &intent.target else { return };
    for (reference, cut) in group.sites() {
        println!(
            "Mouth {} mm, modeled floor {:?}, selected bottom {:?}, tip travel {} mm",
            reference.mouth_z, reference.modeled_floor_z,
            reference.bottom_z, cut.tip_travel_mm,
        );
    }
}
```

For a drill, `full_diameter_depth_mm` measures shoulder travel from that
same mouth. For a through bore, `stock_exit_z` records the measured exit when
backing had to be sampled. A counterbore remains a counterbore in
`MachiningIntent::kind` even when its seat is cut by helical interpolation.

Use `strategy::builtin(kind).plan(input.with_generator(...), chain)` to replace
generation while reusing the selected operation's resolver. The callback gets
the target, the request context and the original chain. Supply the pattern,
feed and spindle settings for the replacement. A submitted path must belong
to this operation and cutter. Register provider evidence separately. The
[client tests](../crates/chipwise/tests/plan_preview/intent.rs) show a partial
witness pass sharing its target with a complete facing operation.

Callbacks run synchronously while the engine owns its planner. Do not reenter
the engine from one. Keep a cheap clone or copy just the fields for display.
If geometry could not be resolved, or there was no selection to bind to a
cutter, there may be no target. A resolved selection with no remaining cuts can
still have one. Do not turn either case into a claim of achieved coverage.

## Independent checks

Vary one physical fact at a time. Move a setup, reverse the approach, change a predecessor, split a selection or change a cutter. Verify the resolved target against independently known geometry, then measure generated coordinates and spans against that target. Include empty, partial and refused cases. Compare warm, restored and fresh results, including cases in which the cutter path changes while the target stays fixed. Keep quality measurements in tests and analysis tools.
