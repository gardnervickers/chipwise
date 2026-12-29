# Resolved machining intent

**Define what material the machinist intends to remove independently of how the toolpath removes it.**

An operation binds a selection to a setup, a tool and the stock left by its predecessors. Resolve that binding once for a planning attempt. Give the same typed objective to the generator, the host inspecting the attempt and the resulting plan. An operator can ask for a rough surface, a partial wall or work from both ends of a hole. Completing the CAD model is never an implicit goal.

## Multiple objectives in one operation

An operation owns the setup, tool, strategy and shared settings. Its geometry can
describe several machining objectives. A flat finish can bring a gallery to size
while leaving 1.4 mm on a deeper sump for a later cut. Both floors still use the
same stepover. A wall finish can stop short of the sump floor while taking the
gallery walls to their usual clearance.

Store only explicit group overrides. Resolve each field against the current
operation settings every time the objective is bound. For a flat finish, add the local axial
adjustment to the shared allowance. For example, +1.1 mm on a 0.3 mm
allowance leaves 1.4 mm. Changing the allowance to 0.2 mm leaves 1.3 mm.
A wall's local clearance above the floor is a fixed limit. An explicit zero
continues to apply until reset.
The group belongs to the selected geometry. Its position in a list, displayed
depth and generated name can all change when the setup changes.

Apply a group setting only when the resolver can identify its geometry
unambiguously and the strategy can honor it independently. Preserve that
identity through grouping and ordering. The shared planner still owns the
sequence of cuts, the stock they encounter, and the transitions between them.
There is one operation to edit, verify and post. Local overrides do not imply
that all connecting motion stays identical after an edit.

## Selection lifetime

Every operation kind declares its [geometry roles](../crates/chipwise-cam/src/engine/spec/targets/geometry.rs).
The workbench reads that declaration to build the editor. Native resolution
checks what each selected entity means in the active setup. For example,
a lower and upper rail can guide a swarf cut while separate faces restrict
contact. A closed loop can also limit stock without becoming a cutting path.

`Operation.targets` stores the authored recipe. Scope, explicit cancellation
of a selection and a field left untouched have different meanings. Clearing
the final member leaves the operation waiting for geometry. A method switch
may carry a named scope only if the destination uses the same population.
Resolved sites, outlines and display highlights belong to one planning
revision. Save, duplicate and reimport operate on the recipe itself.

Save the construction the operator chose. Explicit face sets keep their
members. **Add faces from** copies those members once. Face Contours keeps
the faces and the choice of inner or outer loops, so the resolver can rebuild
the wires. Filtering holes by diameter keeps the rule, its seeds and its
exclusions. Matching a cylinder is useful here because the drill needs its
axis and span. Following an edge should never require recognizing a boss.

Loops derived from a face describe its selected support. An independently
authored containment chain still limits the cutter when it follows that same
outline. For example, an inside-footprint limit can keep the cutter away from
a selected floor rim that would otherwise allow overhang. A wrapped pocket
with an independent footprint cuts within the intersection of that footprint
and the selected support.

For supported STEP selections, placed trims and oriented edge uses establish
the boundary. A shared edge can join selected faces when its uses mate on the
same solid. A seam in a cylindrical chart can split the drawing of an opening
while leaving the physical opening intact. The resolver preserves supported
analytic circles and bounds the deviation of supported projected spline and
conic limits in the machining chart. An unresolved projection can refuse the
selection. Use display triangles to present the region. Flat Finish evaluates
the whole unobstructed opening before applying the cutter limit. A nominal
circular aperture uses its placed diameter. The comparison must resolve before
it can authorize bridging.

2D Contour accepts wall faces, face loops and edge chains. A guide that
matches a wall can carry its local depth and clear side. An explicit change
of side, offset or extension can instead define an independent profile.
Starting radial stock describes material before cutting. Radial stock to
leave locates the final pass. A local floor clearance applies only to its
exact wall group. Removing that group parks its clearance until the group
returns or the operator clears it.

A chain reference follows edits to the source route. Cutter placement,
travel reversal relative to that route, extensions and open-end closure
belong to the receiving operation. Making a local copy freezes the current
chains and ends that relationship. A deleted source or an ambiguous local
setting needs repair. Neither can authorize an automatic whole-part cut.

An editor preview is bound to one job revision. Read the resolved members
and omissions from that revision, keep authored targets in the document,
and discard stale previews. A method change can park incompatible picks.
Plan again only after the operator repairs or clears them.

## Who decides what

1. **The author** selects geometry, process, direction and limits. Preserve source identity, connected components, open ends and intentional offsets. A missing reference and an explicitly empty selection are distinct from whole-part scope.
2. **The resolver** converts the picks, settings and relevant stock facts into physical targets. Resolve heights in the operation frame. Bind each feature's own mouth, floor or datum before applying relative limits. Treat incoming skin, final stock, tool clearance, numerical reserve and access limits as separate quantities. Refuse a contradictory request or report the limiting surface. A tool mounting estimate made before preceding cuts are known can only size the assembly.
3. **The generator** accepts the typed target and the process controls. It can choose passes, sample a surface, try entries, change ordering where allowed and inspect chronological stock. Repeated trials see the same objective. A tried path that cannot be linked does not redefine that objective.
4. **The chain** owns contact, admissibility, authorization, routing, stock transitions and publication. Its decisions can produce omissions or a held preview. Compare actual cuts to the target independently in experiments. A target conveys no evidence of an achieved finish, permission to remove modeled material or authority to post.

## Geometry by family

All lengths are millimetres. A plane maps local chart coordinates into the part. A cylinder also needs an axis, seam and reference radius. A datum on a tilted setup is meaningful in that frame even when the cutter later tilts away from its nominal direction.

For selected Parallel, Waterline and Scallop contact, eligible endpoint
witnesses also need a connected track across the selected domain. STEP paths
use trim evidence and placed incidence where needed. An indexed mesh supplied
directly uses its own edges. Continuous height and slope checks are supported
on planar and cylindrical charts. In a cylindrical chart the height is the
signed radial distance from the reference cylinder and slope uses the local
radial normal. Ambiguous intervals can split a pass or leave no admissible
path. Typed surface guides with changing axes can ask the contact locator
to certify additional stations near a trim. Each resulting interval needs
its own track evidence. Cutter contact, stock, shank and holder clearance
still depend on the machining scene.

The reusable chart pattern for parallel lines needs a uniform metric at
the selected level to set physical stepover. This includes constant skew.
For a varying nonperiodic chart, a Rust caller can supply level polylines
at physically chosen stations and use check-only projection with zero-offset
centre containment. A certified lift bounds each retained path relative to
its source. The caller supplies the spacing, and the check applies to the
centre path. A generated connector with an active limit and no chart bound
for its motion needs full cutter clearance on current stock. See the
[chart contract](../crates/chipwise-camcore/README.md) for the supported path
and projection types.

| Objective | Resolve before making passes | Leave to generation and the chain |
| --- | --- | --- |
| Spot, drill, ream, helical bore, counterbore, grouped holes | Each mouth and axis, stage diameter and depth, selected stop, point compensation, backing, breakthrough and final offsets. Keep a counterbore seat separate from its pilot | Cycle expansion, helical orbits, pilot and stock checks, approach planes |
| Tap and thread mill | Pilot, major diameter, pitch, hand, full form and lead travel | Synchronized motion, radial infeed and spring laps |
| 2D Contour | Directed guides and cutter side, local wall intervals or profile heights, starting stock, final offset, floor clearance, direction, compensation, spring passes and holding tabs where applicable | Radial and axial subdivision, seams, lead trials and reachable spans |
| Facing, flat finish and slot | Top, selected plane or slot endpoints, boundaries, end conditions, retained wall and floor stock | Coverage, row ordering, passes, entry and island navigation |
| Chamfer and trace | Contours, side, edge section or stroke depth, depth reference, projected guide and receiving faces, stock offsets | Compensation, pass subdivision, approach and collision trimming |
| Parallel, waterline, steep and shallow, scallop and swarf | Contact surfaces, containment, slope and depth band, normal or flank offset and quality objective | Contact sampling, step adaptation, guide construction, tilt and joins |
| Roughing | Depth-dependent removal footprint and stops, protected surfaces, keep-outs, retained stock and access constraints | Continuous front propagation, traversal, successive level stock, reachability and revisits |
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

Use `Plan::outcome(setup, operation)` to inspect the retained operation.
The lookup returns `None` for an unknown pair. A known operation can have a
`planning_finding` and no path. Only an explicit stock skip sets
`no_material_remaining`. Without a path, `omitted` is unknown. With a path,
an empty slice means the linker recorded no omissions. Inspect
`adaptive_gaps` separately for stock left within a scheduled level.

For `Target::Roughing(goal)`, `goal.exterior_stop()` distinguishes the
whole-stock exterior from selected or bounded work. Compare its
`requested_floor`, effective `floor` and `tip_z()` in the operation frame.
The tip target adds the intentional bottom allowance once. Grip and
clearance can raise the exterior floor even when an interior pocket goes
deeper. Compare path tips in that frame before drawing conclusions about
depth. A single minimum over the entire path cannot establish wall coverage.

An omitted section can have an exact `interval` on a directed source
piece. Keep `piece_index`, `reversed`, and both (curve, fraction) stations.
A detail marked `counted_in_band` already contributes to the band count.
An absent interval leaves its extent unknown. Samples on rejected curves
and witnesses on blocked approaches can describe different points. See
the [client examples](../crates/chipwise/tests/plan_preview/outcome.rs)
for a vise edit, a deeper pocket and a partially linked finish.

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
