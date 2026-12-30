# Planning against in-process stock

`StockView` exposes the material queries used by planners. A `StockSnapshot`
represents stock at one point in the job. Committing motion produces a
successor, so independent candidates can start from the same snapshot.
The host supplies a `StockBuilder` to choose the implementation.

All geometry lives in the right-handed part frame. Lengths are millimetres,
time is seconds, and angles are radians unless a field names another unit.

The built-in `DexelStock` replays part-frame motion through the same tri-dexel ray kernel
as `chipwise-sim`. A snapshot owns three orthogonal grids, the removal
history, and its derived views. Cloning a snapshot shares its data. A commit
returns a successor. Dropping or rejecting it takes no stock replay and leaves
the original queries and cached values available. A continuation keeps the same
lattice, original ray votes, and removal records. It copies the ray arrays and
native removal history and sweeps only the new moves. Commanded pose and slab
geometry is shared in immutable operation blocks. Constructing new geometry uses memory
proportional to the lattice and its accumulated interval history.

`AnalyticStock` takes the same `StockBlank` and computes occupancy, signed
boundary distance, line intervals and angular intersections from the solid's
inequalities. It is suitable for testing strategy and chart logic with a
fixed blank. Its `commit` returns `StockError::AnalyticCommit`. Call
`DexelStock::from_analytic` to replay material removal.

## API

| Type or method | What the caller supplies or receives |
|---|---|
| `StockBlank`, `AnalyticStock::new`, `DexelStock::new` | A part-aligned `Aabb3` or a finite cylinder with endpoints and radius. The analytic tolerance controls curved output tessellation and the requested rest sampling pitch. `DexelSettings` aliases the simulator settings. `spacing()` gives the three actual native pitches. |
| `StockView::occupied`, `occupied_batch`, `Occupancy` | One or more part-frame points. Analytic occupancy includes the solid boundary and returns the unsigned boundary distance. Dexel occupancy follows the simulator's majority rule and half-open lattice bounds. Outside the blank AABB, its optional distance is a certified lower bound to the reconstructed boundary. |
| `DexelStock::occupied_at`, `occupied_at_batch` | Occupancy at a common time on the continuous planning clock, including previous commits. At a recorded removal time, the simulator classifies the selected projected removal as already gone. Use `occupied` for final stock. |
| `PlaneFrame`, `Grid2` | `Rigid<Chart, Part>` supplies the origin and basis. `Grid2` takes a positive-area chart rectangle and dimensions or a maximum pitch. Samples sit at cell centres. |
| `heightfield`, `HeightField` | The largest signed height on the line through each cell along frame Z. Each `None` is an empty ray. Overhangs contribute their uppermost intersection. |
| `drop_field`, `DropField` | On every output cell, the tip height at first contact when descending from frame +Z. Supply the cutter profile or the whole assembly profile, and a nonnegative spherical allowance. An empty footprint gives `None`. |
| `section`, `PlaneSection` | The material section in chart XY at chart Z = 0, optionally clipped to a chart rectangle. Its `Region2` has CCW outer contours, their immediate CW holes, and separate components for islands inside holes. Positive `Region2::offset` dilates this material. |
| `CylinderChart`, `cylinder_section`, `CylinderSection` | Stock on an arbitrary cylindrical shell. The caller supplies an origin, oriented axis, reference direction, radius, optional axial clip and contour pitch. |
| `PeriodicComponent`, `PeriodicLoop` | A connected material component with a canonical material seed and oriented boundaries in continuous lifted coordinates. See the periodic convention below. |
| `section_raster`, `cylinder_section_raster`, `Bitmap` | Exact occupancy of the respective model at the supplied grid's cell centres. The caller supplies the full chart rectangle for a plane or the axial range for a cylinder. |
| `section_on`, `Bitmap` | A shared `ChartGeometry`, signed depth, chart rectangle and maximum cell pitch. Material is sampled at the centres of the lifted cells. |
| `material_intervals_on` | A chart, signed depth, fixed chart X, chart Y limits and maximum pitch. Returns ordered intervals formed by adjacent material cells, clipped to the supplied range and kept in its unwrapped coordinates. |
| `rest_regions`, `RestRegion` | Six-connected voxel components with nearest-part distance strictly greater than the supplied tolerance. Each result contains voxel bounds, volume, maximum and mean thickness, sorted closest-face IDs, and the centre of a deepest voxel. `finishing_rest_regions` uses the configured `finish_tolerance`. |
| `StockView::rest_regions_in`, `SampledRest` | The same sampled excess for a part-frame clip, with the lattice origin, native pitch, coarsening stride and shape. An empty estimate can still have a review grid. |
| `measure::cells` | Evidence for selected half-open cells of a caller's local partition. Reports expose centre samples and bounds on continuous support, including unknown results when the stock cannot certify them. |
| `engagement`, `engagement_batch`, `EngagementDensity` | Static leading-surface engagement for one or more tool poses and headings with a shared cutting `Profile` and sample density. Configure circumferential, axial and optional path sample spacing. |
| `Engagement`, `EngagementHeading`, `EngagementBand`, `BandResolution`, `AngleInterval` | Signed angular intervals and resolution per axial ring, max angular coverage, axial contact interval and extent, and equivalent radial immersion for lateral travel. |
| `StockView::engagement_summary_batch`, `EngagementSummary` | The summary fields of `Engagement` for independent snapshot queries in input order. Convert a full result with `EngagementSummary::from(&engagement)`. |
| `StockView::commit`, `DexelStock::commit`, `ToolTable`, `CommitOptions` | Validate and replay one `Toolpath`. The trait returns an `Arc<dyn StockView>` successor. The inherent method returns a concrete `DexelStock`. The table maps canonical `ToolId` strings to assemblies and the options carry the tolerance budget, feed assumptions and optional initial spindle RPM. |
| `commit_with_engagement`, `EngagementSample` | A successor and ordered cutting-pose results against the moving stock. Each sample gives a source span and item, lowered move, time, pose and engagement. |
| `DexelStock::commit_with_adaptive_engagement` | Same replay and base midpoints as `commit_with_engagement`, with probes near move ends and refinement between differing signed ring contacts. Weight each result by `interval_fraction` of its lowered move. Matching samples cannot exclude a missed feature. |
| `DexelStock::engagement_along`, `EngagementSeries`, `EngagementSummarySample` | A chronological side table for a candidate `Toolpath` against the incoming stock and the earlier candidate motion. Each sample carries a canonical key, lowered move, time and compact summary. |
| `CommitRecord`, `StockView::last_commit`, `DexelStock::history` | Latest replay record, when available, with the operation ID, lowered move count, incremental removal estimate, time range, lowering bounds and collision findings. Dexel history is returned in execution order. |
| `distance_source`, `StockDistance` | A snapshot-bound `chipwise_contact::DistanceSource` for `ObstacleKind::Stock` with point and batch occupancy and nearest-boundary queries. |
| `StockError` | Non-exhaustive typed failures for invalid or oversized queries, invalid paths, missing tools or RPM, unsupported profiles, analytic commits and geometry/simulator failures. |

`StockView` is object-safe, `Send + Sync`, and has no mutable query inputs.
Batch results preserve input order and carry per-query errors where applicable.
Views return `Arc`s. Each state caches height, drop, plane, shell and raster
views keyed by input dimensions and numeric bit patterns. Each view cache
holds up to 16 keys. Motion commits create a fresh cache. Event-only commits
share the same geometry, so they also share the geometry cache. Derived values
and output ordering are independent of Rayon worker count. The caller owns
the order of candidate evaluation and acceptance. Supply between-operation motion explicitly when it needs clearance review.

## Choosing a stock query

- For motion approval, use [`motion::StockMotion`](src/motion.rs) with the
  incoming `StockView` and full assembly. A provider supplies
  `StockView::continuous_stock` (or `StockModel::continuous_stock_native`)
  from the original solid and every earlier bounded sweep in order.
  Without that history a guaranteed enclosing blank can still prove air
  outside it. An empty sampled view cannot. No usable enclosure or an
  unresolved check requires another proved route or refusal.
- Use `travel` for a straight fixed-axis transfer and `advance` for an
  ordered stroke with its motion error and role. Check before advancing.
  Only a cutting stroke can enter stock with its cutter. An exact return
  may reuse a proven cut with zero edge gap when the caller establishes
  tool and compensation continuity. Shank and holder still need clearance.
  Reuse decisions must bind the continuous prefix and motion inputs.
  Height fields, ray probes, estimated contact distances and sampled
  commit reports remain useful for search and diagnostics.

- For material above an allowed stepdown, use [`CuttingBand`](src/clearance/sweep/band.rs)
  on the actual straight tip move at a fixed tool axis. Heights run from
  the tip toward the spindle. Adaptive uses `clear_at_stock_resolution`
  to compensate for the probe tolerance while accepting the stock model's
  sampling allowance. A small bite within that allowance can go unseen.
  For whole-band clearance, `proves_clear` also covers sampling uncertainty
  on the side and both caps. A false result includes insufficient evidence.
  `observe` distinguishes whole-band clearance, an occupied sample, a
  witness with a positive interior margin and an unresolved query.
  A hit describes one pose. Localizing first contact additionally requires
  proving the earlier portion clear. Finishing can use `swept_stock_above`
  up to the stock enclosure and retry at its permitted radius.
- For an estimate of excess around target faces, use `rest_regions_in`.
  Its return type is now `SampledRest`. Use `.regions` for the components
  and `.grid` to see which centres were reviewed, including the stride
  used to coarsen a large query. Nearest-surface distance can differ from
  thickness along a normal. A zero estimate can miss a thin layer.
- For support or clearance in a specified volume, use
  [`measure::cells`](src/measure/cells.rs). A cell owns the lower face
  and excludes the upper face on each **local** axis. Reversing an axis
  reverses that ownership in part coordinates. A face alone can be
  nonempty with zero volume. A centre vote alone leaves full support
  unknown. Survey once, then ask for unions or joint requirements using
  subsets of the measured indices. Duplicate indices count once.

The optional `StockModel::cell_support_native` hook receives the original
local intervals and frame. A certificate applies to the exact modeled
material and cutting history at that snapshot. Return `Ok(None)` when
unavailable. The generic query can still use an enclosure miss, a
whole-cell cutting-history proof or a certified boundary distance.
The CAM recorder treats provider answers, including declines, as a
dependency on the whole snapshot and its cutting history. These queries
describe the model at its stated accuracy.

## Periodic charts and raster indexing

Cylinder chart `x` is axial distance from the chart origin. Chart `s = R·θ`
increases right-handed around the axis from the projected unit reference
direction. The period is `2πR`, as in the simulator's `CylinderGrid`.
StockView uses the canonical strip `0 ≤ s < 2πR` for point sampling and
seeds. `CylinderChart::lift` accepts any lift `s + k·2πR`.

A `ChartGeometry` can supply analytic plane or cylinder geometry to
`section_on`. A plane uses the native raster at the offset frame. A
cylinder's canonical strip at zero depth uses the native shell raster.
Other cylinder domains and depths sample the requested chart cells using
the same analytic cylinder lift. The grid keeps the reference-radius period
and pitch even at an offset radius. Custom charts supply their lift for
sampling. Chart raster rows wrap
when the supplied Y domain spans one full period. Material intervals sample
the centres of a one-dimensional grid, so a feature narrower than the pitch
can fall between samples.

Each boundary keeps material on its left. The final point equals the first
point plus `(0, winding·2πR)`. A contractible boundary has winding zero
and may extend outside the canonical strip. Interior holes are clockwise
in their lift. An annular band has two axial edges with opposite winding
and can have contractible holes. The seed identifies which side belongs to
the component. There are no edges at the display seam. An explicit axial
clip introduces an axial edge where it intersects material.

The bitmap is row-major, index `column + width * row`, with rows counting
upward in chart Y or S. Columns increase in chart X. `Bitmap::at` wraps
the row for a cylinder. Its period covers exactly one full revolution.
Both kinds sample cell centres. The dexel contour builder uses a padded
lattice and resolves diagonal ambiguity consistently with four-connected
material samples. The angular row wraps during boundary tracing and
component labeling. Positive-area analytic shell sections intersect a
generator line with the blank and trace the resulting axial endpoints.
Cap, tangent and active-constraint angles split the intervals before
tessellation. Coaxial bands have exact straight lifted edges. Other
curves are adaptively chorded to the requested chart tolerance.

## Accuracy and planning margins

Let `h` be the largest effective dexel pitch and `g` the largest effective
query-grid pitch. Each dexel vote is projected by at most half its
transverse diagonal, `eₛ ≤ h/√2`. Away from that boundary neighbourhood
all votes agree with the modeled initial and swept solids. The bound applies
to occupancy, even when the boundary is tilted. Independently add
tool-profile and tip chording deviations. For changing orientations, the
simulator also uses mean axes over short spans. With axis swing `a` and
tool reach `D`, that substitution can contribute up to `2D sin(a/4)` in
a monotone shortest-axis interpolation. See the [simulator stock
model](../chipwise-sim/README.md) for sweep subdivision and reconstruction.

`StockView::sampling_error` returns `eₛ` for the snapshot (zero for the
analytic blank). A plane the stock was cut to lies on the modelled surface,
so a section read at that plane, or less than `eₛ` above it, can show the
whole cut floor as standing or as gone, depending on where the plane falls in
its ray cell. To ask what a cut at a depth left, read `eₛ` above the depth.
`section_above`, with or without a chart rectangle to restrict it to,
needs no lift when the plane's normal is a ray direction of the
dexel stock: the stock above the plane is then read exactly on the rays
along that normal, so a cut floor has nothing above it and a skim thinner
than `eₛ` still does.

- **Plane and cylinder contours.** Interpolated lattice crossings have a
  chart-width sampling allowance of up to one cell diagonal through an
  identified transition. A spatial occupancy error `eₛ` becomes roughly
  `eₛ / |n projected into the chart tangent plane|` at a transverse
  boundary with unit normal `n`. Tangencies, islands narrower than a
  grid cell and topological changes need independent checks at finer
  resolution. Analytic planar box boundaries are linear. Circular and
  elliptical analytic boundaries use a circumscribed radial polygon with
  tolerance reduced by plane inclination. Parallel cuts use the exact
  chord and caps.
- **Height.** Analytic heights are closed form. Dexel heights intersect
  the reconstructed interval votes along the actual query line. A
  Cartesian fast path jumps across dexel cells and reproduces the same
  votes. For a locally transverse top face, the height error can amplify
  by `1 / |n·frame_Z|`. A grid also introduces sampling error between
  cells, which depends on top slope and features missed by the grid.
- **Drop field.** Compute `max(source_height + inverted_profile_height)`
  over grid offsets within the cutter envelope. This includes source
  cells just outside the output rectangle. The inverse profile is offset
  by the allowance, then normalized in Z and translated back in the
  convolution. For a smooth contact on a top and an inverse profile kernel
  whose respective local Lipschitz constants are `Lh` and `Lk`,
  replacing a continuous source by its nearest cell contributes at most
  `(Lh + Lk)·g/√2` when that cell remains within the kernel. Near a vertical
  wall or cutter rim the error may be larger, and small ledges can be
  missed. Use an allowance or finer grid before using a drop field to
  admit a close approach.
- **Rest.** Centre-based grouping can omit a narrow rib or merge nearby
  features. Volume uses whole selected cells. Mesh thickness can change
  by up to half a voxel diagonal within a cell. Rest review skips closed
  part-interior spans and certified empty stock blocks. The distance index
  combines padded oriented bounds with the verifier BVH and seeds each
  worker's exact nearest-triangle search from nearby queries. An incumbent
  point on a triangle gives a distance upper bound for a whole vertical
  run. A node whose distance lower bound is strictly greater at both
  endpoints can be dropped for the run. The squared-distance difference
  is a concave minimum of affine functions along the line. A short
  candidate list lets the exact triangle evaluations share traversal.
  Dense lists fall back to the seeded point search. A distance bound can
  also discard a short block whose entire thickness is below tolerance. The simulator's part parity sign tests reuse vertical
  crossings and fall back to both
  orthogonal directions on a bad crossing count. Unresolved samples
  are omitted. The mesh tessellation budget and the mold's observed
  0.004 mm STEP seam gaps are separate from the voxel spacing. Analytic
  rest uses the same review grid with pitch at least the longest side
  divided by 256.
- **Clearance.** Nearest points and candidates use a lazy voxel-centre
  marching-tetrahedra boundary for dexel stock. Occupancy uses native
  intervals, including between voxel centres. For resolved surfaces,
  budget the dexel projection error and a voxel diagonal for the
  boundary mesh, with extra floating-point rounding from the simulator's
  vertex precision. A subvoxel component can disappear from the mesh.
  Analytic clearance uses the exact sign with a tessellated cylinder
  boundary. The adapter reports `signed_distance_is_lipschitz() == false`.
  Its outside-radius certificate tests that all potentially intersecting
  native rays lack uncut intervals in a box around the probe. This gives
  swept clearance a way to certify interior voids. Treat close or
  indeterminate results as unresolved, and leave margin before relying
  on a clearance decision.

Default spacing, budgets and timing data are in the
[spacing study](tests/fixtures/stockview/measurements.md).

## Engagement convention

### Material, heading and units

Snapshot queries evaluate each pose independently against the same stock,
using the supplied part-frame tip travel direction. Path queries use the
local tip and axis motion and the material remaining at the sample time. For
each path probe, start with the original blank and exclude material where an
earlier tool envelope contained the point in its **interior strictly before**
the sample time. This includes the earlier prefix of the current move, earlier
moves and commits, and removal from rapids and non-cutting tool layers. A
reversal, overlapping lap, or corner keeps all earlier removal. Contact at the
sample time itself is eligible to count.

A ring samples the profile boundary at its axial band midpoint.
During fixed-axis chronological sampling, a straight flank can cross a
floor between midpoints. Probe just inside both edges of a band and bisect
the first observed material transition up to 12 times. Each child gets
its own midpoint and angular intervals. At most eight bands split per
pose, once each, within the ring budget. A narrow sector, a second
transition, or a layer between matching endpoints can still be missed.
`axial_mm` and `radial_mm` give the two endpoints in the directed
profile. The signed `slope` is the local derivative dr/dz at the sample,
including on curved edges. Side samples use the normal proportional to
`radial − r′(z)·axis`. A cutting radial face uses concentric annuli at
the same Z with absent slope. Increasing radius means the face points
away from the spindle and decreasing radius means it points toward it. A probe counts only where the
instantaneous velocity has a positive component along that normal and stock
contains the probe. A horizontal full slot has a leading 180° angle and a straight
wall cut at immersion `ae` has `acos(1 − ae/r)` on its material side.
For simultaneous paths, the local velocity includes the rotating axis.
Angle zero follows the projected lateral tip heading, with positive
angles toward `axis × forward`. This is the left side of travel looking
from the spindle. For a clockwise spindle and stock on just one side,
negative angles are the climb side and positive angles are the conventional
side, with the roles reversed for a counterclockwise spindle. Axial-only
and swing-only headings carry an explicit reference and have no `ae`.
A plunge into solid may engage a full disc. A flat plunge can report a
nonempty zero-height band at the tip.

Angles are in radians. Lengths are in millimetres, with axial coordinates
measured from the tip toward the spindle. Path times are in seconds on the
incoming stock's clock. Every full-result band retains sorted intervals in
`[-π,π]`. For sampled stock, a sector contributes to an engaged
ring's resolution check only if it contributes material at the ring's
height. A nearby cleared sector can have material below the tool tip
without casting doubt on the cut in a neighbouring sector.
For radial end faces and side bands advancing axially into stock,
each engaged sector centre needs material support `eₛ` along the
outward surface normal. A plunge cuts the material behind the face
before the current probe time. A thin residual layer near breakthrough
remains `Unresolved`.

For lateral contact within `eₛ` of the tip the support probe goes
toward the spindle along the profile at the same angle, so a widening
nose does not mistake its own interior for a cleared floor. In a
fixed-axis lateral replay a cylindrical flute can also establish support
over a sampled span of length `eₛ` on the same straight edge, including
below the midpoint. This keeps material below the tip out of the check.
At a widening flank exiting the blank sideways, the pre-move stock at
the original radius can supply the axial witness. Static queries lack
that history. Away from the tip a known outer blank boundary is exempt.
Resolution describes sampled contact and cannot guarantee accuracy between
probes or eligibility to speed up.

The maximum angle is the largest sum of widths on any engaged **resolved**
ring. `ae` takes the maximum `r·(1−cos(min(π, coverage)))` over the same
set. When all engaged rings are unresolved, the two maxima use those rings
and `summary_uses_unresolved` is true. A thin cut with sampled contact
therefore still reports a load. `ap` spans all engaged axial bands, including
intervening gaps and unresolved bands. An air sample has zero angle and depth,
an absent axial extent, and zero `ae` for lateral feed. A positive `ae_mm` is a
straight-wall equivalent suitable for `RadialEngagement::WidthMm`.
Never pass `max_angle_rad` to `RadialEngagement::MaxAngleRad`. That variant
expects a total symmetric slot-entry angle, which uses a different convention.

### Accuracy

Engagement is an estimate. It provides no certified bound on contact or load.
Static analytic queries intersect the ring with the blank using linear
trigonometric roots and polynomial roots for the cylinder side. Static
dexel queries sample native occupancy. With `N` sectors a feature
narrower than `2π/N` can fall between samples. Six bisections refine each
detected transition. For a transverse crossing with spatial clearance
slope `|d(clearance)/dθ|`, the first-order angular error from dexel
projection is `eₛ / |d(clearance)/dθ|`. At straight-wall grazing the
corresponding scale is `acos(1 − eₛ/r)`. Axial bands can miss contact
thinner than the axial step. A resolved isolated axial crossing is
quantized to half the band step, with an additional spatial error from
projected occupancy for static dexel queries. Sector-centre probes fill an
occupancy bitmask for each ring. Transition bisections and the axial support
test retain their point order and short circuit.

Both path queries sample the midpoint of each lowered cutting move by default.
A `path_step_mm` adds uniformly spaced midpoint samples according to tip
travel plus tool reach times axis swing. Peaks between samples can be missed.
The swept-prefix test runs at the probe itself, visiting only envelopes that
overlap the point. The material test is independent of dexel vote order.
Dexel pitch still sets the unresolved-ring threshold.

For an independent simulator replay build `SweptStock::engagement_index()`
once and share it across calls to `ReplayEngagement::sample_move` and
`sample_move_full`. The index tests the original blank and searches the
recorded sweeps for earlier contact at the probe itself. It preserves the
original replay line and clock. Ordinary playback uses its existing grid.

For a fixed axis the inside test minimizes a quadratic over the
intersection of the axial slab and the time prefix. For a changing axis
it subdivides continuous slerp and bounds the departure from the
interval's midpoint axis by tool reach times the maximum angle to that
axis. Expanding the midpoint envelope by that bound can prove a miss.
Eroding it can prove an interior hit. An inconclusive bounded search
retains material, as do coplanar contacts that lack a strict interior
witness. This bias can overestimate stock near tangencies or layer
interfaces. The test uses the lowered chorded tip path and the simulator
profile slabs, so their documented approximation budgets still apply.
Chronological engagement can differ from native stock queries near
dexel boundaries or where native orientation subdivision moves the
boundary. The chronological query avoids using that shifted boundary to
price a leading surface.

### Query conveniences

`engagement_summary_batch` shares the density and validation of
`engagement_batch`. An invalid pose yields an error at its input index. An
invalid shared density or profile sample budget yields an error for every
pose. An empty batch returns an empty vector. Built-in stock views compute the
same summary fields directly, with batched sector-centre probes for dexel
stock. The full ring data is available through `engagement` and
`engagement_batch` for callers that need signed intervals or per-ring radii.

`engagement_along` validates and temporarily replays a candidate using the
same implementation as `commit_with_engagement`. It returns the side table by
itself. Sample indices are zero-based. The `item` is a constant-axis move, a
simultaneous span's destination sample, or a cycle hole. The lowered move
index counts non-cutting moves too. Cutting moves in air still have samples.
Leads, plunges, ramps and cuts count as cutting motion. Rapids, links,
retracts, repositioning and events have no entries. A valid path without
cutting motion returns an empty series. An empty toolpath is a
validation error. `samples_for(span, item)` borrows the contiguous group for
an item. `max_angle_rad(start..end)` returns the largest sampled angle in a
half-open lexicographic range of canonical keys, or `None` if it has no samples.

Run the chronological stock engagement comparison with
`cargo test --release -p chipwise-stockview --lib stock_batch_timing -- --ignored --nocapture`.
Run the full versus compact snapshot comparison with
`cargo test --release -p chipwise-stockview --lib stock_summary_batch_timing -- --ignored --nocapture`.

## Replay and rollback

- The canonical toolpath validator checks continuity, finite geometry,
  feeds, span intent and the supplied tolerance budget. The simultaneous
  axis-lever check uses a farthest-point bound for the whole assembly
  from its tip, including the holder. An empty path
  returns `StockError::Toolpath`. An event-only path records a zero-move
  commit. A path outside stock records zero removed volume.
- Constant-axis lines replay directly. Arcs and helices chord to one
  quarter of the fitting share, capped at its unused portion. Their times use the analytic curve
  length divided among chords.
- Simultaneous spans use the destination sample's kind and feed and the
  simulator's linear-tip and shortest-axis slerp. Pure rotation uses a
  nominal rate of 1800°/min. Setting a different rate changes the clock.
- Canned holes replay as a rapid approach from the return plane, feed
  plunge, optional dwell and rapid withdrawal along the tool axis,
  with straight rapids between return poses.
  Controller-specific pecks, fine-bore shifts and spindle reversal are
  outside this planning replay.
- Reposition is a straight rapid with slerp from its start to its end.
  The caller resolves machine, fixture and joint-space clearance before
  accepting it. Every traverse is checked against stock. The default
  nominal rapid rate is 3000 mm/min.
- Events add no geometry. Spindle starts and stops update RPM for
  per-revolution feeds. Dwells advance the clock. Unknown RPM when
  needed returns a typed error.
- Tool geometry comes from the assembly profile, including shank,
  holder and optional spindle nose. Planning and replay share the
  simulator's axial slabs. Linear, spherical and outer toroidal
  surfaces are exact. Concave arcs use chords with at most 0.002 mm
  meridian error. That bound must fit the remaining tessellation
  allowance and contributes to the cutting inset. A profile that
  cannot meet the bound returns `UnsupportedProfile`, as does a
  shoulder that may touch stock when the disc and its supporting slab
  have different roles. When the incoming stock cannot rule out shoulder
  contact, the check replays only earlier moves in private. Those moves
  must clear all shoulders and have no collisions. The full sweep still
  records feed collisions on non-cutting layers and any collisions on
  traverses. A finding is data on the candidate. The
  simulator subtracts the intersecting envelope, including a collision
  envelope, so reject the candidate before publishing it if the
  findings violate the operation's rules.
- Per-commit removed volume is the sum of newly removed dexel lengths
  weighted by transverse area, averaged over the three grids.
  Move counts and collision lines refer to lowered moves and restart
  for each commit. Time and operation index increase across the branch
  of accepted snapshots.

The simulator additions are `stock::planning::sweep` with `ProfileSlab` /
`SlabRadius`, an immutable `PlanningStock` continuation with native grid,
volume, historical containment, height, boundary mesh and exterior-box
queries. The planning replay also exposes `EngagementReplay` for
strict time-prefix swept geometry, and `PartMesh` exposes the column
crossing/parity and seeded nearest-surface queries used by rest review.
The legacy G-code, pose simulation and setup-transfer entry points keep
their existing semantics.

## Differences from the §5.8 sketch

1. Fallible queries return `StockError`. Heights, drop fields and contours
   return shared cached results. All chart inputs and tolerances are typed
   or validated before sampling.
2. Plane frames are `Rigid<Chart, Part>`. Plane output uses `Region2` rather
   than an unstructured loop list. Cylinders have a separate chart type and
   a periodic component/loop representation. Both expose rasters.
3. Engagement takes a cutter `Profile` and sample density. Assemblies
   provide a profile for this API and the full stack for collision replay.
   `commit_with_engagement` adds stock history, move identity and time.
4. Commit takes an assembly table and options and returns an immutable
   stock-view successor. The concrete dexel API retains its replay history.
   An analytic snapshot can be converted explicitly.
   Historical occupancy, drop fields and the clearance adapter extend the
   sketch.

| Consumer | Calls |
|---|---|
| WP-15 linker | `occupied` and `distance_source` on the same snapshot for cleared-stock linking. Add the adapter as `ObstacleKind::Stock` and use the clearance result with the stock approximation margin. |
| WP-17 feeds | `engagement_along` for compact samples, or `commit_with_engagement` for per-ring intervals, radii and a replay successor. Retain candidate ordering when replanning a suffix. |
| WP-22 adaptive 2D/chart | `engagement_summary_batch` for candidate headings. Use `section` or `cylinder_section` for material boundaries and islands, and `section_on` and `material_intervals_on` for chart sampling. Preserve lifted coordinates and winding. Publish one accepted stock successor per sequential pass. |
| WP-25 adaptive 3D | `heightfield` and `drop_field` along the current tool axis, plus planar or radial level sections. |
| WP-28 rest finishing | `rest_regions` or `finishing_rest_regions`, using the target mesh's face IDs and thickness values to scope rest passes. |
| WP-30 indexed orchestration | Chain commits on a shared part-frame `DexelStock`. Change query/cutter frames with the setup. Review `history` and retained removal before publishing an indexed operation. |

## Writing a stock model

`StockView` is what planners hold. `StockModel` is what a model implements;
every `StockModel` is a `StockView`. A model must supply its bounds, its
pitch, point membership (`contains`), the farthest material along a line
(`height`) and a surface mesh. Everything else has a default: certificates
default to "not proved", which is always sound, and derived views are
computed from the required methods.

To be cut, a model implements `commit`. `lowered` validates a toolpath and
turns it into timed straight moves, the same ones `DexelStock` sweeps. A
model that keeps a `StockCache` per snapshot has its sections, height fields
and clearance scenes kept between queries; return it from `cache`, and
return a copy without it from `shared`.

For motion approval on a sampled model, keep a `proof::Prefix` with each
immutable snapshot and return a clone from `continuous_stock_native`.
Start a known solid box or round bar with `AnalyticStock::new` and take
its `continuous_stock()`. Never treat a bounding box as a solid blank.
A provider can also implement `proof::Seed` for another original solid.

Use [`lowered_with_history`](src/commit.rs) for both commit paths. It
lowers the path once and applies the same assembly and motion bounds as
native planning. Apply those moves to your model. Publish the completed
model and its prefix together on the same branch. Discard both on
cancellation. With an incomplete history, unbounded compensation or
exhausted proof budget, a sampled successor must return `None` for
continuous stock. Retaining the parent's prefix would silently omit a
cut. A prefix fingerprint identifies geometry only. Reuse also requires
the matching model, predecessor, ordered commands, tools and options.

The [voxel provider](../chipwise-gate-extension/tests/voxel/model.rs)
keeps its own grid, commit record and contact reports. Its
[tests](../chipwise-gate-extension/tests/voxel/mod.rs) fork a snapshot,
interrupt a commit and check that an unknown cut stays unknown.

`conformance::check` takes a fresh box blank of any model, cuts a slot in it
and checks the four properties listed on `StockModel`: certificates sound to
the sampling error, commits that neither add material nor remove it away
from the cutter, snapshots that do not change, and repeatable answers. It
also reports how often the model proved a clear region clear. Run it from
the model's own tests.

## Keeping a job's stock

An application that plans a job keeps more than planners see. `StockSnapshot` is
a `StockView` with what that takes: a fingerprint of the material to key
caches on, a size and the allocations behind it to bound them by, the
material's extents and centre of volume for setting up the next setup, and
a commit that returns the contacts it found.

The fingerprints, extents and centre are optional. A model that returns
`None` still plans: what was planned on its snapshots is planned again where
it would have been reused from a cache, and a later
setup is held on the blank. `DexelStock` supplies all of them. An
`Arc<dyn StockSnapshot>` is an `Arc<dyn StockView>` for whoever plans on it.

`conformance::check_snapshot` runs `conformance::check` and then what an
application relies on: `commit_with_contacts` leaves the stock `commit`
does and the same stock each time, a rapid through the blank comes back as a
contact on its own move, different material never shares a fingerprint,
extents enclose the material, and the allocations a snapshot names are the
same when asked again. An answer a model leaves out is not checked.

A `StockBuilder` makes a job's first snapshot from its blank, and is where
an application's model is chosen. The application caches plans on what the
builder returns, so the builder must build the same snapshot for the same
blank and tolerance, and its `identity` must differ from that of any builder
that would build another. A builder refuses a blank with a
`chipwise_finding::Finding` (`stock_refusal` makes one): the application
decides on its code, `stock.too_large` for a blank too large at the job
tolerance, and shows its text. A model's `commit_with_contacts` can lower the
toolpath with `lowered` and place its collisions with `Lowered::contacts`.
