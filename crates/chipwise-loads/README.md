# Cutting loads

Run either command from the repository root. Both print JSON and use the same [Rust physics model](../../docs/feeds/command-evaluator.md). The example uses frozen profiles, a synthetic path and illustrative process limits. These numbers have no machine qualification.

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
Replay checks the cutter shape, diameter, stickout and any specified exposed
flute length and uses the supplied assembly for the sweep.

For straight lateral cuts, the profile can describe a flat, ball, bullnose,
chamfer or face mill. A ball has a hemispherical end. A bullnose needs a
positive corner radius. Specify both tip diameter and full included angle
for a chamfer. A face mill uses a square shoulder by default, a rounded
corner when given a radius, or a conical rim with explicit tip diameter
and included angle. These are surfaces of revolution. They omit individual
insert geometry and bottom-edge cutting.

StockView samples signed angular contact at the midpoint of each axial band.
The calculator checks the sampled radius against the profile and integrates
the changing edge radius over that band. Refine the axial step where contact
changes rapidly along a curved nose. A mismatched radius or an unresolved
engaged band leaves the entire sample without a load estimate.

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

Coverage requires a straight lateral move with a fixed axis and a matching
milling profile. Unsupported motion, unresolved profiles and limits on sampling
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
- StockView lowers the original moves and samples the leading surface at subdivision midpoints against the stock at that time. The clock uses commanded speeds and StockView defaults for travel. It excludes machine acceleration. Travel affects stock but produces no load samples. The library returns the final `StockSnapshot` alongside the report.
- Only uncompensated clockwise, fixed-axis, straight lateral cuts and leads with a matching milling profile get load estimates. Curves, axial motion, missing RPM, and unresolved engagement have no suggested rates. Blank portions of the plot are not evidence of clearance. Air means the sampled rings found no contact. Stock pitch, axial and path steps are in mm. Choose a stock pitch fine enough to resolve the axial rings, and repeat at finer spacing to check convergence.
- When every motion has modeled samples, the report compares the integral of projected area over travel with removal from StockView's sweep. The fixture's slot and two side passes span 24 × (6.35 + 1.5 + 3) × 2 = 520.8 mm³. The last pass retraces cleared stock. A close volume match checks the sampled geometry, not the force calibration.

## Rate advice

Both commands always check machine limits and default to the tool's deflection limit. Set process limits with `--min-chip` and `--max-chip` (peak thickness in mm), `--max-force` (peak resultant N), `--max-stress` (MPa) and `--max-deflection` (mm). These are explicit bounds, independent of recommendation search settings.

By default the search can only hold or reduce feed. Allow increases by supplying both `--feed-cap` (mm/min) and `--max-chip`. At fixed RPM the calculator bisects on upper bounds for chip exponents from zero to one and rechecks the chip floor separately. A missing suggestion can mean a conflict, unsupported motion, unknown contact or air. The controlling margin is measured at the commanded feed. A user feed cap may bind before any modeled limit.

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
