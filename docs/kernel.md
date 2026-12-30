# Chipwise architecture

Chipwise should make building a desktop CAM application feel like embedding a slicer. A host can change how an operator describes work, how passes are generated or which machine runs them. It should be able to keep the same stock history, link checks, machine solution, verification and posting code across all three changes.

Three clients exercise the application boundary. The [workbench](../cam/workbench) owns interactive editing. The [batch client](../crates/chipwise/examples/coupon.rs) goes from a STEP face to a checked program without HTTP. The [indexed client](../crates/chipwise/examples/slicer_client.rs) changes a cut direction and an index independently, then compares edits with fresh plans on two machines. A missing capability in one of those clients is a reason to inspect the boundary before adding policy to a server route.

## Where a decision belongs

| Decision | Owner | What another layer may assume |
| --- | --- | --- |
| What did the operator choose? | [Document and library](../crates/chipwise/src/lib.rs) | Persist geometry references, operation order, orientation, tools, recipes and overrides. A client may display options and submit edits. |
| What work does that describe? | [Machining intent](machining-intent.md) | Resolve picks, limits, allowances and protected regions before choosing passes. A refused selection keeps its identity and reason. |
| How should the cutter touch the work? | [Strategy](../crates/chipwise/src/strategy.rs) | Supply a chart, contact paths and desired axes. Declare constraints. A different strategy may solve the same objective. |
| What can be cut next? | [Pipeline](../crates/chipwise-camcore/src/pipeline), [chain](../crates/chipwise-chain) and [stock](../crates/chipwise-stockview) | Link, validate and advance material in motion order against the actual tool, scene and incoming stock. A rejected attempt leaves its predecessor intact. |
| Can this machine execute it? | [Kinematics](../crates/chipwise-kinematics) and [post](../crates/chipwise-post) | Resolve actual joints, continuity, winding and travel. Preserve events, source intervals and the chosen solution through rounding and readback. The controller executes the trajectory. |
| What happened and what can be released? | [Verification](../crates/chipwise/src/verify.rs) and [release](../crates/chipwise/src/release.rs) | Check the program the host will emit. Carry typed causes, affected entities and locations to the presentation layer. An export decision cannot certify part completeness or a physical setup. |

Follow the [crate layers](../crates/layers.toml). Prefer a small extension to the existing decision owner. Review [shared interfaces](#blind-caller-review) before making them public. Keep experimental ranking, search and benchmarking outside the default path until evidence supports them.

Preserve known curves through planning. A strategy describes the intended path in part coordinates. [Lowering](../crates/chipwise-kinematics/README.md) retains a circular cut when a supported command frame can represent it. The [post](../crates/chipwise-post/README.md) chooses the final representation in its own frame and checks the rounded motion. For example, a helix oblique in work coordinates can be a G17 helix at a fixed table index. A post that needs lines spends its chord allowance and preserves the source intervals. A display mesh or a list of samples alone cannot establish the original curve.

### Decisions shared across strategies

Consider two finish rows on opposite sides of a slot. Moving a start can invalidate a runway. A legal turn can exceed a length cap. A clear transfer may leave part of the second row uncut. Answer each question with the evidence it needs.

| Question | Shared implementation | What the caller decides |
| --- | --- | --- |
| Is the proposed order legal? | [Schedule obligations](../crates/chipwise-camcore/src/link/order.rs) check each directed visit and its required predecessors. | Which visits may move, reverse or change seam, within the strategy and authored constraints. |
| Do these ends fit this cut? | [Attachment](../crates/chipwise-camcore/src/link/attachment.rs) checks the directed poses and joins. [Subdivision](../crates/chipwise-camcore/src/link/conformance.rs) checks the prescribed line or level arc when moving a seam. | Which entry and exit choices can be used together, their heights, grades and approach geometry. |
| May this connector be tried? | [Transfer](../crates/chipwise-camcore/src/link/links/transfer.rs) limits tip travel along a low return. Cutting steps must also fit the directed endpoints and any separate tangent allowance. | Generate candidates and evaluate eligible ones against the scene, stock and machine. |
| Which earlier motions can this attempt rely on? | [Motion trials](../crates/chipwise-camcore/src/motion.rs) bind each checkpoint to a specific accepted prefix. Even an air move advances it. | Audit actual moves in sequence, keep the prefix immutable and publish a complete successful suffix through its owner. |
| How far did the cut get? | [Delivery](../crates/chipwise-camcore/src/link/delivery.rs) accounts for directed source intervals. Recovery retains gaps. [Decoded coverage](../crates/chipwise-camcore/src/link/prepared.rs) checks the source visit and geometric deviation. | Define the required path, permitted omissions and output precision. |
| Where is there material? | [Stock queries](../crates/chipwise-stockview/README.md#choosing-a-stock-query) distinguish a witness on a swept band, a sampled estimate of excess and evidence about a whole cell. | Define the physical volume, threshold and response to uncertainty. |

The linking helpers are internal. A strategy can share them by using the standard linker or a prepared motion judge. A new stock model can supply whole-cell evidence through the stock provider. None of these checks by itself establishes that the finished part meets a drawing.

The standard linker compares eligible visits and connections through final
withdrawal. Every alternative starts at the same incoming stock and checks
its own accepted motion in order. Only the selected route advances stock for
the next operation. Alternatives must preserve directed cuts and precedence
within the granted permissions. Coverage is tracked by visit and delivered
source interval. A partial replacement must keep the intervals already covered.
Recovery can try the opposite direction on eligible open strokes at their
actual place in the stock history. Earlier choices can still block a later
stroke. A closed outside profile with an automatic start may try a new seam
and recheck both leads. An explicit start keeps its attachment.

### What a stock answer means

A drilling cycle can cross a pillar that fits between the sampled rays. A finer
grid can reveal it, and a small movement of the grid can hide it again. Ask
which volume the decision covers and which motions have already occurred.

| Question | Evidence required |
| --- | --- |
| What should playback draw? | A sampled stock model at the playhead. Its spacing describes the grid. It supplies no general bound on the size of a missed feature. |
| Can the tool travel here? | Check the entire moving assembly against the incoming material. Check each leg of a replacement route. A cutter withdrawing inside its own cut can touch the boundary without cutting again. That permission does not extend to the shank or holder. |
| Did the posted program clear it? | Reconstruct the stock in decoded motion order. A rounded coordinate or a different interpolation can change the answer. Planning approval cannot substitute for [checking the emitted motion](continuous-replay.md). |
| Is the selected surface within a limit? | A material witness can disprove an upper limit. A passing result needs an upper bound over the whole selected region, including the trim. Material above a floor and material attached to it are different quantities. |

Retain the original solid and the history of cutting motion through the
requested instant. Bound remaining material from both sides. To establish
air, subtract only what the cutter certainly removed. To establish material,
exclude everything the cutter might have removed. Refine a disputed area
against the original geometry. If the source, numerical bounds or work budget
cannot settle the question, return the reason for uncertainty. Never let a
future cut clear its own approach.

Keep the motion source, setup transform, assembly and cursor with the answer.
A measurement from another branch of an edit cannot describe the current job
just because both revisions have the same number. Discard canceled work.
Intentional material left for a later operation is a machining outcome.
It does not by itself prevent posting.

An [external stock model](../crates/chipwise-stockview/README.md#writing-a-stock-model)
can keep its own grid and use `lowered_with_history` to carry the original
solid and ordered cuts with each snapshot. An enclosure alone can prove
that the tool stays outside. It cannot establish that a pocket is empty.

An indexed withdrawal can be exactly axial in the setup even when the
rounded part coordinates suggest a small sideways movement. For that case
[`AxialRise`](../crates/chipwise-toolpath/src/model.rs) binds the axis and
both stations to the command. Check the original cutter position against
the preceding cut, bound the join and check the noncutting layers throughout.
Lowering consumes this intent. A post that changes the motion still has to
clear the stock along the path the machine receives.

Keep the cost local without weakening the answer. The [ordered sweep
history](../crates/chipwise-dexel/src/stock/proof/history.rs) bounds groups
of earlier cuts so an inspection can skip unrelated branches. For one
[known window](../crates/chipwise-dexel/src/stock/inspect/window.rs), visit
the commands in order but retain only sweeps that can affect that window.
For peak height the window extends all the way through the original stock.
An open measurement session can receive another location, so it needs the
complete history. Never publish a filtered history for another question.

### Blind caller review

A shared interface should preserve the distinctions another caller needs to make its own decision. For example, Adaptive checks for stock above the stepdown up to the end of the flute. Finishing can check a narrower region up to the top of the stock. A clearance result only applies to the volume actually checked.

1. **Define the scope.** State the physical question, frame, units, precision, stock history, failure modes and what the caller knows independently. Give the designer two materially different uses. A plausible future caller counts.
2. **Reserve one or two more callers.** Before design, an independent examiner records their requirements, examples and expected decisions. Prefer two cases that agree on the visible callers’ answers and differ on a hidden one. Include an uncertain or refused case. Start the designer in a fresh context with only the agreed scope and visible uses.
3. **Freeze the contract.** Give a fresh implementer the consumer documentation and new requirements. Withhold the examples and answers until the implementation is fixed. Allow local policy and composition. Changing the contract, reaching into the provider or rebuilding the same physical calculation in each caller defeats the test.
4. **Challenge the result.** If all allowed observations agree but the required decisions differ, the contract cannot express that distinction. Check against independent geometry or a second provider to isolate measurement limits. Try a simpler interface as a control. If a request needs facts outside scope, decide who should own them before expanding the API.

Review how the caller obtained its answer. A correct result that requires inventing a tool pose or duplicating the provider’s search is evidence of a missing operation. Record precision, inconclusive results and cost separately. An immediate speedup or new feature is optional. Keep revealed cases as regressions. Use fresh private cases for a redesign.

## Authoring and cutting data

Import starts a blank job. Present faces, edges, chains, contours and explicit regions directly. Recognize simple geometry when it supplies necessary meaning, such as the axis or exit of a picked bore. An island can be an inner loop without a special boss classifier. Broader recognition or an external authoring agent can supply ordinary selections later. Neither is a prerequisite for using the library.

A tool supplies a named [Default recipe](../crates/chipwise-cam/src/cutting/recipe.rs). Selecting it copies starting values into the operation. A catalog edit must leave an existing cut intelligible. Simple relationships such as pitch-synchronized feed remain explicit. [Calculate](../cam/API.md#tool-recipes) runs the [Rust calculator](../crates/chipwise-feeds) on request. The operator decides what to apply. A [load estimate](feeds/command-evaluator.md) helps diagnose a cut and carries the limitations of its model.

Keep one control for each independent choice. Show uncommon options under the mode that uses them. Geometry-relative defaults follow a replacement pick. Preserve explicit overrides and ask for repair when one no longer fits. Show the resulting direction, side, depth and any omissions. For example, a continuous surface over a bore changes contact geometry. It neither fills the model nor removes material from incoming stock.

## Axes are constraints

**Define the machining goal once. The machine constrains which solutions are feasible and what they cost.**

- Geometry defines what to remove, what to protect and the requested finish.
- Cutting physics limits contact and engagement for the tool, material and process.
- Machine and setup constrain reach, fixtures, travel, winding and when an axis may turn.

Hold the same pocket, cutter and allowance fixed. A locked orientation permits one approach. Indexing can change it between cuts. A moving axis can change it during a cut. A continuous-capable machine may still do best at a locked index. Apply constraints during generation and checking. Identify the physical assumption or measured advantage behind a specialization. Give it to any machine satisfying that assumption.

An authored index sets orientation. Lowering can choose equivalent turns on
eligible continuous axes within travel and clearance limits. Low-level
`LowerOptions::exact_index_windings` pins the specified physical turn, and
`Setup::start_joints` specifies the incoming joints. A later operation can
make an earlier equivalent turn preferable. The
[continuation search](../crates/chipwise-kinematics/README.md#continuation-between-operations)
compares checked sequences under those arrival assumptions and keeps setup
and operation order.

The Rust `Engine`, HTTP workbench and CLI share rotary route selection.
After certain lowering refusals they can retry a complete job with another
authorized route and recompute downstream stock. A qualified plan carries the
exact selected joint motion into verification, replay and posting with matching
inputs. `Plan::rotary_index` and the workbench show the bound turn for indexed
operations. Saved jobs are planned again when reopened.
The engine uses reposition boundaries to move between equivalent turns. A
continuous cut must solve without a generated mid-cut rewind. The returned plan
supersedes provisional previews. Program emission and readback still check
rounded motion and release decisions. The search is bounded. A refused
transition rules out that attempt, and unresolved clearance or exhausted
search leaves other possibilities open. Direct `chipwise_cam::Planner` calls
provide geometric planning. Use the shared machine-aware entry point to
qualify and retain a machine solution.

### Frames and numerical decisions

Use a right-handed part frame for canonical cuts. The unit tool axis runs from tip to spindle. Evaluate height and direction in the operation frame, clearance in the relevant scene and joint limits in machine coordinates. Name the frame at conversions. Planning uses millimetres, seconds, mm/min, radians for geometric angles and degrees for rotary joint coordinates. Keep geometry in double precision through planning. Use [geometric tolerances](../crates/chipwise-geom/src/tolerance.rs) to account for sampling, fitting, interpolation and output precision. A stock grid pitch describes a sample spacing.

Preserve [exact coordinate permutations](../crates/chipwise-geom/tests/rigid_axes.rs)
when a setup specifies signed coordinate axes. A quarter turn can exchange
axes without mixing an axial displacement into a lateral one. A nearby
angle is a different rotation. A cache that relies on how points transform
must distinguish the representations even if their rounded matrices agree.

Preserve deterministic ordering when candidates tie and when workers finish out of order. A failure should retain the operation, stage, location if known and reason. Unknown clearance remains unresolved. Keep the upstream source and license attribution on ported code.

## Reuse after editing a cut

Record dependencies at the decision that reads them. A [setting read](../crates/chipwise-cam/src/engine/setting_reads.rs) may affect geometry, a predicate or just a value written into the result. Stock queries also depend on the incoming material, tool, frame and sequence. A matching picture or unchanged final volume cannot prove reuse. When evidence is incomplete, recompute. A cancelled attempt cannot publish partial evidence.

If earlier cuts change, a former high transfer may still be legal while a
shorter rejected transfer has become clear. Replay the [recorded motion
queries](../crates/chipwise-stockview/src/motion/read_log.rs) on the new
stock, including rejected choices and trial branches. Require matching
answers under the same limits. Unrestricted access to the stock depends
on the whole history. Publication still requires its own approval.

The current document revision and the identity of its plan can differ. A rename can republish the old plan. Use the [published plan contract](../cam/workbench/contracts/status.js) to check availability and the current job revision to read resources. Drop old results as soon as a newer edit supersedes them. Draft geometry can be shown while planning. Only the shared verification and release logic can qualify the emitted program.

## What to challenge

- **Partial work.** Check actual removal at the requested depth and along both sides of an interruption. A completed operation can omit material. Report missing or disabled operations separately. Preserve danger and missing-program holds. Intentional stock is normal. The stock display cannot create a hold. Final stock can provide the specific `replay.thread_not_cut` note.
- **Invisible substitutions.** Compare saved picks with resolved intent, directed cuts and decoded output. A planner that silently changes side, entry, order or allowance has changed the job.
- **Overfitting.** Vary the setup, access, contact or neighboring geometry. Check that an easy coupon and a mixed part both improve. Separate the benefit of a strategy from the effect of giving it a different recipe.
- **Misleading speedups.** Separate first open, first draft, first linked path, verification and export. Verify coverage under edits, cancellation and cache pressure. Keep the slow cases and neutral controls with the wins.

## Technical references

[Authored machining choices](#authored-machining-choices) · [Stock during linking](#stock-during-linking) · [Adaptive roughing](#adaptive-roughing) · [Local inspection](#local-stock-inspection) · [Ball finishing comparisons](finishing.md) · [Validation](integration.md)

## Local stock inspection

In **Simulate → Inspect stock**, pause on a move, then choose **Measure at**.
**Planned playhead** uses the position on the timeline. **Decoded program
end** uses the final state of the posted instructions for that setup, even if
the timeline is partway through the job. The section image stays a planned
grid estimate. A check uses the coordinates of the pick and the chosen source.

| What you want to know | Workbench check |
| --- | --- |
| Is material present at this location? | Use **Point** in **Section** or **Surface**. A point exactly on a boundary can remain unresolved. |
| Did a web survive between two passes? | In **Section**, use **Check region** and mark a rectangle through the suspected web. An empty center point alone cannot settle the rectangle. |
| How far does material extend from this spot? | In **Surface**, use **Thickness**. A gap stops the measurement. Reaching the search distance gives a lower bound. |
| Does any stock exceed the finish limit here? | In **Surface**, choose **Face** on a planar face. Enter the allowance and peak limit. The check looks along its outward normal and includes detached stock over the selected triangles. Holes in the face are excluded. |

The last check concerns the imported triangle model. A single high point
can establish failure before the rest of the face has been examined. A
passing upper bound must cover the entire selected face. A tighter grid
changes the preview but cannot remove uncertainty about the input model.

### Library measurements

For a quantitative answer, get a `StockAt` from the selected source. Use
`Playback::stock_at` with a `PlannedCursor`, or `Replay::stock_at` with a
`DecodedCursor` for the actual posted moves. `Before(i)` excludes the start
of move i. `Through(i, u)` includes its starting pose and the geometric
motion through parameter u. `End` includes the entire sequence. Never reuse
an index between the two sources or treat a fraction of elapsed time as a
geometric parameter.

Use `StockRequest::point` for the selected XYZ and `StockRequest::region`
for a closed box. Choose a [measurement lifetime](../crates/chipwise/src/replay/continuous/measurement.rs)
based on how the client will use the answer.

| Client | Call | What stays in memory |
| --- | --- | --- |
| One check | `StockAt::inspect_stock_at` | Only the sweeps needed for this request, discarded on return. |
| Repeated picks on a large part | `StockInspector::inspect` | Bounds for groups of moves at one cursor. Another pick can skip groups strictly outside its own window. |
| Many measurements on a smaller history | `StockAt::inspection` | A complete prefix shared between calls within the session budget. |

Only a completed inspection walk can supply bounds for later picks.
The index accounts for uncertainty even in a group it skips. A changed
program, time mapping, tool, remount or cursor invalidates it. Each call
still needs its own result and a fresh check that the caller wants it.
If a full session exceeds the budget, a single window may still fit.

Check the requested precision and achieved interval before displaying a
number. A line has length in mm, a rectangle has area in
mm² and a box has volume in mm³. Attached length follows the continuous
material from the anchor to its first gap. Reaching the end of the search
without finding a gap gives a lower bound. A peak over a trimmed floor can
include a separate upper wall. Choose the measurement that fits the question.

### Sampled section and region check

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

For a stronger answer, mark a rectangle or enter its two coordinate ranges.
The third coordinate is the current section plane. The region check answers
for that closed rectangle, independent of screen pixels or the highlighted
operation.

[`Playback::inspect_region`](../crates/chipwise/src/replay/inspection/region.rs)
accepts ordered lower and upper setup XYZ corners in mm, the same planned
clock and a cancellation flag. At least two dimensions must be positive.
Each coordinate is finite and within ±10⁷ mm. With three positive dimensions
the query is a closed box. For example, to investigate a face at Z25, give
its X and Y ranges and a Z range above 25 up to the original stock surface.
An allowance belongs in the chosen limits. Including the cut plane may leave
a boundary unresolved.

| Result | Meaning for this selection at this clock |
| --- | --- |
| Clear | The whole region misses the original blank or the preceding cuts cover every part of the region that could contain stock. |
| Material | The returned setup XYZ point is strictly inside the original blank and excluded from every possible removal. It may be on the edge of the selected rectangle. This gives no thickness or volume estimate. |
| Unresolved | The blank or a prior setup is unavailable, motion is incomplete, the conservative bounds overlap, or the work budget was exhausted. Testing a smaller region away from a surface can separate the bounds. |

The workbench posts explicit measurement requests to
`/api/jobs/{id}/sim/inspect`. For a section rectangle, the query has kind
`region` and two ordered XYZ corners in setup mm, with one coordinate
fixed. Match the verification run, revision, setup, motion source, cursor,
selection and request generation before publishing a result. A canceled
request provides no evidence.

The [stock model](../crates/chipwise-dexel/src/stock/proof.rs) and
[measurement routines](../crates/chipwise-dexel/src/stock/inspect.rs)
work from the original solid, completed earlier setups and only the active
move's executed fraction, including its starting pose. At a remount, map
the question back to the previous setup with its history intact.
Conservative tool envelopes include the errors from the motion chord,
tool rotation, profile and remount. Cutting portions can supply interior
proofs. Non-cutting contacts can prevent a material witness.
A cell is clear only when the evidence covers its entire extent. If a
cell is split, both children must be clear. Inspection leaves the job
stock, verification, motion and permission to post unchanged. See the
[union experiments](research/stock-union/README.md).

For a sampled estimate, `Playback::inspect_surface` takes a point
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

The sampled view is approximate. It cannot change planning stock, verification,
collision reports or permission to post. It cannot inspect mesh stock,
tilted boxes or oblique remounts. Excessive sweep work or subdivision
returns an error for sampled queries or an unresolved region. A host must discard a response after a revision, setup,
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

One footprint can straddle a milled floor and a transverse bore. Where the
operation permits a zero-gap cutter feed, parts of the footprint may rest
on the previous swath while the others are strictly clear. The [combined
check](../crates/chipwise-dexel/src/stock/proof/clearance/landing/mixed.rs)
must account for the entire footprint. A strip of uncut material between
those regions still blocks the feed. Rapid travel cannot use this rule.

When direct entry fails, Adaptive can propose a short level or sloped
cut into the original start if the entry settings allow it. Check the
approach separately, apply the engagement and cutting constraints to
the added stroke, and include it in the accepted history. A higher
transfer still needs a valid descent. Check the [resulting operation
coverage](../crates/chipwise/tests/stock_clearance_bearing.rs) as well
as the operation count. A path can reach the program with a pass omitted.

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
measures new material on the climb side of each directed cut at the centres
of the stock grid cells. A thin crescent between samples can produce a
higher instantaneous width. Helical entry has its own checks. The planner
tries the exit, travel and first part of the next cut together and can
choose a checked lift. For one-sided cutting the effective width cannot
exceed the cutter radius. The workbench preserves the requested width
and reports the cap.

The protected wall includes the authored allowance and the error in
projecting the part into the cutting plane. For supported STEP solids,
the importer can bound the distance from the placed CAD faces to a finer
mesh. A planar level uses that mesh only when the bound is smaller than
both the tessellation budget and bottom allowance. It clips below the tip
by the same error it adds around the projected boundary. Otherwise the
ordinary mesh and reserve apply. The refined projection cancels opposing
edges after snapping to the planar grid. Changing a panel's interior
diagonal then leaves the clipping input unchanged when its snapped
boundary is the same. [Bracket and manifold measurements](research/crossings/posted.md)
separate the effect of this change from changes to cut order.

The [return plate comparison](research/continuous-eval/README.md) shows
lower peak contact with more short moves, longer planning time and a little
more material left. Compare at the same allowances and depth. A lower
contact peak alone cannot predict the cycle time.

**Linking → Prepared start** lets you pick a pilot hole or milled opening.
Pick a hole centre, a point on the part, or type part X, Y, Z in mm.
The tool axis through that point sets the location. The first cutting
level sets entry depth. Adaptive checks the incoming stock, cutter, shank
and holder, then proposes a straight move at depth to the first cut.
Leave room for stock sampling and the cone of a pointed drill.

The pick is a preference. Linking reports the resolved position and
explains any automatic fallback. **Require this start** blocks the operation
if the approach cannot be proved. The opening can come from any preceding
cut. Moving the preparation later can invalidate it. Later entries stay
automatic. Clear the point to remove both settings. Turn off **Outside
entry only** before selecting an opening.

**Linking → No-engagement feed** sets the speed of a clear return at cutting
depth. Leaving it blank follows the fastest of cutting, lead-in and lead-out.
Adaptive rolls into and out of the cut at cutting feed, so the default follows
cutting feed today. Pin a value in mm/min to change only those returns.
A ramp, a lift, the approach and the final plunge keep their own rates.
Rapid moves retain separate machine timing.

**Heights → Between passes** defaults to **Automatic**. It compares the
estimated times of a clear return, a local lift and a full retract. By
default a low return can travel up to five cutter diameters, measured
along the route including bends. **Stay low** prefers the cleared route
and has no default distance limit. Set **Linking → Stay down within**
to limit either policy, or choose **Up to retract** to require a lift.
Each alternative still needs clearance against stock at that point in the job.

A native job can set `no_engagement_feed_mm_min` and `max_stay_down_mm` in
the operation overrides. Omit them to follow the current feeds, tool and
retraction policy.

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

For [adjacent open shelves](../crates/chipwise-roughing-adapter/src/native/shoulder.rs),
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

The [planner](../crates/chipwise-roughing-adapter/src/native.rs) can reorder a continuous,
nested pocket over part of its height. For direct depth-first cuts, it checks
the reachable targets of the reordered levels against the actual stock up to
the blank top. The [coverage test](../crates/chipwise-roughing-adapter/src/native/taper.rs)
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
