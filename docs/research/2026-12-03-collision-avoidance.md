# General collision avoidance: survey and design

Date: 2026-12-03. Issue: #22 (and the collision clause of #12). Status: design, first slices in progress.

The goal is one detect-and-avoid layer that every strategy gets for free, on
3-axis, indexed and simultaneous rotary motion, covering the tool, holder,
fixtures and workholding, stock, and the machine. Avoidance means tilting,
changing stickout, trimming the path and reporting it, or rerouting links.

## 1. What main already has

| Capability | Where | Used while planning? |
| --- | --- | --- |
| Certified pose and swept clearance of the whole assembly (cutter, neck, shank, holder, spindle nose) against part, fixtures, fixed machine bodies and stock, with witnesses and lower bounds | `chipwise-contact::clearance` | Yes, in resolve and the linkers |
| Ordered recovery at a blocked sample: `TiltAway`, `Lift`, `Trim`, `Fail` | `camcore/pipeline/collision.rs` | Yes, but every product operation asks for `Fail` (rest and chamfer ask for `Trim`) |
| Accessibility map and the `Accessible` axis policy (graph search over collision-free axes) | `contact::clearance::access_map`, `camcore/axis/accessible.rs` | Yes, multi-axis strategies |
| Setup-fixture trimming on planar fixed-axis cuts, with fixture leftovers reported | `camcore/pipeline/resolve/fixtures.rs` | Yes |
| Moving machine bodies (head, table, trunnion, chuck) against each other, the assembly, fixtures, part and stock, swept over the real joint interpolation | `kinematics::MachineBodyChecker` | No. Lowering only |
| Linear and rotary travel limits | `kinematics::lower` | No. Lowering only (axis direction is projected in planning) |
| Stickout chosen from reach and deflection (`reach_plan`) | `chipwise-cam/job_policy.rs` | Before planning; it does not see collisions |
| Posted-program replay | `chipwise-camcheck` | After posting |

So detection is strong and certified. The gaps are:

1. **The planner cannot see the machine** (architecture review F4). A head,
   chuck or trunnion hit, or an over-travel after the table swings, is a
   lowering refusal. Tilt, lift and trim never get a chance.
2. **Product operations do not avoid.** They refuse at the first blocked pose.
3. **Stickout is not a response.** A holder hit is a refusal even when a
   longer stickout the tool supports would clear it, and a stickout longer
   than the cut needs is never shortened.
4. **Trims are not reported as collisions.** `SplitReason::PoseCollision`
   exists, but the operation does not say what was left, where, or what hit.
5. **Links react to the part, stock and fixtures but not to machine bodies.**

## 2. Survey

### Shipping CAM systems

- **Fusion** exposes five shaft-and-holder modes per operation: disabled, pull
  away, trimmed, detect tool length, and fail. Multi-axis collision avoidance
  tilts within user tilt limits and falls back to trimming. "Detect tool
  length" computes the minimum length that keeps the holder clear by a given
  clearance and writes it back to the tool.
- **hyperMILL** computes a collision-free tilt automatically, lets the user
  prioritise a rotary axis, leaves colliding paths out so a longer tool or a
  different tilt can machine them, and predicts tool length extension or
  reduction. Since 2025 links consider the updated stock.
- **Cimatron** has "minimum clear length", skipped when tilting is active.
- **ModuleWorks-based systems** (not confirmed by this search; from memory of
  their public material) offer the same ordered list per check surface:
  tilt, retract along the tool axis, trim and relink, stop, report.

The common shape is an **ordered response list per operation**, with the
machine simulation as a separate, later authority. Chipwise already has that
shape in `CollisionResponse`. What the leaders add is tool length as a
response and stock-aware links.

### Research

- **Accessibility and visibility maps** (Elber 1994; Balasubramaniam et al.
  2003; later GPU variants by Bi and Wang) compute, per surface point, the set
  of collision-free directions. Holder-aware variants note that plain
  visibility is wrong once the holder radius varies with height. Chipwise's
  `accessibility_map` already tests the full assembly per direction, which is
  the general form.
- **Feasibility map plus global search**: nodes are feasible orientations per
  contact point, edges carry rotary motion cost, and Dijkstra or dynamic
  programming picks a smooth path (Plakhotnik and Lauwers 2014 and many
  follow-ups; QP variants minimise angular jerk in machine coordinates, since
  smooth part-frame axes are not smooth joint motion). This is the `Accessible`
  policy's design. Machine limits belong in the node test, which is what this
  work adds.
- **Local, test-driven methods** (Bartoň, Bizzarri and co-authors, 2024, for
  toroidal cutters) avoid building configuration space and run a fast
  collision test inside motion planning. This matches the recovery search in
  `collision.rs`: cheap, local, deterministic.
- **Tool length optimisation** (Cho and Park 2010) lengthens the tool per NC
  block until the holder clears, optionally re-tilting to reduce the length.
- **Continuous collision detection**: conservative advancement and swept
  distance bounds are the state of practice for certified sweeps. Implicit
  swept-volume SDFs (SIGGRAPH 2024) and learned swept-volume tests (2025) are
  faster but not conservative. Chipwise's Lipschitz sweep certificate is
  already in the conservative family and should stay the authority.
- **Sampling planners (RRT and variants)** are used for non-cutting moves in
  inspection and robotics. They are non-deterministic and slow against our
  plan budgets. A deterministic retract-ladder (raise, widen, full retract)
  fits links better.

**Choice.** Keep certified, deterministic geometry tests as the only source
of truth, use local ordered responses per sample, and use the graph policy
where an operation has real axis freedom. Nothing found in recent work beats
that for a planner with hard time budgets and a zero-false-ready rule. The
recent ideas worth adopting are cheap spatial certificates so the common
case costs almost nothing (section 4.2) and tool length as a first-class
response (section 4.4).

## 3. Semantics and the categories

**Model.** Rigid bodies: cutter (cutting surface), non-cutting assembly
(neck, shank, holder, spindle nose), machine bodies on the head side, table
side and fixed, part with allowance, in-process stock, fixtures. Motion is
the posted program as the controller interpolates it. No concurrency: one
tool moves at a time. Failure model: geometry is as modelled within the
tolerance budget; unmodelled objects are out of scope.

**Safety property (correctness).** No emitted program contains a motion where
(a) a non-cutting body is closer than its required clearance to anything,
(b) the cutter enters the part beyond allowance plus tolerance, or
(c) the cutter enters stock or anything else on a non-cutting move.

| Category | Requirement | Mechanism (a design choice unless noted) |
| --- | --- | --- |
| Correctness | The safety property holds for every emitted program | **Existing and unchanged**: certified scene checks in resolve and linking; machine-body and travel sweep in lowering over the true joint interpolation; posted replay. One conservative authority at the last stage is *necessary*; where earlier stages check is a choice |
| Correctness | A trimmed or lifted path never claims the material was removed | Stock is committed from the emitted path only (existing); the report states what was left (new) |
| Availability | A collision the machine could avoid produces a program, not a refusal | New: planning-time machine oracle; responses wired into product operations; stickout response; machine-aware links |
| Availability | Planning stays inside the per-strategy budgets | New: spatial clearance certificates; the oracle is consulted only where it can matter |
| Operational | The user learns what was avoided, how, and what was left | New: avoidance ledger on the resolved operation, surfaced as operation notes and refusal detail |
| Misuse safeguard | No silent loss of material on an operation the user expects complete | Trimming is opt-in per operation kind, and every trim is reported with length and location. A trimmed operation is not presented as fully done |

Consequence of this split: **the planning-time machine oracle is an
availability mechanism, not a correctness one.** It predicts what lowering
will decide so that responses can react. If it is wrong in the unsafe
direction, lowering still refuses. If it is wrong in the safe direction, we
lose availability only. That is what lets it use a predicted inverse
kinematics branch and joint-linear chords instead of duplicating lowering.

Uncertain: whether a predicted branch that differs from the one lowering
selects is common enough to matter on the two-rotary profiles. The tests in
slice 1 measure this on the bundled 4- and 5-axis profiles.

## 4. Design

### 4.1 One oracle interface for pose-dependent obstacles

`PlanEnv::pose_obstacles` stops being reserved. The trait gains:

```rust
pub trait PoseObstacles: Send + Sync {
    /// A blocker if the pose cannot be certified clear, else None.
    fn pose_hit(&self, tip: Point3, axis: Unit3) -> Option<PoseHit>;
    /// A blocker on the chord between two poses, else None.
    fn motion_hit(&self, from: ToolPose, to: ToolPose) -> Option<PoseHit>;
    /// Stable content so operation caching keeps working.
    fn fingerprint(&self, h: &mut FingerprintHasher);
}
```

`PoseHit` names both bodies, the kind (`Machine` or `Travel`), and a location.
`MachinePoseObstacles` implements it from `MachineModel`, `Setup`, the
assembly and the scene: inverse kinematics near the previous solution, linear
travel when the work offset is known, then `MachineBodyChecker`. Any other
pose-dependent obstacle (a robot loader, a probe arm) can implement the same
trait; the planner has no machine-specific branch.

Consumers, all through the same two calls:
- resolve's sample and chord checks (so `TiltAway`, `Lift`, `Trim` respond);
- recovery candidates (a tilt or lift must also clear the machine);
- the `Accessible` policy's node test (machine limits inside the graph);
- smoothing's re-check;
- hole cycles and links (section 4.5).

### 4.2 Spatial certificates keep it inside the budget

For a fixed set of rotary angles, every head-to-table relative pose is a pure
translation by the tip position. So one padded query certifies a whole box of
tip positions. The oracle keeps, per quantised orientation, a grid of
certified cells (64 mm, refined by halving down to 1 mm before falling back
to exact pose checks). A cell's verdict is a pure function of the cell, so
results are deterministic whatever the thread order. A 3-axis or indexed
operation away from the machine costs a few padded queries in total; each
sample after that is a hash lookup. Chords inside one cell are covered by its
certificate; others use the exact swept check. Simultaneous motion uses exact
pose and swept checks with the existing bounding-box early-outs.

### 4.3 Responses and their order

Per blocked sample, in the operation's order (unchanged mechanism):
tilt (if the axis policy has freedom and the machine can reach it), lift
along the axis, trim, fail. New: every response taken is recorded in an
**avoidance ledger** on `ResolvedOperation`: pass, arc-length span, response,
obstacle kind and name, tool component, and the lift or tilt size. Trim spans
carry the trimmed length.

Product policy (one function, no per-machine code):
- axis freedom present → `TiltAway` first;
- operation kind tolerates gaps (finishing, rest, chamfer, trace) → `Trim`
  with report; kinds whose later steps assume the cut happened (roughing
  levels, holes, floors) → `Fail`, with the richer diagnostic;
- `Lift` only where the user selects pull-away, since it leaves a scallop.

### 4.4 Stickout as a response

Stickout is one physical length per tool per setup, so it is a job-level
response, not a per-sample one:

- `clear_stickout_range(path, scene, tool)`: the smallest stickout for which
  the non-cutting assembly clears the scene over the whole path. Computed by
  bracketing over rebuilt assemblies with the certified checker, so it is
  exact to the search step and holds for any holder profile and any axis.
- **Lengthen**: when an operation fails on a holder, shank or spindle-nose
  contact, compute the needed length; if the tool and deflection limit allow
  it, re-plan at that length through the existing setup-assembly
  reconciliation and report it. Otherwise the refusal says how much is
  missing.
- **Shorten**: reported as a recommendation with the stiffness gain. It is
  not applied silently because it changes feeds for every operation sharing
  the tool.

### 4.5 Links

Links already avoid part, stock and fixtures. With the oracle, a link that
the machine cannot make is caught at planning. Rerouting uses a deterministic
ladder: direct, raised to the operation clearance, full retract along the
axis to machine-safe height. Files under `camcore/link/` belong to the
adaptive thread, so this slice is coordinated with it and lands last.

## 5. Slices

1. Oracle interface, `MachinePoseObstacles`, travel, resolve and recovery
   wiring, ledger. Tests on `xyz`, `xyza-table`, `xyzac-table-table`,
   `xyzbc-head-head`.
2. Gate and app wiring, machine refusal diagnostics with body names, ledger
   in operation notes.
3. Stickout response (lengthen automatically, shorten as advice).
4. Product response policy and workbench surfacing.
5. Machine-aware hole cycles and links (with the adaptive thread).

## Sources

- [Fusion: Shaft and Holder Modes reference](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDD505C759-C325-4C99-BBDD-35FE39B3761F.htm)
- [Fusion: Avoid collisions in a toolpath](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-AVOID-COLLISIONS.htm)
- [hyperMILL collision avoidance](https://openmind-tech.com/en/cam/5-axis-milling/collision-avoidance)
- [Cimatron: Minimum Clear Length](https://help.cimatron.com/en/2026/Parameters/Motion_Parameters/Stock_Management/Minimum_Clear_Length.htm)
- [Cho and Park 2010, optimal tool length for 5-axis ball-end milling](https://koreascience.kr/article/JAKO201011949345109.pdf)
- [Algorithms for collision detection and avoidance for five-axis NC machining: a state of the art review](https://www.researchgate.net/publication/273813065_Algorithms_for_collision_detection_and_avoidance_for_five-axis_NC_machining_A_state_of_the_art_review)
- [Graph-based optimization of five-axis machine tool movements by varying tool orientation](https://www.researchgate.net/publication/271736922_Graph-based_optimization_of_five-axis_machine_tool_movements_by_varying_tool_orientation)
- [Collision-free tool motion planning for 5-axis CNC machining with toroidal cutters (2024)](https://dspace.zcu.cz/items/628b38c3-3d10-42bd-a115-72a1b1599281)
- [Efficiently constructing collision-free regions of tool orientations for holder in five-axis machining of blisk](https://www.sciencedirect.com/science/article/pii/S1000936120302697)
- [Implicit Swept Volume SDF (SIGGRAPH 2024)](https://arxiv.org/pdf/2405.00362)
- [NeuralSVCD for efficient swept volume collision detection (2025)](https://arxiv.org/pdf/2509.00499)
- [Hardware-accelerated ray tracing for discrete and continuous collision detection (2024)](https://arxiv.org/pdf/2409.09918)
