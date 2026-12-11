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
flat end mills, thread mills and barrel mills map to `flat_endmill` for
nominal data lookup. Ball, bullnose, face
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
that will actually run. The returned `CutResult` includes peak force, bending
stress, deflection, feed diagnostics and individual limit violations.
`command_status()` checks the modeled limits independently of the original
search ranges. `valid` checks both. For example, a lighter cut can fall
outside the depth range and still meet every modeled limit. The operation
uses its nominal orbit conversion. For a different orbit, pass its own
`contour_to_center` ratio to `chipwise_feeds::evaluate_programmed_cut`.
The feed limit uses tool-center speed and the load uses contour speed.

## Assign canonical feeds

| Move kind | Feed |
| --- | --- |
| Cut, Lead | Cutting tip feed |
| Plunge, Ramp | Calculator plunge feed, also used for native entry and helix defaults |
| Link | Cutting tip feed for a stay-down link |
| Retract | Cutting tip feed for a fed withdrawal |
| Rapid | `Feed::Rapid` for an explicitly cleared traverse or withdrawal |

Thread milling uses a 3D tool-center feed at the major diameter. The
calculator supplies a contour XY target. `ThreadFeed::nominal` converts
that target using the pitch and nominal orbit, and `ThreadFeed::at_radius`
preserves the contour target at each actual helical radius up to the
programmed center-feed ceiling. The prismatic pattern accounts for pilot
diameter, pass count, stock allowance and spring passes. Reassign rates
on canonical helices before converting them to chords. This kinematic
conversion does not estimate remaining stock or change the nominal
thread-load model.

A rigid tapping operation uses `Feed::PerRevolution(pitch)` for its
cutting kinds. Hole cycles use the operation's cutting feed. A rigid tap
cycle's pitch must agree with the tapping operation when assigning its feed.
Canonical cycle expansion handles the withdrawal mode. Linkers decide
which retracts or links have enough clearance to use rapid.

`assign_feeds` supports overwrite and fill-missing. Fill-missing preserves
authored feeds, including valid per-revolution feeds. A zero rate, or rapid
on a cutting move or cycle, is a placeholder. Existing spindle starts keep
their direction. Overwrite updates their RPM and fill-missing preserves
positive authored RPM. Fill-missing scales missing per-minute cutting and
cycle rates by `min(1, active RPM / nominal RPM)` to preserve advance per
revolution on a slower spindle. Increasing RPM alone cannot authorize a
higher feed. A cutting span with no active spindle gets a start. Assignment
validates path structure. Recheck the actual commands at their intended
engagement to assess load, including any preserved authored rates.

### Use the actual contact diameter

For a finish pass with known contact, call `feeds::surface_rates` with the
requested surface speed, feed per tooth, flute count and machine limits.
Set `SurfaceRatesInput::contact_diameter_mm` to twice the radius of the
cutter at the identified contact. For a fixed contact fraction on a barrel
this diameter is constant along the pass, even when the tool axis changes.
Use the returned RPM and tip feed when authoring canonical moves. With the
option absent, the conversion uses the nominal diameter. Existing operation
recommendations and feed assignment retain their current behavior.

The conversion computes `rpm = 1000 V / (π D)` and `feed = rpm × teeth × fz`.
RPM is reduced when the spindle or feed cap binds, keeping feed per tooth
constant. The returned surface speed reports the result after capping. Use
cutting data appropriate for the actual engagement and tool. The conversion
does not model cutting power, chip thinning or rotary-joint feed limits.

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

## Gaps

- Lowering supplies aggregate timing for nonlinear carriage motion.
  Rate caps on that motion can have an unknown limiting joint.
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
- Engagement-driven feed scheduling (varying feed along a path from measured
  stock engagement) and entry or corner slowdowns were removed on 2026-11-30
  and are deferred. Feeds are constant per move kind within an operation.
- **WP-22** owns its radial engagement control in path generation.
- **WP-50** can map the legacy resolved calculator inputs into
  `OperationInput` and map its operation readouts to the app. Job-specific
  feed and geometry overrides, surface-finish limits, and posting stay
  with their existing layers.
