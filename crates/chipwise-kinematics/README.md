# Chipwise kinematics and TCP lowering

`lower` accepts canonical part-frame toolpaths, a `MachineModel`, a `Setup`,
lowering options and an optional fixed-obstacle clearance provider. Its output
is ordered and deterministic. The same model and setup can replay it through
`chipwise_sim::lowered::joint_moves` before a post is involved.

## Machine and setup

A profile starts with a `chipwise_tools::Machine` JSON or YAML record. Use
`MachineModel::from_machine` for a parsed record, `MachineModel::from_json` for
JSON, or `profiles::named` for any of the six generic fixtures listed in
`profiles::NAMES`. A profile must provide TCP modal codes. Linear travel,
velocity and acceleration use mm, mm/s and mm/s². Rotary travel, velocity
and acceleration use degrees, degrees/s and degrees/s². `rotaries` lists
table stages followed by head stages, innermost first on each side. Each
stage stores its unit direction at zero angles, sign, side and pivot. Set
`continuous: true` on a stage that can make full turns. A continuous joint
with `winding_limit_deg: 720` can command angles in the inclusive range
from −720° to +720°. Omit the positive `winding_limit_deg` to allow unlimited
winding. The older `continuous_rotaries` list still declares continuous
axes. Other joints use inclusive `min` and `max`. Controller address
wrapping is a separate setting.

All rotary profiles, including a single A table, use `RotaryChain`.
For direct construction, replace `XyzA::with_joints(frame, linear, axis)`
with `RotaryChain::with_work_limits(frame, linear, vec![axis])` when the
bounds already describe work coordinates. Use `RotaryChain::new` for
carriage bounds and supply machine offsets to `inverse_with_machine_offsets`.
If a rotary is free to turn, a linear travel limit can divide the allowed
angles into disconnected intervals. The solver retains the nearest angle
in each interval even when the incoming angle fits.

Lowering iterates the installed joints. The current `Machine` and simulator
contract exposes three Cartesian coordinates and up to two installed
rotaries through the shared XYZABC layout. Additional independent linear
joints would need a shared machine and simulator representation.

`Setup::work_from_part` maps part coordinates to zero-angle work coordinates.
It uses the row-major legacy transform. `work_offset` is the linear
machine-minus-work offset before tool length compensation. Gauge lengths
are keyed by canonical tool ID. `start_joints`, when supplied, specifies
initial TCP tip coordinates and unwrapped rotary angles. An operation starts
from that state or the preceding operation. When the first canonical pose
is already the incoming pose, lowering preserves the incoming winding. A
gap in pose is bridged by a `Start` reposition after any leading events.
Without any initial state, the first canonical pose is the entry point and
zero angles are the reference for selecting its winding.

### Collision bodies

The optional `bodies` list defines machine collision geometry and also
supplies the geometry displayed in the Lab. The generic profiles were
migrated from `lab_bodies` to `bodies`. A profile with only the old field
has no machine-body checks. `MachineModel::from_path` loads JSON or YAML
and resolves STL path references from the profile's directory. Call
`MachineModel::from_machine_in` when the profile is already parsed and
requires a mesh directory.

Each body has a unique `name`, a `mount`, a `shape` and an optional
`clearance_mm` (zero by default). Geometry uses millimetres by default.
`units: inch` scales the geometry and its `center` offset by 25.4.
`clearance_mm` always uses millimetres. `center` defaults to `[0, 0, 0]`.
When checking two machine bodies, their margins add.

- `mount: fixed` places the solid in the stationary zero-angle work frame.
- A linear mount (`X`, `Y` or `Z`) follows that slide and its outer slides
  on the same side, with X/Y/Z ordered outermost first. The optional
  `table_linear` list assigns slides to the table. Other slides are assigned
  to the head. Positive programmed carriage travel moves head-side slides
  in the positive direction and table-side slides in the negative direction.
  Head-side linear geometry uses the zero-gauge reference and neither head
  nor table linear mounts inherit a rotary stage.
- An installed rotary mount follows its own rotation, the outer rotary
  stages on its side and that side's linear slides. Table rotary geometry
  starts in the zero-angle work frame. Head rotary geometry starts relative
  to the zero-angle spindle gauge point, using the same coordinates as head
  rotary pivots.

`Setup::work_from_part` places the part and workholding into the profile's
zero-angle work frame. `Setup::work_offset` rebases carriage travel limits
to controller machine coordinates. It does not translate collision geometry,
which shares the profile's rotary and body datum.
`Setup::table_from_work` translates the part and workholding onto the
profile's table bodies for machine-body clearance only; program coordinates
and the kinematic solve still use `work_from_part`. `table_seat::seat_on_table`
centres a work envelope on the innermost table rotary's bodies and rests it on
their top, and `check_table_fit` reports the first other body that envelope
overlaps at zero rotary angles.

`shape: box` uses full lengths `size: [x, y, z]`. `shape: cylinder` uses
`diameter`, `length` and an optional `axis` vector (default +Z). The
cylinder is represented by a conservative circumscribed 32-sided mesh.
`shape: mesh` uses a `path` to a binary or ASCII STL. The STL must describe
a nondegenerate, closed solid with outward-facing triangles and no
self-intersections. The loader checks dimensions, edge consistency and
net winding, while self-intersections are an authoring constraint. For STL,
`center` adds a translation to the imported vertex coordinates. Boxes and
cylinders are centered at `center`.

Bodies rigidly mounted to the same link are treated as one assembly for
pair checking. Use `body_collision_exclusions` for intentional contacts
between two named machine bodies on different links, such as a slide and
its guideway. An exclusion applies to that pair throughout travel. Machine
body errors are reported as typed `ProfileError::Body` variants.

A setup's stock and workholding are seated on the innermost table rotary's
bodies: centred across that rotary's axis and resting against the bodies
along it. `work_standoff_mm` leaves a gap there, for example the stock a
chuck grips behind the part. It defaults to zero.

This example describes an XYZ machine with a moving XY table, a fixed bed
and a spindle casting carried by Z. `casting.stl` sits next to the profile
and places its vertices relative to the head's zero-gauge reference.

```yaml
name: example-moving-table
min_rpm: 100
max_rpm: 12000
peak_torque_rpm: 4000
max_feed_mm_min: 6000
max_rapid_mm_min: 12000
spindle_power_kw: 2.5
tcp: {}
linear_motion:
  x: { min: -350, max: 350, max_velocity: 200, max_acceleration: 800 }
  y: { min: -250, max: 250, max_velocity: 200, max_acceleration: 800 }
  z: { min: -200, max: 300, max_velocity: 150, max_acceleration: 600 }
table_linear: [X, Y]
bodies:
  - name: Bed
    mount: fixed
    shape: box
    center: [0, 0, -120]
    size: [450, 350, 70]
  - name: Table
    mount: Y
    shape: box
    center: [0, 0, -65]
    size: [300, 250, 40]
  - name: Spindle casting
    mount: Z
    shape: mesh
    path: casting.stl
    units: mm
    clearance_mm: 0.5
body_collision_exclusions:
  - [Bed, Table]
```

To add a machine to the Workbench, set `CHIPWISE_MACHINE_PROFILES` to the
directory containing local `.json`, `.yaml` or `.yml` profiles when launching
`chipwise-cam-server`. Each profile needs a unique machine name and explicit
`tcp` codes. The machine appears in the normal machine selector under its
profile name. Keep referenced STL files relative to the profile and restart
the server after editing either the profile or a mesh. Plan cache keys include
the loaded profiles and their collision meshes.

## Controller and simulator contract

- The TCP program frame is the **PART frame**. `TcpMove.from` and `to`
  use XYZABC slots, with XYZ giving the canonical part-frame tool tip in
  millimetres. These are the coordinates accepted by `JointMove::new_tcp`.
  A post that emits axis-aligned work coordinates must apply
  `work_from_part` to XYZ and arc centers as points, and apply its rotation
  to arc normals as directions. A pivot post also maps points through the
  held-angle carriage inverse and rotates normals with
  `Kinematics::linear_delta_for_tip`. Check the actual emitted frame for a
  principal plane before writing a controller arc.
- Rotary slots hold physical unwrapped angles in degrees. Emit words for the
  installed axes and preserve winding across the address seam. Arc centers
  and normals use the same frame as XYZ. A normal and positive right-handed
  sweep give the arc direction, including when the normal has a negative
  principal sign. Helical rise is implicit in the endpoints.
- Tip and rotary coordinates interpolate linearly on a straight move.
  On an arc or helix, the tip traces the specified curve and rotaries are
  fixed. Pivot offsets and gauge compensation enter the carriage calculation
  through the shared FK and explicit-angle TCP inverse.
- `feed` is the original tip feed in mm/min or mm/rev, or the rapid marker.
  Use `motion` for the controller primitive and `semantic` for the seven
  canonical motion intents. A fed traverse can be a linear move with
  non-cutting semantics. `start_s` and `duration_s` describe the estimated
  timeline, including gaps for dwells. Rate limiting changes this estimate.
  The post can emit the programmed feed unchanged.
- `tool` and `op` index first-use tool and input-order operation tables.
  Source span and move/sample/hole indices are zero-based. A subdivided
  move retains the original arrival source and tag. A straight run lowered
  as one command has its last move's source and tag. Its `stations` hold
  the end fractions of the preceding moves. `TcpMove::source_intervals`
  locates each source on the command. Events retain their execution order
  and payloads. Use either the original canned cycle or its expanded moves
  when posting a cycle.

## Admissible axes and inverse branches

`Admissible` describes part-frame unit directions. A fixed spindle gives a
`Single`; a freely rotating perpendicular spindle gives a `GreatCircle`.
`Cone` describes an inclusive spherical latitude band, with equal tilt
limits representing a latitude circle. Its optional azimuth tuple gives a
reference direction and inclusive start and end angles in radians. Azimuth
increases right-handedly about the cone pole. A fixed-axis circle or tilted
patch can be clipped to an azimuth window. A `Union` combines these sets.

Projection returns the nearest direction and its true angular error in
radians. At an unrestricted pole, the first vector from
`Unit3::any_orthonormal_pair` supplies the tie direction. At a restricted
pole, projection uses the low azimuth. A union preserves the first equal
minimum. These rules follow the camcore axis contract. Empty sets have
infinite projection error. `for_machine` is exact for all bundled machines
under arbitrary rigid setup rotations. A general nonmeridional two-rotary
chain with restricted swivel can have curved boundaries that the standard
set variants cannot express. In that case `for_machine` gives a containing
latitude band, and `project_for_machine` uses the exact inverse and analytic
travel boundary sweeps. Lowering always corroborates admissibility with IK.

`MachineModel::inverse` enumerates distinct inverse branches modulo a turn
using the shared kinematics. Each independent constrained angle records
its feasible integer turns. Free pole axes are flagged separately with a
representative near the supplied reference, and coupled parallel-axis
continua use the representative from the shared travel-aware inverse.
The returned joints include the physical Cartesian TCP inverse, including
the supplied gauge length.

## Winding, refinement and timing

Lowering validates the canonical toolpath and checks rotary reach before
emission. `lower_with_control` also reports fractions for validation,
selection and emission, and polls an optional cancellation flag. It
selects the inverse branch and limited winding over each operation's
motion graph. Bounded joints enumerate physically admissible windings.
For a continuous joint with a winding limit, the search favors authored
clearance repositions and retract or rapid links, then pass boundaries,
before interrupting between two cutting commands. It minimizes the
additional rewinds and uses rotary travel divided by joint rate to rank
equivalent paths. Unlimited joints normally take the equivalent angle
nearest the preceding command and can accumulate turns. `prefer_unwound`
adds a small per-sample cost for absolute winding and lets the search
choose an equivalent angle near zero at a clearance opportunity. The
preference alone can select a rewind at an existing clearance reposition
or rapid link. `Lowered::max_winding_deg` gives the maximum absolute angle
of each installed rotary.

### Continuation between operations

A checked operation leaves its physical joints, tool, spindle and setup
arrival state for the next operation. A later winding, clearance or travel
failure can send the search back to an earlier exit. A generated interruption
or a long reposition can also trigger lookahead on a successful run. The
search tries up to 32 additional operation extensions, including cache hits
and rejections. It ranks complete checked sequences by fewer generated
interruptions, then the sum of their exact-stop operation times. Ties keep
the first sequence. It retains the selected commands for assembly. The
operation store keeps the preferred local answer only. A different exit
depends on the suffix and cannot use a posting key for the operation alone.

`Lowered::continuation` records the additional work, whether the search
hit a bound, and whether a suffix changed any selected exit. These fields
describe this invocation and do not enter the serialized command stream.
An unresolved work limit with no complete sequence fails lowering. On
success the commands witness a checked trajectory under the setup's
arrival assumptions. Other trajectories can be faster. Free-turn axes
normally follow the nearest representative. After a blocked entry or
reposition the search can try an adjacent turn. A fixed index may use an
equivalent turn on an eligible continuous axis. The inverse branch stays
fixed. Use `exact_index_windings` to require the literal coordinates.
For each operation attempt up to eight failed edges can be excluded.

### Interruptions within operations

Cutting edges stay on a continuous inverse branch. A branch may merge
through a pole if the swivel stays parked. A generated rewind retracts at
the preceding pose, unwinds with its tip parked, then returns to that pose
before resuming the interrupted move. Winding changes at authored
repositions use their requested clearance and outgoing pose.
The retract, unwind and transfer use rapid. The return is a linear
approach with `Lead` semantic and the interrupted arriving sample's
unmodified feed. A sample with rapid feed keeps a rapid approach.
`rewind_by_op` overrides the default `allow_rewind` for generated
retracts. Authored clearance moves remain available to winding selection
when generated retracts are disabled. The production chain disables
generated interruptions. Explicit clearance spans, setup arrival and
tool-change withdrawals retain their separate rules.

Within the pole cone, which defaults to one degree, lowering holds the
swivel at the incoming angle when the predicted tool direction satisfies
the orientation share. Simultaneous chords with both samples outside
the cone are checked for an interior approach to either pole. At an
interior pass, lowering establishes the swivel at cone entry and holds
it through closest approach and exit. The `singular_hold` flag marks
affected motion. A hold that exceeds the orientation share returns a
localized `Singular` error, including when raw IK could follow a
continuous path by moving the swivel inside the cone. Selecting a
different inverse for a clearance reposition is permitted.

For simultaneous motion, the intended tool axis follows shortest-arc
slerp. The second derivative of the actual-minus-intended unit vector
is bounded by the square of the summed rotary angular spans plus the
square of the slerp angle. Uniform samples and the interpolation remainder
`bound * spacing² / 8` bound the deviation between samples. The chord bound
is converted to an angle, then multiplied by the configured lever in mm.
Segments are bisected and their midpoints re-solved on a connected branch
and winding until this bound fits the orientation share. A zero lever
keeps the same conservative angular threshold as a 1 mm lever, while the
reported linear orientation effect is zero. Splitting keeps every tip
on its original chord. Fixed-axis motion keeps its rotary commands.

Adjacent straight cuts or fed links of one constant-axis span lower as one
command when every post that can run the machine writes their stations on
one line (`straight::LinearWords`). The span must hold every rotary where
its first move finds it. The moves share kind, feed and tag, and all but
one linear word of each station is the same at every supported precision,
including coarser grids an independent post can request. The words are the tip in the work frame, and on a
machine with a single rotary also the linear axes a pivot post states
behind it at the held angle and gauge length. Without the gauge length a
head pivot needs, the stations stay, as they do under wear or cutter
compensation, where the controller offsets the path. A cut keeps its own
length beside a cut that turns back, and is not joined along the tool axis.
Selection still
sees every pose. The joined command is checked for travel and machine
clearance, and timed, as the single block it posts as.

A fed arc or helix stays analytic in part coordinates when its endpoint
radii agree to roundoff and a supported program frame has a principal
plane for it. Lowering checks the mounted work plane and, on a
single-table-rotary machine with fixed rotary commands, the carriage
plane. The carriage transform is rigid at fixed angles, so the original
curve also describes the physical shape used to check travel, machine
clearance, and timing. The selected post checks its own plane and word
precision. Other curves use straight chords sized by the tessellation
share. `Lowered` records the maximum certified angular and linear
orientation deviation and the maximum tessellation deviation.

Lowering and the independent simulator use the same exact-stop block model.
It measures how rapidly the TCP inverse moves each physical joint as the
block progresses. The trace pads sampled carriage secants using a second
derivative bound. It intersects the requested feed with joint velocity
limits, then uses a triangular or trapezoidal progress profile when every
moving joint has acceleration data. The model reserves part of the
acceleration budget for carriage curvature. When acceleration data are
missing it uses constant progress speed with the available rate limits.
The estimate includes programmed dwells and models a stop between blocks.
Controller blending, jerk, and controller-managed tool changes are outside
this estimate. Quantization and arc linearization can change the decoded
block geometry and time.

Absolute linear travel uses the TCP inverse plus work offset and gauge
compensation along the zero-angle spindle. Lowering checks samples and
bounds intervening extrema. It records `LinearTravelSkipped` when either
absolute reference is missing. Relative carriage timing uses zero gauge
when no length is supplied. Feed per revolution uses the active spindle
speed. A lowered move keeps the velocity-only duration for feed audits
and stationary-tip angular feed words. Its achievable duration drives
replay and the program total.

## Cycles, clearance and consumers

A cycle keeps its original hole and cycle data and its fixed rotary
commands. It links holes in a plane perpendicular to the tool axis at
the higher of the neighboring return levels and approaches the next R
plane axially. Its expanded moves include the programmed cut, applicable
pecks, chip-break lifts, boring withdrawal and fine-bore shift. Bottom
dwell advances the timeline. Rigid tapping preserves pitch and reversal
intent for the post.

A reposition retracts along the incoming tool axis to the requested
plane, cylinder or sphere. It turns at a parked part-frame tip, transfers
on the clearance side and approaches along the outgoing direction.
For radial clearance it uses outside tangent segments if the direct
chord would cross inside. With a `PoseClearance` provider, lowering sweeps
the actual TCP trace and bisects only intervals the provider cannot
certify. The deterministic search polls cancellation and caps each
clearance candidate at 20 bisection levels and 131,072 interval queries.
Each interval bound is its tip travel plus the full assembly
radius times the summed rotary angular travel in radians. The caller
supplies a radius covering the complete checked assembly. If clearance
is blocked or unresolved, lowering retries with bounded outward offsets
before reporting `RepositionBlocked`.

Declared machine bodies are checked through the chain during lowering.
For a profile without machine bodies and without a provider, generated
`Start` and `Rewind` clearance uses the geometric withdrawal from
`rewind_distance_mm`.

- **WP-16** consumes the TCP primitives, feed, physical angles, timing and
  cycle intent. The post and readback agree on any conversion from the
  part-frame coordinates described above.
- **WP-14b** can use `Admissible` and the profile's rotary and linear rate
  and acceleration data when smoothing orientation.
- **WP-12** can implement `PoseClearance` for `ClearanceChecker` by
  forwarding `pose_margin` and `path_clear` to its existing methods.
- **WP-30** can supply explicit indexed repositions with its clearance
  geometry and inspect the resolved reason and motion chain.
- **Camcore** can re-export `Admissible`, `Projection` and `AzimuthRange`
  and retain its `AdmissibleAxes` trait with a forwarding implementation.
