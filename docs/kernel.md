# Chipwise kernel map

[Engineering handoff](handoff.md) · [Worked example of wall extension and stock clearance](trials/channel-trials.md#measure-the-posted-path)

A host should be able to change how a surface is swept without taking responsibility for machine motion, stock history or permission to post. The [indexed slicer client](../crates/chipwise/examples/slicer_client.rs) exercises that boundary. It changes facing direction and rotary index separately, then compares edited and fresh plans on two machines.

## Authoring and cutting data

Import supplies geometry and selectable features. A new job has no machine selection, setups or toolpaths. The host authors each setup, operation, target and tool choice. The planner respects the operation order. Recognition can resolve a selected feature or a geometric limit without choosing work for the operator. An empty operation list stays empty across planning, saving and reopening. Regression programs generated under the test-only `test-programs` feature are never requested by an imported document.

Each tool has one named [Default recipe](../crates/chipwise-cam/src/cutting/recipe.rs). An operation stores a copy when the cutter is selected. The saved cut can be understood without the current shop library. Explicit operation settings take precedence. A new tool selection refreshes the copy. Editing the catalog or changing material leaves existing values alone. Derived quantities still follow their definitions, including pitch-synchronized tapping feed. The workbench [Calculate action](../cam/API.md#tool-recipes) is a separate read on one revision. Applying its values creates ordinary operation edits.

## Machining intent

[Resolve the machining objective](machining-intent.md) before generating passes. A selected feature can cover only part of a surface. Incoming stock, desired finish and physical access are different constraints. A strategy can change its approach or subdivision while preserving that objective.

## Reuse after editing a cut

Plan dependencies include the settings read by the strategy, stock queries and geometric decisions made in the chain. A planner can identify feed and spindle fields that it only writes to the result. During generation, [setting reads](../crates/chipwise-cam/src/engine/setting_reads.rs) for those fields and their decision predicates go into a second record. When the output can be rewritten and all predicates still hold, an edit can reuse the geometry. On refusal or incomplete coverage of the output fields, the cache folds those reads into the ordinary key and retains the exact result. This avoids repeating generation to discover dependencies. A canceled attempt cannot publish a result.

## Axes are constraints

**Define the machining problem once. The machine constrains which solutions are feasible and what they cost.** This principle applies to roughing, finishing and future strategies.

Separate three questions when designing a strategy.

- **Geometry.** What material should be removed or protected? What surface quality and stock allowance are required?
- **Cutting physics.** Which cutter contacts, engagement and loads are acceptable for the tool and material?
- **Machine.** Which paths can the actual joints, fixtures and controller realize? Account for reach, clearance, travel, winding and the permitted timing of orientation changes.

Apply constraints during candidate generation as well as verification. Reject infeasible motion before comparing costs. Among feasible paths, cutting time, repositioning and rewinds can change the ranking. Use rigidity estimates only where a model or measurements support them.

For example, keep the same pocket, cutter and stock allowance. A fixed setup permits one orientation. Indexing permits changes between cuts. Continuous motion permits changes during a cut within the machine's reachable range. A continuous-capable machine can still benefit from holding an index. Adding a degree of freedom does not oblige the planner to use it.

**Design test.** Lock a rotary joint on the same machine, then allow it to move. The machining goal and meaning of the controls stay fixed. The feasible paths, their costs and even the ability to finish the job can change. A specialized solver should identify the constraint it exploits or demonstrate a measurable advantage at equal quality. Any machine satisfying the same assumptions should be eligible.

## Where a decision belongs

| Question | Source | Contract |
| --- | --- | --- |
| What did the user ask to machine? | [Library](../crates/chipwise/src/lib.rs) and [job](../crates/chipwise/src/job.rs) | A document holds authored intent. Each engine has its own configuration and providers. A host can plan, verify and post in process. |
| Where should the cutter go? | [Strategy registry](../crates/chipwise/src/strategy.rs) | A planner can replace a pattern or frame for an existing operation kind. Keep the selection, define the chart and desired axes, and declare supported combinations. New operation schemas still need host support. |
| Is that path feasible here? | [Planning pipeline](../crates/chipwise-camcore/src/pipeline) and [shared chain](../crates/chipwise-chain/src/lib.rs) | Resolve passes and links against the scene. Check capability, reach and clearance. Unsupported combinations need an explicit refusal. |
| What material exists at this instant? | [Stock interface](../crates/chipwise-stockview) | Read the incoming snapshot and apply removal in motion order. A rejected candidate leaves its predecessor usable. |
| How will this machine express motion? | [Kinematics](../crates/chipwise-kinematics) and [posts](../crates/chipwise-post) | Select actual joint solutions and preserve winding, events and source intervals through coordinate conversion and output rounding. The controller owns real-time interpolation. |
| What can the host release? | [Verification](../crates/chipwise/src/verify.rs) and [release](../crates/chipwise/src/release.rs) | Bind evidence to the current inputs and posted motion. Preserve the affected operation, contact and location through replay. Presentation supplies wording. |

## Local stock inspection

An embedded client can ask [`Playback::can_inspect_stock`](../crates/chipwise/src/replay/inspection.rs)
before opening an inspector. `inspect_stock` takes the setup plane, XYZ center,
square width in millimetres, playback position and a cancellation flag. Position
is the zero-based move index plus its fractional progress. The end is the move
count. Use the matching **planned** playback for this clock. A posted program can
have different segment boundaries.

The inspector supports round bars and setup-aligned boxes.
It crops the fine grid to the requested window. A bar keeps its original
work-frame endpoints and radius, even when its axis is tilted. Each ray
starts with the part of the cylinder inside the window. The inspector
sweeps the original blank at a local pitch using all preceding motions
and the full active motion. First contact at the requested time determines
occupancy. An offscreen tool center can still cut the window. The section
samples 256 × 256 points at pixel centers from the bottom row up, with independent
stock and model masks. The grid is anchored to the blank with about 64 cells
across the window. Actual XYZ pitches are returned. The sample count alone tells
you little about resolved detail.

For **Inspect stock → Surface**, `Playback::inspect_surface` takes a point
on the target mesh, its triangle normal in setup coordinates, a reach of
0.1–100 mm and the same clock and cancellation flag. It checks which side
of the solid is outside and follows the attached stock up to the first
gap. A wall across that gap contributes nothing. `SurfaceStock` distinguishes
an estimate, no stock detected, stock through the reach, another target
boundary and an ambiguous pick. A client can use the local grid pitch,
ray spacing and target mesh deflection to explain how much detail is
resolvable. A single ray can miss neighboring peaks.

The workbench can highlight the first cutting move to remove each sample.
**Removed by** filters those samples by operation in the current setup up to
the playhead. Earlier setups supply the incoming stock. A second pass through
empty space gets no credit. **Here** counts highlighted pixels times their
area in this plane. **Total** uses the whole operation, including future
moves, on the coarser or finer job grid. The server computes the volume
breakdown on first request and shares it within that setup playback. A thin
cut can appear in a zoomed section and still have a zero volume estimate.

Keep each preceding `Arc<Playback>` alive while inspecting a job with multiple
setups. A flip, translation or axis swap maps the requested window back to the
original blank. The inspector replays each earlier setup to completion on the
fine window and transfers those intervals into the next setup. It stores only
weak references to prior playbacks. Evicting one makes inspection unavailable.

This view is approximate. It cannot change planning stock, verification,
collision reports or permission to post. It cannot inspect mesh stock,
tilted boxes or oblique remounts. Excessive sweep work or subdivision
returns an error. A host must discard a response after a revision, setup,
playhead or window change. See the [workbench client](../cam/workbench/src/ui/StockInspection.tsx)
and [replay comparisons](research/local-refinement/README.md).

## Authored machining choices

The [method catalog](../crates/chipwise-cam/src/engine/spec/commands.rs) and
[availability rules](../crates/chipwise-cam/src/engine/spec/picker.rs) define
what a host can offer. The strategy registry also contains research implementations.
Steep and shallow, Scallop finish, Rotary rough and standalone Rest roughing
remain identifiable when opening a job. Replace or disable those operations
before planning with the built-in strategies. The [portfolio audit](research/portfolio/README.md)
records the machining evidence behind the withdrawals.

An explicit process constrains tool selection. A drill must fit the selected
holes. Helical boring needs room for an orbit after accounting for wall stock.
For threading, distinguish a specified hand from a guess based on pilot diameter.
An explicit hand must agree with the target, cutter and available cycle.

Face and Flat finish use Pattern to specify traversal. A saved Linking value
can supply the traversal when Pattern was absent. Conflicting pins require
an edit. Choosing a fresh Pattern clears the old Linking choice. Pass angle
applies to rows. Waterline's flat-area stepover controls the rows across
detected flats, while axial spacing controls the levels on the walls.

[Fixed-axis surface finishes](../crates/chipwise-cam/src/engine/next_surface/access.rs)
use the same contact and access rules after indexing. Pick faces for the
contact area, and use **Stock to leave** for a normal allowance. The
[automatic depth](../crates/chipwise-cam/src/operation_targets/surface.rs)
allows the rounded nose to reach an inclined face. A manual depth stops
the tool tip. The
[linker](../crates/chipwise-camcore/src/link/routes.rs) compares checked
routes over the directed strokes. A connected run has a single entry and
exit. **Preferred start** and **Preferred end** are points on the part.
They influence the order and free loop seams within the operation's
constraints. Coverage takes priority over proximity to those points.

In Parallel and Waterline, **Machine over holes and pockets** defaults to
on in Geometry. Pick the surrounding faces together. Each **Machine**
group in Surface Manager inherits the operation setting until you set its
own value. A face belongs to the last applicable group. Remaining picked
faces form one group. With **Model surfaces**, use a Machine group to
identify the surface to continue.

The [opening resolver](../crates/chipwise-cam/src/engine/next_surface/openings.rs)
continues a surface across openings completely surrounded by its group.
Green patches in Geometry show the continuation. An open slot stays open.
An explicit tool boundary still clips the passes, and Avoid still applies.
The original part and incoming stock remain the basis for clearance.
This choice makes no assumption that a bore has been drilled. Flat finish
has its own controls for crossing a gap and machining its lower floor.

Automatic leads look for a tangent approach from clear space. A custom
lead can specify separate arrival and departure geometry. **Allow cutting
ramps** permits a separate ramp or helix through stock. Turning it off
still permits leads, surface cuts and turns that remove material. Review
[the entry study](research/2026-12-18-parallel-finishing.md#entry-and-exit-on-prepared-stock)
for the distinction and the effect of a preparation pass.

[Mill slot](../crates/chipwise-cam/src/operation_targets/slot.rs) can use
a planar round-ended floor with straight vertical walls even when the rim
follows a curved surface. The lower boundary establishes the slot geometry.
The highest point of the upper trim matters for tool reach.

For [Wrapped pocket](../crates/chipwise-cam/src/engine/wrapped_pocket.rs),
**Leave on floors** defaults to zero. A positive allowance increases the
cut radius on each cylindrical floor and raises each selected tangent end
along its own normal. The wrap reference radius and wall allowance stay
fixed. For example, leaving 0.30 mm on an R22 floor in an R28 bar gives
an R22.30 cut and a depth of 5.70 mm at flush tangent ends.

## Stock during linking

A clear sweep permits travel at the operation's link feed. Machine maximum
feed is a capability, never an automatic feed selection. A kernel client
can request a separate air feed for checked moves. Rapid travel remains a
distinct motion kind.

The linker can tell a pattern which transfers are possible under the job's
settings. [SchedulingConstraints](../crates/chipwise-camcore/src/pattern.rs)
carries the effective cutting step limit into scene generation. The standard
linker takes the shorter of the cutting step and stay-down limits. A required
full retract makes the limit zero. An absent constraint means the pattern
has no policy information. A proposed connection still needs clearance and
stock checks when the tool reaches it.

For example, [flat finishing](../crates/chipwise-ops-prismatic/src/floor.rs)
can connect adjacent zigzag rows whose endpoints shift along a sloping wall.
The limit applies to the length of the proposed step. Row spacing determines
which rows are neighbors. Where several pieces of one row can continue
into a single stroke on the next row, the pattern prefers the shortest
connection that fits the region and the known limit. A separate region
on the same scanline does not change that decision.

A scheduled pass can enter space opened by earlier cuts. Only moves the
linker has accepted can remove material for a later check. An approach
cannot clear its own path, and a rejected or skipped pass earns no credit.

After cutting a cylindrical blank, the native stock provider retains a
round outer bound with a reserve for sampling and rounding. A position
inside that bound can still be clear. The linker checks the actual sweep.
Full automatic retracts account for fixtures in the clearance plane,
cylinder or sphere used for the move. When an entry fails, a recorded
attempt and obstacle witness can explain the rejection in the viewport.
These diagnostic positions never become program moves.

The [linker](../crates/chipwise-camcore/src/link/mod.rs) offers three
[stock policies](../crates/chipwise-camcore/src/link/options.rs). Incoming
uses the operation's initial snapshot throughout. Rolling commits accepted
batches as it goes. Flat finish uses OnDemand. With fixed workholding,
removal can only reduce the material present. An older snapshot is therefore
conservative for clearance and upper bounds on engagement. When it blocks a
pass, the linker can replay the accepted prefix, discard stock-dependent
certificates and retry the same pass. This avoids replaying after every row.
An unavailable successor leaves the original check in force.

Each [link attempt](../crates/chipwise-camcore/src/link/progress.rs) owns
its intermediate snapshots. Backing out an earlier batch discards its stock
and any proofs that relied on it. Normal operation replay still determines
the stock passed to the next operation. The [layer tests](../crates/chipwise-camcore/tests/link/mutations.rs)
cover successive cuts, a missing middle cut, read-only stock and a batch
that needs no replay.

## Adaptive roughing

**Add toolpath → Clear material → Adaptive Roughing** uses the continuous
planner for every level. The entry search keeps independent starts on
opposite sides of narrow passages. A front already in the cut can continue
through a narrower region if each chord fits and respects the engagement
limit. A blocked entry leaves an explicit gap.
The [connected feature trials](research/roughing-breadth/README.md)
measure this distinction separately from roughing order.

On a turn, equal spacing between centerlines can expose very different
amounts of the cutter. [Adaptive Roughing](../crates/chipwise-adaptive/DESIGN.md)
measures new material on the climb side of each directed cut. It tries the
exit, travel and first part of the next cut together. A checked lift is
still possible. The bound applies to level cuts, with a separate helical
entry. For one-sided cutting the effective width cannot exceed the cutter
radius. The workbench preserves the requested width and reports the cap.

The [return plate comparison](research/continuous-eval/README.md) shows
lower peak contact with more short moves, longer planning time and a little
more material left. Compare at the same allowances and depth. A lower
contact peak alone cannot predict the cycle time.

Adaptive Roughing uses the cutting feed for leads and cleared feed links,
including the rate used to compare possible connections. The final descent
keeps its entry feed. Rapid moves retain separate machine timing.

Stepover sets the maximum distance between passes. By default radial
engagement follows that width as a percentage of cutter diameter. A 1.2 mm
stepover on a 6 mm end mill gives 20%. Pinning a separate 15% limit caps
the same cut at 0.9 mm. Resetting the limit restores the job setting or,
without a job limit, follows stepover again. Turns and the fit across the
stock can reduce the spacing further.

Choose **Passes → Roughing order** per roughing operation.
The [setting](../crates/chipwise-cam/src/engine/spec/adaptive.rs) is
`traversal` in a native job. It governs cutting order inside a qualifying
drafted pocket or across open shelves. Assign separate operations to
features that need different choices, as in the
[mixed mold example](research/depth-width/mixed-features.md).

| Choice | Value | Planning behavior |
| --- | --- | --- |
| Level first | `levelFirst` | Default. Clear the scheduled levels in descending order. |
| Depth first | `depthFirst` | Try a bulk cut and work back up the wall or shelf. Commit the first independently qualified order. |
| Compare | `compare` | Also plan the ordinary order from the same stock and require a modeled time win and a favorable sampled stock comparison. |

For [adjacent open shelves](../cam/spikes/s5-front/src/native/shoulder.rs),
rounding the two depth ranges separately can cost an extra layer. When one
step can span the shelf, the planner tries the deeper band first, with an
additional axial engagement check. It returns to the exact shelf height,
removing only leading strokes that the stock proves are entirely in air.
If the first returning stroke just grazes stock, the planner can space
the rows back from the wall at the allowed width. It changes spacing only
if another complete stroke can then be proven clear. The first retained
stroke gets a new approach. The
[stepped test piece](../crates/chipwise/tests/roughing_shoulders.rs) checks
the posted cuts against its known cross section.

The [planner](../cam/spikes/s5-front/src/native.rs) can reorder a continuous,
nested pocket over part of its height. For direct depth-first cuts, it checks
the reachable targets of the reordered levels against the actual stock up to
the blank top. The [coverage test](../cam/spikes/s5-front/src/native/taper.rs)
allows the job tolerance at the scheduled floors and edges. It evaluates
the roughing staircase, which can leave steps along a sloping surface.
The original lower levels then use the resulting stock. A failed attempt
rolls back its motion and stock. Ordinary leveling handles ineligible work
and regions with no certified alternative. A requested traversal therefore
does not guarantee a particular depth of cut or a cycle-time improvement.
The workbench shows the order used below the setting, including mixed
orders and cases with no depth-first candidate.

[Posted comparisons](research/depth-width/traversal-acceptance.md) separate
planning latency from machining time and final replay. All choices share
the operation's tool, load settings and downstream verification.
The [edit and undo check](research/depth-width/roughing_traversal_reuse.rs)
compares warm plans with fresh ones after the incoming stock changes.

## Three useful ways to challenge a change

- **Replace one stage.** [Strategy substitution](../crates/chipwise/tests/strategies.rs) changes traversal. [A cone chart](../crates/chipwise/tests/strategy_frame.rs) changes the surface and axis policy. Both use the ordinary release path. The [finishing experiments](../crates/chipwise/examples/saddle/README.md) compare candidates under a common quality target.
- **Change coordinates.** Rotate the part, stock and fixtures together and compensate the setup. Compare physical results where the machine can realize both poses. An unreachable pose should produce a specific refusal. A locked rotary joint can still change posted coordinates.
- **Edit one input.** [The slicer tests](../crates/chipwise/tests/slicer_client.rs) compare warm and fresh plans and reject stale results. Identical outputs alone cannot justify skipping work. A provider with incomplete dependency information recomputes.

[Layer declarations](../crates/layers.toml) describe crate dependencies. [Planning conventions](../cam/design/multiaxis/conventions.md) cover frames and units. [Research notes](research/README.md) record experiments at particular revisions.
