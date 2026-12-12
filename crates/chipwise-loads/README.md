# Cutting loads

Run either command from the repository root. Both print JSON and use the same [Rust physics model](../../docs/feeds/command-evaluator.md). The example uses frozen profiles, a synthetic path and illustrative process limits. These numbers have no machine qualification.

## Straight wall

```sh
d=crates/chipwise-loads/examples
nix develop -c cargo run --locked --profile quick -p chipwise-loads -- wall \
  --profile "$d/profile.json" --stepdown 2 --stepover 1.5 --rpm 3000 --feed 360
```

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
- Only uncompensated clockwise, fixed-axis, straight lateral cuts and leads with a flat end mill get load estimates. Curves, axial motion, missing RPM, and unresolved engagement have no suggested rates. Blank portions of the plot are not evidence of clearance. Air means the sampled rings found no contact. Stock pitch, axial and path steps are in mm. Choose a stock pitch fine enough to resolve the axial rings, and repeat at finer spacing to check convergence.
- When every motion has modeled samples, the report compares the integral of projected area over travel with removal from StockView's dexel sweep. The fixture's slot and two side passes span 24 × (6.35 + 1.5 + 3) × 2 = 520.8 mm³. The last pass retraces cleared stock. A close volume match checks the sampled geometry, not the force calibration.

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
