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
`ChartGeometry::unwrap_near` to map a periodic point into the nearest branch.
`lift_polyline` takes continuous coordinates, which can cross any number
of seams. Cylinder subdivision uses the bound
`(r + depth) × angular_span² / 8` on the distance to the interpolated
chord. A plane lifts each original segment exactly.

A custom planning chart implements `chipwise_geom::ChartGeometry` for its
coordinate map, lift and metric, then `chipwise_camcore::chart::Chart` for certified
polyline lifting and the optional nominal-axis override. Stock and retained-
part contact accept the same chart through its geometry trait. A chart can
supply conservative lift bounds for curved contact fibres. The plane and
cylinder also expose their analytic geometry so those consumers can select
specialized calculations.

The metric maps local chart displacements to part-frame lengths through
a symmetric quadratic form. The plane metric is the identity. On a
cylinder, the axial stretch is one and the arc stretch is `(r + depth)/r`.
`ParallelLines` uses the perpendicular distance between lines in this
metric to set the row separation at the chosen depth. It clips the rows
to the filled region, including holes and circular boundaries. An
explicit positive extension grows each clipped end along its line.
The chart's finite domain provides a fallback region. The reusable
pattern requires a uniform metric at the chosen level. Constant skew
metrics are supported. Physical center offsets use the full quadratic
form. A bound along one lifted line cannot certify spacing across a
varying level.

For a custom nonperiodic chart with a varying metric, provide level
polylines at physically chosen stations with `Pass::chart_polyline` and
`Projection::CheckOnly` or `CheckOnlyAnalytic`. Use chart contours with
`Center` and zero offset or clearance. The resolver partitions each line
against the original contours before the certified lift. Rejected
intervals advance the guide clock and never become cutting pieces.
The lift certificate bounds the actual chords relative to the accepted
source path. It gives no authority to relocate the tip onto another
surface or infer a projected cutter footprint.
`TraceCurve::new` follows continuous chart coordinates as supplied,
including edges longer than half a turn. Use `TraceCurve::shortest_wrap`
for sampled periodic data whose successive points should take the
nearest branch. The first point retains its supplied branch.

Patterns return cutting passes in travel order with stable operation-local
IDs. Traverse moves come from the linker. A pass can supply a chart path,
a part-frame guide already placed at its depth floor, or explicit tool
poses. An explicit pose source supplies its own motion intent, feed,
attribution and contact where known. Use `SolverAxes` when the strategy
solves orientation and contact together, or `Fixed` to require every
supplied direction to agree within 1e-9 radians. A mixed guide and pose
pattern can use `Fixed` for both. Guide policies such as `LeadLean` require
a guide at every pass, and `SolverAxes` rejects guides. Incompatible inputs
produce `plan.axis_policy_conflict` at the offending point. Prepared streams
and hole cycles check the supplied axis too. Explicit poses skip chart lift
and contact location. Reachability, pose checks, swept clearance and swept
gouge still apply. Patterns can poll the shared cancellation token.
Feeds are already part-frame tool-tip speeds. For timing a chart
displacement in a pattern, convert its length with the chart metric.
Canonical moves use their resolved part-frame tip geometry and the
programmed feed.

### Curve passes and tabs

`Pass::Chart` takes a `ChartPath` with connected `Seg2::Line` and
`Seg2::Arc` segments in continuous chart coordinates. Connect periodic
segments in the same unwrapped branch. An arc with equal endpoints
represents a full circle. `Pass::chart_polyline(info, polyline)` produces a
constant-depth line path, as used by `ParallelLines` and `TraceCurve`.

The pass depth is the default for the whole path and the nominal depth for
linker ordering. Supply `ChartPath::depths` to set the signed depths at
both ends and every join, with one more depth than segments. Depth
interpolates linearly in chart arc length on each segment.
`ChartPath::intent` provides one optional kind and feed override per
segment. The pass kind and the operation feed for the effective kind are
the defaults. Use `MoveKind::Lead` for a pattern-supplied lead. Lead
geometry supplied by the pattern is checked with the rest of the pass.

`ContourPath` wraps a `Contour2` in a single chart pass and optionally
subdivides segments at tab boundaries. `Tab::at` is the center of the
full-height span measured from the start in chart arc length. `length`
is the length at full height and `ramp` is the length on each side where
the depth changes linearly. `height` is positive relative to the nominal
pass depth. Ramps receive `MoveKind::Ramp` and keep the original line or
arc geometry in chart coordinates. The tab and both ramps must fit the
open contour, and tabs including ramps can touch at their bases. Tabs on
a closed contour can cross its start. Use `CheckOnly` when the contour is
already a cutter-offset tool-tip path and the plateau must retain its
programmed depth.

### Geometry selection

`select::Selection` is the serializable geometry selection for one operation.
The default selects the whole part. A job adapter can attach a selection to
any existing `OpInput` before passing it to a strategy, resolver or linker.
Use the same attached input for resolution and linking.

The whole-part default bypasses region derivation, avoid-scene construction,
and the selection checks in the sample and chord loops. An active selection
shares its derived region across passes at the same nominal chart level.

```rust,ignore
let selected = job.with_selection(&selection);
let input = selected.as_input();
let linked = chipwise_camcore::pipeline::plan(&input, &mut env, &linker)?;
```

A target can name part faces by their mesh `FaceId`. The framework supplies
their silhouette to the pattern when no explicit containment is selected.
Contact location and gouge checks still query the complete part. The pattern
receives the filled result through `PatternCtx::region`, including any
explicit `OpInput::region` intersection. Patterns that draw their own geometry
also receive sample and chord checks against the containment masks.

Containment accepts closed chart contours, closed part-frame polylines, and
silhouettes of the selected faces, whole part, or incoming stock. Chart
contours use continuous coordinates. A cylinder loop can cross the seam using
coordinates on either side of zero or one period. Part-frame loops are
unwrapped edge by edge. A finite chart domain or explicit region supplies the
working area for an exterior-only selection.

Projection uses `ChartGeometry` for the inverse map, branch selection, and
the analytic plane or cylinder description. Selection subdivides inverse
cylinder edges, tiles complete facets and contours, and unions silhouettes.
The shared chart API supplies point mappings and forward-lift bounds. A
part-frame projection that reaches the cylinder axis or cannot safely
tessellate a curved facet reports a geometry error.

| Tool mode | Boundary offset in mm at the pass level | Allowed center location |
| --- | --- | --- |
| `Center` | Extra offset | Inside or on the shifted boundary |
| `Inside` | Extra offset − cutter footprint radius | Inside or on the contracted boundary |
| `Outside` | Extra offset + cutter footprint radius | Outside or on the expanded boundary |
| `On` | Extra offset | Along the shifted contour |

Positive offsets expand the filled boundary. Containments combine by
intersection. `On` supplies the trace to `Pattern::generate_on`, whose default
follows the first `On` boundary at the operation depth. The resolver clips
those passes against every other constraint. Contour strategies can override
the hook for their pass levels and motion intent. Use `CheckOnly` to follow
an already compensated center line directly.

Pattern generation offsets by the maximum radius of the cutter profile.
For an axis normal to a plane, this is the exact radius of the full projected
cutter. It also bounds a cutter pointing radially outward from a cylinder
when the tip is on the nominal level and the cutter extends toward the
spindle. For a ball, bull or tapered cutter it can be larger than the
radius at the actual contact height. This makes an `Inside` pocket smaller
and an `Outside` keep-out larger than a slice at that height would require.

A single slice radius requires the boundary height and the actual tip height
along an aligned cutter axis. A chart loop or a silhouette supplies no
boundary height, and a projected part loop may span several heights. The
nominal pass depth can be a locator floor, and tabs or authored poses can
change tip height within a pass. The selection therefore applies to the
projected cutter footprint across its full axial extent.

Tilt projects some of the cutter's axial reach sideways. A rotary tip off
its nominal level also changes the angular scale. For `Inside` and
`Outside`, the resolver bounds the full cutter projection at the actual
tip and axis and certifies its sweep against the boundary within the
tessellation budget. A span that cannot be certified splits the pass.
`Center` and `On` constrain the tip, and `On` uses only the authored offset.
The edge certificate uses an analytic plane or cylinder and a uniform
level metric.

The cylinder metric converts offsets to physical lengths at the nominal depth.
Offsets preserve circular arcs on isometric levels. An anisotropic
cylindrical level tessellates circular segments within the budget when the
scaling makes them elliptical. The framework derives the pattern region at
the operation depth and checks each pass at its own nominal depth.

| Avoid geometry | Pattern region | Cutting, lead and link checks |
| --- | --- | --- |
| Part faces | Subtract the silhouette expanded by cutter radius and clearance | Cutting surfaces maintain the specified clearance from both sides of the selected faces |
| Closed solid volume | Subtract the silhouette expanded by cutter radius and clearance | Every surface of the assembly maintains the specified clearance from the solid |
| Chart loop | Subtract the loop after applying its signed tool offset and adding clearance | Exclude that area from cutting passes. `Outside` also checks the actual projected cutter footprint. |

Avoid zones belong to an operation. Fixtures belong to the setup clearance
scene and protect the whole assembly. The resolver checks physical avoid
zones at poses and across swept chords, independently of the projected
shadows. Blocked poses go through the configured collision response chain.
An isolated blocked chord is split or reported according to that chain's
terminal action. Both linkers check physical avoid zones in their route and
entry/exit moves. A failed route or pose can report the zone name and the
tool-tip location in part-frame mm.

Slope limits compare the witness normal with the outward chart normal.
Height limits use the witness's signed chart depth, or the tool tip for a
`CheckOnly` pass. Ranges include both endpoints. A located face selection
requires a witness on a selected face. A tip-only pass uses the target
silhouette, or the explicit containment when selected. A slope limit
requires a witness normal. A failed sample ends the piece before that
sample. The next surviving run starts a new piece, with no cutting chord
across the gap. For target, slope or height selection, the resolver drops pieces
shorter than twice the Contact tolerance share, with a 0.001 mm minimum.
Located passes with those filters use an initial sample pitch of at most
0.25 mm before adaptive refinement and retain linear cutting chords.

For a typed contact track on an analytic plane or cylinder, each linear
witness run must satisfy the limits throughout. On a cylinder the radial
minimum and the alignment of the outward radius with the projected facet
normal can occur at different points. The resolver tests both and brackets
each limit on the corresponding monotone intervals. It intersects those
crossings with the eligible trim spans. A fixed-axis translation with
unchanged contact support can insert stations directly. A moving-axis
guide can instead request subdivisions from the locator near a boundary.
Both children must independently certify. An exhausted request leaves an
unresolved trim break. Explicit varying poses without a guide supply no
intermediate pose law. Every resulting chord still owes the contact and
clearance checks. A source rim needs its whole deviation envelope to
satisfy the limits. A custom chart without an analytic level model cannot
certify these limits between witnesses.

For WP-21, read the resolved `PatternCtx::region` to generate pocket or boss
contours and use `generate_on` to customize a selected trace. For WP-25,
generate finishing passes from the same region and let the resolver apply
the contact limits. A strategy that creates a child `OpInput` with a new
pattern should attach the parent `job.selection()` to the child before
calling the shared pipeline.

### Contact projection

Set `OpInput::projection` as the default and use the `projection` field on
`Pass::Chart` or `Pass::Guide` to override it. The contact direction points
toward the start of the locate line. The axis policy still determines the
tool's spindle direction.

| `pipeline::Projection` | Guide interpretation |
| --- | --- |
| `ToolAxis` | Locate along the selected tool axis. This is the default mode. |
| `Fixed(direction)` | Locate along one unit direction in the part frame. |
| `PerVertex(directions)` | Supply one part-frame unit direction per original chart vertex or retained polyline vertex. Adjacent directions interpolate along their shortest spherical arc and must be non-antipodal. |
| `ChartNormal` | Use the chart's outward normal at each guide vertex. For a part-frame guide, look up the chart location by inverse mapping. |
| `CheckOnly` | Use the guide as the tool-tip path for floors, pre-offset profiles or waterline loops. Run axis selection, reachability, pose and swept checks, and optional smoothing. |

`CheckOnly` keeps the supplied geometry through policy and collision
rechecks. Tilt recovery can change the axis at the same tip. When an
action would require an axial lift, recovery continues to the next
configured action. Use `Trim` to keep the certified pieces or `Fail` to
report a blocking location.

### Arc preservation

For `CheckOnly` with constant axis, a plane chart arc lifts to an
analytic part-frame `Curve3::Arc` at constant depth or a
`Curve3::Helix` at changing depth. The chart plane and its normal
determine the curve at any part orientation. The constant-axis span
separately specifies the spindle direction. The orientation stages
sample the guide and use the Tessellation share for line chords where
the axis varies and for lifts on the cylinder chart. Chart extensions
can expose an analytic `Chart::offset_model` to support curve and
varying-depth lifts.

The resolver and both linkers sweep curved chords along the actual arc
or helix for assembly clearance and cutter gouge. A curved interval's
tip travel bounds displacement during the sweep. Each linker emits
the retained curves in constant-axis spans and uses lines for a
resolved piece with no curve data. The arriving samples carry the
kind and feed for those moves.

Located passes use line chords by default. Set
`OpInput::fit_located_arcs` to try arc fitting on constant-axis
runs within each checked piece after smoothing. Runs keep the motion
kind and feed boundaries, and splits remain separate. The fitted
geometry must pass swept checks. Accepted deviations are recorded
under `Fitting` in `ToleranceUse`.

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
| `LeadLean` | Project the signed feed tangent into the plane perpendicular to the contact normal `n` and normalize it to `f`. Rotate `n` right-handedly by lead about `n × f`, then right-handedly by lean about the original `f`. Positive lead points the spindle forward. Positive lean points it toward `f × n`. Use the chart normal before contact. A parallel feed requests the unrotated normal. |
| `CurvatureMatched` | Align the barrel's effective cutting curvature across the pass while controlling its contact position on the active arc. Use lead/lean on ball and bullnose cutters. |
| `TowardPoint` and `FromPoint` | Normalize `target - tip` or `tip - target`, respectively. Use the guide before the first locate and the chart normal at coincidence. |
| `TowardCurve` and `FromCurve` | Use the nearest point on the part-frame polyline as the target. Equal distances favor the earliest position along the polyline. Use the same tip estimate and coincidence behavior as for point targets. |
| `NormalToAxis` | For rotary direction `a`, normalize `(a × n) × a`. Use the projected chart normal in the absence of a witness or if `n` is parallel to `a`. If that projection also vanishes, use the first deterministic perpendicular to `a`. |
| `Ruled` | Request the source's unit ruling at the original lifted guide distance. The ruling is exact. |
| `Interpolated` | Slerp on the shortest arc between keyed axes at constant angle per mm of original lifted guide distance. The end keys extend outward. The constructor rejects non-increasing parameters and consecutive antipodes. In-range keys become guide vertices. |

### Accessible orientation

Set `OpInput::policy` to `Accessible { primary: &lead_lean, options }` to
search for another cutting axis when the primary field cannot clear the
assembly or satisfy the orientation constraints. Use
`MachineAdmissible { model, setup }` in `PlanEnv` to include the mounted
machine's rotary travel and inverse branches. The standalone
`intersect_access_map` and `Accessible::solve` APIs also accept geometric
`Admissible` sets, including fixed axes and single rotary circles.

The resolver locates the primary guide as usual. It preserves the original
field and output when all sampled primary poses are clear and reachable
and the primary transitions satisfy the accessibility limits. Otherwise
it builds maps at the located contact points with the original relative
tip offsets. A direction enters the graph after a map cap or exact sample
certifies it, or after a direct check certifies the unchanged primary pose.
Any machine projection must itself be certified at the projected
direction. The resolver re-locates each proposed direction and checks its
resulting pose against the full clearance scene and any physical avoids.
The pipeline checks the changed chords again for contact deviation, gouge,
machine admissibility and swept clearance before linking. Optional
smoothing re-locates and rechecks its changed poses and chords.

Each layer contains candidate directions from the map's centres and their
projections. The graph also tries the exact requested axis when certified.
Node cost is angular deviation from the primary request. Edge cost combines
tool-axis turn and rotary-joint travel from the machine's inverse branches.
The hard turn limit uses both guide arc length and tip chord length. The
dynamic program minimizes this cost within each uninterrupted run and
restarts after a refused sample or edge. Stable candidate ordering resolves
equal costs. The default search considers up to 32 directions per sample
within 60 degrees of the primary request and limits turn to 0.25 radians per
mm. `AccessibleOptions::map` configures the separate normal cone, angular
resolution and numerical tolerance. Exact policies constrain the search to
their requested axis.

The certificates assume a fixed part-frame scene and assembly during
planning. The finite candidate set and sampled reachability checks can miss
a narrow free passage. Joint costs guide the choice of field. Continuous
joint winding, travel and timed joint-rate checks apply through the
machine's lowering and the optional rate-aware smoother. The range of
certified cutting pieces and the located reasons for gaps are available in
`ResolvedOperation::access_refusals`. Refusals distinguish no clearance
certificate, no reachable candidate or transition, and a turn-rate gap.
`PlanErrorKind::AccessiblePath` carries the first refusal when no cutting
piece survives. `resolve_with_stats` records map work and stage time.

### Contact-normal references

`PassPoint.contact_normal` normally uses a Phong-style reference on the
mesh. The resolver prepares angle-weighted vertex normals once for the
operation and shares them across the passes. Each corner belongs to a fan
of coherently wound triangles connected across smooth edges. An edge
between two triangles is smooth when its dihedral is below
`PlanOptions::contact_normal_crease_rad`, which defaults to 30 degrees.
Boundary, inconsistent, nonmanifold and sharper edges never join fans.
The policy normal is the normalized barycentric blend of the triangle's
three fan normals at the contact witness. On an edge it uses the two edge
normals, and at a vertex it uses the contacted triangle's fan normal.
Both sides of a smooth edge therefore share the same reference there.
At a crease, separate fans supply the one-sided references. If a crease
ends at a vertex and the incident triangles reconnect around it through
smooth edges, both sides share the endpoint normal. An isolated sharp
edge with such a reconnection at both ends needs an additional vertex
along the edge for this vertex-based field to represent its jump.

The cutter-surface normal remains available on the locate result. Its
opposite supplies the policy fallback when a smoothed reference is
unavailable or faces away from the cutter. Setting the crease option to
`None` uses this fallback wherever a verified source normal is unavailable.
Gouge and clearance still use the cutter profile and mesh. Slope selection
and the published contact witness still use the winding or feature
pseudonormal, since slope limits describe the part and its selected surface.

On a tessellated sphere, even the cutter normal can turn steeply as a
function of the guide position. For a ball of radius `r`, the programmed
tip is the ball center minus `r` times the spindle axis. Across a convex
facet edge the center moves by `r` times the change in cutter normal.
Lead and lean rotate the spindle at the same time. On a shallow slope,
these two displacements can nearly cancel or reverse in chart projection.
The normal then turns through a finite angle over a very short guide
interval. The parallel dome showed this away from the apex with a constant
chart feed tangent. Quarter-point residuals exceeded the orientation
allocation even where the midpoint policy solve converged. The
short-interval cutoff treated those transitions as discontinuities,
breaking a continuous raster row into pieces.

For ball-nose contact on an outward spherical source face, `LeadLean`
prefers the analytic radial normal at the located ball center. The planner
checks the winding and bounds the radial deviation over every triangle of
the source face. It debits that bound from the remaining tessellation share.
This preserves the exact source axis reference where supported. Absent or
out-of-budget spherical metadata, non-nose contact, and trim features where
the incident sources disagree use the prepared mesh reference.

Orientation interpolation and the final policy recheck use the selected
normal reference and the original orientation allocation. The smoothed
reference also reports a separate bound on its angular difference from
the mesh facet normal in `ResolvedOperation::smoothed_normal_facet_bound_rad`.
For each triangle, the cone around the facet normal containing all three
corner normals also contains their nonnegative blend when the cone
half-angle is below 90 degrees. Its half-angle is the maximum of the three
corner deviations. At or above 90 degrees the bound uses π. The operation
reports the largest of these bounds over the prepared mesh.
A mesh without source derivatives cannot bound the difference from the
underlying CAD normal from facet positions alone. The angular diagnostic
measures the finite change of reference from the tessellation. The
orientation budget certifies the requested axis field about that
reference. The mesh remains the geometric reference for contact deviation.

The contact sampler also subdivided the dome heavily after the axis field
was smooth. It bounded the motion of an enclosed ball using the rotation
radius of the whole cutter when proving the lower contact bracket. A
ball's shape is rotation invariant. The lower-bracket proof now uses the
chord between its endpoint centers and shrinks the ball by a bound on the
center path's deviation from that chord. The upper bracket and role
checks still cover the whole swept cutter.

### Circle-segment finishing

`CurvatureMatched::new(contact_fraction, fallback)` interprets a barrel's
cutting guide as a surface contact curve. Place the guide on or near the
target surface. The planner queries the nearest regular mesh neighborhood,
using analytic hints that agree with the local tessellation and winding.
For a freeform patch it fits a symmetric curvature form from weighted
normal differences. It samples a bounded neighborhood and excludes sharp
normal discontinuities, so coarse tessellation, sliver facets and nearby
trims can affect or prevent the estimate. A caller with source derivatives
can construct a `SurfaceCurvature` directly and use
`CurvatureMatched::sample` to compute the contact pose.

The contact fraction runs from the tip side of the selected circle segment
to the spindle side. Both endpoints are excluded. At its meridian angle
θ, the cutter principal curvatures are 1/R along the profile arc and
cos(θ)/r around the tool axis, where r is the contact radius. The tool axis
must make the chosen point tangent to the surface. This leaves rotation
around the surface normal as the free variable. The policy minimizes the
cutter's normal-section curvature across the feed. When the meridian is
flatter than the hoop and both azimuths are equivalent, it chooses the side
of normal × feed. Keep the directed feed consistent between passes when
that side matters.

The surface principal curvatures are positive on outward convex regions.
Relative quadratic clearance is the cutter curvature tensor plus the
surface tensor. A concavity thus subtracts clearance. The full relative
tensor must be positive definite, including along-feed and mixed terms.
This is a local condition at a regular point. The resolver starts the
exact profile locate from the predicted contact pose, verifies the
located witness lies on the active arc, and checks pose and sweep gouge
and assembly clearance. A change in axis from the operation tilt limit,
machine travel, collision recovery or smoothing must still permit
contact within the active arc. For general bounded travel sets, the
solver probes alternate azimuths and may accept a different point inside
the contact zone if it cannot reach the requested fraction. A finite
azimuth search can refuse a narrowly reachable contact.

`BarrelMatch::effective_radius_mm` reports the reciprocal of the cutter
curvature in the cross-pass normal plane. For the swept cusp estimate,
let the relative tensor in the cross/feed frame have terms A, B and C,
with B the mixed term and C the along-feed curvature. Minimizing the
relative height quadratic along the feed gives the swept curvature
K = A − B²/C. Two nearby passes a distance s apart leave height
approximately K s²/8, so `stepover_mm(cusp)` returns √(8 cusp/K).
This assumes small spacing and similar contact frames across the strip.
It loses accuracy near osculation, rapid curvature variation, endpoints
of the active arc, and surface or cutter boundaries. Confirm the chosen
spacing and coverage with stock replay. The cutter's spindle-speed
diameter at contact is 2r.

`axis::Admissible`, `axis::AzimuthRange`, and `axis::Projection` are re-exported from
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

1. Generate ordered passes and lift chart paths. Record the certified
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
   orientation share. A guide using the mesh-interpolated contact field
   can spend up to nine tenths on interpolation. Adaptive contact
   certification spends the measured remainder of the same share on
   cutter-point secant deviation. A contact-normal probe locates once at the
   interpolated axis and measures the policy residual there. A probe
   within budget needs no fixed-point solve. When refinement is needed,
   the midpoint's measured result seeds its solve and becomes the
   boundary of the two child intervals. Each accepted interval checks
   all three probes. Two adjacent accepted intervals on the same guide
   edge can share a chord after rechecking the removed knot and all three
   probes on that chord. Original vertices and keyed orientations remain.
   An edge next to a blended corner reserves extra
   room if needed for the endpoint residual. A localized jump in a
   contact-normal policy splits the guide with `PolicyDiscontinuity`.
   The two sides keep their independently certified chords.
   Other unresolved interpolations hit the depth cap and report
   `ToleranceNotAchievable` with a location.
   Flexible retargeting changes the requested trajectory before contact.
   The maximum projection angle is returned in
   `ResolvedOperation::max_projection_error_rad`.
3. For located passes, descend along the chosen projection direction
   from a support bound above the part and stock to the guide's depth floor.
   A contact-dependent policy uses the normal at the located contact or the
   located tip.
   At a new guide vertex, the solver starts with the previous converged
   axis from that pass when available. A new normal-based pass starts
   with the chart axis. Point and curve policies can start from
   the guide-to-target request. Each iteration locates, requests an axis, and
   applies the cone and machine limits. The solve stops when the change at
   assembly reach fits one eighth of the orientation share at vertices
   and new subdivision anchors. The interval allocation is sufficient
   when testing quarter probes for a gap. A reversing
   update takes a half step and reapplies the limits. Repeated axes at
   the same guide point reuse their measured result. After at most 24
   updates, the smallest measured residual wins, with ties resolved
   by evaluation order. The residual is charged to the guide's orientation
   allocation. The guide projects the tool tip. Even when the cutter
   normal turns continuously along the ball-center locus, the tip
   projection can fold or switch between competing contact branches
   at a concave crease. Intervals without a certifiable contact-normal
   solution become `PolicyDiscontinuity` gaps. A guide with no usable
   interval reports `ToleranceNotAchievable` with a location. The ordered
   recheck measures the policy residual against the actual emitted
   axis and its saved cutter witness.

   Adaptive contact receives fixed or per-vertex axes and locate directions.
   Record the maximum **certified** chord bound under `Contact`. For
   `Orientation`, add the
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
   certificate for each retained chord. When every obstacle certifies a
   1-Lipschitz signed distance, the existing endpoint margins and the
   assembly's material-point travel bound can prove clearance for the
   whole chord. The latest full pose report can also certify gouge and
   clearance at a nearby pose after subtracting the same travel bound.
   A changed pose or an inconclusive chord bound uses the swept
   query. Certify swept gouge as well for
   explicit poses, `CheckOnly` passes and changed chords. `Trim` drops
   blocked poses or chords and splits the pass at those positions.
   `Fail` returns a location-bearing error.
   Pieces without a cutting chord are discarded. Material in
   `Transition`, `Unresolved`, `PolicyDiscontinuity`, and `Trim` gaps is left uncut by the pass.
   Call `pipeline::resolve` to see the retained `ResolvedPass` pieces,
   their pass IDs, adjacent split reasons, and gaps in `guide_parameters`.
   The parameters remain distances along the original lifted guide.
   Both sides of an axis corner can share the same guide distance.
   A fully discarded pass has no retained piece for its ID. An operation
   whose pattern made no motion reports `RegionEmpty`; one whose motion
   was all discarded reports `MotionRemoved`. The caller supplies a
   scene containing the part at the operation's allowance and the
   relevant non-cutting obstacles.
5. Optionally smooth each checked piece with
   `plan_with_options` or `resolve_with_options` and a
   `SmoothingOptions { max_turn_per_mm }`. The piece's original split
   endpoints and guide parameters carry through. Explicit pose geometry,
   lifted sample axes, and exact policy axes are pinned.
6. Try arc fitting for opted-in located passes. Link and validate the
   operation. The linker receives ordered checked pieces with stable pass
   IDs, direction hints, depth, contact witnesses, guide parameters, split
   reasons and optional curve geometry. Validation uses the assembly reach
   as its axis lever.

The pipeline runs independent passes concurrently. Results, failures and
tolerance maxima reduce in pass order, and progress is delivered from the
planning caller. Cancellation is checked between queries. An in-flight
contact or sweep query completes before the next check.

### Operation fingerprints

Use `op_fingerprint` to key a resolved operation with the default planning
options. Use `op_fingerprint_with_options` when smoothing is configured,
and `plan_fingerprint` to key a canonical toolpath including linker
identity, linking options, and any stock separately configured on the
linker. The fingerprint is a 32-byte SHA-256 digest with lowercase hex
serde encoding. It covers the job and the immutable planning inputs,
including part and obstacle mesh contents. BVHs are derived acceleration
structures under the same semantic query contract. Serde values are encoded
directly into the hash using tagged binary fields. Derived structs encode
their fields in declaration order, and maps hash their key-value pairs in
content order. Floats keep their bits at their original width with signed
zeros normalized. A NaN passed through `write_value` or a serialization error
makes the input uncacheable. Components with an explicit float encoding can
use `write_f64` to record NaN payload bits.
Scene obstacle insertion order participates in the key because ties can
select the first witness. Even an insertion reorder that leaves the result
unchanged invalidates the key.

Supply a content fingerprint for every stock snapshot used by the operation
or linker. The stock key must identify all query-relevant contents and
configuration for the lifetime of the snapshot. The contact trait's
`DistanceSource::fingerprint_mesh` defaults to `None`. Custom distance sources
can return a cacheable mesh when it completely describes their queries.
Opaque sources and stock snapshots without a key make the operation
uncacheable. Cancellation and progress callbacks are transient services.
Only successful results from valid inputs belong in a cache.

The camcore pattern, chart, axis policy, and admissible-axis traits default
to an uncacheable fingerprint. Built-in implementations contribute a
stable identity and their planning parameters. Wrappers delegate to their
inputs, including custom ruling fields behind `Ruled`. Custom linkers
also opt in. Third-party implementations must encode a unique schema
identity, version and every input that can affect results. A component that
depends on additional state can include a stable content key for it or call
`mark_uncacheable`. When planning behavior or key encoding changes within
the same package version, increment `CAMCORE_FINGERPRINT_VERSION`'s suffix.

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

`PlanEnv::pose_obstacles` takes a provider for bodies that move relative
to the part, including spindle housings, trunnion cradles and heads, and
for joint travel. `MachineObstacles` builds one from a machine profile.
Resolution answers a finding on a cutting pose or chord with the
operation's collision response. The standard linker asks the provider
about every link motion it tries and takes the next way round when one
meets the machine. Each link into a piece is judged on the rotary branch
the machine continues on from the end of the previous piece
(`PoseObstacles::path_hit_from`), the branch lowering keeps. A piece or
final retract that only the machine keeps
from linking fails at the linking stage, naming both bodies. Hole cycles
need `None`. Lowering remains the authority for emitted motion.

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
  primary axis. It re-locates each trial for located passes and keeps
  the guide tip for `CheckOnly`. It keeps the closest checked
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

## Linking

Strategies use `link::StandardLinker` with `pipeline::plan`. Supply a pattern
of cutting pieces, the chart, the axis policy, the operation feeds and the
incoming stock snapshot. The linker supplies entry, exit, ordering and
transfer motion. For Lab diagnostics, call `pipeline::resolve` and then
`StandardLinker::link_with_report`. Keep the resolved tolerance record when
assembling the toolpath. The report gives the source piece index, direction,
lead size and style, entry style, connector class, surface and query count.
`DirectRetractLinker` remains available as the simple reference used by the
original toy and pipeline tests. It retracts and enters along the adjacent
pass axes and checks swept clearance and gouge on direct connectors.
For an orientation change it emits a checked part-frame `Reposition`
request. Machine lowering still checks the motion it generates for that
request. The direct linker can reject a traverse that requires a different
route or entry.

```rust,ignore
use chipwise_camcore::{
    link::{LinkOptions, StandardLinker},
    pipeline,
};

env.stock = Some(stock);
let linker = StandardLinker::new(LinkOptions::default(), Some(stock));
let linked = pipeline::plan(&job, &mut env, &linker)?;
```

Linking returns `Linked { path, omitted }`. An `OmittedCut` carries the
refusal's stable code, operation, part-frame witness when known and
measurements. A band counts cut sections after recovery. Keeping the middle
of one stroke and trimming both ends leaves out two of three sections.
This count gives no estimate of area or volume. A detail marked
`counted_in_band` is already included in the count. An `interval` locates
the omission along the directed piece after seam selection. A station
uses a curve index and a fraction of that curve's nominal length.

In this example, `stock` is a borrowed `StockView`. Pass the snapshot directly
to both slots. `PlanEnv::stock` makes it available to patterns and provides a
conservative enclosure to the direct linker. The snapshot supplied to
`StandardLinker` enables occupancy queries and in-process stock tracking.
Use `StockView::material_bounds` for the enclosure alone.

### Ordering, trials and delivery

Each resolved piece owes a visit even if another has identical geometry.
Ordinary schedules keep split pieces in source order. Continuous Rows can
reverse the order of independent strips of the same guide when both sides
mark the intervening gap. A runway belongs to the original directed start.
Returning to the same point later on a loop does not renew that permission.

Standard linking and the prepared judge share a [motion checkpoint](src/motion.rs).
Each trial keeps its incoming prefix and stages its own successor. Only
its owner can publish it, while the prefix is still current. A nested
acceptance remains local to its enclosing trial. Rejection, cancellation at
publication or unwinding a group callback restores the accepted state.
The motion buffer belongs to the caller. Cloning a checkpoint does not
copy that buffer.

`PreparedStream::verify_decoded_coverage` is an explicit comparison for
source-tagged decoded chords. It checks forward progress, including repeated
turns, and bounds departure throughout each chord at the registered stations.
Use chords shorter than a half turn on circular motion. Endpoint rounding
can absorb a discrepancy within the post step only on an advancing chord.
An inconclusive bound fails this comparison. It does not inspect stock.

Multi-level strategies use `pipeline::plan_levels` with an initial shared
stock snapshot, the ordered levels, and a planning callback. The callback
receives the current stock for both the planning environment and the linker.
The helper replays each completed path, passes the successor to the next
level, and returns the canonical paths in execution order with the final
stock. A planning error, commit error, or recorded replay collision stops
the sequence.

### Options and candidate order

`LinkOptions` is a serde value with defaults and rejects unknown fields.
Bounded candidate search and deterministic selection apply across charts.
Distances are in mm and angles are in radians.

| Option | Default |
|---|---|
| Piece order | `as_given`, with hard precedence |
| Reversal | off |
| Lead in, lead out | `[none]` |
| Lead side | automatic from the contact normal when known |
| Material entry | 0.6-diameter helix at 3°, 3° straight ramp, 3° zigzag ramp, outside entry up to 20 mm, drill plunge |
| Short direct link length | 2 mm |
| Stay-down link distance | 15 mm |
| Local minimum lift | 1 mm |
| Stay-down lift profile | axial lift, straight transfer, axial descent |
| Clearance geometry | automatic |
| Safe distance, additional retract distance | 2 mm, 3 mm |
| Reposition angle | 10° |
| Stock margin | 0.4 mm, twice a 0.2 mm roughing planner pitch |
| Rapids inside the original stock bound | off |

Each lateral lead uses the tool axis and the projected cut tangent at the
piece endpoint. Horizontal arcs and side lines use the cross product of
those directions. Vertical arcs and ramps lift toward the spindle.
Configured styles run in list order at full, half and quarter size.
Automatic side selection tries the preferred side before the opposite side
at each size. The straight axial approach remains available after lateral
candidates fail. Leads keep the cut endpoint's axis, including at the ends
of simultaneous pieces. They require stock clearance at lead feed, so feed
motion intended to remove stock uses an entry style instead.

An air or cleared start receives a checked axial feed approach. In material,
the linker tries the entry list in order. A helix starts above the stock
support, uses a radius given as a fraction of tool diameter, and divides
the descent among enough turns to stay within the ramp angle. Straight and
zigzag ramps use the available continuous local run. An outside entry tests
extensions along the incoming tangent for air at the start and checks the
fed entry along the extension. Outside extrapolation stays available at
axis-corner and policy-discontinuity splits. Other splits disable it.
A supplied predrilled point requires swept access through the opening at the
requested axis before the fed approach to the piece. An axial entry into
stock is enabled for the modeled drill shape. The cutter model lacks a
centre-cut capability flag for other profiles.

A short direct connector is tried first, then a small-lift stay-down link
using the selected lift profile, then a minimum lift above the stock
support with a fresh entry if needed. The stay-down limit applies to the
distance travelled by the tip along the low connector. Count a direct
retrace, the bend in a spline and both vertical legs of a small lift.
Minimum lift may transfer farther if its lift, traverse and approach are
clear. The full clearance surface follows.
A shared guide location at an axis corner can use a checked in-place pivot.
Each candidate must satisfy the checks for its motion type. Unresolved or
blocked queries fall back or return a linking error with the piece location.

An operation can allow a fed continuation over a change in contact.
Resolution records consecutive pieces on the same directed guide before
linking. A lone accepted pose between contact changes has no cutting
chord to skip. A rejected pose or a dropped cut breaks the connection.
Only the live resolver result can supply that relationship. A matching
pass ID or split reason in saved, edited or reordered input is insufficient.

### Stock and clearance guarantees

The supplied snapshot is the incoming state. The linker checks its stock
distance source as a whole-assembly obstacle on links and as a
non-cutting-assembly obstacle during material entry. Dexel replay advances
immutable snapshots every 16 accepted pieces and rejects simulator collision
findings. Between commits, a straight connector can exactly retrace a recent
accepted cut at the same axis. An axial withdrawal of a monotone end mill or
drill can reuse the final cleared flute envelope if the stock lies below
its flute end. Older snapshots remain a conservative obstacle for all other
uncommitted paths. Analytic blanks support these geometric proofs and
incoming-stock queries.

Without an explicit linker snapshot, the standard linker uses a conservative
solid enclosure of the part and any stock supplied in `PlanEnv`. Both linkers
use the corners of the stock distance source's part-frame AABB for support.
This can raise a traverse above the minimum clear height for an oblique
mounting. A stock-bound query error stops clearance planning. Axial support
can prove separation from the convex enclosure. For a three-dimensional
enclosure, the contact query can also prove separation from its enclosing
box. Material-entry sweeps allow
the cutting bands to enter that volume while checking the non-cutting
bands. Split gaps are never added to the cleared envelope. Distance
queries use the configured link margin. An exact retrace and an axial
release may reuse previously cut volume at an endpoint. Rapids need an
empty sweep and normally stay outside the original stock bound.

`StockBlank::Box` is axis-aligned in the part frame. Its other variant
is a finite cylinder with an arbitrary axis. The tilted pocket test cuts
locally equivalent channels in a part-frame axis-aligned box, so its
rotation assertions cover cut geometry and connector choices. Stock
support and retract heights depend on the actual box in each run.
The rotated toy coupons register their physical stock mesh in the scene
and use its AABB as the stock snapshot. Their rotation checks account for
the increased support height and the resulting straight-ramp approach.

Automatic geometry uses the chart's rotary axis for a cylinder, a plane
normal to the common tool axis for fixed-axis work, and a sphere enclosing
the support vertices for other axis fields. Initial sizing uses part
and stock bounds. The shared contact scene is the authority on all fixed
obstacles. The caller supplies the part and any relevant stock, fixtures
and machine bodies in that scene. Every trial connector checks the same
scene. Full retract trials can raise the surface if a supplied obstacle
blocks the route.

The contact scene keeps its bounds and obstacle roles private. This
prevents analytic culling of the entire scene and prevents replacing a
scene stock source with the rolling stock snapshot. The linker uses a
supplemental query of the supplied stock view for whole-tool or
non-cutting-band clearance, with no duplicate fixture or machine list.
Provide the current stock view for links near changing stock.

The maximum projection of a convex support onto a plane normal is bounded
by its maximum vertex projection. Distance to a point or line is convex,
so the maximum sphere or cylinder radius is also bounded at the vertices.
The retract follows the current axis to the raised surface. Plane
transfers join exterior positions with a straight chord. For radial
surfaces, the linker either proves the chord's minimum radius is outside
or uses a tangent polygon with the same test on every chord. During stock
checks each assembly band lies inside its bounding cylinder. Projecting its
axial interval and radial disc gives an enclosing swept interval or box.
Separation of those enclosures proves the whole assembly misses stock and
allows the stock distance query to be skipped. Work near material uses separate contact sweeps to certify allowance gouge
and assembly clearance.
At a parked orientation change the certificate includes a ball covering
any orientation of the assembly at that tip. Radial transfers after the
pivot use explicit exterior chords, which the stock simulator and lowering
can both consume.

### Ordering and strategy call sites

ByDepth finishes each shallower chart level before descending. ByRegion
groups overlapping tool-radius-dilated chart footprints, with periodic
overlap at cylinder seams. InsideOut and OutsideIn use region-centroid
distance. ShortestLink picks the nearest ready endpoints, tries a bounded
local reordering, and keeps the precedence-correct source order if the
endpoint-link length would increase. All modes preserve shallower-before-
deeper order for overlapping footprints and preserve split-piece order.
The current direction hint records travel direction but has no per-pass
reversal permission. Opt in only for work that permits it. ShortestLink
can then reverse an unsplit, uncompensated cut and flip its direction hint.
Axis decisions, including any obstacle kind, and off-contact flags stay
with their poses. Guide parameters stay paired with their poses and
measure distance along the original guide. Ties use stable pass and piece
order.

WP-20 facing and WP-26 parallel/waterline can choose ByDepth or keep their
raster order. WP-21 contour can supply offset `Contour2` chains to
`ContourPath` with `CheckOnly` and a fixed tool axis. Use `Tab` for
plateaus and ramps, and attach lead geometry with segment intent or
configure linker lead styles. Keep reversal off when direction or
compensation matters. WP-22 pocket
and adaptive work can choose ByRegion and adjust ramp angle and stay-down
distance while providing stock for the operation. WP-30 indexed operations
can supply setup obstacles in the contact scene and use checked lowering. WP-32
rotary finishing and WP-40 simultaneous contour pass their chart and axis
policy and can leave clearance on Auto. Patterns own cutting geometry and
strategy-specific precedence expressed in pass order and depth. Strategies
request shared linking behavior through these options.

### Machine lowering

Use `lowering_clearance` with the same scene and assembly. Its `lower`
method supplies the provider and sets the material travel radius that
bounds the cutter, shank and holder for every inserted move. An optional
stock snapshot is a whole-tool obstacle. Earlier stock can conservatively
reject motion through material removed in the meantime.

Kinematics uses the provider for generated Start and Rewind requests and
for explicit Reposition requests, including OrientationChange and End.
The same check covers the automatic 10 mm retract and any retries.
The linker emits its operation exit explicitly. This version of
kinematics generates no additional terminal End after the canonical path.
Lowering without the provider leaves generated motion unchecked and
must never be used for output.

Canonical curves are in the part frame. Lowering retains arcs and helices
in a supported controller plane and tessellates oblique curves within its
Tessellation share. A post applies the output frame to the endpoints
and center as points and to the normal as a direction. It must check
plane eligibility in the emitted frame before choosing G2 or G3, and
use certified linearization if the transformed circle or helix cannot
be programmed on that controller. The transformed normal and the
right-handed sweep determine its direction.

```rust,ignore
use chipwise_camcore::link::lowering_clearance;
use chipwise_kinematics::LowerOptions;

let clearance = lowering_clearance(env.scene, env.assembly, stock)?;
let options = LowerOptions::default();
let lowered = clearance.lower(&paths, machine, setup, &options)?;
```

### Performance

`pipeline::resolve_with_stats` and `pipeline::plan_with_stats` return the
usual resolved result or toolpath alongside a serializable `PlanStats`.
The optional counters measure generated passes, checked guide samples,
policy and locator work, pose checks, sweep evaluations, selection,
smoothing, and link attempts. Parallel passes and candidate spans collect
their counters locally and reduce them in input order. Use `PlanWork` as
the performance regression signal for strategy packages, the gate, and
camcheck metrics. Compare counts across Rayon thread counts and runs.
`contact_policy_iterations` and `max_contact_policy_iterations` record
total and peak per-solve evaluations. `contact_policy_damping_steps`
counts the half steps, and `policy_splits` counts policy gaps.

A default selection has zero region derivations, predicate checks, and
avoid queries. Active regions are derived once per level. The resolver
chooses the active sample and chord checks before walking the pass.

Stage wall times are informational. Selection time covers region derivation
and avoid scene preparation. Clearance and smoothing time include the
selection predicates they evaluate. `swept_checks` and `sweep_evaluations`
count the queries and evaluations reported by the contact sweep API. The
resolver and linker's endpoint-travel certificate attempts count under
`bounded_path_checks`. `locate_calls` includes point casts and the query
count from each adaptive attempt, including failed recovery probes. Work
inside custom planner callbacks contributes to the stage time. Built-in queries routed
through the measured pipeline contribute to its counters.

The linker caches stock support by axis and accepted fixed-scene chords
at piece endpoints. Analytic box and projection tests precede stock
sweeps. Exterior transfers use the contact checker's endpoint travel
certificate before falling back to separate collision and gouge sweeps.
The linker bounds the retained exact-cut envelope and batches stock
commits. Independent segments of a longer candidate can be checked on
Rayon and reduce in their original order. The ignored
`link_mold_window_timing` test reports wall time and query counts for the
resolver and linker at two orientations. On the Mac release build with
four Rayon workers, the 6 × 6 mm mold window produced 12 pieces per
orientation.

| Orientation | Revision | Queries | Queries per piece | Resolve | Link | Link ms per query | Link share |
|---|---|---:|---:|---:|---:|---:|---:|
| Upright | Before | 92 | 7.67 | 2.82 ms | 9.45 ms | 0.103 | 77.0% |
| Upright | After | 81 | 6.75 | 2.86 ms | 9.17 ms | 0.113 | 76.2% |
| 30° compound tilt | Before | 116 | 9.67 | 771 ms | 2.210 s | 19.05 | 74.1% |
| 30° compound tilt | After | 94 | 7.83 | 749 ms | 2.213 s | 23.54 | 74.7% |

The per-query figures divide link wall time by reported clearance queries,
including failed certificates and fallback sweeps. Both cases exceed the
25% linking target. The WP-12 request is to expose conservative scene
bounds including required margins and add orientation-aware BVH separation
against the cutter's individual bounding cylinders. Reusable collision-only
and gouge-only prepared sweep certificates would let the linker reuse
clear endpoints without repeating tilted collision work at gouge stations.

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
