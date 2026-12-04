# Rotary work: wrapped operations, automatic indexing and smooth orientation

Dec 3, 2026. Informs #11 (wrapped operations and rotary finishing), #37 (automatic indexing) and #38 (smooth, collision-free orientation). Written against main `d9b71737`; verify file references before acting.

The target is a mill with one continuous servo rotary along X. Nothing below names that machine. Every rule is stated against the machine profile (`chipwise-kinematics`), and each piece is checked on `xyza-table` and on at least one two-rotary profile.

## What already exists

- **Charts.** `CylinderChart` (`chipwise-camcore/src/chart.rs`) lifts chart coordinates (axial, arc length) with a certified chord bound and a depth-dependent metric. Trace, contour and parallel lines already pass on it in library and gate tests, including a seam crossing on `xyza-table`.
- **Indexing.** `chipwise-ops-rotary::indexed` resolves a fixed orientation to a joint solution with nearest winding and inserts a checked `Reposition`. `auto_index::suggest` ranks fixed orientations by certified, area-weighted coverage of a face selection.
- **Orientation.** `AxisPolicy` with `Accessible` (intersect accessibility samples, choose a continuous field), plus piecewise smoothing with recertification (`pipeline/smoothing.rs`).
- **Gaps.** No operation in the product reaches a cylinder chart (the app's `OperationFrame` is a plane and a fixed axis). No wrapped pocket exists: the planar pocket is the adaptive kernel, which is plane-only (#28, blocked on the adaptive redesign). Auto-index stops at suggestions; nothing assigns work to the chosen orientations. Smoothing averages locally; it does not optimise rotary motion over a pass or between passes.

## Survey

### Existing implementations

| System | Wrapped (axis substitution) | Rotary roughing and finishing | Automatic indexing |
|---|---|---|---|
| Fusion | "Wrap" on 2D adaptive, pocket and contour: unroll, plan flat, re-wrap at a radius. Needs a true cylinder. Closed contours around the part are refused, and the Y axis stays on centre. | Rotary (spiral, line, circular), and the ModuleWorks-based Rotary Pocket and Rotary Contour for walls that radiate from the axis. | Manual tool orientations only. |
| Mastercam | Axis substitution with "unroll" of chained geometry at a diameter; a separate roll-die tool. | Rotary Advanced, with an axis offset that shifts the tool off centre to keep the contact point off the tip. | Manual planes. |
| hyperMILL | Wrapped through its rotational machining. | Rotational roughing and finishing. | "Automatic indexing" finds fixed tool inclinations and splits a path into segments, each with its own collision-free orientation. hyperMILL 2026 adds a preliminary analysis of the whole path that mixes indexed and simultaneous motion. |
| Creo, NX | Wrap by diameter. | 4-axis rotary rough sequences. | Feature-based setup suggestions. |

What carries over: unroll, plan, re-wrap is universal and cheap; the known weaknesses are the seam, closed loops around the part, and wall error with depth. The useful differentiators are an off-centre tool (Mastercam's axis offset) and segmenting by orientation (hyperMILL).

### Research

- **Covering with fixed orientations.** Accessibility cones on a sampled sphere and a minimum set cover go back to the 1990s (MIT). DSCarver (Zhao et al., SIGGRAPH 2018) covers the surface with the fewest accessible regions, then extracts connected patches so each orientation gets a contiguous region. VDAC (Mahdavi-Amiri et al., SIGGRAPH Asia 2020) does the same for roughing volumes. 2026 preprints still use greedy set cover for setup directions.
- **Simultaneous 4-axis.** Zhang et al., "Continuous Toolpath Optimization for Simultaneous Four-Axis Subtractive Manufacturing" (Computer Graphics Forum 2024): slice along the rotary axis, split slices into primitives, merge them into the fewest fabricable segments, remove overlaps with a graph cut, and order segments as a travelling-salesman problem. Their objective is low variation of tool direction with as much continuous cutting as possible.
- **Smooth orientation.** Castagnetti, Duc and Ray (2008): a domain of admissible orientation per point. Lavernhe et al. (2008): smooth in joint space under axis velocity, acceleration and jerk limits. Plakhotnik and Lauwers (2014), Mi et al. (2017): shortest path through a graph of admissible orientations. "Safe Attitude Corridor" (IEEE, 2024 to 2026 listings): collision-free regions as convex sets in rotary joint space, rotary motion as B-splines, and a quadratic program that minimises integrated squared rotary jerk.
- **Access maps.** Chen et al. (2019) and later: accessibility per point against the whole scene; Chipwise already has a certified version (`accessibility_map`).

What generalises best, and what I am taking:

1. **Cover, then make patches contiguous** (DSCarver, Zhang 2024). A greedy cover alone fragments the surface; a labelling step with a smoothness term fixes that. Chipwise has the cover; it lacks the labelling.
2. **Corridor then convex smoothing in joint space** ("safe attitude corridor", Lavernhe). On a single rotary the corridor is one interval per sample, so the problem is a banded quadratic program in one variable per sample. The same formulation extends to two rotaries with a box per sample.
3. **Unroll with a certified error**, not a fixed tessellation (already Chipwise's chart contract).

## Design

Three layers, each usable without the next.

### 1. Wrap frame and wrapped operations (#11, WP-31)

**Semantics.** A wrapped operation plans in chart coordinates `(u, v)` = (distance along the cylinder axis, arc length at the reference radius), with depth measured along the outward radial direction. The tool axis at every point is the chart normal.

**Correctness requirements** (model: rigid part and machine, controller follows interpolated joints, tolerances from the operation's budget):

- C1. Every lifted pose is reachable: the chart normal at each pass point is in the machine's admissible set for the setup, and the unwrapped rotary travel stays inside the profile's limits. Stated against `Admissible`, so a 5-axis machine can wrap about any axis and a single-rotary machine only about its own.
- C2. The lifted curve between consecutive samples stays within tolerance of the true wrapped curve (the chart's chord bound), and the machine's interpolation between samples stays within tolerance (lowering's subdivision).
- C3. Winding is preserved. A turn and no turn are different cuts. Chart `v` is continuous across the seam and is never reduced modulo the period after unrolling.
- C4. Selected geometry lies on the reference cylinder within tolerance before it is unrolled. Geometry that does not is refused, not projected silently.
- C5. A pocket's reported wall and floor geometry is what a radial flat-bottomed cutter leaves. The lateral position of a wall at depth `d` differs from the unrolled design by a bounded amount (below), and that bound is checked against the tolerance budget or reported.

**Wall error bound (C5).** The pattern is offset in the chart at the reference radius `R`. At depth `d` (radius `r = R - d`) the same chart curve has circumferential arc length scaled by `r / R`. A cutter of radius `ρ` held radial cuts a wall parallel to its own axis, tangent at lateral offset `ρ` from the axis line, so the wall it cuts is a plane, not a radial surface: seen from the tool's axis line, the wall sits at angle `asin(ρ / r')` at radius `r'`. The pattern therefore offsets each depth level by the exact angle `asin(ρ / r)` for that level's floor radius `r`, which puts the wall exactly on a radial design wall at the floor of every level. Between floors the wall leaves material, never a gouge, of at most `r' * (asin(ρ / r) - asin(ρ / r'))` with `r' = r + stepdown`. That scallop is checked against the tolerance budget; the stepdown is reduced to meet it, and a feature that cannot meet it (deep and close to the axis) is refused with the bound in the message. Indexed milling is the alternative there. This assumes the design walls are radial (a wrapped or embossed feature). Walls made by a straight extrusion are parallel, and the ordinary gouge check against the part refuses those; they belong to indexed operations.

**Not correctness, but wanted.** Availability: an XYZ-only profile simply never offers wrapped operations; planning one returns a typed refusal. Misuse guards: refuse a reference radius that disagrees with the selected cylindrical face; refuse a continuous cut longer than the remaining rotary travel instead of silently rewinding mid-cut.

**Mechanism (a choice).** `chipwise-ops-rotary::wrapped` owns: resolving the wrap frame (from a cylindrical face hint, or from the machine's rotary line through the setup), the reachability check C1, unrolling 3D curves into continuous chart polylines (C3, C4), and a contour-parallel pocket pattern with per-level metric offsets (C5). Trace and contour stay the prismatic strategies on the chart, as the plan says. Rotary adaptive roughing stays with #28.

An alternative is to wrap finished planar toolpaths (Fusion's approach). It is simpler but cannot certify chord error or correct the metric per level, so it is rejected.

### 2. Automatic indexing (#37, WP-45)

**Semantics.** Given target faces, a tool and a setup, choose a small ordered set of fixed orientations and a partition of the targets among them, such that every assigned region is certified accessible at its orientation, then plan the requested fixed-axis strategy once per orientation on shared stock.

- **Correctness.** Each assigned sample has a certified static clearance at its orientation (existing accessibility certificates), each planned operation still passes the ordinary resolve, link and lowering checks (the assignment is only a proposal to those checks), and every reposition is checked (existing `indexed::connect`). Unassigned area is reported with a reason, never dropped.
- **Quality (not correctness).** Few orientations, contiguous regions, small rotary travel.
- **Mechanism.** Keep the greedy cover as the candidate generator. Add a labelling pass over the sample adjacency graph: cost = normal misalignment at the sample, smoothness = penalty for neighbouring samples with different labels, solved by alpha-expansion style moves restricted to labels that are certified for the sample. Order the chosen orientations by rotary travel from the current joints (exact for small counts). On a single rotary the candidate set is a circle, so the cover is an interval-cover problem and can be solved exactly.

### 3. Smooth, collision-free orientation (#38, WP-44)

**Semantics.** For a pass with free tool direction, choose joints `q(s)` along arc length such that every pose is inside its admissible set and the rotary motion is as smooth as the limits allow.

- **Correctness.** Every emitted pose is recertified (contact relocated, clearance checked) after smoothing; rotary velocity and acceleration are within profile limits at the planned feed or the feed is reduced; winding is continuous. The corridor is only a search space; the certificate comes from the final check, so a coarse corridor cannot produce an unsafe path, only a refusal.
- **Mechanism.** Per sample, an interval (single rotary) or box (two rotaries) of certified joint values around a seed branch, from the accessibility samples. A shortest path picks the homotopy class when the admissible set is disconnected. A banded quadratic program then minimises squared third differences (jerk) with a small pull to the preferred direction, subject to the corridor. Across neighbouring passes a coupling term keeps the field smooth over the part, which is the "across the part" requirement.
- **Dependency.** Clearance queries come from the general collision work (#22). This layer needs exactly two queries, both of which exist today for part, fixtures and stock: a certified pose check and an accessibility map per point. When #22 adds machine bodies at a pose, the corridor narrows with no change here.

### 4. Posting for controllers without TCP (#44)

Decided by Gardner on Dec 3: Chipwise does the pivot arithmetic for 4-axis machines that do not enable TCP, and keeps TCP posting for machines that do. The choice is made per machine profile.

**Semantics.** Lowered motion is unchanged: tip in the part frame plus physical rotary angles. The `linuxcnc-pivot` post writes, for each block, where the linear axes must be for the tip to be at that point of the turned part, with unwrapped rotary words.

- **Correctness.** (a) Block ends: programmed linear coordinates equal the profile's kinematics applied to the lowered tip and angles, within the rounding budget. (b) Between ends the controller moves every axis linearly, so a turning move is split until the tip's deviation from the lowered path is within the post's chord budget; the bound is analytic and readback recomputes it per block. (c) Winding: A is unwrapped and compared without reduction. (d) Time: turning blocks use inverse time, so the block duration, not a feed along some path, is what the controller is told. All four are checked by the post's own readback, and (a) to (c) again by replaying the posted text through the simulator's independent kinematics.
- **Assumption.** The controller interpolates all axes linearly in one block and applies tool length along machine Z (`G43`). That is LinuxCNC `trivkins` with `WRAPPED_ROTARY = 0`.
- **Cost, not correctness.** Each turning block is timed as an exact-stop block, which is the shared timing model. Short blocks therefore run slower than the programmed feed. Blending them would need a bound on the error relative to the turning part, which nothing provides yet.
- **Compatibility guard.** A rotary profile without TCP stays the plain XYZ model for a job that never asks for an orientation, so existing three-axis jobs on that machine do not change.

## Order of work

1. Wrap frame, unroll and reachability in `chipwise-ops-rotary::wrapped`, with a wrapped pocket pattern; gate tests on `xyza-table` and a two-rotary profile; Lab case with pictures.
2. `OperationFrame` gains a wrapped mode so trace, contour and the wrapped pocket are ordinary operations in the app (#21's last item, coordinated through the integration lane).
3. Labelling and ordering for automatic indexing, then an "automatic" orientation mode on fixed-axis operations.
4. Corridor smoothing as an axis policy stage, first on the single-rotary case (rotary finishing with an off-centre tool), then two rotaries.

## Sources

- Fusion: [4th Axis Wrap Toolpath reference](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID-7FF25192-AED7-4230-92DC-E22ADF15D498.htm), [Rotary Pocket](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MULTI-AXIS-ROTARY-POCKET-STEPS.htm), [Rotary Contour](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MULTI-AXIS-ROTARY-CONTOUR-STEPS.htm), [Rotary Parallel](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MULTI-AXIS-ROTARY.htm)
- hyperMILL: [tilt strategies](https://openmind-tech.com/en/cam/5-axis-milling/tilt-strategies), [collision avoidance](https://openmind-tech.com/en/cam/5-axis-milling/collision-avoidance), [hyperMILL 2026](https://www.metal-am.com/open-mind-launches-hypermill-2026-with-new-cam-features/)
- Mastercam: [2026 release highlights](https://my.mastercam.com/whats-new-2026/?tid=1568); Creo: [4-axis rotary rough sequences](https://support.ptc.com/help/creo/creo_pma/r12/usascii/manufacturing/nc/to_create_4xis_rotary_rough_sequences.html)
- Zhang et al., [Continuous Toolpath Optimization for Simultaneous Four-Axis Subtractive Manufacturing](https://haisenzhao.github.io/FourAxis/index.html), Computer Graphics Forum 2024
- Zhao et al., [DSCarver](https://www.researchgate.net/figure/Overview-of-DSCarver-our-decompose-and-carve-algorithm-for-3-2-axis-CNC-machining-of_fig1_326733189), 2018; Mahdavi-Amiri et al., [VDAC](https://dl.acm.org/doi/abs/10.1145/3414685.3417772), 2020
- [Safe Attitude Corridor: A Convex Optimization Method for Tool Orientation Smoothing in Five-Axis CNC Machining](https://ieeexplore.ieee.org/document/10816242/)
- Lavernhe, Tournier and Lartigue, [Optimisation of tool axis orientation in 5 axis machining taking into account kinematical constraints](https://arxiv.org/pdf/0904.1076)
- [Implicit Neural Field-Based Process Planning for Multi-Axis Manufacturing](https://arxiv.org/pdf/2511.17578), 2025 (survey of accessibility-aware roughing)

I read the vendor pages and paper abstracts or project pages, not the full text of the IEEE corridor paper, so its details above are from its abstract.
