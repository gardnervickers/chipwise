# Chipwise CAM core

The framework plans in the right-handed part frame. Distances are in mm,
feeds are tool-tip speeds in mm/min, time is in seconds, and angles are in
radians. Tool axes point from the tip toward the spindle.

## Charts and patterns

A chart maps coordinates to offset levels. Positive depth moves toward the
tool. A plane uses its rigid frame's first two axes for chart coordinates
and moves along its oriented normal. A cylinder uses axial position and
arc length at its reference radius. Depth changes the radial distance to
`r + depth`, and the nominal axis is radial and outward. The inverse uses
the arc branch `[0, 2πr)` and the seam on the axis itself. Use
`Chart::unwrap_near` to map a periodic point into the nearest branch.
`lift_polyline` takes continuous coordinates, which can cross any number
of seams. Cylinder subdivision uses the bound
`(r + depth) × angular_span² / 8` on the distance to the interpolated
chord. A plane lifts each original segment exactly. `SurfaceChart` is a
future implementor.

The metric maps local chart displacements to part-frame lengths through
a symmetric quadratic form. The plane metric is the identity. On a
cylinder, the axial stretch is one and the arc stretch is `(r + depth)/r`.
`ParallelLines` uses the perpendicular distance between lines in this
metric to set the row separation at the chosen depth. It clips the rows
to the filled region, including holes and circular boundaries. An
explicit positive extension grows each clipped end along its line.
The chart's finite domain provides a fallback region. The reusable
pattern requires a uniform metric at the chosen level.
`TraceCurve::new` follows continuous chart coordinates as supplied,
including edges longer than half a turn. Use `TraceCurve::shortest_wrap`
for sampled periodic data whose successive points should take the
nearest branch. The first point retains its supplied branch.

Patterns return cutting passes in travel order with stable operation-local
IDs. Traverse moves come from the linker.
They can supply a continuous chart polyline, a part-frame guide already
placed at its depth floor, or explicit tool poses. An explicit pose
source supplies its own motion intent, feed, attribution and contact
where known. It bypasses chart lift, policy evaluation and contact
location. Reachability, pose checks, swept clearance and swept gouge
still apply. Patterns can poll the shared cancellation token.
Feeds are already part-frame tool-tip speeds. For timing a chart
displacement in a pattern, convert its length with the chart metric.
Canonical moves use their resolved part-frame tip geometry and the
programmed feed.

## Axis requests and machine reachability

All policies use part-frame axes pointing from the tool tip toward the
spindle. `Fixed` requests an exact direction. `ChartNormal` requests the
chart's outward direction and permits projection. The other policies are
available through the same object-safe `AxisPolicy` interface.

`PassPoint::pass` carries the original pass ID, depth and travel hint.
`guide_parameter` is distance along the original lifted guide. At ordered
rechecks it is the exact value reported by `ResolvedPass`, even on a split
piece. `previous_axis` is absent during the guide vertex and refinement
probe evaluations. In the ordered contact and clearance recheck it is the
last accepted axis in the current piece, after any split already applied
and before evaluating the incoming chord. During smoothing, policy queries
use the preceding axis from the checked field before smoothing. These
rules are independent of the order in which worker threads evaluate other
pieces. `AxisCtx::env` exposes the part BVH, clearance scene, and admissible
axes through shared references. `TiltAway` uses the same clearance scene.

| Policy | Request |
| --- | --- |
| `LeadLean` | Project the signed feed tangent into the plane perpendicular to the witness normal `n` and normalize it to `f`. Rotate `n` right-handedly by lead about `n × f`, then right-handedly by lean about the original `f`. Positive lead points the spindle forward. Positive lean points it toward `f × n`. Use the chart normal before contact. A parallel feed requests the unrotated normal. |
| `TowardPoint` and `FromPoint` | Normalize `target - tip` or `tip - target`, respectively. Use the guide before the first locate and the chart normal at coincidence. |
| `TowardCurve` and `FromCurve` | Use the nearest point on the part-frame polyline as the target. Equal distances favor the earliest position along the polyline. Use the same tip estimate and coincidence behavior as for point targets. |
| `NormalToAxis` | For rotary direction `a`, normalize `(a × n) × a`. Use the projected chart normal in the absence of a witness or if `n` is parallel to `a`. If that projection also vanishes, use the first deterministic perpendicular to `a`. |
| `Ruled` | Request the source's unit ruling at the original lifted guide distance. The ruling is exact. |
| `Interpolated` | Slerp on the shortest arc between keyed axes at constant angle per mm of original lifted guide distance. The end keys extend outward. The constructor rejects non-increasing parameters and consecutive antipodes. In-range keys become guide vertices. |

`Admissible`, `AzimuthRange`, and `Projection` are re-exported from
`chipwise-kinematics`. The CAM trait `AdmissibleAxes` also accepts custom
sets. A great-circle pole uses the first vector of the normal's deterministic
orthonormal pair. A restricted cone uses the lower azimuth at a pole. A union
uses the first minimizer. An empty set reports infinite projection error.
Use `MachineAdmissible { model, setup }` for the exact nearest axis, including
skewed rotary chains with limited travel whose `Admissible::for_machine`
descriptor can be a containing band. It also supplies setup and joint limits
to smoothing. Machine lowering still selects the branch and verifies complete
controller motion.

The precedence order is primary policy, collision avoidance, operation tilt
limit, then machine limits. Wrap a policy with
`AxisStack::new(&policy).max_tilt_from(reference, radians)?` to add a spherical
cone about a fixed part-frame reference. The first contact solve uses the
constrained primary pose. When it is blocked, proposals pass back through the
cone and the machine projection. The changed pose is re-located and checked
again. The machine can move an axis outside the operation cone when the
constraints disagree. An exact request that would leave its orientation
share at assembly reach fails with a part-frame location. An exact axis can
still be lifted without changing its direction.

For guide passes, `ResolvedPass::axis_decisions` has one entry per pose.
Each `AxisDecision` gives the primary request, the collision proposal before
axis limits, the final axis and its angular departure from the request, and
the highest-precedence constraint that changed the direction. Smoothing
updates the final direction and error while retaining the pre-smoothing
constraint attribution. An explicit pose source has no policy decisions.
These fields are additive in the serialized result.

## Shared pipeline

1. Generate ordered passes and lift chart polylines. Record the certified
   lift error under `Tessellation`. The supplied mesh represents the
   design geometry for contact and clearance.
2. Request and project guide axes. Charts push the feed direction through
   the lift at each probe. The plane and cylinder provide analytic
   tangents, so a straight chart edge retains its smooth tangent through
   tessellation and across a periodic seam. A part-frame guide estimates
   tangents from the neighboring chords. Turns of at most 20° use a
   shared bisector and spherical interpolation along the adjacent edges.
   This treats shallow turns as samples of a smooth curve. Open ends use
   their one-sided directions. Sharper vertices preserve both tangents.
   When the two projected axes differ by more than the orientation
   share at assembly reach, the guide splits with `SplitReason::AxisCorner`.
   Each side keeps its own axis, and the linker checks the connection.
   Smaller axis changes share a midpoint direction. Its endpoint error
   is included in the policy residual. When the projected axes coincide,
   corner handling leaves the original vertex unchanged.

   Reject an exact projection when the linear change at reach exceeds
   the orientation share. Probe each edge at one-quarter, one-half, and
   three-quarters and bisect until the projected policy matches spherical
   interpolation within its allocation. The default is half the
   orientation share. An edge next to a blended corner reserves extra
   room if needed for the endpoint residual. The depth cap returns
   `ToleranceNotAchievable` for an unresolved policy interpolation.
   Flexible retargeting changes the requested trajectory before contact.
   The maximum projection angle is returned in
   `ResolvedOperation::max_projection_error_rad`.
3. Locate tool contact by descending along the projected tool axis, from a
   support bound above the part and stock to the guide's depth floor.
   A contact-dependent policy uses the locator's witness normal or tip.
   At a new point, normal-based policies start with the chart axis or an
   available neighboring estimate. Point and curve policies can start from
   the guide-to-target request. Each iteration requests an axis, applies the
   cone and machine limits, and re-locates if the change at assembly reach
   exceeds one eighth of the orientation share. Four unsuccessful iterations
   return `ToleranceNotAchievable` at that sample. Later adaptive samples
   use their current witness as the starting estimate. A faceted surface
   with an axis field that jumps at contact can exceed the iteration or
   interpolation budget.

   Adaptive contact receives fixed or per-vertex axes. Record the maximum
   **certified** chord bound under `Contact`. For `Orientation`, add the
   maximum accepted exact projection displacement and the maximum policy
   residual from probes and shared corner axes on accepted guide edges to the locator's certified orientation
   bound. A moving-axis guide gives the locator only the share remaining
   after the first two terms. The operation records the largest such sum
   across passes. The policy term measures its probes. Arbitrary policies
   can vary between probes, so they should describe smooth fields along
   each guide or supply their breakpoints. Split at each `Transition` and
   `Unresolved` interval, carrying the reason and any reported height jump
   for the linker.
4. Check pose gouge and assembly clearance, then require a clear swept
   certificate for each retained chord. Certify swept gouge as well for
   explicit poses and changed chords. `Trim` drops blocked poses or chords and splits
   the pass at those positions. `Fail` returns a location-bearing error.
   Pieces without a cutting chord are discarded. Material in
   `Transition`, `Unresolved`, and `Trim` gaps is left uncut by the pass.
   Call `pipeline::resolve` to see the retained `ResolvedPass` pieces,
   their pass IDs, adjacent split reasons, and gaps in `guide_parameters`.
   The parameters remain distances along the original lifted guide.
   Both sides of an axis corner can share the same guide distance.
   A fully discarded pass has no retained piece for its ID. An operation
   with no retained motion reports `RegionEmpty`. The caller supplies a
   scene containing the part at the operation's allowance and the
   relevant non-cutting obstacles.
5. Optionally smooth each checked piece with
   `plan_with_options` or `resolve_with_options` and a
   `SmoothingOptions { max_turn_per_mm }`. The piece's original split
   endpoints and guide parameters carry through. Explicit pose geometry,
   lifted sample axes, and exact policy axes are pinned.
6. Link and validate the operation. The linker receives ordered checked
   pieces with stable pass IDs, direction hints, depth, contact witnesses,
   guide parameters and split reasons. Validation uses the assembly reach as its axis
   lever. Fitting and post rounding have no use recorded in this increment.

The pipeline runs independent passes concurrently. Results, failures and
tolerance maxima reduce in pass order, and progress is delivered from the
planning caller. Cancellation is checked between queries. An in-flight
contact or sweep query completes before the next check.

`DirectRetractLinker` is the toy strategy and test placeholder for
WP-15. It retracts and enters along the adjacent pass axes, checks direct
traverses at clearance against the stock bound, and requires swept
clearance and gouge certificates for its connectors. For an orientation
change it emits a checked part-frame `Reposition` request. Machine lowering
must still check the actual motion it chooses for the request. The
placeholder can reject a traverse that needs a different route or entry.
WP-15 owns production linking and ordering. Supply the incoming WP-13
`StockView` snapshot to `PlanEnv::stock` whenever remaining stock can extend
outside the part's support envelope. The direct linker uses the corners of
the stock distance source's part-frame bounding box as a conservative
enclosure. This can raise a traverse above the minimum clear height for an
oblique mounting. A stock-bound query error stops clearance planning.

## Clearance scene

Register the finished part with `ClearanceScene::add_part`, using the
operation's machining allowance. Supply the same scene to `PlanEnv` for
pose checks, collision recovery and smoothing. When there is in-process
stock, register its mesh or the snapshot's `distance_source()` as
`ObstacleKind::Stock`. The stock may contact cutting surfaces. The
`PlanEnv::stock` slot separately provides the snapshot to patterns and
the conservative bound to the direct linker.

Fixtures and fixed machine bodies are optional. Register vise jaws,
chucks and clamps as `ObstacleKind::Fixture` meshes in the part frame.
Use `ObstacleKind::Machine` for bodies static in that frame, such as a
rotary table face that turns with the part. Both kinds are checked
against the full assembly. Obstacle names are diagnostic labels. After
successful recovery, `AxisDecision::collision_obstacle` reports the kind
associated with the smallest failing assembly margin lower bound at the
blocked pose. Equal bounds keep scene order. Cutting-only gouge reports
`Part`. The field is omitted for an ordinary clear pose.

Leave `PlanEnv::pose_obstacles` as `None`. It reserves a provider for bodies
that move relative to the part, including spindle housings, trunnion cradles
and heads. Planning rejects a supplied provider with a clearance-stage
`PlanError` until pose-dependent clearance is supported.

## Collision recovery

Set `OpInput::collision_response` to one action or a borrowed
`CollisionResponse::Sequence(&[...])`. For example, try `TiltAway` before
`Lift`, then `Trim`. The chain ends at the first certified result or at
`Trim` or `Fail`. Exhausting the chain fails at the blocked location.

- `TiltAway { max_tilt, directions }` visits eight evenly spaced
  angular radii up to `max_tilt`. Each ring uses `directions` equally
  spaced azimuths, starting from the projected feed tangent when
  available. The operation and machine projections filter the candidates
  and the search tests distinct final axes in order of distance to the
  primary axis. It re-locates each trial, keeps the closest checked
  candidate within the discrete search, and checks its pose and adjacent
  cutting chords. Both adjacent contact chords must certify and record
  their contact deviation. An uncertified incoming chord can advance the
  search or the fallback chain. Trim can split at an uncertified chord
  and retain the clear tilted pose. Larger direction counts improve
  azimuth resolution.
- `Lift { max }` tries increasing displacements along the current tool
  axis. A coarse scan can find a clear interval below an obstructed upper
  pose. Bisection refines a sampled clear bracket to the contact tolerance.
  A higher checked displacement can be needed to certify the incoming
  chord. Narrow clear intervals between probes can be missed. The output
  clears the contact witness and stores the axial lift in mm in
  `ResolvedPass::off_contact`. An empty vector means no lift. Otherwise
  entries align with `samples`, with `Some(distance)` marking intentional
  leftover. This distance measures the shift along the axis.
- `Trim` and `Fail` also handle a blocked or unresolved swept chord.
  `Trim` creates a piece break. The linker must treat both sides of that
  break as independent checked endpoints and verify any intervening move.

WP-15 can use `AxisDecision::final_axis` and the sample as the actual link
endpoint. The primary request and the collision proposal are diagnostic
orientations. A lifted pose remains a checked pass endpoint, with intentional
leftover and no witness for a contact-based lead tangent.

## Smoothing and certification

The solver works on one piece at a time. Two light, arc-length-weighted
spherical averages reduce high-frequency noise. Alternating pairs then share
only the correction needed to meet the turn limit. Machine-rate violations
relax the affected neighborhoods in unwrapped joint space. Each trial is
projected through the operation cone and then the admissible set. Rejected
poses back off toward their original axes. The admitted values act as soft
anchors while the solver reprojects their neighbors at the new tip spacing.
Exact axes remain pinned. A zero turn limit explicitly requests a constant
axis.

The geometric bound is the angle between successive axes divided by the
distance between their resolved tips. For a `MachineAdmissible` environment,
the original arriving feed sets each chord duration from its tip length.
Inverse solutions at endpoints and midpoints follow a continuous branch and
unwrapped winding. The solver checks all specified linear and rotary speeds
from the half-chord joint deltas and accelerations from the change of those
velocities over the interval between their midpoints. A small part-frame turn
can use substantial rotary travel near a pole. The solver retains the feed
and reports the failing sample when these constraints cannot be met. The
rate certificate covers this sampled branch and starts within the piece.
Controller interpolation, branch selection during lowering, and acceleration
through links or from rest remain downstream.

**Gouge beyond the Contact share never increases. Pose gouge never
increases beyond numerical comparison tolerance.** Smoothing re-locates a
changed pose and compares witnessed depth at a tight 0.00001 mm gouge
query resolution. The allowed difference uses the larger of that
resolution and the locator's numerical tolerance, which is capped at
0.000001 mm. Independently, the absolute pose gates require certified
collision clearance and a gouge lower bound within the total machining
tolerance.

Clearance witnesses use one third of the Contact share as their query
resolution and comparison allowance, or 0.001 mm with the finishing
budget. The retained pose margin must be at least the smaller of its
original value and the operation's `clearance_margin`, less that
allowance. Every changed chord must still have a clear swept assembly
certificate.

The solver looks up baseline pose measurements only when a candidate
needs a relative comparison and caches them across retries. A candidate
whose certified gouge bound fits the numerical allowance already passes
the relative depth comparison. Chord checks run on rate-feasible fields.
Unchanged chords reuse their existing checks and a revised pose invalidates
its neighboring chord certificates.

Changed chords also require a swept gouge certificate at the Contact
share, with no extra penetration allowance. This keeps their depth
within the larger of the original depth and the Contact share while
respecting the Contact stage cap. Dense verification samples chord
depth at 0.001 mm query resolution and checks the depth limit directly.
The certificate's upper bound on
penetration is recorded under Contact along with any deviation from
the re-located contact path. Contact verification combines each adaptive
subinterval's certificate with its endpoint residual and can retry at
a smaller inner budget. Only the final accepted chords contribute
their bounds. Deliberately retargeting a flexible axis incurs no
separate orientation charge. Its certified chord interpolation error
still counts.

## Verification

The integration test helpers under `tests/toy/` exercise canonical
validation with reach, dense gouge sampling, pose and swept clearance,
stock-box traverses, analytic leftover, deliberate failures and
repeatable output across Rayon pool sizes. The rotated analytic coupons
and wrapped trace use the same pattern and pipeline interfaces. The
helpers operate in the part frame. Lowering, posting and the simulator
are separate generality-gate slices.

The ignored timing tests print stage progress and host load. Use
`whole_mold_raster_timing` for the complete 110 × 80 mm raster and
`mold_window_raster_timing` for a square window on the same mesh.
Select a rotation with `CHIPWISE_TIMING_ORIENTATION=up|tilted`, a window
side in mm with `CHIPWISE_MOLD_WINDOW_MM`, or a Rayon pool size with
`CHIPWISE_TIMING_WORKERS`. The whole-mold test defaults to 14 workers.

```sh
nix develop -c cargo test -p chipwise-camcore --release --test toy_timing -- whole_mold_raster_timing --exact --ignored --nocapture
```

`sample_mold_swept_clearance` compares the same 1 mm chords in both
orientations. Both orientations certified the six chords at two pose
evaluations per chord and a 40 mm sampled clearance. The unrotated
chords used the Cartesian separating-plane shortcut and visited zero
candidate triangles. After the rigid rotation, padded world AABBs
admitted roughly 103,000–116,000 candidate triangles per chord. Most of
the extra time was spent in the triangle callbacks. WP-12 can address
this upstream with a tighter orientation-aware separation or candidate
query.
