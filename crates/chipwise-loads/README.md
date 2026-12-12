# Cutting loads

Run either command from the repository root. Both print JSON and use the same [Rust physics model](../../docs/feeds/command-evaluator.md). The example uses frozen profiles, a synthetic path and illustrative process limits. These numbers have no machine qualification.

For display only, `Calculator::preview_engagement` includes every observed
contact strip at its sampled width. The simulator marks the estimate as
partial if even one engaged strip is unresolved, including when all of them
are unresolved. It can err in either direction. Missing ring evidence,
unsupported motion and mismatched geometry still leave gaps. The preview
exposes no limit assessment or rate advice. Strict queries and reports
withhold loads and suggestions for any unresolved contribution.

The workbench **Stock accuracy** setting changes the replay grid without
replanning toolpaths. Custom spacing is a maximum in millimeters. The grid
fits whole cells on each axis, so actual spacing can be slightly finer.
The sidebar and load sampler use the largest actual pitch for the current
setup. Hover the value for all three pitches. The drawn volume is capped
at 384 cells on its longest axis. This display cap does not limit the
grid used for replay. Finer grids cost more memory and sampling time.

With a fixed tool axis, replay checks for stock transitions along straight
cutting edges and can split a strip at a machined floor. A one-cell skim
can have enough support even when the region above the floor is clear.
Genuinely unsupported contact stays partial in the display. For arcs and
helices the timeline groups short playback chords by distance traveled and
probes the original chord containing the group midpoint. Short events may
still fall between probes.

## Use from a planner or simulator

Prepare one calculator from the selected machine, range, cutter and material.
If you already have the signed engagement immediately before a straight
clockwise cut, call `calculator.evaluate_engagement(&engagement, motion)`.
`motion` is a `chipwise_feeds::physics::Motion` with RPM and tool-center
mm/min. This reads the commanded load without running a feed search or
advancing the stock.

For a candidate path, pass the planner's `ToolTable` and an
`Arc<dyn StockSnapshot>` in the same part frame. Clone the Arc for each
alternative starting at that stock. The caller associates the profile with
the table's tool ID, including material, flutes, helix and beam properties.
Replay checks the cutting diameter, stickout and any specified exposed
shank diameter and flute length and uses the supplied assembly for the sweep.

`Calculator::new` checks the assembly against the shape in the feed
profile. It supports a flat, ball, bullnose, chamfer or face mill and drills. A ball has a hemispherical end. A bullnose needs a
positive corner radius. Specify both tip diameter and full included angle
for a chamfer. A face mill uses a square shoulder by default, a rounded
corner when given a radius, or a conical rim with explicit tip diameter
and included angle. Drilling requires a full included point angle and
accepts a specified tip diameter. The default is a sharp point.

Use `Calculator::from_profile` to evaluate the supplied assembly's cutting
surfaces directly, including barrels, tapers, reduced-neck thread heads
and custom revolved profiles. For thread mills this measures the head
envelope, which omits individual thread teeth.
The feed profile still supplies nominal dimensions, tooth count, helix,
material and machine data. The caller is responsible for the correspondence
between those properties and the mounted cutter.

StockView samples signed angular contact on axial bands along the flank
and radial bands across a face. Lateral cuts with standard milling shapes
integrate the modeled edge radius analytically. Plunges, straight ramps,
drilling and supplied profiles use sampled strips with midpoint phase.
Refine the step where contact changes rapidly along the nose. In strict
reports a mismatched radius or an unresolved engaged band leaves the
entire sample without a load estimate. The model omits individual insert and chisel-edge geometry.

`Metric::ThrustForceN` reports estimated mean axial force magnitude. The
calculator checks it against `machine.max_thrust_n` when supplied. A
nominal plunge estimate cannot establish that a cutter is center-cutting.

```rust
use chipwise_loads::{Calculator, Metric, Policy, ReplayOptions};
use chipwise_stockview::{CommitOptions, EngagementDensity};

let calc = Calculator::new(&profiles, None, Policy::default())
    .map_err(|error| error.message)?;
let options = ReplayOptions {
    commit: CommitOptions { spindle_rpm: Some(rpm), ..Default::default() },
    density: EngagementDensity { path_step_mm: Some(0.4), ..Default::default() },
    ..Default::default()
};
let run = calc.analyze_path(&path, &tools, stock.clone(), options)?;
if let Some(peak) = run.report.peak(Metric::SpindleUtilization) {
    println!("{}% at {:?} mm", 100.0 * peak.value, peak.sample.tip_mm);
}
```

- `analyze_paths(&paths, ...)` carries stock, clock and spindle events across
  paths for one tool. For another tool, supply the successor `run.stock`
  with its inherited clock and RPM, set `spindle_direction` to
  `run.spindle_direction` and leave `commit.spindle_rpm` unset. The default
  direction is clockwise. Set `suggest_feeds` to opt into local rate advice.
  The stock model must support chronological engagement commits. Combined
  reports also need the preceding commits' total tip travel.
- `report.at_time(seconds)` uses the stock clock. `report.at_distance(mm)`
  starts at zero for this report and counts all lowered tip travel, including
  rapids. `report.at_move(path_index, lowered_move, fraction)` identifies a
  pass unambiguously even at a repeated XYZ. Both indexes start at zero.
  The fraction and sample intervals include their start and exclude their end.
  Each query returns the probe representing the interval, without interpolating
  its loads. Travel gaps have no sample. Unsupported or unresolved cutting
  samples retain their source with absent loads. Sampled air has zero load.
- `report.peak(metric)` returns the earliest maximum among known predictions
  with the complete source sample, or `None` without any known predictions.
  Spindle utilization is the larger of power and torque fractions at that
  sample's RPM. A fraction above one exceeds capacity. Maxima cannot bound
  missing samples or contact changes between probes.

See [the external library tests](tests/library.rs) for complete examples.

### Strategy assertions and manual comparisons

Use the report returned by `analyze_path` or `analyze_paths`. For example,
a strategy test with its own force and spindle limits can use

```rust
let loads = &run.report;
assert!(loads.peak_spindle_pct().expect("spindle coverage") < 85.0);
assert!(loads.peak_force_n().expect("force coverage") < 400.0);
assert!(loads.overload_duration_s().expect("spindle coverage") < 0.1);
let force = loads.statistics(Metric::PeakResultantForceN).unwrap();
let p99 = loads.percentile(Metric::PeakResultantForceN, 99.).unwrap();
let seconds = loads.duration_above(Metric::PeakResultantForceN, 300.).unwrap();
println!("{} N std. dev., {p99} N P99, {seconds} s above 300 N", force.std_dev);
```

These queries return `None` for an empty report or any missing value of
the requested metric. Use `peak(metric)` to locate the largest **known**
sample when diagnosing partial coverage. Generic spindle utilization is a
fraction. `peak_spindle_pct()` and the summary's `spindle_pct` use percent.
Overload duration counts seconds strictly above spindle capacity, counting
simultaneous power and torque excess once. Other limits can be checked
individually with `duration_above`.

`summary()` totals resolved cutting, sampled air and unknown feed seconds
separately. Travel gaps and dwells have no weight. Mean, population standard
deviation and percentiles include zero-load air cuts. Each sample is weighted
by its interval duration even where adaptive sampling puts many probes close
together. The percentile is the smallest observed value covering the requested
percentage of time, from 0 to 100. The path CLI's JSON and offline plot include
the same summary. For your own serializer use `report.with_summary()`.

### Physics checks

Run the small replay cases with
`cargo nextest run --cargo-profile quick -p chipwise-loads -E 'package(chipwise-loads)'`.
The [slot and facing cases](tests/convergence.rs) compare integrated swept
area, simulated stock loss and constant-energy power to analytical sections
at three pitches. They refine path and axial sampling along with the grid.
The face mill can lose support at the stock exit. The test integrates the
display estimate across the whole pass and checks that any missing strict
readings remain visible. The [corner case](tests/corner.rs) checks the chip
and force rise against the previous slot boundary. The [axial cases](tests/surface.rs)
check ramp volume, drill point geometry, torque, thrust and recuts.
These are numerical checks of the model under specified assumptions. They
do not establish measured machine accuracy or rule out peaks between probes.

## Workbench playback

Toggle **Loads** beside the simulation timeline to show or hide the overlay.
It starts off. The blue spindle utilization and purple peak cutter force
traces share the stock timeline and its playhead. Scrub the timeline to
inspect both estimated values at the upper left of the 3D view. Each pixel retains the largest estimate it covers.
The meters show the interval at the cursor, so a narrow peak can be higher
than the current reading. When spindle utilization exceeds 100%, a dashed line marks that threshold.

The workbench requests `/api/jobs/{id}/sim/loads` per setup only while the
mode is enabled. It uses the existing stock sweep, the job calculator's
tool and material profiles and machine overrides, and the programmed feed
and RPM. Playback timing locates each reading. Speed controls do not change
the prediction. These estimates do not include controller acceleration,
measured motor current or machine calibration beyond the supplied profile.
They have no effect on verification, posting or feed commands.

Playback uses fixed-axis lines and the replay chords for arcs and helices.
Coverage requires a matching cutting profile. Unsupported motion, unresolved profiles and limits on sampling
work leave gaps with a reason at the cursor. The UI uses fixed spacing
(one quarter diameter capped at 1 mm, at least the stock resolution) and
limits each setup to 32,768 intervals and 64 million stock probes, with up
to 4 million per move. For tighter control over density or adaptive
refinement, use the library.

## Straight wall

```sh
d=crates/chipwise-loads/examples
nix develop -c cargo run --locked --profile quick -p chipwise-loads -- wall \
  --profile "$d/profile.json" --stepdown 2 --stepover 1.5 --rpm 3000 --feed 360
```

The wall command requires a cylindrical edge. Use path replay for round or
conical edges, whose immersion changes with height.

Stepdown and stepover are absolute millimetres. Feed is tool-center mm/min. The example removes 1.08 cm³/min and predicts about 90 N peak resultant force. Change the normalized `ProfileSnapshot` JSON to change machine, cutter or material. Supply `--range NAME` if the machine has multiple spindle ranges.

## Inspect a path without editing it

```sh
d=crates/chipwise-loads/examples
nix develop -c cargo run --locked --profile quick -p chipwise-loads -- path \
  --profile "$d/profile.json" --stock "$d/stock.json" --path "$d/path.json" \
  --max-force 105 --max-chip 0.045 --feed-cap 650 \
  --plot loads.html > loads.json
```

Open the new HTML file locally. It embeds the samples and works offline. The cursor starts at peak force. Hover or use the slider to inspect the original time, operation, zero-based span, item, lowered move, tip position, RPM, limits and advisory feed. Omit `--plot` for JSON only. Use a fresh output filename each time.

- Input is a native `ToolpathDocument`, one tool across ordered operations, plus a box in the same part coordinate system. The profile supplies the cutter and exposed flute length. If `tool_id` is absent the caller is responsible for matching the single tool. The stock file can set initial clockwise RPM. Spindle events take precedence, including across operations. Feed per revolution requires an active spindle.
- Add `--tools FILE` to use an explicit assembly. The file contains a serialized `chipwise_stockview::ToolTable`, a JSON object keyed by tool ID with an assembly as each value. This selects the supplied-profile calculation just like `analyze_with_tools` in Rust.
- StockView lowers the original moves and samples the leading surface at subdivision midpoints against the stock at that time. The clock uses commanded speeds and StockView defaults for travel. It excludes machine acceleration. Travel affects stock but produces no load samples. The library returns the final `StockSnapshot` alongside the report.
- Replay estimates loads for uncompensated clockwise, fixed-axis straight cuts, leads, ramps and plunges. Drill and dwell cycles use the cutting stroke of each hole. Drill tools require feed into stock along the axis. Other cycles, curved moves, missing RPM and unresolved engagement have gaps. Blank portions of the plot are not evidence of clearance. Air means the sampled rings found no contact. Stock pitch, axial and path steps are in mm. Choose a stock pitch fine enough to resolve the axial rings, and repeat at finer spacing to check convergence.
- When every motion has modeled samples, the report compares the integral of projected area over travel with removal from StockView's sweep. The fixture's slot and two side passes span 24 × (6.35 + 1.5 + 3) × 2 = 520.8 mm³. The last pass retraces cleared stock. A close volume match checks the sampled geometry, not the force calibration.

## Rate advice

Both commands always check machine limits and default to the tool's deflection limit. Set process limits with `--min-chip` and `--max-chip` (peak thickness in mm), `--max-force` (peak resultant N), `--max-stress` (MPa) and `--max-deflection` (mm). These are explicit bounds, independent of recommendation search settings.

Feed suggestions are limited to standard lateral milling. Axial, mixed and supplied-profile samples provide loads only. By default the search can only hold or reduce feed. Allow increases by supplying both `--feed-cap` (mm/min) and `--max-chip`. At fixed RPM the calculator bisects on upper bounds for chip exponents from zero to one and rechecks the chip floor separately. A missing suggestion can mean a conflict, unsupported motion, unknown contact or air. The controlling margin is measured at the commanded feed. A user feed cap may bind before any modeled limit.

These are pointwise estimates. They do not account for unsampled peaks, braking, controller blending, chatter, holder collisions or actual machine response. No posted code is generated or modified.

## Adaptive sampling and simulated load meter

Fixed travel spacing remains the default. To refine the example replay, add
`"adaptive_step_mm": 0.05` alongside `"path_step_mm": 0.4` in the stock
JSON. The finer step must be positive and no larger than the base step.
The [benchmark](../../docs/research/2026-12-12-adaptive-engagement.md)
compares this setting with a uniform 0.05 mm replay.

StockView retains every base midpoint and probes half a fine step from
both ends of each lowered cutting move longer than the target spacing.
It bisects gaps where any signed interval or engaged ring resolution changes
until the neighbors agree or their spacing reaches the target. Every probe
queries the original stock history at its own time. Probes do not split or
reschedule the motion. The existing per-path sample and ring budgets include
all additional probes. Exceeding a budget fails the analysis.

Each sample represents the interval halfway to its neighbors, clipped to
the move boundaries. Use `distance_mm` for integrated quantities on supported
lines. Counting samples biases comparisons toward rapidly changing contact.
The chart shows the estimated distance over any checked limit when every
sample has known load and distance.

Scrub the report or select **Jump to peak force**. Peak cutter force is
compared with the optional `--max-force` value. The other two bars compare
mean power and torque with the modeled spindle capacities at that RPM.
A tick marks 100%. Missing limits or loads have no percentage. These
predictions are quasi-static estimates, independent of measured motor current.

Matching probes can straddle an unseen feature. Reduce the base step to
look for short islands, and refine angular and axial resolution independently.
The target controls refinement of observed changes only. Even the dense
reference cannot certify continuous coverage.
