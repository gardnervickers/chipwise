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

`Fixed` requests an exact direction. `ChartNormal` requests the chart's
nominal direction and allows projection before contact is solved.
Custom policies can use the guide location, nominal direction and
travel tangent. The input also carries an optional normal for stages
that run after a contact solve.

`AdmissibleAxes` projects to the nearest unit direction on the sphere
and reports the angle to the request. A great-circle pole uses the
first vector of the normal's deterministic orthonormal pair. For a cone
at a pole, projection uses the lower azimuth limit or the first
equatorial basis vector if the azimuth is unrestricted. Equal cone
endpoint candidates use the earlier limit, and a union uses its first
minimizer. Invalid or empty sets have infinite projection error.
For WP-04, kinematics should own the machine profile's reachable-set
descriptor. The integrating caller can convert it into `Admissible` or
provide a shared adapter implementing `AdmissibleAxes`. This keeps
kinematics independent of CAM and lets both use the same setup-specific
set. The pipeline checks projected guide requests, actual located
directions, and vertices and interior probes of explicit pose chords.
Lowering checks reachability for the complete motion and selects joint
solutions for each canonical span.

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
   certificate for each retained chord. For explicit poses, certify
   swept gouge as well. `Trim` drops blocked poses or chords and splits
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
5. Run the smoothing hook. WP-14a leaves axes as resolved. WP-14b adds
   more policies, policy precedence, the `TiltAway` and `Lift` responses
   and smoothing. Changed guides go through contact and clearance again.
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
