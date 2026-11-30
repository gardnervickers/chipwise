# Operation feeds and TCP timing

## Calculate once per operation

Call `feeds::calculate_operation` with an `OperationInput` and keep its
`OperationFeeds` for the operation. It accepts the bundled material name,
a `chipwise_feeds::MachineProfile`, coolant, a normalized `ToolProfile`,
an `OperationClass`, and one of these engagement inputs.

| Engagement input | Use |
| --- | --- |
| `CalculatorDefault` | Search the class's standard axial and radial bounds. |
| `Search(EngagementBounds)` | Supply stock depth, stock allowance, an adaptive width cap, or an authored step. The recommendation still chooses values within the applicable bounds. |
| `Fixed { doc_mm, radial }` | Hold a known milling engagement. Give the radial width in mm or the symmetric adaptive-pocket angle in radians. Drilling requires axial depth and uses full diameter. |

The symmetric adaptive-pocket angle converts to width as
`ae = D × (1 − cos(angle / 2)) / 2`. Stockview reports its own leading-ring
angle, so use stockview's equivalent `ae_mm` for measured engagement.
Tapping and thread milling use their dedicated geometry and calculators.
Thread milling takes engaged length from the tool's flute length.

| Operation class | Cutting profile | Strategy |
| --- | --- | --- |
| Facing | `facing` | `facing` |
| Full-width roughing | `slotting` | `slotting` |
| Adaptive roughing or adaptive pocket | `roughing` | `adaptive_roughing` |
| Pocket or slot | `slotting` | `slotting` |
| Bore | `boring` | `slotting` |
| Contour or profile | `wall_finishing` | `profile_finishing` |
| Floor finish, including flat parallel finishing | `floor_finishing` | `pocket_finishing` |
| Parallel, waterline or scallop surface finish | `surface_finishing` | `profile_finishing` |
| Chamfer | `chamfering` | `profile_finishing` |
| Drilling, including spot drilling | `drilling` | `standard` |
| Thread milling | `thread_milling` | `profile_finishing` |
| Tapping | Dedicated tapping solver | Dedicated tapping solver |

Resolve the family with `calculator_family(kind, flutes)`. Flat and
single-flute end mills with one flute map to `single_flute_endmill`. Other
flat end mills and thread mills map to `flat_endmill`. Ball, bullnose, face
and chamfer mills use their corresponding calculator families. Drills and
taps map to `drill`, and spot drills to `spot_drill`. Unsupported types
produce a typed error.

Use the cutter diameter, flutes, material, stickout, flute length, helix,
shank, corner radius, tip diameter and included angle from the tool
definition. For STEP CAM parity its flat tool-row adapter defaults to
carbide, 30° helix, and two flutes for drill geometry or three otherwise.
It uses tooth height when flute length is absent and retains the tool's
material overrides. Tap defaults at the legacy tapping boundary are HSS and
three flutes. Call `calculate_operation_with_facing_limits` for face mill
insert limits with their declared source and provenance.

The operation policy preserves the STEP CAM 15% spindle-power reserve,
conservative titanium carbide bands, coolant effects, and bore tool-center
feed conversion. Adaptive chip thinning and the long-tool deflection check
use the shared calculator. The output gives nominal spindle and tip feed,
engagement and stepover, chipload, surface speed in m/min, power, torque, limiting
constraints, warnings, and explanations. Use `readouts_at` to evaluate a
milling or drilling operation at the geometry, spindle speed, and tip feed
that will actually run.

## Assign canonical feeds

| Move kind | Feed |
| --- | --- |
| Cut, Lead | Cutting tip feed |
| Plunge, Ramp | Calculator plunge feed, also used for native entry and helix defaults |
| Link | Cutting tip feed for a stay-down link |
| Retract | Cutting tip feed for a fed withdrawal |
| Rapid | `Feed::Rapid` for an explicitly cleared traverse or withdrawal |

A rigid tapping operation uses `Feed::PerRevolution(pitch)` for its
cutting kinds. Hole cycles use the operation's cutting feed. A rigid tap
cycle's pitch must agree with the tapping operation when assigning its feed.
Canonical cycle expansion handles the withdrawal mode. Linkers decide
which retracts or links have enough clearance to use rapid.

`assign_feeds` supports overwrite and fill-missing. Fill-missing preserves
authored feeds, including valid per-revolution feeds. A zero rate, or rapid
on a cutting move or cycle, is a placeholder. Existing spindle starts keep
their direction. Overwrite updates their RPM and fill-missing preserves
positive authored RPM. A cutting span with no active spindle gets a start.
The path is validated before the edit is accepted.

Optional entry and corner reductions default to disabled. Entry scales
newly assigned lead, plunge and ramp feed. For constant-axis cuts the
caller can supply the material side. A turn toward that side uses
`L / (L + R_tool × turn_angle)` for the next move, where `L` is the
shorter of the two adjacent moves. An inside circular move also uses
`R_path / (R_path + R_tool)`. The stronger reduction wins, bounded by
the configured minimum. Synchronized feed remains tied to the pitch.

## Report TCP rate caps

Run `feeds::rotary::feed_report` after kinematics lowering. It consumes
the lowered move durations and cap flags and preserves canonical operation,
span and item indices. It recovers the programmed rate in mm/min using the
move's RPM for per-revolution feed. Effective tip feed is
`60 × tip_length_mm / duration_s`. The per-operation and program totals
include the number of flagged moves, elapsed time added by caps, and the
share of actual cutting time below a threshold. The default threshold is
80% of programmed feed.

Use `feed_report_with_machine` with the same machine model and setup to
include the rapid rate and limiting-joint attribution. Rotary deltas and
straight fixed-angle carriage deltas can be attributed from the available
data.

Before emitting a heavy rotary span, use `rotary_feed_ceiling` with its
tip length `L` and unwrapped physical joint endpoints. For each moving
rotary the ceiling in mm/min is `60 × L × max_rate_deg_s / abs(Δdeg)`.
Use the lowest ceiling, or expect no rotary restriction if every rotary
is stationary. For a single rotation on a wrap of radius `R` this is
`R × ω_max` in matching units. Lowering owns the final timing, including
the effects of linear axes.

## Stock engagement feed hooks

After geometry, linking, and nominal assignment, call
`feeds::engagement::schedule_feeds` with the incoming `DexelStock`,
canonical path, tool assemblies, replay and smoothing options, nominal
feeds, and an `EngagementFeedPolicy`. The `Nominal` policy gives identity
factors. `ConstantChipThickness` evaluates the measured lateral width
and axial depth at the programmed spindle speed with the calculator's
native chip-thinning model. It converts to the original tool-center feed
reference and clamps by the configured factors and the model's feed,
power, torque and deflection limits. Physical limits can take the result
below the minimum requested factor. Resolved air cuts use a separate
factor, default 1.0, within the machine feed limit. Unresolved engagement
and samples without lateral width fall back to the programmed rate and
are counted in the summary.

Stock replay returns a successor snapshot and reports collisions separately.
The schedule rejects any recorded collision and keeps the incoming stock
available for another candidate. Reported max and p95 angle are weighted by
sample count. The proposed time delta uses the scheduled path fractions and
feeds.

The scheduler always sets a maximum along-path step for stock engagement.
The bound is one quarter of the cutter profile's maximum radius, capped at
half of `min_run_mm` when that distance is positive. A finer
`density.path_step_mm` is kept. A coarser setting is reduced to the bound.
Stockview divides each lowered chord or simultaneous segment into intervals
bounded by that step using tip translation plus travel due to tool-axis
swing. It evaluates engagement at the interval midpoints. An invalid step
or an exhausted stockview sample budget returns a typed error. The
scheduler keeps the spacing bound even for long paths.

Only Cut moves receive suggestions. A straight move can split into packets
at least `min_run_mm` long when the move is long enough. Each packet starts
with the lowest sampled factor it contains. Smoothing takes the minimum
across packets separated by at most `min_run_mm` plus half of the effective
step, measuring from packet edges. The half-step margin carries low
observations across packet and contiguous move boundaries. The first and
last packets of a cutting run are capped at their programmed feed because
the endpoints lack a neighboring cutting sample. Adjacent packets on the
same move merge at the lower feed when their values differ by at most the
configured fraction of programmed feed.

Apply with `apply_schedule`, which verifies the original source, writes
changed rates in mm/min, and validates the edited canonical path.

## Gaps

- Lowering supplies aggregate timing for nonlinear carriage motion.
  Rate caps on that motion can have an unknown limiting joint.
- Arcs, helices, and simultaneous segments retain one conservative feed per
  source move to preserve their geometry. The sampled estimate can miss
  engagement features smaller than the path step or the stock grid.
- The scheduler uses dexel engagement directly. A consumer adding a WP-13 drop-field
  check should account for low estimates near vertical walls and cutter
  rims, where the grid can miss ledges. Use an allowance or a finer grid
  before admitting a close approach. [WP-13 drop-field notes](../chipwise-stockview/README.md#accuracy-and-planning-margins)
- The stock successor carries timestamps from the original programmed
  feeds. Use the time delta for estimates or replay the applied path to
  obtain retimed stock history.
- The caller supplies a normalized `ToolProfile`. Converting tool definitions
  such as `chipwise_tools::Tool` is the adapter's responsibility.
- WP-17 added `builtin_material`, `builtin_tool_family`, and
  `builtin_strategy` in `chipwise_feeds::calculator`, plus
  `chipwise_feeds::ProfiledOptions::set_insert_limits` to reuse the typed
  calculator catalog and insert limits.
- WP-17 made `chipwise_cam::cutting::resolve_tool` public for legacy catalog
  rows and added `chipwise_cam::Planner::plan_preview_with_cut_observer`.
  The observer receives a `CutCalculation` with the resolved inputs and
  nominal readouts, plus `CutReadoutParameters` and effective readouts for
  supported cuts. The differential tests use these to compare the same
  operations and settings.

## Strategy and adapter use

- **WP-21 and WP-25** calculate once for each profiling or adaptive operation.
  Build the canonical path with its move intent, then assign feeds before
  lowering or stock replay.
- **WP-22** can call the policy directly for a measured
  `EngagementSample`, or use the schedule after creating a candidate path.
  Path generation still owns its radial engagement and clearance criteria.
- **WP-50** can map the legacy resolved calculator inputs into
  `OperationInput` and map its operation readouts to the app. Job-specific
  feed and geometry overrides, surface-finish limits, and posting stay
  with their existing layers.
