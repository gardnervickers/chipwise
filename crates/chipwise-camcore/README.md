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

## Linking

Strategies use `link::StandardLinker` with `pipeline::plan`. Supply a pattern
of cutting pieces, the chart, the axis policy, the operation feeds and the
incoming stock snapshot. The linker supplies entry, exit, ordering and
transfer motion. For Lab diagnostics, call `pipeline::resolve` and then
`StandardLinker::link_with_report`. Keep the resolved tolerance record when
assembling the toolpath. The report gives the source piece index, direction,
lead size and style, entry style, connector class, surface and query count.
`DirectRetractLinker` remains available as the simple reference used by the
original toy and pipeline tests.

```rust,ignore
use chipwise_camcore::{link::{LinkOptions, StandardLinker, StockViewAdapter}, pipeline};

let mut enclosure = StockViewAdapter::new(stock)?;
env.stock = Some(&mut enclosure);
let linker = StandardLinker::new(LinkOptions::default(), Some(stock));
let path = pipeline::plan(&job, &mut env, &linker)?;
```

The adapter fills the provisional pipeline stock slot with the same
snapshot's enclosure. The linker uses the real snapshot for stock queries.
When the pipeline receives a `StockView` directly, the adapter can retire.
StockView currently exposes a usable enclosing box through its distance
source. Accessing its bounds and pitch without constructing the boundary
would help stocking and enclosure setup.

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
fed entry along the extension. Split starts disable outside extrapolation.
A supplied predrilled point requires swept access through the opening at the
requested axis before the fed approach to the piece. An axial entry into
stock is enabled for the modeled drill shape. The cutter model lacks a
centre-cut capability flag for other profiles.

A short direct connector is tried first, then a small-lift stay-down link
using the selected lift profile, then a minimum lift above the stock
support with a fresh entry if needed. The stay-down distance limit
applies to the small-lift candidate. Minimum lift may transfer farther if
its lift, traverse and approach are clear. The full clearance surface follows.
A shared guide location at an axis corner can use a checked in-place pivot.
A stock or scene query must certify every proposed motion. Unresolved or
blocked queries fall back or return a linking error with the piece location.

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
incoming-stock queries. A missing view treats the part and legacy stock
enclosure as solid. Axial support can prove separation from its convex
enclosure. For a three-dimensional enclosure, the contact query can also
prove separation from its enclosing box. Material-entry sweeps allow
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
Ties use stable pass and piece order.

WP-20 facing and WP-26 parallel/waterline can choose ByDepth or keep their
raster order. WP-21 contour can supply lead sizes, sides and fallback order
and keep reversal off when direction or compensation matters. WP-22 pocket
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

```rust,ignore
use chipwise_camcore::link::lowering_clearance;
use chipwise_kinematics::LowerOptions;

let clearance = lowering_clearance(env.scene, env.assembly, stock)?;
let options = LowerOptions::default();
let lowered = clearance.lower(&paths, machine, setup, &options)?;
```

### Performance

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
