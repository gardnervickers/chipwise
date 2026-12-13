# A new CAM library for 3, 4 and 5 axis toolpaths

Historical design study, 2026-11-30. The waves, work packages and assignments below record the original proposal. See the [current kernel map](../../../docs/kernel.md) for implemented boundaries.

Contents:

1. Summary and decisions
2. Goals, constraints and what exists today
3. State of the art
4. What a professional CAM library is expected to have
5. Architecture
6. First-target toolpaths
7. Verification: making toolpath work checkable
8. Work packages
   8A. Acceptance testing, continuous integration and the workbench
9. Risks, open questions and decisions for Gardner
10. References

---

## 1. Summary and decisions

**What we are building.** A Rust CAM library, living in this repository as a family of `chipwise-*` crates, whose core has no built-in notion of "three axis". Every toolpath is a sequence of tool poses (tip position plus tool-axis direction) in the part frame. The machine's kinematics decide which poses are reachable and how they become joint motion. 3-axis, indexed 3+1, continuous 4-axis and 5-axis are then machine and policy settings on one engine, and they share one stock model, one collision checker, one post path and one verifier.

**The shape of the engine.** Research in section 3 shows that almost every production toolpath, in every commercial system examined, decomposes into the same six stages. The library is built as those six stages with a trait at each seam:

1. **Region and chart.** Where to cut, and a 2D parameter domain to plan in (a plane, an unrolled cylinder, a surface's parameter space).
2. **Pattern.** Curves in that domain (offsets, zigzag, spiral, constant-engagement, level sets).
3. **Tool-axis policy.** The desired tool direction at each point (fixed, lead and lean from the surface normal, toward a point or curve, along a ruled surface), projected onto what the machine can reach.
4. **Contact.** Place the actual cutter shape against the actual part so it touches and does not gouge.
5. **Clearance.** Check the whole tool assembly against part, stock and fixtures, and fix violations by tilting, lifting or trimming.
6. **Linking.** Leads, ramps, retracts, repositioning and ordering, all collision-checked.

Swarf (flank) milling is the one first-target strategy that does not fit stages 2 to 4 and gets its own solver that plugs in at stage 3.

**Decisions this plan makes.**

| # | Decision | Why |
|---|---|---|
| D1 | New crates in this repo, not a camlib fork. | Confirmed by the fork assessment: camlib's motion, stock, contact and verification are all Z-up. |
| D2 | Canonical toolpath is machine-independent: spans of (tip, axis) in the part frame. A separate lowering step produces joint-space motion. | The 1960s APT cutter-location convention, still what every commercial kernel passes to its post. ModuleWorks describes its toolpath structure as "X,Y,Z,I,J,K". |
| D3 | The lowered form is the simulator thread's motion list (`chipwise-sim::motion`) in its TCP mode, and kinematics is its `chipwise-kinematics` crate, extended. | One definition of machine motion shared by post, simulator and verifier. No second kinematics. |
| D4 | The planner reads in-process stock from the simulator's tri-dexel model through a narrow query trait. The verifier stays independent by running only on decoded G-code. | Stock-aware planning (rest machining, engagement, safe links) needs a volumetric stock. Independence of the check matters more than independence of the data structure. |
| D5 | Planning geometry is triangle meshes plus analytic B-rep hints from specify-core. No NURBS kernel. | Meshes are the only representation that every strategy, the simulator and the collision checker can share. Analytic hints (planes, cylinders, hole axes, ruled faces) are used where they give exactness: holes, flats, swarf. |
| D6 | Constant-axis spans keep true arcs and helices. Simultaneous spans are pose polylines with a stated interpolation rule. | Arcs matter for 2.5D quality and file size. Nothing interpolates arcs with a moving tool axis on LinuxCNC. |
| D7 | 2D algorithms that are already axis-agnostic are ported from camlib (MIT) onto the new types where that is faster than rewriting, with attribution. OpenCAMLib (LGPL) is a source of ideas only. | camlib's planar offset, pocket, hole-cycle and entry code is tested against Chipwise's samples. The new library should not regress them. |
| D8 | No specific machine. The library targets a configurable machine profile (which linear and rotary axes exist, where each rotary sits in the chain, limits and rates) and assumes a modern controller with tool-centre-point control (TCP). 5-axis strategies are first-class and are verified in the simulator on generic profiles. Decided by Gardner on 2026-11-30. | Modern machines only. With TCP the controller does the pivot arithmetic, so the program is tool tip plus rotary angles in the workpiece frame and is independent of the machine's offsets. |
| D9 | Every strategy ships with oracle tests: analytic coupons, simulator metrics with thresholds, and mutation tests that must fail. A package is not done until its oracle tests pass. | This is what turns "looks right" into a verifiable problem, per Gardner's direction. |
| D10 | On 2026-11-30, camlib was removed from the app and workspace. The canonical strategy registry is the sole planner. Live differential testing against camlib ended with the removal. | Gardner accepted an empty program until the first strategies land. |

**Size.** 39 work packages and 4 one-week spikes in six waves (section 8), roughly 70 to 130 engineer-weeks of nominal effort depending on how the large packages land. Waves are parallel inside, so the calendar length is set by the longest chain: contracts, contact engine, 3D finishing, tilted multi-axis finishing. The first useful milestone (generalized 2D profiling and adaptive clearing on the new engine, at any fixed orientation and on a rotary) is waves 0 and 1, the generality gate, and the first two strategy packages.

**Three things I need from Gardner** are listed in section 9.3. None blocks wave 0.

---

## 2. Goals, constraints and what exists today

### 2.1 Goals

- One engine and one toolpath representation for 3, 4 and 5 axis.
- A defined extension point for new toolpaths: adding a strategy means writing a pattern, a tool-axis policy, or both. It does not mean touching stock, contact, linking, post or verification.
- Every claim about a toolpath (no gouge, leftover within tolerance, engagement bounded, no collision, reachable, within axis limits) is checked by something other than the code that produced it.
- Work is cut into packages that separate Codex sessions can implement without sharing files.

### 2.2 Non-goals for this plan

- Turning, mill-turn, wire EDM, additive, probing cycles and multi-channel synchronization. They are listed in section 4 so the architecture does not preclude them, and nothing more.
- A NURBS or B-rep modelling kernel.
- GPU computation. The simulator thread set CPU performance targets, and the planner follows them.
- Controller-side motion planning (look-ahead, jerk-limited feed profiles, corner smoothing). The library estimates time with a simple model and leaves real trajectory generation to LinuxCNC.

### 2.3 Constraints

- **Machine.** None in particular (decided 2026-11-30). A machine is a profile: 3 linear axes plus zero, one or two rotary axes, each rotary with a direction, a place in the chain (carries the part or carries the tool), limits, continuous or limited travel, and maximum rates. The controller is assumed to have TCP. Machines without TCP, where the post must do the full inverse kinematics, linearize the tip path and write inverse-time feed, are out of scope and listed as T3. Gardner's PM728 is no longer a design input. The 4th-axis study remains useful for conventions but its PM728 specifics do not bind this plan.
- **Process.** Implementation by Codex `gpt-6.2-sol` in separate threads. Each run is reviewed by its dispatching thread before main. `scripts/check.sh` is the full suite.
- **Repo rules.** Workspace members match `crates/chipwise-*`. LinuxCNC runtime files are never edited.

### 2.4 What exists today

This is the original inventory. D10 supersedes the legacy engine's app and differential-oracle roles below.

| Piece | State | Role in this plan |
|---|---|---|
| camlib (vendored, MIT, about 47k lines of Rust, 24 Chipwise patches) | 3-axis engine. `Curve` is XYZ lines, arcs, helices. Stock is an XY height field. Surface contact is a Z-up drop-cutter. | Stays until each operation is replaced. Source for ported 2D code. Differential oracle for 3-axis results. |
| `chipwise-cam` (25k lines) | Job model, planning policy, feature targeting, execution against camlib, verification glue. | Becomes the client of the new library through an adapter (WP-50). |
| `chipwise-post`, `chipwise-gcode` | LinuxCNC post and an independent interpreter and checker. XYZ only today. | Extended for rotary words and TCP programs (WP-16). |
| `chipwise-feeds`, `chipwise-tools` | Feeds calculator, tool and machine library. | Consumed unchanged. Feeds gets engagement inputs from the new stock (WP-16). |
| `chipwise-part-insight`, specify-core | STEP analysis: faces, hole axes, analytic surfaces, tessellation with face ids. | Supplies meshes and analytic hints. |
| Simulator thread (in progress) | `chipwise-kinematics` (FK, IK, `Xyz`, `XyzA`), `chipwise-sim` (joint-space `JointMove`, sweep sampler, time-stamped tri-dexel stock, leftover, gouge and collision classification), `chipwise-gcode sim` CLI, `/sim` API. | The oracle. This plan depends on it and asks for a few additions (section 7.6). |
| 4th-axis study (`cam/design/rotary/4th-axis-study.md`) | Frames, registration, winding, index transitions, acceptance coupons, written for one non-TCP XYZA machine. | A source of conventions and coupons. Its non-TCP posting, G93 and machine-specific parts are superseded by D8. |

---

## 3. State of the art

Sources are in section 10. Items marked *(from memory)* were not re-read during this research pass and should be checked before anyone leans on a detail.

### 3.1 Toolpath representation

- **Cutter location data.** APT's CL file (later ISO 3592 and ISO 4343) records `GOTO/x,y,z,i,j,k`: tool tip and tool-axis unit vector in part coordinates, with feed, spindle and coolant as separate statements. Every commercial CAM system keeps a machine-independent toolpath of this kind and gives the post processor the job of inverse kinematics. ModuleWorks' published toolpath structure is "(X,Y,Z,I,J,K)".
- **What CL data loses.** Machine state: which of the two inverse-kinematic solutions, how many turns a rotary has wound, and the fact that the controller interpolates joints, not the tip. Commercial systems recover this either in the post (ModuleWorks lists "pole handling", "rewinds" and "limited kinematic conversion" as post-side work) or by putting the kinematic solver inside the toolpath calculation loop (their "Machine/Simulation Awareness"). hyperMILL's tilt strategies are described as chosen "based on machine kinematics".
- **Adopted.** Part-frame poses as the canonical form (D2), with the kinematic lowering done inside the library, before the post, so the planner sees reachability and winding problems at planning time. Lowered programs carry the chosen solution and the unwrapped rotary values explicitly.

### 3.2 Cutter contact

Four families, all still in use:

- **Drop-cutter.** For a fixed XY position, find the highest Z at which the cutter touches the triangle mesh, by closed-form tests against each nearby vertex, edge and facet. Exact for the mesh. OpenCAMLib implements it for cylinder, ball, bull and cone cutters and their composites, with an adaptive variant that subdivides a path until the result is flat within tolerance.
- **Push-cutter.** The same tests with the cutter moving horizontally along a line at fixed Z. Intersecting the resulting intervals gives constant-Z (waterline) loops. OpenCAMLib builds its waterline from two batches of push-cutter fibres and a "weave" that orders the contact points into loops.
- **Offset-surface (cutter-location surface) methods.** Compute the surface on which the cutter's reference point may lie, then slice or trace it. The inverse tool offset method (Kondo and Kishinami, *from memory*) does this on a height grid by sweeping the inverted cutter over the part. Robust, simple, resolution-limited.
- **Implicit and distance-field methods.** Represent part and offsets as signed distance fields on sparse grids (OpenVDB), take level sets and slices. White et al. (2023) plan slicing and surface paths this way at 0.2 mm voxels. Good for robustness and offsets of any size. Accuracy is bounded by voxel size.

For a tilted tool the same drop-cutter works after rotating the mesh into the tool's frame. This is how FreeCAD and OpenCAMLib do rotational scans, and it is the generalization the library uses: drop along the tool axis for any axis direction, and project along any other direction when the pattern asks for it.

For 5-axis point milling the literature adds curvature matching: tilt a flat or toroidal cutter so its effective cutting curvature matches the surface and each pass cuts a wider strip. The principal axis method (Rao, Ismail and Bedi 1997), multi-point machining (Warkentin, Ismail and Bedi 2000), and the arc-intersect and rolling-ball methods (Gray, Bedi and Ismail, 2003 to 2005) are the standard references *(from memory)*. Commercial systems expose this as lead and lean angles, with barrel (circle-segment) cutters as the current productivity frontier (Fusion's multi-axis finishing calls them "best suited", and ModuleWorks and hyperMILL both market barrel-tool cycles).

### 3.3 Roughing

- **Constant-engagement ("adaptive") clearing.** The idea, from Stori and Wright (2000) and the commercial products that followed (Surfware TrueMill, Celeritive VoluMill, Adaptive Clearing by HSMWorks, now in Fusion, Mastercam Dynamic Motion, SolidCAM iMachining), is to bound the cutter's radial engagement angle instead of its stepover, so the tool can run full flute depth at high feed without overload in corners. Fusion documents the control as "Optimal Load": "the maximum amount of engagement the Adaptive toolpath should maintain", with the stepover varied to hold it. ModuleWorks sells the same thing as "Adaptive Roughing" for 3-axis, 4-axis, 5-axis and turning.
- **How it is computed.** Two workable approaches are public. (a) Incremental stepping: keep a 2D model of cleared area, and at each small step choose the heading for which the engagement of the tool disc with uncleared material equals the target (FreeCAD's `Adaptive2d` in libarea does this with Clipper polygons). (b) Medial-axis guided trochoids: move along the medial axis of the remaining region with circular arcs sized to the local clearance (Held and Spielberger 2009 for smooth spirals, Elber, Cohen and Drake 2005 for trochoids, *from memory*). camlib has its own front-propagation implementation (`adaptive_front.rs`, `engagement.rs`).
- **Around the core.** What separates a usable adaptive strategy from a demo: helical or ramped entry sized to the tool, entry from outside the stock when possible, stay-down links through already-cleared area with a small lift, minimum cutting radius, both-ways cutting with a different load for conventional passes, fine intermediate step-ups after each deep level, rest roughing from the real stock, and ordering by region and depth.
- **Multi-axis roughing.** Commercially this is either automatic 3+2 (ModuleWorks: "5-axis direction finder, 3-axis toolpath, Cutsim verifier for in-process stock, 5-axis Linker") or offsets from a floor surface up to a ceiling surface with the tool tilted (Fusion's Multi-Axis Roughing). Both reuse a 2D pattern on a different chart.

### 3.4 Finishing patterns

The Ma et al. (2023) survey gives the standard taxonomy:

| Family | Idea | Commercial names | Key references |
|---|---|---|---|
| Iso-planar | Intersect the surface with parallel planes. | Parallel, raster, zig-zag | Ding et al. 2003 |
| Constant-Z | Slice the cutter-location surface at Z levels. | Waterline, contour, Z-level | OpenCAMLib push-cutter |
| Iso-parametric | Follow u or v lines of a parametric surface. | Flow, flowline, ISO machining | Loney and Ozsoy 1987, Elber and Cohen 1994 |
| Iso-scallop | Space passes so the cusp height is constant. | Scallop, constant stepover, equidistant | Suresh and Yang 1994, Feng and Li 2002, Tournier and Duc 2002 |
| Scalar-field level sets | Paths are level sets of a function on the mesh. | Morph, blend, geodesic | Zou et al. 2014, Zou 2020, Crane et al. 2013 (heat method) |
| Curvature driven | Follow concave creases where a larger tool could not reach. | Pencil, corner, rest finishing | Bitangency tracing |
| Space filling | Spirals, Hilbert-like, trochoidal. | Spiral, radial, morphed spiral | Held and Spielberger 2009 |

Two findings matter for implementation:

- **Constant scallop on meshes.** Zou (2020) computes a geodesic distance field with the heat method (two sparse linear solves) and takes level sets at spacing `sqrt(8 h R r / (R + r))` for scallop height `h`, tool radius `r` and local surface radius `R`. It needs reasonably shaped triangles. CAD tessellations are full of slivers, so a remeshing step or a different distance solver is required. None of the mesh scallop papers handle gouging. That stays the contact engine's job.
- **Steep and shallow.** Every commercial system splits by slope: constant-Z on steep faces, a projected or scallop pattern on shallow ones, with an overlap (hyperMILL "complete finishing", ModuleWorks "combined cycles for shallow/steep machining", Fusion "Steep and Shallow"). Flat areas are detected and finished separately with a flat tool at the exact height.

### 3.5 Tool-axis control

What the commercial systems expose, from Fusion's reference pages and the hyperMILL and ModuleWorks material:

- **Primary modes.** Fixed (the setup or tool orientation Z). Lead and lean relative to the surface normal and the cutting direction (about 15 degrees of lead is the usual advice for a ball mill, to get off the zero-speed centre). Toward a point or away from a point. Toward a curve or away from a curve. Along a ruled surface (swarf). Interpolated between user-placed orientations along the path.
- **Limits.** Fusion offers a minimum and maximum tilt from a reference axis and two behaviours when the limit is hit: "Trim Toolpath" or "Machine At Tilt Limit".
- **Collision avoidance.** Automatic tilt away from the part, or tilt steered by a guiding point or curve, with separate shaft and holder clearances, optional checks against the machine's spindle and table, and a smoothing distance over which the tilt is blended. hyperMILL adds lateral shift and, as an alternative to simultaneous motion, "automatic indexing": find a small set of fixed collision-free orientations and segment the path among them.
- **Precedence.** Fusion states it explicitly: preferred tilt overrides the primary mode, collision avoidance overrides both, and tool-axis limits override everything.
- **Machining type.** Fusion's multi-axis tab has a 3-axis, 4-axis or 5-axis selector on the same strategy. That is the same "project onto what the machine allows" idea as D2.
- **Upgrade of 3-axis strategies.** Fusion applies these multi-axis options to Steep and Shallow, Pencil, Scallop, Parallel, Spiral, Radial, Morphed Spiral and Project. So "tilted multi-axis finishing" in a modern system is the 3-axis pattern library plus a tool-axis policy and collision avoidance, not a separate family. ModuleWorks' stable-tilt options ("Stable Tilt", "Stable Side Tilt", "Limit Tilt Rate") show where the tuning effort goes: keeping the rotary axes quiet.

The academic side frames the same problem as a search:

- **Accessibility.** For each contact point, the set of tool directions that do not collide (a visibility or accessibility map). Morishige and Takeuchi (1997) and Jun, Cha and Lee (2003) search it in configuration space. Chen et al. (2019) compute it on the GPU against an octree: 4096 orientations against 27 million voxels in under 18 ms.
- **Smooth selection.** Choose one direction per point so the sequence is smooth, usually as a shortest path through a graph of admissible orientations (Plakhotnik and Lauwers 2014, Mi et al. 2017), or within a "domain of admissible orientation" (Castagnetti, Duc and Ray 2008).
- **Kinematics-aware smoothing.** Smooth in machine joint space, not on the unit sphere, because a small change of direction near the pole is a large rotary move (Lavernhe, Tournier and Lartigue 2008, who minimise time under per-axis velocity, acceleration and jerk limits; Xu et al. 2017 for flank milling).

### 3.6 Swarf (flank) milling

The side of the cutter machines a ruled or nearly ruled wall in one pass. The positioning literature, summarised in Xu et al. (2017) and the Harik et al. review *(the review itself from memory)*:

- **Single-point and two-point offsets.** Place the tool axis parallel to a ruling, offset by the tool radius along the normal at one or two points (Liu 1995). Exact on developable surfaces, overcuts or undercuts on twisted ones.
- **Improved local positioning.** Redonnet, Rubio and Dessein (1998), Bedi, Mann and Menzel (2003), Menzel, Bedi and Mann (2004, three points of tangency), Senatore et al. (2005). Each reduces the twist error by choosing the tangency points better.
- **Global optimisation.** Treat the whole path as one problem: minimise the distance between the tool's envelope surface and the design surface over all positions (Ding and Zhu 2009 for cylindrical cutters, Zhu et al. 2010 for conical, Chu et al. 2011, Pechard et al. 2009).
- **Error evaluation.** By the envelope of the moving tool, computed from grazing curves, or numerically by simulation.

Commercial swarf (Fusion's Swarf and Advanced Swarf) takes either faces or an upper and lower guide curve, supports flat, bull, ball and tapered mills, has a maximum tool-axis sweep and maximum segment length, multiple depths, a gouge check, and a 3, 4 or 5 axis machining type. Fusion states the requirement plainly: the side of the tool must sit flat on the face.

### 3.7 Stock models and simulation

| Representation | Strength | Weakness | Evidence |
|---|---|---|---|
| Height field (Z-map) | Tiny, fast, trivially supports 3-axis rest queries. | One height per cell: no undercuts, no second orientation. | camlib today. |
| Tri-dexel (three orthogonal ray grids with material intervals) | Memory grows with area, not volume. Sub-cell accuracy along each ray. Handles any orientation. | Anisotropic. Sharp features between rays are approximated. | Van Hook 1986, Benouamer and Michelucci 1997, Müller et al. 2003. Dambly et al. 2024 extract cutter engagement from it for 5-axis force models. RhinoCAM 2026 moved its simulator to GPU tri-dexel. |
| Voxels and octrees | Isotropic, simple set operations, easy to parallelise. | Memory grows with volume unless hierarchical. Quantised: Nie et al. (2019) need tool radius over voxel size near 1000 for removal rate to match an exact model. | Schnös et al. 2021: 100 micron voxels in an octree of bit bricks, a 13,200 cm³ part simulated in under a minute on a GPU. Nie and Zhao 2025: a three-level grid with sub-voxel surface cells. |
| Distance fields | Smooth surfaces, exact offsets, direct distance-to-part queries. | Swept-volume updates are involved, and adaptively sampled distance fields for milling are covered by a family of patents. | White et al. 2023 (OpenVDB narrow band). |
| Exact B-rep or mesh booleans | Exact. | Slow and fragile over tens of thousands of moves. | Used commercially only for final in-process stock export. |

The simulator thread chose time-stamped tri-dexel. That agrees with the evidence for a CPU implementation that must serve both a verifier and a planner. The practical caveat is the last column of the tri-dexel row: thin leftovers and sharp inside corners are resolved only to the ray spacing, so oracle thresholds in section 7 are stated in units of spacing, and coupons use analytic answers where they need to be tighter.

### 3.8 Kinematics and posting

- **Machine families.** Table-table (both rotaries carry the part), head-head (both tilt the spindle) and head-table. The post-processor framework paper read for this plan writes the three as RRTTT, TTTRR and RTTTR and gives closed-form inverse kinematics for each: rotary angles from `atan2` and `acos` on (i, j, k), then linear axes from the pivot offsets. Lee and She (1997) is the classic derivation *(from memory)*.
- **What a closed-form solution leaves out.** The same paper explicitly does not handle multiple solutions, singularities, rotary limits, winding, linearization or feed conversion, and defers to Sørby (2007) and later work. Those five items are the real content of a production multi-axis post: choose between the two solutions by continuity and limits, detect the pole (tool axis parallel to the rotary axis, where one rotary becomes undetermined and can spin 180 degrees for a small change of direction), wind and rewind limited axes with a retract, subdivide moves so that joint-linear interpolation stays within tolerance of the intended tip path, and convert tip feed into inverse-time feed.
- **LinuxCNC.** Ships `trivkins` (identity), `xyzac-trt-kins` and `xyzbc-trt-kins` (table rotary-tilting, with pivot offsets on HAL pins and the tool length fed from `motion.tooloffset.z`), `5axiskins` (bridge mill), and general serial and hexapod modules. With the trt modules the controller does tool-centre-point kinematics, and `switchkins` toggles between that and identity kinematics from G-code (`M428`, `M429`, `M430` by convention). Its documentation warns that axis limits and offsets behave differently between kinematics types.
- **Other controllers.** Tool-centre-point control (`G43.4` on Fanuc-style controls, `TRAORI` on Siemens, `M128` and `FUNCTION TCPM` on Heidenhain) and tilted work planes (`G68.2`, `CYCLE800`, `PLANE SPATIAL`) move the inverse kinematics into the controller *(from memory)*. A post dialect therefore needs to say which of three output modes it wants: joint coordinates, tip plus rotary angles under TCP, or tip plus tool vector.
- **Controller-side smoothing.** Corner blending, spline fitting and jerk-limited feed profiles (Erkorkmaz and Altintas 2001, Beudaert et al. 2013, Tajima and Sencer 2019) live in the controller. The CAM library's share is to emit well-conditioned geometry: arcs where possible, evenly spaced points, no micro-segments, and a tolerance it can state.

### 3.9 The commercial landscape, in one table

| Capability | ModuleWorks | hyperMILL | Fusion | Open source |
|---|---|---|---|---|
| 2.5D: face, pocket, contour, drill cycles | yes | yes | yes | camlib, FreeCAD |
| Constant-engagement roughing | Adaptive Roughing, VoluMill | via partners | Adaptive | FreeCAD Adaptive2d, camlib |
| 3D: parallel, constant-Z, scallop, pencil, rest, steep and shallow | yes | yes | yes | OpenCAMLib (drop, push, waterline), camlib |
| Stock-aware rest machining | Stock Manager, gouge check against in-process stock | stock tracking | rest machining | camlib (height field) |
| Indexed 3+2 with automatic orientation | Automatic 3+2 roughing | automatic indexing | manual tool orientation | none |
| 4-axis rotary | rotary package, patterns beyond 360 degrees | yes | Rotary | FreeCAD rotational scan |
| 5-axis from 3D patterns plus tilt | yes | 5-axis versions of each 3D cycle | multi-axis options on most 3D strategies | none |
| Swarf | yes | yes, plus blade and impeller | Swarf, Advanced Swarf | none |
| Deburring | automatic edge detection, shaped cuts | freepath and contour | Deburr | none |
| Barrel cutters | yes | yes | Multi-Axis Finishing | none |
| Collision avoidance | tilt, retract, stock-aware | tilt, lateral shift, segment to indexed | automatic or guided tilt | none |
| Machine-aware post | kinematic solver, pole handling, rewinds | yes | machine builder | LinuxCNC kinematics only |
| Cutting and machine simulation | Cutsim, machine sim | yes, on NC code | yes | camlib (height field), Chipwise sim (tri-dexel, in progress) |

No open-source project offers general multi-axis toolpath generation. The two right-hand columns are the gap this library fills.

---

## 4. What a professional CAM library is expected to have

This is the full inventory. Each line has a tier:

- **T1**: in the first target. Built and verified.
- **T2**: designed for. The architecture has a named place for it and nothing in T1 blocks it. Built after T1.
- **T3**: out of scope. Listed so the design does not accidentally preclude it.

### 4.1 Geometry in

| Feature | Tier |
|---|---|
| Triangle mesh with face ids, tolerance-controlled tessellation from STEP (specify-core) | T1 |
| Analytic face hints: plane, cylinder, cone, torus, ruled or extruded, with axes and bounds | T1 |
| 2D and 3D curves: lines, arcs, helices, polylines, with arc fitting | T1 |
| Edge loops and chains from the B-rep, with convexity (for chamfer and deburr) | T1 |
| Hole features with axis, diameter, depth, thread and countersink data (part-insight) | T1 |
| Region selection: faces, boundaries, containment and avoid regions, slope ranges | T1 |
| STL, 3MF and OBJ meshes as parts and stock | T2 |
| Mesh repair, isotropic remeshing, working-mesh offsets | T2 (remesh for scallop is T1 if spike S1 needs it) |
| NURBS surface evaluation for iso-parametric patterns | T2 |
| Sketch and text geometry for engraving | T2 |
| Feature recognition beyond holes: pockets, slots, bosses, fillets, chamfers | T2 (part-insight has a start) |
| PMI and tolerance-driven strategy choice | T3 |

### 4.2 Stock, fixtures and setups

| Feature | Tier |
|---|---|
| Stock as box, cylinder or mesh | T1 |
| Volumetric in-process stock carried across operations, orientations and setups | T1 |
| Stock allowance: radial and axial, per operation and per face | T1 (per-face is T2) |
| Fixtures as meshes attached to the table, the rotary or the part, with clearance | T1 |
| Setups with work offsets, part-to-work registration, rotary centre | T1 |
| Multiple orientations inside one setup (tool orientation, index angles) | T1 |
| Stock transfer between setups (flip, re-fixture) | T2 |
| Multiple parts, patterns, sub-programs, tombstones | T2 |
| Soft jaws and fixture design | T3 |

### 4.3 Tools

| Feature | Tier |
|---|---|
| Flat, ball, bull nose, drill, spot, chamfer, tap, reamer, boring bar | T1 |
| Tapered flat and tapered ball | T1 |
| Lollipop, dovetail, slot (T-slot) cutters, thread mills, engravers | T2 |
| Barrel and circle-segment cutters (tangent, taper and lens forms) | T2 |
| Any convex or non-convex revolved profile as a generic cutter | T1 (the generic fallback path) |
| Shank, neck, holder stack and spindle nose as collision solids | T1 |
| Tool length, stick-out, flute length, reach checks | T1 |
| Tool library mapping (chipwise-tools, Fusion, LinuxCNC tool table) | T1 (exists) |
| Tool wear and cutter radius compensation (G41 and G42) on 2D contours | T1 |
| 3D cutter compensation (surface-normal output) | T3 |
| Tool life, presetter data, sister tools | T3 |

### 4.4 Machine and kinematics

| Feature | Tier |
|---|---|
| Kinematic chain model: linear and rotary joints, limits, velocity, acceleration | T1 (simulator thread, extended) |
| XYZ and XYZA with table rotary | T1 |
| Any profile with up to two rotaries: table-table, head-table, head-head, single rotary on any axis | T1 |
| Head-table and head-head, nutating (45 degree) heads | T2 |
| Inverse kinematics with solution enumeration and selection | T1 |
| Singularity (pole) detection and avoidance | T1 for detection and refusal, T2 for automatic re-routing |
| Rotary winding, limits and rewind moves | T1 |
| Subdivision so interpolated tool orientation stays within tolerance | T1 |
| Rotary rate caps and time estimate under TCP feed | T1 |
| Tool-centre-point output: tip plus rotary angles (and tip plus tool vector) | T1 |
| Travel and reach checks at planning time | T1 |
| Machine component collision (head, table, column) | T2 |
| Tilted work plane output for indexed work (G68.2 style) | T2 |
| Non-TCP machines: post-side inverse kinematics with pivot offsets, tip-path linearization, inverse-time feed | T3 |
| Robots, 6-axis, redundant axes | T3 |

### 4.5 Toolpath strategies

**2.5D**

| Strategy | Tier |
|---|---|
| Facing | T1 |
| 2D contour and profile: climb or conventional, multiple depths, finishing passes, tabs, leads, compensation | T1 |
| Pocket: offset and zigzag, islands, open pockets, rest | T1 |
| Adaptive (constant-engagement) clearing in 2D | T1 |
| Slot, trochoidal slot | T2 (falls out of adaptive) |
| Trace and engrave | T1 (needed for wrapped work) |
| Chamfer and 2D deburr along edges | T1 |
| V-carve | T2 |
| Thread milling, helical bore milling | T2 |
| Drill, peck, chip-break, spot, counterbore, ream, bore, tap (rigid and floating) | T1 |
| Back boring, gun drilling cycles | T3 |

**3D, fixed axis**

| Strategy | Tier |
|---|---|
| Adaptive 3D roughing by levels, from real stock | T1 |
| Rest roughing | T1 |
| Parallel (raster) | T1 |
| Waterline (constant-Z), with flat detection | T1 |
| Scallop (constant 3D stepover) | T1 |
| Pencil | T1 |
| Rest finishing from stock or from a reference tool | T1 |
| Steep and shallow combination | T2 (composition of T1 parts) |
| Flat-area finishing | T1 (inside waterline) |
| Spiral, radial, morph, flow, project | T2 (patterns only: everything else is shared) |
| Ramp (helical constant-Z) | T2 |
| Undercut machining with lollipop and slot cutters | T2 |

**Four axis**

| Strategy | Tier |
|---|---|
| Indexed 3+1: any fixed-axis strategy at any A angle, shared stock, checked index moves | T1 |
| Orientation suggestion for indexed work | T2 |
| Wrapped trace, pocket and contour on a cylinder | T1 |
| Rotary finishing: rings, helix, axial lines, with the tool axis free in the plane normal to the rotary | T1 |
| Rotary roughing by radial levels | T2 |
| Patterns that wind beyond 360 degrees | T1 (falls out of unwrapped A) |
| Cam and lobe specific cycles, axial-offset (Y-shifted) cutting | T2 |

**Five axis**

| Strategy | Tier |
|---|---|
| Indexed 3+2 (any fixed-axis strategy at any orientation) | T1 (same code as 3+1) |
| Swarf on ruled faces and between guide curves | T1 |
| Tilted multi-axis finishing: any T1 3D pattern with a tool-axis policy and collision avoidance | T1 |
| Multi-axis deburr and chamfer along 3D edges | T1 |
| Multi-axis contour (curve on surface, tool normal with lead and lean) | T1 (smallest instance of the above) |
| Automatic 3+2 roughing with orientation search | T2 |
| Multi-axis roughing between floor and ceiling surfaces | T2 |
| Barrel-tool finishing with contact-point control | T2 |
| Geodesic and morph patterns on drive surfaces | T2 |
| Impeller, blisk, blade, port and tube cycles | T3 |
| Convert a simultaneous path to segmented indexed paths | T2 |

### 4.6 Cross-cutting behaviour

| Feature | Tier |
|---|---|
| Gouge-free contact for every supported cutter | T1 |
| Holder, shank and fixture collision checking of cutting and linking moves | T1 |
| Collision response: lift, trim, tilt away, tilt toward point or curve | T1 (lift and trim everywhere, tilt for multi-axis) |
| Leads: arc, tangent line, perpendicular, ramp, helix, with fallbacks | T1 |
| Links: direct, stay-down through cleared stock, minimum lift, full retract | T1 |
| Clearance geometry: plane, cylinder about the rotary, sphere | T1 |
| Entry: plunge, ramp, helix, pre-drilled, from outside stock | T1 |
| Ordering: by region, by depth, shortest link, inside-out and outside-in | T1 |
| Tool-axis smoothing with rate limits | T1 |
| Feed assignment per move kind, feed reduction on entry and in corners | T1 |
| Engagement-based feed optimisation from stock | T2 |
| Chip thinning, spindle and power limits (chipwise-feeds) | T1 (exists) |
| Arc fitting and point distribution to tolerance | T1 |
| Tolerance budget across tessellation, contact, linearization, post rounding | T1 |
| Cycle-time estimate | T1 (simulator's trapezoid model) |
| Determinism, cancellation, progress, caching, parallelism | T1 |
| Associativity: regenerate only what an edit invalidates | T2 (cache keys in T1) |
| Templates, operation presets, knowledge-based defaults | T2 |

### 4.7 Output and verification

| Feature | Tier |
|---|---|
| TCP post: generic ISO dialect (G43.4 tip plus angles, G43.5 tip plus vector) and LinuxCNC with TCP kinematics, arcs, canned cycles | T1 |
| Post readback and comparison against the plan | T1 (exists for XYZ) |
| Material-removal simulation on posted code, in joint space | T1 (simulator thread) |
| Leftover, gouge and collision reports with line and operation | T1 (simulator thread) |
| Setup sheets and reports | exists |
| Other controller dialects (Fanuc, Haas, Siemens, Heidenhain), TCP and tilted-plane output | T2 |
| Machine simulation with full machine model | T2 |
| NC program optimisation and editing | T3 |
| Probing, in-process inspection | T3 |
| Turning, mill-turn, wire EDM, laser and plasma, additive | T3 |

---

## 5. Architecture

### 5.1 Principles

1. **Part frame is truth.** Geometry, stock and toolpaths live in the part frame. Machine coordinates appear only after lowering.
2. **Axis count is data.** No type, module or function is named for a number of axes except machine definitions.
3. **Plan against the model the verifier will use.** The planner reads the same stock representation the simulator writes, and the same kinematics.
4. **Refuse at planning time.** Unreachable orientation, travel overrun, winding exhaustion and unresolved collision are planning errors with a location, not surprises in the post.
5. **Tolerance is budgeted, not assumed.** Each stage has a share of the total and reports what it used.
6. **Deterministic.** Same inputs, same bytes, independent of thread count.
7. **Strategies are thin.** A strategy contributes a pattern and parameters. If a strategy needs its own stock handling, linking or collision code, the framework is missing something and that is fixed in the framework.

### 5.2 Crates

```text
chipwise-geom          math, frames, 2D and 3D curves, polygons, meshes, BVH, sampling
chipwise-cutter        cutter and assembly solids of revolution, profile queries
chipwise-toolpath      the canonical part-frame toolpath, validation, serialization
chipwise-contact       cutter-to-mesh contact, gouge and clearance queries
chipwise-kinematics    machine model, FK and IK, lowering to joint space   (simulator thread, extended)
chipwise-sim           joint-space motion, sweeps, tri-dexel stock, reports (simulator thread)
chipwise-stockview     planning queries on in-process stock
chipwise-camcore       the operation framework: charts, patterns, axis policies, linking, ordering
chipwise-ops-prismatic facing, contour, pocket, adaptive 2D, holes, chamfer, trace
chipwise-ops-surface   adaptive 3D, parallel, waterline, scallop, pencil, rest
chipwise-ops-rotary    indexed orchestration, wrapped operations, rotary finishing
chipwise-ops-multiaxis axis-policy driven finishing, swarf, multi-axis deburr
chipwise-camcheck      oracle harness: coupons, metrics, thresholds, mutation tests
chipwise-post          existing, extended to joint-space programs
chipwise-gcode         existing, extended by the simulator thread for rotary words and TCP
```

Dependency direction is strictly downward in that list. Strategy crates depend on `chipwise-camcore` and never on each other. `chipwise-camcheck` is a dev-dependency of the strategy crates. Splitting strategies across four crates is deliberate: it gives four Codex sessions four disjoint directories.

Third-party crates: `cavalier_contours` (arc-preserving polyline offsets), `clipper2-rust` (polygon booleans), `robust` (exact predicates), all already pinned by camlib. `glam` (f64) for vectors. `rayon` for parallel loops. `faer` only if spike S1 chooses the heat method. No C or C++ dependencies.

### 5.3 The canonical toolpath

```rust
/// One operation's motion, in the part frame, independent of any machine.
pub struct Toolpath {
    pub op: OpId,
    pub tool: ToolId,
    pub spans: Vec<Span>,
    pub tolerance: ToleranceUse,       // what each stage consumed
}

pub enum Span {
    /// Tool axis fixed. Geometry keeps true arcs and helices.
    ConstantAxis { axis: Unit3, moves: Vec<Move> },
    /// Tool axis changes. Poses are samples of the intended motion.
    Simultaneous { samples: Vec<PoseSample>, rule: InterpRule },
    /// Canned-cycle intent, kept so the post can emit G81 to G89.
    Cycle { axis: Unit3, cycle: HoleCycle, holes: Vec<HoleTarget> },
    /// "Get from this pose to that pose safely." Resolved during lowering.
    Reposition { from: Pose, to: Pose, via: Clearance, reason: RepositionReason },
    /// Spindle, coolant, dwell, tool change, stop.
    Event(MachineEvent),
}

pub struct Move {
    pub curve: Curve3,                  // Line | Arc | Helix, in the part frame
    pub kind: MoveKind,                 // Rapid, Lead, Plunge, Ramp, Cut, Link, Retract
    pub feed: Feed,                     // tip feed relative to the part, or per revolution
    pub tag: MoveTag,                   // pass id, source geometry, compensation side
}

pub struct PoseSample {
    pub tip: Point3,
    pub axis: Unit3,
    pub kind: MoveKind,
    pub feed: Feed,                     // tip feed relative to the part
    pub contact: Option<Contact>,       // contact point and surface normal, when known
    pub tag: MoveTag,
}

pub enum InterpRule {
    /// Between samples: tip moves on the chord, axis turns at constant rate
    /// about the fixed axis that carries one to the other.
    TipLinearAxisSlerp,
}
```

Points that are easy to get wrong, fixed here:

- **Feed** is always the speed of the tool tip relative to the part. Under TCP that is what the controller's F word means, so it is posted as is. Lowering only lengthens a move's time where a rotary rate limit would be exceeded.
- **`Simultaneous` states intent.** Lowering must keep the machine's actual joint-interpolated motion within tolerance of the interpolation rule, in both tip position and axis angle, by subdividing.
- **Arcs in `ConstantAxis`** may lie in any plane in the part frame. The post emits G2 or G3 when the lowered arc lies in a controller plane and linearizes otherwise.
- **`Reposition` is a request.** It exists because a safe transition depends on the machine: on a table-rotary machine, changing orientation swings the part and fixture through space. Lowering expands it into checked joint moves.
- **`Contact`** is kept because the verifier, compensation output and feed optimisation all want it, and it cannot be recovered later.
- **Validation** (`Toolpath::validate`) checks unit axes, continuity between spans, finite feeds on every cutting move, no zero-length moves, and that sample spacing is consistent with the stated tolerance.

### 5.4 Lowering to the machine

`chipwise-kinematics::lower(toolpaths, profile, setup) -> Result<Vec<TcpMove>, LoweringError>`

The machine profile is data: the linear axes, and for each rotary its letter, direction, whether it carries the part or the tool, its order in the chain, travel (continuous or limited), and maximum rate and acceleration. Offsets and pivot distances are in the profile for simulation and collision checking, but they never enter the posted coordinates, because TCP is assumed (D8).

Under TCP the program states the tool tip in the workpiece frame plus the rotary angles, and the controller keeps the tip on the straight line between programmed points while the rotaries turn. That removes three jobs a non-TCP post would have (pivot compensation, tip-path linearization, inverse-time feed) and leaves these:

1. **Admissibility.** Every axis direction is tested against the profile's reachable set for this setup: a single direction with no rotary, a great circle with one, a band or cone with two. Planning already projected onto this set, so a failure here is a bug or an edit, reported with the operation and sample.
2. **Rotary angles** from the axis direction, enumerating solutions (two for a two-rotary machine away from the pole).
3. **Solution and winding selection** over each continuous span by dynamic programming on the graph of (sample, solution, winding): minimise rotary travel, forbid limit violations, forbid solution flips inside a cutting move. A span with no feasible assignment is split at a retract (a `Reposition`), which is a visible event and can be disallowed per operation.
4. **Singularity handling.** Samples within a configurable cone of the pole are flagged. T1 behaviour: hold the undetermined rotary at its previous value inside the cone if the resulting axis error is within tolerance, otherwise fail with a location.
5. **Orientation subdivision.** The controller interpolates rotary angles linearly, so between two samples the tool axis does not follow the intended great-circle turn exactly. Moves are subdivided until the axis deviation, and the gouge it could cause at the cutter's contact radius, are inside the budget. The tip path needs no subdivision.
6. **Reposition expansion.** Retract along the tool axis to the clearance geometry, turn the rotaries with the tool parked, approach. Using the profile's full chain, the moving bodies are swept against the fixed ones (`chipwise-contact`) and the retract is raised until the sweep is clear.
7. **Rates and travel.** Tip feed is posted as is. Each move's time is lengthened where a rotary or linear axis would exceed its rate, and that time feeds the cycle-time estimate. Linear axis travel is checked through the profile's forward kinematics.
8. **Arcs.** A `ConstantAxis` arc stays an arc when it lies in a plane the controller can interpolate at that orientation, and is otherwise split into lines.

The output is a list of TCP moves (kind, tip, rotary angles, feed, tool, op), which is the simulator's motion list with its TCP interpolation flag set. The post serializes it. The simulator can also consume it directly, which gives a pre-post check for free (section 7.2).

### 5.5 Geometry services (`chipwise-geom`)

- Vectors, unit vectors, rigid transforms, frames with explicit names (`part`, `work`, `tool`, `chart`). Functions take and return typed frames so a transform cannot be applied twice.
- 2D: line and arc polylines, offsetting (cavalier), booleans (clipper2), medial axis and Voronoi of polygons (needed for pencil-like corner detection and trochoidal slots), arc fitting.
- 3D: `Curve3` (line, arc, helix), polylines with arc-length parameter, resampling to tolerance.
- Mesh: indexed triangles with face ids and per-face analytic hints, a bounding volume hierarchy, and queries: ray cast, closest point with normal, plane section to loops, triangles in a box or cylinder, signed distance with sign from winding number.
- Region tools: restrict a mesh to faces, a boundary, a slope band or a height range. Silhouette along a direction.
- Tolerances: one `Tolerance` struct threaded through, never module-level constants.

### 5.6 Cutters (`chipwise-cutter`)

A cutter is a solid of revolution described by a profile `r(z)` made of line and arc segments, with a cutting range and a non-cutting range. Named shapes (flat, ball, bull, drill, chamfer, tapered ball, lollipop, barrel) are constructors for that profile. An assembly adds neck, shank, holder segments and optionally a spindle nose, each flagged cutting or not.

Queries: radius at height, bounding cylinder segments, the offset profile for an allowance, the inverted profile (for stock-view sweeps), and per-shape fast paths for contact tests. A cutter the fast paths do not know falls back to a generic profile test, so adding a cutter shape is a constructor, not a new contact engine.

### 5.7 Contact (`chipwise-contact`)

The one question every surface strategy asks:

> Given a cutter, a tool-axis direction `u`, a guide point `g`, and a projection direction `d`, find the tool tip on the line `g + t d` with the largest `t` against `-d` such that the cutter, oriented along `u`, touches the part mesh (offset by the allowance) and does not penetrate it.

- `d = u` is drop-cutter in the frame of the tool. This covers every fixed-axis 3D strategy at any orientation, and rotary finishing.
- `d = surface normal` or a user direction covers projection patterns and normal-offset finishing.
- Horizontal `d` at fixed height is push-cutter, used by waterline.

Implementation: transform candidate triangles into the tool frame (from the BVH, by the cutter's swept bounding cylinder), then closed-form vertex, edge and facet tests for flat, ball, bull, cone and tapered-ball profiles, and the generic profile test otherwise. Batched and parallel over guide points.

Also in this crate:

- **Adaptive sampling along a guide curve**: subdivide until the tip path is flat within the contact share of the tolerance budget (OpenCAMLib's adaptive path drop-cutter idea), so facet edges are never skipped.
- **Gouge check at a pose**: minimum signed distance from the cutting profile to the part. Used when a pose came from somewhere other than the solver (swarf, normal offset, a policy change after contact).
- **Clearance at a pose and along a move**: minimum distance from non-cutting assembly segments to part, fixtures and in-process stock, with a conservative sweep bound between poses.
- **Accessibility at a point**: for a set of candidate directions, which are free of collision. T1 samples a hemisphere and tests with the clearance query. A GPU or octree accelerated map is T2.

### 5.8 Stock for planning (`chipwise-stockview`)

A trait over the simulator's tri-dexel stock, plus cached derived views. The planner never touches dexels directly.

```rust
pub trait StockView {
    /// Is this point material? With a distance bound when cheap.
    fn occupied(&self, p: Point3) -> Occupancy;
    /// Height field of the stock's top as seen along `axis`, on a grid in that frame.
    fn heightfield(&self, frame: &Frame, grid: Grid2) -> HeightField;
    /// Cross-section of the stock by a plane: loops in the plane's 2D frame.
    fn section(&self, plane: &Plane) -> Vec<Loop2>;
    /// Cross-section by a cylinder about `axis` at `radius`: loops in (axial, arc-length).
    fn cylinder_section(&self, axis: &Line3, radius: f64) -> Vec<Loop2>;
    /// Stock lying outside the part by more than `tol`, as regions with thickness.
    fn rest_regions(&self, part: &Mesh, tol: f64) -> Vec<RestRegion>;
    /// Engagement of a cutter at a pose: axial and radial contact extent.
    fn engagement(&self, cutter: &Cutter, pose: Pose, heading: Unit3) -> Engagement;
    /// Apply an accepted toolpath so later operations see its result.
    fn commit(&mut self, toolpath: &Toolpath);
}
```

`commit` runs the simulator's sweep on the part-frame toolpath directly (no post, no kinematics), so planning does not wait on lowering. The height-field view along a fixed axis is the fast path that lets ported 2D and 3D roughing code keep its current performance.

A second, trivial implementation of the trait (a box or cylinder with nothing removed) lets strategies be tested without the simulator.

### 5.9 The operation framework (`chipwise-camcore`)

```rust
pub trait Chart {            // a 2D domain to plan in, and the way back to 3D
    fn to_chart(&self, p: Point3) -> Point2;
    fn lift(&self, q: Point2, depth: f64) -> ChartPoint;   // point, chart normal, metric
    fn metric(&self, q: Point2, depth: f64) -> Metric2;    // local stretch, for stepover and feed
}
// PlaneChart(frame)            2.5D at any orientation
// CylinderChart(axis, radius)  wrapped operations: (axial, arc length), periodic
// SurfaceChart(mesh patch)     flow and morph patterns (T2)

pub trait Pattern {          // curves in a chart, or guide curves in space
    fn generate(&self, ctx: &PatternCtx) -> Result<Vec<Pass>, PlanError>;
}

pub trait AxisPolicy {       // the desired tool direction along a pass
    fn axis(&self, at: &PassPoint, ctx: &AxisCtx) -> AxisRequest;
}

pub trait Strategy {         // what a strategy crate implements
    fn plan(&self, job: &OpInput, env: &mut PlanEnv) -> Result<Toolpath, PlanError>;
}
```

`PlanEnv` carries the part, the stock view, fixtures, the machine's admissible axis set, the cutter assembly, the tolerance budget, a cancellation token and a progress sink. The framework provides the standard pipeline as a function most strategies call:

```text
passes   = pattern.generate(chart, region, stock)
for each pass:
    axis     = machine.admissible.project(policy.axis(point))      // stage 3
    tip      = contact.locate(cutter, axis, guide, direction)      // stage 4
    (tip, axis) = clearance.resolve(tip, axis, response)           // stage 5: lift, tilt or trim
axis     = smooth(axis, rate limits), then re-run stages 4 and 5 where it changed
toolpath = linker.link(passes, leads, links, clearance geometry)   // stage 6
```

**Axis policies in T1:** `Fixed(u)`, `LeadLean { lead, lean }` from the contact normal and feed direction, `TowardPoint` and `FromPoint`, `TowardCurve` and `FromCurve`, `NormalToAxis` (the rotary default: normal projected onto the plane perpendicular to the rotary axis), `Ruled` (supplied by the swarf solver), and `Interpolated` between key orientations. Precedence follows Fusion's stated order: primary policy, then collision avoidance, then machine limits last.

**Admissible sets:** `Single(u)`, `GreatCircle(normal)`, `Cone { axis, min_tilt, max_tilt }` with optional azimuth range. `project` returns the nearest admissible direction and the angular error. Each operation says whether a non-zero error is acceptable (finishing with a ball mill: yes, contact is re-solved. Swarf: no).

**Why this handles 4-axis well.** On XYZA with a vertical spindle the admissible set is the great circle of directions perpendicular to X. The tool tip is unconstrained: the tool does not have to point through the rotary centreline. So a rotary finishing pass can keep the tool along the projected surface normal, cutting on the ball's flank, with the machine supplying the offset in Y. The same `LeadLean` policy that drives 5-axis finishing drives this, projected onto the circle. No special rotary contact code is needed.

**Linker.** Inputs: ordered passes, lead style with fallbacks, link style thresholds, clearance geometry (plane along the axis, cylinder about the rotary, sphere), and the stock view. It produces lead-in and lead-out moves, stay-down links when the straight or lifted link is through cleared stock and clear of the part, retract links otherwise, and `Reposition` spans when the axis changes between passes by more than a threshold. Every link is checked with the clearance query before it is emitted. Ordering (by region, by depth, nearest next) is part of the linker so strategies do not each reinvent it.

**Entry.** Plunge, ramp, helix, pre-drilled position, and entry from outside the stock, chosen by a shared routine that asks the stock view where material is.

### 5.10 Feeds

`chipwise-feeds` already turns tool, material and engagement into speed and feed. The framework calls it once per operation for nominal values and stores feed by move kind. Lowering applies the rotary caps. Engagement-driven feed scheduling along a path (T2) will use `StockView::engagement`.

### 5.11 Post

`chipwise-post` gains an entry point that takes lowered TCP moves plus events and cycles. A dialect descriptor says how TCP is switched on and off, whether orientation is written as rotary angles or as a tool vector, which rotary letters exist, and arc and cycle support. First dialects: a generic ISO one (`G43.4` with angles, `G43.5` with vector, matching what the simulator decodes) and LinuxCNC with a TCP kinematics module active. Canned cycles are emitted only with rotaries stationary. 3-axis output is unchanged.

### 5.12 Tolerance budget

Default total 0.010 mm for finishing, split as: tessellation 0.003, contact sampling 0.003, orientation interpolation 0.002, arc fitting and smoothing 0.001, post rounding 0.001. Roughing uses a 0.05 total with the same proportions. Each stage records what it used in `ToleranceUse`, and the oracle checks the sum.

### 5.13 Errors, progress, cancellation, caching

- `PlanError` variants carry the operation, the stage, a location in the part frame and a message a machinist can act on: unreachable orientation, travel exceeded, collision unresolved, no admissible entry, tool too short, region empty, tolerance not achievable.
- Long loops poll a cancellation token and report progress as a fraction with a stage name.
- A strategy's result is a pure function of (inputs, incoming stock fingerprint, library version). A future strategy cache can key on that fingerprint.

### 5.14 Migration from camlib

Camlib was removed from the workspace and the workbench on 2026-11-30,
before any production strategy was registered. D10 supersedes the staged
WP-50 and WP-51 migration, including per-kind default flips and the camlib
differential oracle. The sole planning path is `NextRegistry`, with canonical
toolpaths in operation order. The app keeps job authoring and shows an empty
program until WP-21 and WP-25 land. Strategies use the analytic, simulation,
and posted-readback gates in section 7.

The MIT port source for WP-21 and WP-22 is upstream camlib at
`d05c0df8d74d6b766e1460da4c70010005e676f8`, pinned in
[`cam/upstream-sources.json`](../../upstream-sources.json), with the listed
patches. Fetch it with `nix develop -c python cam/scripts/fetch_camlib.py --port-source`.
It is port source only for the workspace and also builds in the standalone
S2 spike. Upstream paths for the port and adjacent prismatic strategies:

| Geometry or pattern | Upstream source |
|---|---|
| Planar loops and offsets (WP-21, WP-22) | `src/planar.rs`, `src/planar/`, `src/pocket/offset.rs` |
| Contours and tabs (WP-21) | `src/contour.rs`, `src/contour/tabs.rs` |
| Pockets and routing (WP-22) | `src/pocket.rs`, `src/pocket/routing.rs` |
| Adaptive front and engagement (WP-22, S2) | `src/adaptive.rs`, `src/adaptive_front.rs`, `src/adaptive_front/`, `src/engagement.rs` |
| Entry and contour entry (WP-21, WP-22) | `src/entry.rs`, `src/contour/entry.rs`, `src/pocket/air_entry.rs` |
| Holes and cycles (WP-23) | `src/holes.rs`, `src/holes/` |
| Facing (WP-20) | `src/facing.rs` |

---

## 6. First-target toolpaths

For each: the algorithm chosen, what is reused, and what its oracle test must show. Oracle terms are defined in section 7. "Standard gates" means: toolpath validates, lowering succeeds on the named machines, zero gouge beyond tolerance, zero collisions, zero rapids through stock, leftover on the target region inside tolerance plus two spacings, deterministic output.

### 6.1 Prismatic

| Toolpath | Approach | Oracle additions |
|---|---|---|
| **Facing** | Zigzag or one-way lines on a `PlaneChart` over the stock silhouette, with overhang and lead-off. Port camlib `facing.rs`. | Top face flat within tolerance at the programmed height. Runs at an arbitrary plane orientation with identical part-frame result. |
| **2D contour** | Offset of the boundary by tool radius (cavalier), multiple depths, optional finishing passes and spring pass, tabs, arc leads with fallback to line, optional G41 or G42 with a wear-only offset. Port `contour.rs`, `profiles.rs`. | Wall position within tolerance against the analytic boundary. Tabs present with stated size. Arcs survive to G2 and G3. |
| **Pocket** | Inward offsets or zigzag with a finishing offset, islands, open edges extended past the stock, helix or ramp entry, rest pocketing against the stock section. Port `pocket.rs`, `planar.rs`. | Floor and wall leftover gates. No full-width cut except the entry (engagement metric below a stated bound outside the first pass). |
| **Adaptive 2D** | Constant-engagement clearing on a chart section of the stock. Algorithm per spike S2 (incremental stepping on a cleared-area model versus camlib's front propagation, ported). Helix entry, stay-down links with lift, minimum cutting radius, finishing allowance. | Radial engagement never above target plus 10 percent after entry, measured by the simulator. Leftover equals the allowance within tolerance. Air-cutting fraction below a stated bound. |
| **Hole cycles** | From hole features: spot, drill, peck, chip-break, ream, bore, rigid and floating tap, counterbore dwell. Emitted as `Cycle` spans so the post can use G81 to G89 and G33.1, and expanded to explicit moves for simulation. Port `holes.rs`. Works at any axis direction (so cross-holes on the rotary are the same code). | Hole axis, depth and diameter in the simulated stock match the feature. Retract heights respect the stock. A cycle is never emitted with a rotary in motion. |
| **Chamfer and 2D deburr** | Offset of top edges by the chamfer tool's effective radius at the chosen depth, with tip offset and collision check against walls. Port `chamfer.rs`. | Chamfer width within tolerance on a coupon with analytic edges. No wall gouge beside an adjacent boss. |
| **Trace** | Tool centre follows a curve on a chart at a depth. | Path length and depth exact on the coupon. |

### 6.2 Fixed-axis 3D

| Toolpath | Approach | Oracle additions |
|---|---|---|
| **Adaptive 3D roughing** | Levels along the tool axis. At each level the region is the stock section minus the part's silhouette-offset at that level (from the contact engine's push-cutter loops, so any cutter shape is correct). Adaptive 2D runs on each region. Intermediate fine step-ups afterwards. Rest roughing is the same code with a smaller tool and the current stock. | Leftover everywhere is at least the allowance and at most allowance plus step-related bound. Engagement gate as for 2D. No gouge on the mold sample's draft walls. |
| **Parallel** | Lines on a `PlaneChart` at an angle, dropped along the axis with adaptive sampling, optional slope limits and up-or-down milling control, links by a short arc or lift. | On a sphere coupon, cusp height matches `r - sqrt(r² - (s/2)²)` on the flat-ish top within spacing. Zero gouge with flat, ball and bull cutters. |
| **Waterline** | Push-cutter loops at Z levels (levels refined where the slope is shallow, optional), with flat-area detection that inserts a pass at exact flat heights, ordered by region, linked by ramp or helix where possible. | On a cone coupon, loops are circles of the analytic radius for ball and flat cutters. On the mold sample, walls are within tolerance and flats are at exact height. |
| **Scallop** | Distance field on the working surface from the region boundary (method per spike S1), level sets at the spacing for the requested cusp, each turned into a guide curve, located by normal offset then axial lift for gouge. Inside-out or outside-in, optional single spiral. | Measured cusp height on sphere and on a 45 degree plane within 20 percent of the request, where parallel would differ by 40 percent. |
| **Pencil** | Detect concave creases as the locus where the ball cutter touches the part at two separated points (bitangency), found from the drop-cutter contact records over a fine grid, then traced. Optional parallel offsets on each side. | On a coupon with a known fillet smaller than the tool, the traced curve lies on the analytic bisector and removes the leftover a larger tool left. |
| **Rest finishing** | `StockView::rest_regions` gives regions where stock exceeds the tolerance. The chosen pattern (parallel, waterline or scallop) is restricted to those regions with an overlap. | After a deliberately oversized previous tool, leftover is within tolerance in the rest regions and no pass runs in already-finished areas (air-cut gate). |

### 6.3 Four axis

| Toolpath | Approach | Oracle additions |
|---|---|---|
| **Indexed 3+1** | Not a strategy. Any strategy above with `Fixed(u)` where `u` is on the machine's great circle. The framework inserts `Reposition` between orientations. Stock is shared through the stock view. | The study's four-flat block: features on each face at analytic positions, returning to A0 preserves earlier cuts, a 45 degree orientation works, a jaw placed in the sweep makes lowering fail at the reposition. Metamorphic: the same operation at A=37 degrees and as plain 3-axis on a pre-rotated part give the same part-frame removal. |
| **Wrapped trace, pocket, contour** | The prismatic strategies on a `CylinderChart`. The chart's metric corrects stepover with depth (arc length scales with radius). Tool axis is radial (`NormalToAxis` on a cylinder). Chord error on the cylinder is handled when the chart lifts the pattern, by sampling to tolerance. Periodic regions cross the seam by construction because A is unwrapped. | The study's helical mark: one turn starting at 350 degrees, analytic length 63.339 mm, signed 360 degrees of travel, correct handedness. A wrapped pocket's floor radius and wall positions within the bound the chart metric predicts. Mutations (dropped turn, reversed seam) fail. |
| **Rotary finishing** | Patterns on the cylinder chart (rings at axial steps, a helix with pitch from the cusp request, or axial lines at angular steps). At each guide point the axis policy is `NormalToAxis` or `LeadLean` projected onto the great circle, and the contact engine drops the cutter along that axis. | The study's lobe coupon: radius function `r(θ) = 2 cos θ + sqrt(81 − 4 sin² θ)`, verified surface within tolerance at all angles including flanks. The raw-radial mutation (no cutter offset) must gouge. |

### 6.4 Five axis

| Toolpath | Approach | Oracle additions |
|---|---|---|
| **Multi-axis contour** | A curve on the part, tool along the surface normal with lead and lean, tip on the curve at a depth. The smallest possible exercise of policies, smoothing, lowering and repositioning. | Engraved groove depth constant on a sphere coupon. Rotary rates within limits after smoothing. |
| **Tilted multi-axis finishing** | Any 6.2 pattern, with a T1 axis policy, collision avoidance by tilt (search the accessibility samples for the nearest clear direction to the policy's request, then smooth), contact re-solved after smoothing. | On a deep-cavity coupon where a vertical tool's holder would collide, the path completes with zero collisions and zero gouge and the tilt stays inside the machine cone. With policy `Fixed`, output is identical to the fixed-axis strategy. Axis angular rate bounded. |
| **Swarf** | Input: a ruled face (from the analytic hint) or an upper and lower guide curve. Rulings are sampled by arc length with synchronisation between the curves. Initial position: tool axis along the ruling, offset by the tool radius along the mid normal. Refinement: adjust each position within a small tilt range to minimise the maximum signed deviation of the cutter from the surface, evaluated with the gouge query along the flute (a local version of the envelope methods). Multiple depths and a fanning-rate limit. Tapered cutters supported through the generic profile. | On a cylinder, cone and plane (developable): deviation zero within tolerance. On a twisted ruled coupon with analytic rulings: maximum overcut and undercut reported and inside the bound from the two-point literature for that twist. Flute length and reach refusals work. |
| **Multi-axis deburr** | Sharp convex edges from the B-rep (dihedral angle threshold), chained. Tool (ball or lollipop) contacts the edge with its axis in the bisector plane, tilted to clear, with a constant chamfer width. Collision avoidance as above. | On a cube and on an edge between a cylinder and a plane: chamfer width within tolerance along the whole chain, zero gouge of adjacent faces, edges inaccessible to the tool are reported and skipped. |

---

## 7. Verification: making toolpath work checkable

### 7.1 The idea

A toolpath is correct when the machine motion it produces, cutting the real stock with the real tool, leaves the part within tolerance, never cuts the part, never hits anything, and stays within what the machine can do. The simulator measures exactly that from the posted G-code. So each strategy's definition of done is a set of numeric gates on simulator output, plus analytic answers where they exist, plus proof that the gates can fail.

### 7.2 Layers

| Layer | What it checks | Where it runs |
|---|---|---|
| **L0 Unit and property tests** | Geometry primitives, contact against closed-form cases, IK inverting FK over random poses, offsets against area formulas. | Each crate. |
| **L1 Structural validation** | `Toolpath::validate`, lowering succeeded, joint limits, feed present, cycles legal. | Every plan call, in tests and in production. |
| **L2 Analytic oracles** | Quantities with closed forms: helix length, lobe radius, cone waterline radii, sphere cusp height, removed volume of simple pockets. | `chipwise-camcheck` coupons. |
| **L3 Simulator on the part-frame toolpath** | Sweep the canonical toolpath directly. Fast, no post. Leftover, gouge, collision, engagement. | Strategy crate tests. |
| **L4 Simulator on posted G-code** | Post, decode with the independent interpreter (TCP semantics: tip linear in the workpiece frame, rotaries linear), sweep. Same metrics, plus travel, rotary rates, winding and limit checks. | Integration tests. This is the authority. |
| **L5 Cross-checks** | L3 and L4 agree (post and lowering fidelity). Use analytic coupons and posted readback. D10 supersedes the legacy differential checks. | Integration tests. |
| **L6 Mutation tests** | Deliberately broken toolpaths must be rejected: cutter radius ignored, sign of A flipped, pivot shifted, one turn dropped, allowance negated, holder shortened, feed missing. | `chipwise-camcheck`. |
| **L7 Metamorphic tests** | Rigidly move part and setup together and the result is unchanged. An indexed operation equals the 3-axis operation on the rotated part. Halving the tolerance does not increase the error. A 5-axis machine with a `Fixed` policy equals the 3-axis result. Thread count does not change bytes. | `chipwise-camcheck`. |
| **L8 Controller and machine** | A real controller's interpreter accepts the file. Air cut and a measured coupon on whatever machine is available. | Manual, outside CI, not a gate for any milestone. |

L6 matters most. A gate that has never failed proves nothing. Each coupon ships with at least two mutations that its gates must catch, and the test asserts the failure and that it is reported at the right operation and line.

### 7.3 Metrics the harness exposes

From the simulator report, restricted to an operation's target region where relevant:

- `gouge_max_mm`, `gouge_volume_mm3`
- `leftover_max_mm`, `leftover_p95_mm`, `leftover_volume_mm3`, against the operation's allowance
- `collisions` (holder, shank, rapid through stock), each with time, line, operation
- `engagement_max_deg`, `engagement_p95_deg`, `axial_engagement_max_mm` for cutting moves after entry
- `air_cut_fraction` (cutting-feed time with no material removed)
- `cusp_height_mm` on a named face (maximum leftover normal to the face, sampled between passes)
- `removed_volume_mm3`
- `cycle_time_s`, `rotary_rate_max`, `joint_limit_margin`
- `tolerance_used` from the toolpath

Thresholds are written as `value <= tolerance + k * spacing` so that a coarse simulation cannot produce a false pass or a false fail, and each test picks the spacing it needs.

### 7.4 Coupons

Small parts with known answers, generated in code (no CAD files needed), each with stock, tool and expected values:

| Coupon | Exercises |
|---|---|
| Box with rectangular and round pockets, islands, an open pocket | facing, contour, pocket, adaptive, volume and wall positions |
| Plate with a hole pattern: through, blind, threaded, counterbored | cycles |
| Sphere cap on a plate | parallel and scallop cusp, 5-axis contour, tilt |
| Cone and a 45 degree ramp | waterline radii, scallop on slope, flats |
| Filleted inside corner with radius below the tool radius | pencil, rest finishing |
| Four-flat block on the rotary, with cross-holes and a vise model | indexed, reposition sweeps |
| Cylinder with a helical groove and a wrapped pocket | wrapped operations, winding |
| Eccentric lobe between journals | rotary finishing |
| Developable walls (cylinder, cone, plane) and a twisted ruled wall | swarf |
| Deep cavity with a tall boss beside it | collision avoidance by tilt |
| Cube and a cylinder-plane intersection | deburr |
| The three existing samples: bracket, manifold, mold | Strategy and posted-program regression |

### 7.4A Real parts

Coupons prove a single property with a known answer. They do not show whether a strategy copes with a real part: many faces, mixed features, awkward tessellation, tool reach, ordering and linking across regions. So the test workflow also carries a corpus of actual parts as STEP files, each run end to end (import, plan, post, simulate) on every landing in the full tier and shown in the Lab.

Today's corpus is three parts (bracket, manifold, mold), all prismatic or 3-axis. It grows with the strategies:

| Part | Added with | Exercises |
|---|---|---|
| Bracket, manifold, mold (exist) | now | profiling, adaptive 3D, pockets, holes, 3D finishing |
| Housing with features on five faces and angled ports | first strategies, indexed | profiling and adaptive at many fixed orientations, shared stock, repositioning on 4 and 5-axis profiles |
| Shaft with flats, keyway, cross-holes and a wrapped slot | indexed, wrapped | rotary setups, wrapped contour and pocket, winding |
| Camshaft section with two lobes and journals | rotary roughing and finishing | radial-level adaptive, rotary finishing, shoulders |
| Deep-cavity mold core with steep walls and small fillets | 3D finishing, tilted finishing | waterline, scallop, pencil, rest, collision avoidance by tilt, short-tool reach |
| Freeform consumer-style shell (compound curvature, no flats) | scallop, tilted finishing | pattern quality on real surface tessellation, axis smoothing |
| Tapered-wall pocket part and a simple impeller-like part with ruled blades | swarf | ruled faces from real CAD, twisted rulings, flute reach, fanning |
| Part with many sharp edges, including edges between curved faces | deburr | edge detection, chaining, accessibility |

Rules for the corpus:

- Parts are generated by script (extending `cam/samples/make_samples.py`, build123d) so they are reproducible and free of licensing questions. Gardner can also drop his own STEP files into `cam/samples/` and they join the corpus automatically.
- Each part has a job file with its setups, tools and operations, and a set of expected gates: zero gouge, zero collisions, leftover within tolerance on named faces, and per-strategy metrics in the baseline (section 8A.3).
- Real parts have no closed-form answer, so their check is the simulator comparing final stock with the CAD model, plus the tracked metrics and the visual comparison. Coupons stay as the exact-answer layer underneath.
- Persona acceptance (section 8A.5) runs on these parts, not on coupons.

Building the corpus and its jobs is package WP-09 (owns `cam/samples/`, size M, grows with each wave).

### 7.5 Machines used in tests

- `xyz`: plain 3-axis.
- `xyza-table`: one rotary about X carrying the part, continuous.
- `xyzac-table-table`: a trunnion, generous limits. Also `xyzbc-head-table` and `xyzbc-head-head`, so every strategy is checked on all three families.
- `xyzac-tight`: the trunnion with a tilt limit of 30 degrees, a limited C and slow rotaries, to exercise projection, limits, rewinds and rate caps.

All are generic profiles with TCP. None models a particular product.

### 7.6 What this plan needs from the simulator thread

Most of it is already in that thread's brief. The additions:

1. A library entry point that sweeps a list of part-frame poses and moves (not only G-code) into a stock, for L3 and for `StockView::commit`.
2. Read access to the stock for the `StockView` queries: point occupancy, ray intervals along an arbitrary direction (or the three grids plus enough to resample), plane and cylinder sections.
3. Per-operation and per-face-set restriction of leftover and gouge metrics.
4. Engagement sampling during a sweep: for each cutting move, the angular and axial extent of contact.
5. A table-table AC kinematics implementation (it was optional in that brief). If it does not land there, WP-04 builds it.
6. Stable, documented spacing-to-error behaviour so thresholds can be expressed in spacings.

**Status, 2026-11-30.** The simulator is on main (d165f52). Items 1, 2, 3, 5 and 6 landed: the G-code-free sweep of part-frame poses and moves, stock queries (occupancy, plane and cylinder sections, height field along any axis), per-operation and per-face metrics, spacing-to-error documentation in `crates/chipwise-sim/README.md`, and table-table AC and BC kinematics. The machine profile is generic with TCP (G43.4 and G43.5). Item 4, engagement sampling, did not land and is now part of WP-13. Wave 0 is unblocked.

### 7.7 Performance gates

Recorded per strategy on the three samples and the coupons, and failing the build on a 2x regression: plan time, peak memory, toolpath point count, posted file size. Initial targets: 2.5D operations under 1 s, adaptive 3D on the mold under 30 s, each finishing strategy on the mold under 20 s, on the simulator thread's reference machine class.

---

## 8. Work packages

Each package is one Codex session's worth of work or a short chain of them, with its own directory, a stated interface, and oracle tests as acceptance. Sizes: S is up to one week, M is one to three, L is three to five.

**Rules for every package**

- Start from `origin/main`, work on a branch, own only the listed paths.
- Public types named in section 5 are frozen after wave 0. A change to them is a separate reviewed change, not part of a strategy package.
- Acceptance is the package's tests plus `scripts/check.sh`. The dispatching thread reviews the diff against the brief and reruns the tests before main.
- No strategy package adds stock, contact, linking or post code. If it needs something, it stops and reports the gap.

### Wave 0: contracts (serial, then everything fans out)

| ID | Package | Owns | Depends on | Size | Acceptance |
|---|---|---|---|---|---|
| WP-00 | Workspace scaffold, conventions doc, empty crates with the dependency rules enforced, tolerance type | new crate directories | none | S | Crates build. A test fails if a strategy crate depends on another strategy crate. |
| WP-01 | `chipwise-geom` | `crates/chipwise-geom` | WP-00 | L | Property tests for transforms, offsets, booleans, mesh queries against analytic shapes. BVH query timing on the mold mesh. |
| WP-02 | `chipwise-toolpath` | `crates/chipwise-toolpath` | WP-00 | M | Round-trip serialization. Validator rejects each malformed fixture. The legacy event importer was retired with D10. |
| WP-03 | `chipwise-cutter` | `crates/chipwise-cutter` | WP-00 | M | Profile queries against closed forms for every named shape. Mapping from chipwise-tools definitions. |
| WP-04 | Kinematics extension: configurable machine profile (any chain with up to two rotaries), admissible sets and projection, solution and winding selection, singularity flags, orientation-deviation subdivision, rotary rate caps, reposition expansion, the test profiles of section 7.5 | `crates/chipwise-kinematics` (shared with the simulator thread: coordinate first) | simulator S1 on main, WP-02 | L | FK and IK round-trip on random poses for each profile. Orientation deviation bound holds on dense resampling. A forced 400 degree span winds on a continuous axis, and a limited axis rewinds with a retract. The same toolpath lowers on all three 5-axis families. |
| WP-05 | `chipwise-camcheck` harness: coupon generators, metric extraction, threshold helpers, mutation runner | `crates/chipwise-camcheck` | simulator S1 on main, WP-02 | M | Hand-written toolpaths for three coupons pass. Their mutations fail with the right location. |

### Wave 1: engines (parallel)

| ID | Package | Owns | Depends on | Size | Acceptance |
|---|---|---|---|---|---|
| WP-10 | Contact: axial and directional locate for flat, ball, bull, cone, tapered ball, generic profile. Batch API. Adaptive sampling. | `crates/chipwise-contact/src/locate*` | WP-01, WP-03 | L | Closed-form cases for every cutter against vertex, edge and facet. Random orientations agree with a brute-force reference. Agreement with frozen Z-up drop-cutter reference data on the mold. |
| WP-11 | Contact: push-cutter and level loops | `crates/chipwise-contact/src/level*` | WP-10 | M | Cone and sphere loops match analytic radii. Loops are closed and nested correctly on the mold. |
| WP-12 | Contact: gouge, clearance and swept clearance queries, accessibility sampling | `crates/chipwise-contact/src/clearance*` | WP-01, WP-03 | M | Known near-miss and known-hit fixtures. Swept bound is conservative against dense sampling. |
| WP-13 | `chipwise-stockview` over the tri-dexel stock, plus the trivial implementation | `crates/chipwise-stockview` | simulator S1 on main, WP-01 | M | Sections and height fields of a partly machined coupon match analytic shapes within spacing. `commit` then `rest_regions` finds what a known toolpath left. |
| WP-14 | Framework: charts, pattern and policy traits, the standard pipeline, T1 axis policies, admissible projection, axis smoothing | `crates/chipwise-camcore/src/{chart,pattern,axis,pipeline}*` | WP-02, WP-10, WP-12 | L | A toy strategy (lines on a plane, ball cutter) passes standard gates at three orientations. Policy precedence tests. Smoothing respects rate limits and never increases gouge. |
| WP-15 | Framework: linker, leads, entries, ordering, clearance geometry | `crates/chipwise-camcore/src/link*` | WP-12, WP-13, WP-14 | L | Every emitted link passes the clearance query. Stay-down is chosen only through cleared stock. Lead fallbacks are exercised. |
| WP-16 | TCP post and readback: rotary words, TCP on and off, angle and vector output, cycles with stationary rotaries, arcs | `crates/chipwise-post`, coordination with `chipwise-gcode` | WP-04 | M | Readback comparison passes on the coupons and fails on the mutations. The posted tip path equals the canonical toolpath to rounding. Canonical facing on the XYZ profile matches a TCP output snapshot. |
| WP-17 | Feeds bridge: per-kind feeds from chipwise-feeds, rotary caps, hooks for engagement | `crates/chipwise-camcore/src/feeds*` | WP-13 | S | Feeds agree with app cutting-data resolution for the same operation, tool, material, and engagement inputs. |

### Spikes (parallel with wave 1, one week each, each ends with a written recommendation)

| ID | Question | Method | Decides |
|---|---|---|---|
| S1 | Which distance solver for scallop on CAD tessellations? | Heat method with remeshing versus fast marching on a narrow-band grid, on sphere, ramp and mold. Measure cusp uniformity, time, failure cases. | WP-27 design. |
| S2 | Which adaptive kernel? | Port camlib's front propagation onto charts versus incremental stepping on a cleared-area raster. Measure engagement error, path smoothness, time, on the pocket coupon and the mold. | WP-22 design. |
| S3 | Does projected-normal rotary finishing meet tolerance on the lobe at useful cost? | Hand-built pattern through WP-10 and WP-04, simulated. | WP-32 scope, and whether rotary roughing joins T1. |
| S4 | How much does local refinement buy for swarf on twisted rulings? | Two-point start versus refined, on the twisted coupon. | WP-42 design. |

### Generality gate (before any wave 2 package starts)

The risk with building 2.5D first is that the interfaces get shaped by the easy case and later strategies need new machinery. So breadth does not start until one thin strategy has run end to end at every axis count, through the same framework code, post and simulator:

| Slice | What it forces the framework to get right |
|---|---|
| Lines on a plane with a ball cutter, at Z-up and at a tilted fixed axis | chart, contact at arbitrary orientation, linking |
| The same lines at two A angles on the `xyza-table` profile | shared stock, `Reposition`, lowering, rotary words |
| A trace on the cylinder chart crossing the seam | chart metric, winding, TCP output |
| Rings on the lobe coupon with the projected-normal axis policy (spike S3) | axis policy on the great circle, contact with a moving axis |
| Multi-axis contour on the sphere coupon, on all three 5-axis profiles (WP-40, pulled forward) | free axis policy, smoothing, two-solution IK, pole handling, machine independence |
| One ruled-wall pass with the tool along the rulings (start of spike S4) | a pose source that bypasses pattern and contact |

All six must pass the standard gates with no slice-specific code outside its own pattern or policy. Any interface change they force is made here, while only the toy strategies depend on it. Ported camlib 2D code enters only as patterns in chart space, so it cannot shape the stages below it. This gate is owned by WP-14 and WP-15 and adds roughly two to three weeks before wave 2.

### First strategies (decided 2026-11-30)

Gardner chose 2D profiling and 3D adaptive clearing as the first strategies on the new engine. Between them they exercise nearly every shared stage for fixed-axis work, which makes them a good second test of the framework after the generality gate:

| Strategy | Packages on its path | What it proves |
|---|---|---|
| 2D profiling (WP-21) | WP-00 to WP-03, WP-12, WP-14, WP-15, WP-16 | charts, arc-preserving offsets, leads, tabs, compensation, arcs surviving lowering and post |
| Adaptive 3D clearing (WP-25) | the above plus WP-10, WP-11, WP-13, spike S2 and the adaptive kernel half of WP-22 | stock view, level loops for any cutter, engagement control, stay-down links, entries, rest roughing |

Both are built in their generalized form from the start, not as 3-axis strategies to be extended later:

- **Profiling** is "follow a boundary on a chart with a tool-axis policy". The same strategy code must produce a planar contour at any fixed orientation, a wrapped contour on the cylinder chart, and a contour with the tool tilted by an axis policy on the 5-axis test profiles.
- **Adaptive clearing** is "constant-engagement clearing of a stock section on a chart, repeated over a family of levels". The same code must run on planar levels along any fixed axis and on radial levels of the cylinder chart (which brings rotary roughing into the first target). Levels offset from a floor surface with a tilted tool stay T2, but the level family is a trait so that case is an addition, not a rewrite.

Their acceptance therefore includes one rotary coupon each on the `xyza-table` profile, and for profiling one 5-axis coupon, in addition to the fixed-axis gates.

Suggested sequencing: profiling first because its path is shorter and it shakes out linking and post, with S2 and the adaptive kernel running in parallel so adaptive 3D follows directly. Both must pass their section 6 gates at Z-up and at one tilted fixed axis, so the first indexed work needs only WP-30 on top. Pocketing, facing, holes and chamfer (the rest of prismatic parity) move behind these two.

### Wave 2: fixed-axis strategies (parallel)

| ID | Package | Owns | Depends on | Size |
|---|---|---|---|---|
| WP-20 | Facing, trace | `chipwise-ops-prismatic/src/{facing,trace}*` | WP-14, WP-15 | S |
| WP-21 | 2D contour with tabs, compensation, multiple depths | `.../contour*` | WP-14, WP-15 | M |
| WP-22 | Pocket and adaptive 2D | `.../{pocket,adaptive}*` | S2, WP-13 to WP-15 | L |
| WP-23 | Hole cycles | `.../holes*` | WP-14 to WP-16 | M |
| WP-24 | Chamfer and 2D deburr | `.../chamfer*` | WP-12, WP-14, WP-15 | S |
| WP-25 | Adaptive 3D roughing and rest roughing | `chipwise-ops-surface/src/rough*` | WP-11, WP-13, WP-22 | L |
| WP-26 | Parallel, and waterline with flats | `.../{parallel,waterline}*` | WP-10, WP-11, WP-14, WP-15 | L |
| WP-27 | Scallop | `.../scallop*` | S1, WP-10, WP-14, WP-15 | L |
| WP-28 | Pencil and rest finishing | `.../{pencil,rest}*` | WP-10, WP-13, WP-26 | M |
| WP-29 | Measured cusp auto-tune for ball finishing (added 2026-12-03, from the toolpath research survey) | `chipwise-ops-surface/src/ridge*`, scallop dispatch in `chipwise-cam` | WP-27 | S |

WP-29 measures the crests a planned ball finish actually leaves (swept ball capsules against the part mesh, transects across neighbouring passes, bisection to where two envelopes meet) and nudges the spacing parameter until the 99th-percentile crest is 90–100% of the scallop limit, in at most three plans. Vavruska et al. (IJAMT 139, 2025) report about 20% less machining time from this step on 3+2 point milling. It ships first on constant-cusp scallop. Parallel finishing joins when it has an authored cusp limit, using the same tuner with stepover as the parameter (ridge proportional to stepover squared). Bull-nose cutters need a torus envelope in the probe before they join.

Acceptance for each is its row in section 6 plus the standard gates, on its coupons and on the three samples, at Z-up and at one tilted orientation.

### Wave 3: four axis (parallel, can start once WP-20 and WP-23 exist)

| ID | Package | Owns | Depends on | Size |
|---|---|---|---|---|
| WP-30 | Indexed orchestration: orientations in a setup, shared stock, reposition policy, vise-on-rotary fixture model | `chipwise-ops-rotary/src/indexed*` | WP-04, WP-13, WP-15, any wave 2 strategy | M |
| WP-31 | Wrapped trace, pocket and contour on the cylinder chart | `.../wrapped*` | WP-14, WP-20 to WP-22 | M |
| WP-32 | Rotary finishing: rings, helix, axial | `.../finish*` | S3, WP-10, WP-14, WP-15 | L |

### Wave 4: five axis (parallel)

| ID | Package | Owns | Depends on | Size |
|---|---|---|---|---|
| WP-40 | Multi-axis contour | `chipwise-ops-multiaxis/src/contour*` | WP-04, WP-14, WP-15 | S |
| WP-41 | Tilted multi-axis finishing with collision avoidance by tilt | `.../finish*` | WP-12, WP-26 to WP-28, WP-40 | L |
| WP-42 | Swarf | `.../swarf*` | S4, WP-12, WP-14, WP-15 | L |
| WP-43 | Multi-axis deburr | `.../deburr*` | WP-12, WP-41 | M |
| WP-44 | Smooth rotary motion: minimum-jerk rotary fits inside the collision-free joint corridor (added 2026-12-03) | `chipwise-camcore/src/axis*`, coordination with `chipwise-kinematics` | WP-04, WP-12, WP-14, WP-41 | M |
| WP-45 | Automatic 3+2 direction finding for whole operations, roughing included (added 2026-12-03) | `chipwise-ops-rotary/src/auto_index*`, `chipwise-ops-multiaxis/src/three_plus_two*` | WP-30, WP-25, WP-12 | M |

**WP-44, smooth rotary motion.** Today axis smoothing keeps rate limits and never increases gouge, but it smooths tool directions, not the rotary joints that actually move. Near singular poses a smooth direction field can still whip a rotary axis. This package works in joint space after inverse kinematics: for each simultaneous span, compute per sample the admissible interval of each rotary joint from the tilt tolerance and the swept clearance query (the collision-free corridor), then fit each rotary axis as a quintic B-spline that minimises integrated jerk subject to staying inside the corridor and within the orientation-deviation bound. This is a small sparse quadratic program per span. Where the corridor pinches to nothing the span is split at the pinch and the existing winding and retract logic handles it. Sources: Ding, Indri and Rizzo, minimised-jerk trajectory optimisation (Machines 13, 2025), rotary axes as quintic B-splines in a QP inside a joint-space collision-free domain; and SO(3)-based orientation smoothing for rotary-axis motion (J. Manuf. Proc. 166, 2026), which smooths in the rotation group and explains continuity loss near singular poses. Acceptance: on the sphere and blade coupons on all three 5-axis profiles, peak rotary jerk and achievable cycle time both drop against the current smoothing, with no new gouge or clearance failure and the deviation bound held on dense resampling. The QP must fit the strategy plan budgets: it runs per span, warm-started, and falls back to the current smoothing if it does not converge.

**WP-45, automatic 3+2 directions.** `auto_index` already suggests area-weighted fixed orientations for finishing faces in one mounting. This package turns that into automatic direction finding for whole operations, as Fusion's 3+2 Clearing (July 2026) now does for roughing: given the remaining stock after the previous setup, choose a small ordered set of tool directions (manual, automatic or both) that maximise reachable removal per orientation change, respecting machine limits and fixtures, then run each fixed-axis strategy (adaptive roughing, rest, finishing) once per direction on shared in-process stock. Candidate directions come from clustering face normals of the unreached surface (Li et al., AppliedMath 6, 2026 use k-means on normals with a 40° shallow/steep split) and are scored with the accessibility map. For point finishing, a later step can add the grid search over cutting direction, lead and tilt from Vavruska et al. (2025), with the WP-29 tune as its inner loop. Acceptance: on the mold and one 5-axis coupon the automatic set reaches at least the coverage of a hand-picked set with no more orientations, every direction is verified from the posted program, and the suggestion runs inside the auto-index plan budget.

### Wave 5: integration

| ID | Package | Owns | Depends on | Size |
|---|---|---|---|---|
| WP-50 | Superseded by D10 for engine switch and strategy integration. Future strategy packages add registration and their job schema needs. | `crates/chipwise-cam`, `crates/chipwise-cam-server` | — | — |
| WP-51 | Superseded by the 2026-11-30 engine removal. | `crates/chipwise-cam/tests`, `cam/` | — | — |
| WP-52 | Workbench: orientations, wrapped and rotary operations, axis policy controls | `cam/web-next` | wave 3 | L |
| WP-53 | Persona acceptance on rotary samples, per the study's section 9 | `cam/samples`, `cam/acceptance` | WP-52 | M |
| WP-54 | Performance pass and gates | all | waves 2 to 4 | M |

### Dependency picture

```text
WP-00 ─┬─ WP-01 ─┬─ WP-10 ─ WP-11 ─────────────┐
       │         └─ WP-12 ───────┐             │
       ├─ WP-03 ─────────────────┤             │
       ├─ WP-02 ─┬─ WP-04 ─ WP-16│             │
       │         └─ WP-05        ├─ WP-14 ─ WP-15 ─┬─ wave 2 ─┬─ wave 3 ─┐
simulator S1 ────┴─ WP-13 ───────┘                 │          └─ wave 4 ─┼─ wave 5
                                  S1 S2 S3 S4 ─────┘                     │
```

### Milestones

| Milestone | Contents | What Gardner can do at that point |
|---|---|---|
| M1 Foundations | Waves 0 and 1, spikes | Nothing new in the app. The oracle harness runs and catches mutations. |
| M2 First strategies | WP-21, WP-25 with the adaptive kernel and strategy registration | Profile and adaptively rough the samples on the new engine, verified in the simulator, at any fixed orientation. |
| M2b Prismatic parity | WP-20, WP-22 pocket, WP-23, WP-24 | Plan the bracket's remaining 2.5D operations on the new engine, with identical verified results. |
| M3 Indexed | WP-30, WP-16, part of WP-52 | Plan the four-flat block on a 4-axis profile and a 3+2 part on a 5-axis profile: any fixed-axis operation at any orientation in one setup, verified from the posted program. |
| M4 3D parity | WP-25 to WP-28 | All three samples run end to end. |
| M5 Continuous rotary | WP-31, WP-32, WP-53 | Wrapped engraving and pockets, rotary roughing and finishing of a lobe, on any profile with a rotary. |
| M6 Five axis | Wave 4 | Swarf, tilted finishing and deburr verified in the simulator on all three machine families. |

M3 can be reached before M4. Waves 2 and 3 can be reordered without changing any package.

---

## 8A. Acceptance testing, continuous integration and the workbench

Section 7 says how a toolpath is proven correct. This section says how work reaches main in small steps, how Gardner sees and tries each step in the workbench, and what "accepted" means at each level.

### 8A.1 Principles

1. **Main is always usable.** Every landing keeps `scripts/check.sh` green. Job authoring stays available while the registry has no strategies.
2. **Land small and often.** A package lands in increments of a few days, not as one branch at the end. No branch lives longer than about a week.
3. **Everything new is visible on the day it lands.** A landing is not done until it can be opened in the workbench on the try-out server.
4. **One strategy registry.** Strategies use the acceptance gates below before a milestone is complete.
5. **Numbers are tracked, not remembered.** Gate metrics are written to files in the repo so a regression shows up as a diff.

### 8A.2 Four levels of acceptance

| Level | Question | Who or what decides | When |
|---|---|---|---|
| **A1 Package gates** | Does the toolpath meet its section 6 gates on coupons and samples, and do its mutations fail? | `chipwise-camcheck`, automatically | Every landing |
| **A2 Main integration** | Does the whole repo still pass, and did any tracked metric regress? | `scripts/check.sh` plus the metrics baseline, run by the reviewing thread on the frozen candidate | Every landing |
| **A3 Product acceptance** | Can someone who did not write it use it in the workbench to get a correct program? | Fresh persona agents on the samples and shop challenges, checked by `cam/acceptance/check_ngc.py` and the simulator | Every milestone |
| **A4 Gardner's look, then the machine** | Does it look right and behave sensibly? Does it cut? | Gardner in the workbench. A real machine cut is optional and not a gate. | Every strategy for the look. Every milestone for the machine. |

A1 and A2 gate main. A3 and A4 gate milestone completion. A failed A3 or A4 opens a fix package.

### 8A.3 Landing on main continuously

- **Trunk-based with a single planner.** WP-06 originally introduced the registry and an engine switch. D10 superseded the switch and retained the registry and preview routes.
- **Increments.** Land the plane-chart pattern with L3 gates, then post it with L4 gates and register it for real jobs. Follow with tilted fixed-axis and rotary coupons.
- **Review and merge.** Unchanged from the standing rule: Codex pushes a branch, the dispatching thread reviews the diff against the brief, reruns the package tests and the full suite on the frozen candidate, then rebases onto `origin/main` and pushes. Never force-push.
- **Fast and full tiers.** `chipwise-camcheck` has a fast tier (coarse spacing, coupons only, target under five minutes) that workers run constantly and that is part of `scripts/check.sh`, and a full tier (fine spacing, all samples, all machines) that the reviewer runs once per candidate.
- **Metrics baseline.** The full tier writes `cam/acceptance/metrics/<strategy>/<case>.json` (the section 7.3 metrics, plan time, point count). The files are committed. The reviewer's diff shows every number that moved, and a change beyond a stated band without an explanation in the commit message is a failed review.
- **Interface changes.** A change to a frozen section 5 type lands alone, with every dependent crate updated in the same commit, so main never holds a half-migrated interface.
- **Conflicts with other threads.** Coordinate shared workbench and server paths with the UI and simulator threads.

### 8A.4 Seeing and trying it in the workbench

Two surfaces, both served by the existing local server and reachable from the try-out server on the Mac (http://127.0.0.1:8792):

**1. The Lab.** A page in the workbench that lists every coupon and sample case the oracle harness knows. For each case it shows:

- the part, stock and fixtures, with the toolpath drawn (cutting, linking and rapid moves distinguishable, tool axis shown as short ticks on multi-axis spans),
- the simulator playback from the thread building the simulator, in machine view and part view,
- the gate table: each metric, its threshold, pass or fail, and the change since the last landing,
- the mutations for that case and proof that each one failed.

The Lab is how the generality gate's toy slices, the spikes and half-finished strategies become visible before they are real operations. It needs no job setup: open the page, pick a case, watch it.

**2. Real jobs.** Each authored operation uses the registered strategy for its kind. The setup's ordered canonical toolpaths feed display, replay and posting. Unsupported kinds report that no strategy is available yet. New orientations, wrapped and rotary operations, and axis policies appear in ordinary jobs as their packages land.

**Keeping the try-out server current.** Part of every landing's definition of done: the dispatching thread rebuilds and restarts the try-out server from main on the Mac, confirms the new case loads, and posts a short note to Gardner with what landed, the Lab link for it, two or three screenshots, and what to click to try it in a real job. If the Mac is unreachable, the note says so and carries the screenshots from a cloud build.

### 8A.5 Product acceptance

The project's existing success criterion carries over: fresh persona agents, given only the workbench, get through the sample parts and a random shop challenge with only minor struggles.

- **Per milestone.** M2: profile and adaptively rough the three samples, each with one random challenge, and pass `check_ngc.py` and simulator gates on the downloaded program. M3 and M5: the rotary samples from the 4th-axis study (four-flat block, helical mark, lobe), which requires extending `check_ngc.py` for rotary words, TCP and winding, or replacing its geometry checks with the simulator CLI. M4: all three samples end to end. M6: the swarf, tilted finishing and deburr coupons as jobs on the 5-axis test profiles.
- **Trial rules.** Unchanged from earlier rounds: fresh agents, the real server, the real downloaded file, logs and a short report per trial kept in the project files, struggles classified as minor or blocking, and blocking ones turned into fix packages before the milestone closes.
- **Visual regression.** Playwright captures the Lab view of each case at start, middle and end of playback. Images are compared against the last accepted set with a tolerance, so a toolpath that still passes its numbers but looks different is flagged for a human look.
- **Machine acceptance.** Not a gate, since the plan no longer targets a particular machine. When a TCP machine is available, the natural first cuts are the four-flat block, the helical mark and the lobe, and results would be recorded next to the metrics baseline as a dated note.

### 8A.6 Definition of done for a landing

1. Package tests and the fast oracle tier pass. Mutations fail as expected.
2. Reviewer has read the diff against the brief and run the full suite and the full oracle tier on the frozen candidate.
3. Metrics baseline updated and every moved number explained.
4. On main, rebased, not force-pushed.
5. Visible in the Lab, and selectable in a real job if it is a real operation.
6. Try-out server rebuilt from main and the note with link and screenshots sent to Gardner.

### 8A.7 Packages this adds or changes

| ID | Package | Owns | Depends on | Size |
|---|---|---|---|---|
| WP-06 | Registry and preview plumbing. D10 superseded the original engine switch and comparison. `NextRegistry` plans ordinary operations and supplies the capabilities and one-operation preview routes. | `crates/chipwise-cam`, `crates/chipwise-cam-server/src/next*` | WP-02, simulator on main | M |
| WP-07 | The Lab: case list, toolpath and tool-axis drawing, embedded playback, gate table, mutation proof, Playwright capture and image comparison | `cam/web-next/lab/`, `cam/web-next/tests/lab*` | WP-05, WP-06 | M |
| WP-08 | Metrics baseline and acceptance runner: fast and full tiers, baseline files and diff report, fast tier wired into `scripts/check.sh`, script that rebuilds and restarts the try-out server and collects screenshots | `cam/acceptance/metrics/`, `scripts/` | WP-05 | S |
| WP-50 (changed) | Superseded by D10. The relevant strategy packages own new orientation, rotary setup, and axis-policy schema. | as before | wave 2 onward | — |
| WP-53 (changed) | Persona acceptance runs at every milestone, not only for rotary. Includes the `check_ngc.py` extension or its replacement by the simulator CLI. | as before | each milestone | M per milestone |

WP-06 to WP-08 join wave 0 and wave 1 so that the generality gate's six slices are the first things shown in the Lab.

---

## 9. Risks, open questions and decisions for Gardner

### 9.1 Risks

| Risk | Likelihood | Consequence | Mitigation |
|---|---|---|---|
| Tri-dexel spacing too coarse to judge finishing tolerance | medium | Gates pass or fail on discretisation, not on the toolpath. | Thresholds in units of spacing. Analytic coupons for tight claims. Local fine-resolution sweeps on a region. |
| Stock-view queries too slow for adaptive roughing | medium | Roughing slower than camlib. | Height-field view cached per orientation. S2 measures it. |
| Contact engine performance at arbitrary orientation | medium | Finishing strategies miss time targets. | BVH in the part frame with oriented queries, batch and rayon, benchmarks in WP-10's acceptance. |
| Scallop distance field fails on CAD slivers | high without S1 | Uneven or broken passes. | S1 before WP-27. Fallback: constant stepover in the chart with slope correction. |
| Swarf error on twisted surfaces larger than users expect | medium | Visible over or undercut. | Report the predicted deviation before posting. S4 sets expectations. |
| Tool-axis smoothing reintroduces collisions or gouges | medium | Unsafe paths. | Contact and clearance are re-solved after smoothing, always. L3 gate on every test. |
| Interface churn after wave 0 | medium | Parallel sessions conflict. | Freeze rule, toy strategy in WP-14 exercising every interface before wave 2 starts. |
| Two threads editing `chipwise-kinematics` | high | Merge conflicts. | WP-04 starts only after the simulator thread's S1 is on main, and adds new modules. |
| No real machine in the loop | certain for now | Controller-specific behaviour (TCP smoothing, look-ahead, dialect quirks) is untested. | Verification is entirely in simulation and stated as such. Dialects are small and isolated. A real-controller dry run is the first thing to do when a machine is chosen. |
| Patents on specific roughing or simulation methods | low to medium | Legal exposure if a patented method is copied. | Build from published academic methods and existing open-source implementations. I have not done a patent search, and this is not legal advice. |

### 9.2 Open technical questions (answered by spikes or early packages)

- Scallop distance solver (S1) and adaptive kernel (S2).
- Whether the planner's stock should run at the verifier's spacing or coarser with a safety margin (WP-13 measures).
- Default `Reposition` policy per machine family: how far to retract and whether to move linear axes aside before turning a table that carries a tall fixture (WP-30).
- Point density and tolerance settings for simultaneous TCP moves differ by controller (smoothing modes, look-ahead). The post dialect carries them as options. Defaults need a real controller eventually.

### 9.3 Decisions for Gardner

1. **Order after the foundations.** Decided by Gardner on 2026-11-30: the first two real strategies are 2D profiling (WP-21) and adaptive clearing in 3D (WP-25, with the adaptive kernel from WP-22 and spike S2), in either order. See "First strategies" in section 8. The generality gate still comes before them. The order of everything after is open.
2. **Port or rewrite the 2D code.** Decided by Gardner on 2026-11-30: port camlib's planar offset, pocket, contour, hole and entry code onto the new types, with MIT attribution. No clean-room rewrite.
3. **How far to take five axis without a machine.** Resolved by Gardner's direction on 2026-11-30 to forget the specific machine and assume a configurable profile with TCP: five axis is first-class and is built and verified in simulation on generic profiles.

No hardware facts are needed from Gardner any more.

---

## 10. References

Read during this research pass:

- ModuleWorks, toolpath components overview: https://www.moduleworks.com/software-components/toolpath
- ModuleWorks, "Advancements in Development for Toolpath", MIC 2022: https://www.moduleworks.com/wp-content/uploads/2022/07/Advancements-in-Development-for-Toolpath-by-Niren-and-Christian_MIC-2022.pdf
- ModuleWorks 2023.04 release summary: https://www.machinery.co.uk/content/product-launches/moduleworks-announces-the-202304-release-of-its-digital-manufacturing-software-components
- OPEN MIND, hyperMILL CAM strategies brochure: https://www.openmind-tech.com/fileadmin/pdf/cam/strategies/bro-cam-strategies-en.pdf
- OPEN MIND, tilt strategies: https://www.openmind-tech.com/en/cam/5-axis-milling/tilt-strategies/
- Autodesk Fusion help: Multi-Axis Finishing, Multi-Axis Roughing, Swarf, Advanced Swarf, Multi-Axis Contour, 2D Adaptive, and the tool axis mode, tool axis limits and collision avoidance reference pages, under https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/ (for example `MFG-REF-3D-STEEP-SHALLOW-TOOL-AXIS-MODE.htm`, `MFG-REF-3D-STEEP-SHALLOW-COLLISION-AVOIDANCE.htm`, `MFG-MULTI-AXIS-SWARF.htm`, `2D-ADAPTIVE-READ.htm`)
- Autodesk, "We've Upgraded the Multi-axis Capabilities for Toolpaths in Fusion 360": https://www.autodesk.com/products/fusion-360/blog/extended-multi-axis-capabilities-toolpaths-machining-extension/
- LinuxCNC, 5-axis kinematics and switchable kinematics: https://linuxcnc.org/docs/html/motion/5-axis-kinematics.html and https://linuxcnc.org/docs/html/motion/switchkins.html
- OpenCAMLib documentation: https://opencamlib.readthedocs.io/
- Ma, Shen, Jiang, Zou and Yuan (2023), survey of path planning and feedrate interpolation in CNC machining: https://arxiv.org/pdf/2303.01368
- Zou (2020), "Robust and efficient tool path generation for poor-quality triangular mesh surface machining": https://arxiv.org/pdf/2004.09136
- Zou, Zhang, Deng and Zhao (2018), "Iso-level tool path planning for free-form surfaces": https://arxiv.org/pdf/1811.07580
- Shen et al. (2025), boundary-conforming spiral toolpaths by scalar field optimisation: https://arxiv.org/pdf/2512.22502
- Lavernhe, Tournier and Lartigue, tool axis optimisation under kinematic constraints: https://arxiv.org/pdf/0904.1076
- Xu, Wang, Chu and Tang (2017), "Cutting force and machine kinematics constrained cutter location planning for five-axis flank milling of ruled surfaces", JCDE 4(3): https://academic.oup.com/jcde/article/4/3/203/5715411
- "A framework for practically effective creation of postprocessors for 5-axis CNC machines": https://gala.gre.ac.uk/id/eprint/42999/
- Schnös et al. (2021), "GPU accelerated voxel-based machining simulation", IJAMT 115: https://link.springer.com/article/10.1007/s00170-021-07001-w
- Nie and Zhao (2025), tri-level grid and envelope theory for NC simulation, Machines 13(1):69: https://www.mdpi.com/2075-1702/13/1/69
- Dambly et al. (2024), "Tri-dexel-based cutter-workpiece engagement", IJAMT 131 (abstract only): https://link.springer.com/article/10.1007/s00170-023-10950-z
- Nie, Lynn, Tucker and Kurfess (2019), voxel-based removal-rate accuracy: https://par.nsf.gov/servlets/purl/10131368
- Chen, Konobrytskyi, Tucker, Kurfess and Vuduc (2019), "Faster parallel collision detection at high resolution for CNC milling", ICPP: https://par.nsf.gov/servlets/purl/10131371
- White, Quaife, Borish, Adkins and Roschli (2023), "Level Set Grids for Hybrid Manufacturing", SFF Symposium: https://utw10945.utweb.utexas.edu/sites/default/files/2023/058%20LevelSetGridsforHybridManufacturing.pdf
- MecSoft, RhinoCAM 2026 tri-dexel simulation note (vendor claims): https://mecsoftcorp.github.io/RhinoCAM-2026/WebHelp/tridexel-simulation.html

Could not be loaded (site blocked automated access): the FreeCAD wiki pages on Adaptive and Waterline, and the HAL copy of "Five-axis machining: technologies and challenges".

Cited from memory, not re-read. Check before relying on details:

- Stori and Wright (2000), constant engagement tool path generation.
- Held and Spielberger (2009), smooth spiral tool paths for high-speed pocketing. Elber, Cohen and Drake (2005), medial-axis based trochoidal paths.
- Suresh and Yang (1994), Feng and Li (2002), Tournier and Duc (2002), iso-scallop paths. Loney and Ozsoy (1987), iso-parametric paths. Crane, Weischedel and Wardetzky (2013), the heat method.
- Rao, Ismail and Bedi (1997), principal axis method. Warkentin, Ismail and Bedi (2000), multi-point machining. Gray, Bedi and Ismail (2003, 2005), rolling ball and arc-intersect methods.
- Morishige and Takeuchi (1997) and Jun, Cha and Lee (2003), configuration-space tool orientation. Castagnetti, Duc and Ray (2008), domain of admissible orientation. Plakhotnik and Lauwers (2014), graph-based orientation optimisation.
- Liu (1995), Redonnet et al. (1998), Bedi, Mann and Menzel (2003), Menzel, Bedi and Mann (2004), Senatore et al. (2005), Ding and Zhu (2009), Zhu et al. (2010), flank milling positioning. Harik, Gong and Bernard (2013), flank milling review.
- Van Hook (1986), Benouamer and Michelucci (1997), Müller, Surmann and Weinert (2003), dexel and tri-dexel stock.
- Lee and She (1997), Sørby (2007), Affouard et al. (2004), five-axis post-processing and singularities.
- Erkorkmaz and Altintas (2001), Beudaert et al. (2013), Tajima and Sencer (2019), feed profiles and corner smoothing.
- Kondo and Kishinami, inverse tool offset method.
- Controller codes for TCP and tilted work planes on Fanuc, Siemens and Heidenhain.
