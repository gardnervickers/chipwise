# Feeds presets and CAM readouts

Call these methods through `chipwise_feeds::dispatch_result(method, &input)`. Each method name also names a function re-exported from `chipwise_feeds`. Dispatch returns the JSON value shown below or a `FeedsError`. The `dispatch` wrapper adds `{"ok":true,"result":…}` or `{"ok":false,"error":…}`. In the native JSON-lines host, pass the method as `kind` and include the request ID.

Lengths are mm, feed is mm/min, surface speed is m/min, Ra is µm, and cycle time is seconds. Ranges are inclusive objects with `minimum` and `maximum`. Examples use abbreviated responses, with numerical values rounded for reading. Identifiers prefixed by `$` in example requests stand for full JSON objects to substitute before dispatch.

## Calculated values and hints

Return `Explanation.text` beside each `Calc` value. Match `Explanation.field` to the readout and use `limited_by` for machine-readable behavior. `value` is the numeric output, `unit` is its display unit, and `source` identifies the input or modeled constraint behind the hint. A readout can be derived from a model with headroom, such as predicted power at 35% of the spindle's limit. Keep a user's editable value in the operation's override state and present the calculated value separately when offering Reset to calculated.

This is a minimal example of a `ProfileSnapshot` (`$profiles`).

```json
{
  "machine": {
    "name": "Example mill", "min_rpm": 500, "max_rpm": 8000,
    "peak_torque_rpm": 4000, "max_feed_mm_min": 2500, "spindle_power_kw": 1.0
  },
  "tool": {
    "name": "6 mm carbide endmill", "family": "flat_endmill", "tool_material": "carbide",
    "diameter_mm": 6, "flutes": 3, "stickout_mm": 18, "flute_length_mm": 12,
    "shank_diameter_mm": 6, "modulus_gpa": 500, "max_deflection_mm": 0.025
  },
  "family": {"name": "flat_endmill", "geometry": "flat"},
  "material": {
    "name": "aluminum", "unit_power_kw_per_cm3_min": 0.015,
    "tooling": {
      "carbide": {
        "surface_speed_m_min": {"minimum": 80, "maximum": 150},
        "chipload_ratio": {"minimum": 0.0033333333333333335, "maximum": 0.01}
      }
    }
  },
  "strategy": {"name": "standard"}
}
```

Use an explicit `CalculationOptions` object (`$options`).

```json
{
  "doc_mm": {"minimum": 1, "maximum": 4},
  "woc_mm": {"minimum": 0.5, "maximum": 1.5}
}
```

### `apply_intent`

Takes `{profiles, options, intent?}`. Intent defaults to `normal`. Returns `{options, changes, spindle_power_fraction}`. `changes` is an array of explanation objects. A non-null spindle fraction is an extra power ceiling that requires a machine snapshot to enforce. Use `calculate_with_intent` for a complete solve, including automatic speed resolution before the spindle cap and the preset's power ceiling.

```json
{"profiles":"$profiles","options":"$options","intent":"conservative"}
```

```json
{
  "options":{"doc_mm":{"minimum":1,"maximum":2.8},"woc_mm":{"minimum":0.5,"maximum":1.1}},
  "spindle_power_fraction":0.6
}
```

Conservative uses the lower 30% of the resolved speed and chipload bands, the lower 60% of variable engagement bands, half the strategy's normal deflection allowance, and at most 60% of rated spindle power. Aggressive uses the upper 30% of speed and chipload bands, caps the 1.5× deflection factor at the strategy allowance, and uses at most 90% of rated spindle power. When the base calculation is already at the strategy ceiling, Aggressive keeps that allowance. An existing tighter machine power cap still applies. Explicit speed and chipload ranges skip preset slicing. Fixed engagement is honored. A user deflection limit can tighten the applied policy.

### `calculate_with_intent`

Takes `{profiles, options, request?: {intent?, coolant?}}`. Defaults are `normal` and `flood`. Returns `{outcome, explanations, notes}`. The original `CalculationOutcome` shape nests the solved cut, effective recommendation request and defaults, warnings, and either a result or refusal details. When the solver finds a best attempt, inspect its validity before using it. The policy notes use `{severity,text}`.

```json
{"profiles":"$profiles","options":"$options","request":{"intent":"normal","coolant":"flood"}}
```

```json
{
  "outcome":{"result":{"rpm":7957.7472,"woc_mm":1.5,"doc_mm":4},"error":null},
  "notes":[]
}
```

With Normal and Flood, the nested outcome is identical to `calculate` with the same snapshot and options. Other coolant modes adjust the source speed and chipload bands before machine limits are evaluated. These factors also apply to explicitly supplied bands. Keep `outcome.request` as the `$recommendation` and `outcome.result` as the `$cut` for calls that refine this cut.

### `coolant_effect`

Takes `{material, tool_material, mode}`. Use the material profile name or family ID and the tool material string. Modes are `flood`, `mist`, `air`, and `off`. Returns `{speed_scale, chipload_scale, recommended, severity, explanations}`. Severity is `none`, `note`, or `warning`. Unknown combinations keep neutral factors and return a note. The table's values are starting heuristics for the requested material and cutter class. Manufacturer-specific coolant guidance can vary by cutter and operation. [Sandvik Coromant milling guidance](https://www.sandvik.coromant.com/en-us/knowledge/milling/dry-milling-or-with-cutting-fluid)

```json
{"material":"titanium","tool_material":"carbide","mode":"off"}
```

```json
{"speed_scale":0.5,"chipload_scale":0.8,"recommended":"flood","severity":"warning"}
```

### `explain_cut`

Takes `{profiles, options, outcome?, result?, intent?, coolant?}` with exactly one of `outcome` or `result`. Use the original profiles and options with the full outcome when available. The outcome carries the effective bounds and machine capability. The result-only route uses the supplied profiles and options. Attach optional intent and coolant values when those policies were applied. Returns an array of explanation objects, or an empty array if the outcome has no modeled readouts.

```json
{"profiles":"$profiles","options":"$options","outcome":"$outcome","intent":"normal","coolant":"flood"}
```

```json
[
  {
    "field":"rpm","value":7957.7472,"unit":"rpm","limited_by":"material_speed","source":"defaults.material",
    "text":"7957.7472 rpm. The selected 150 m/min cutting speed is translated to rpm using the 6 mm engaged diameter. Surface speed comes from the 80–150 m/min range. The range comes from aluminum cutting data for carbide."
  }
]
```

Milling returns a `stepover_mm` hint for `woc_mm` and a `feed_per_tooth_mm` hint for the programmed feed. Drilling uses mm/rev for chipload and provides a thrust hint. Explanations read the actual modeled utilization and rejected constraints, so a field selected from a range can describe headroom or a nearby limit. They include machine RPM and feed, material speed, spindle power and torque, bending or deflection, chipload and chip thinning, intent/coolant adjustments, stock or tool geometry, cutting force, thrust, and overrides where applicable.

## Surface finish

### `stepover_for_ra`

Takes `{target_ra_um, tool, surface, real_world_factor?}`. Here `tool` is `{diameter_mm, flutes, corner_radius_mm?, ballnose?}` and `surface` is `floor`, `wall`, or `freeform`. Returns `{stepover_mm, max_feed_per_tooth_mm, predicted_scallop_height_mm, predicted_scallop_ra_um, predicted_feed_mark_height_mm, predicted_feed_mark_ra_um, predicted_ra_um, limited_by, explanations}`. `limited_by` is `scallop`, `feed_marks`, or `both`.

For either pitch \(s\), geometric height is \(s^2/(8R)\) in mm and Ra is approximately \(1000(0.032)s^2/R\) in µm. The optional factor, at least 1 and defaulting to 1.5, multiplies the Ra estimate to allow for runout and deflection. The larger of the two mark estimates governs. Rounded contact uses the ball or corner radius. Freeform requires a rounded cutter. A flat floor with overlapping passes or a wall cut with the straight flank has no modeled stepover cusp. For those surfaces, the stepover and scallop readouts are null and the feed-mark estimate uses half the cutter diameter. CAM still sets coverage and checks the cutter contact for the actual surface.

```json
{"target_ra_um":0.8,"tool":{"diameter_mm":10,"flutes":2,"ballnose":true},"surface":"freeform"}
```

```json
{
  "stepover_mm":0.288675,"max_feed_per_tooth_mm":0.288675,
  "predicted_scallop_height_mm":0.00208333,"predicted_scallop_ra_um":0.8,
  "predicted_feed_mark_height_mm":0.00208333,"predicted_feed_mark_ra_um":0.8,
  "predicted_ra_um":0.8,"limited_by":"both"
}
```

### `ra_for_stepover`

Takes `{tool, surface, real_world_factor?, stepover_mm?, feed_per_tooth_mm?}`. Supply at least one pitch applicable to the surface. Returns the same predictions and explanations as `stepover_for_ra`, without the two pitch outputs. A prediction for an omitted mark is null.

```json
{
  "tool":{"diameter_mm":10,"flutes":2,"ballnose":true},"surface":"freeform",
  "stepover_mm":0.25,"feed_per_tooth_mm":0.125
}
```

```json
{
  "predicted_scallop_height_mm":0.0015625,"predicted_scallop_ra_um":0.6,
  "predicted_feed_mark_height_mm":0.000390625,"predicted_feed_mark_ra_um":0.15,
  "predicted_ra_um":0.6,"limited_by":"scallop"
}
```

### `clamp_cut_for_ra`

Takes `{request, result, max_feed_per_tooth_mm}`, where the first two values are a matching `RecommendationRequest` and milling `CutResult`. Returns `{result, clamped, explanations}`. The recalculation uses the existing cut's RPM, stepdown, and radial engagement. If the new feed drives chipload below the allowed range, the nested result is invalid and its explanation describes the conflict. Use `result.valid` before emitting feeds to a toolpath.

```json
{"request":"$recommendation","result":"$cut","max_feed_per_tooth_mm":0.04}
```

```json
{"clamped":true,"result":{"rpm":7957.7472,"feed_mm_min":954.9297,"chipload_mm":0.04,"valid":true}}
```

## Tool reach

### `reach_plan`

Takes `{tool, required_reach_mm, holder_clearance_mm, max_deflection_mm, max_stickout_mm?}` with the full `ToolProfile`. Returns `{stickout_mm, max_radial_force_n, deflection_mm_per_n, stickout_ratio, stickout_severity, blocker, explanations}`. Use the sum of cut reach and holder clearance, rounded up to a whole mm and bounded by the supplied tool or holder maximum. A non-null `blocker` means the cap leaves insufficient reach. The severity is `note` above 4× cutter diameter and `warning` above 6×. The engine's stepped cantilever estimates bending under a point load at the tool tip with a rigid holder.

```json
{"tool":"$profiles.tool","required_reach_mm":16.2,"holder_clearance_mm":3,"max_deflection_mm":0.025}
```

```json
{
  "stickout_mm":20,"max_radial_force_n":227.404801,"deflection_mm_per_n":0.000109936113,
  "stickout_ratio":3.333333,"stickout_severity":"none","blocker":null
}
```

Copy the returned stickout into the tool snapshot before solving feeds or engagement.

### `deflection_at_force`

Takes `{plan, radial_force_n}` with the full response from `reach_plan` as `plan`. Returns `{deflection_mm, explanations}`. It is also available as `ReachPlan::deflection_at_force`.

```json
{"plan":"$reach_plan","radial_force_n":100}
```

```json
{"deflection_mm":0.010993611}
```

### `deflection_limited_engagement`

Takes `{request, doc_mm, surface_speed_m_min, chipload_mm, max_deflection_mm, max_woc_mm?}`. Returns `{max_woc_mm, doc_mm, peak_force_n, max_peak_force_n, deflection_mm, explanations}`. The cut's DOC, surface speed, and chipload are fixed. The width ceiling defaults to the cutter diameter. The model uses peak resultant force at half the cutting depth and includes machine holder compliance. This calculation isolates bending. Pass the resulting width ceiling into the cut solver to check feed, spindle and other modeled constraints.

```json
{
  "request":"$recommendation","doc_mm":4,"surface_speed_m_min":140,"chipload_mm":0.04,
  "max_deflection_mm":0.001,"max_woc_mm":1.5
}
```

```json
{
  "max_woc_mm":0.133990569,"doc_mm":4,"peak_force_n":14.162705338,
  "max_peak_force_n":14.162705709,"deflection_mm":0.000999999974
}
```

## Cycle time

### `estimate_cycle_time`

Takes `{motions, kinematics?, start?, blend?}`. `start` is an absolute `{x,y,z}` in mm and defaults to the origin. Each motion has a `type` tag.

| `type` | Fields |
| --- | --- |
| `rapid` | Absolute endpoint `x, y, z` |
| `linear` | Absolute endpoint `x, y, z`, `feed_mm_min` |
| `arc` | Absolute endpoint `x, y, z`, center offsets `i?, j?, k?` in mm from the start, `clockwise`, `plane`, `feed_mm_min` |
| `dwell` | `seconds` |
| `tool_change` | Tool number `tool` |
| `spindle` | Target `rpm` |
| `op` | String `id` and `name` |

An arc's omitted offsets default to zero. Clockwise is viewed from +Z for `xy`, +Y for `xz`, and +X for `yz`. Matching planar endpoints mean a full circle. Motion along the perpendicular axis makes it a helix. Cutting distance includes the helix pitch.

| Kinematics field | Default |
| --- | --- |
| `rapid_mm_min` | 6000 mm/min, accepts a scalar or `{x,y,z}` |
| `max_feed_mm_min` | 4000 mm/min |
| `accel_mm_s2` | 500 mm/s² |
| `tool_change_s` | 8 s per event |
| `spindle_accel_s_per_krpm` | 0.25 s per 1000 rpm of speed change |
| `feed_override` | 1.0 as a multiplier, applied before the machine feed cap |

Rapids time each axis separately with trapezoidal or short-move triangular acceleration. The slowest axis determines the duration. Rapid distance sums the endpoint chords. Spindle time starts at zero, charges for the magnitude of each RPM change, and assumes every tool change stops the spindle within the tool-change delay. The default exact-stop result is a conservative upper estimate within the supplied machine timing model. Set `blend:true` to estimate corner speed between adjacent linear cutting moves, bounded by their angle, feed, and available acceleration distance.

Returns `{total_s, cutting_s, rapid_s, dwell_s, tool_change_s, spindle_s, cutting_distance_mm, rapid_distance_mm, total_distance_mm, formatted, conservative_estimate, per_op, explanations}`. Each operation repeats the timing fields, distance fields, formatted duration and explanations, with its own `id` and `name`. Motions before the first marker are grouped under `Setup` with a null ID.

```json
{
  "motions":[
    {"type":"op","id":"op-1","name":"Face"},
    {"type":"rapid","x":30,"y":90,"z":0},
    {"type":"tool_change","tool":2},
    {"type":"spindle","rpm":6000}
  ],
  "kinematics":{"rapid_mm_min":{"x":7200,"y":3600,"z":3600},"accel_mm_s2":120}
}
```

```json
{
  "total_s":11.5,"cutting_s":0,"rapid_s":2,"dwell_s":0,"tool_change_s":8,"spindle_s":1.5,
  "cutting_distance_mm":0,"rapid_distance_mm":94.86833,"total_distance_mm":94.86833,
  "formatted":"00:12","conservative_estimate":true,
  "per_op":[{"id":"op-1","name":"Face","total_s":11.5,"formatted":"00:12"}]
}
```

## Policy tables

Edit the `.yml` twins in `mymill_feeds/profiles/intent/` and update the matching JSON tables under `crates/chipwise-feeds/src/tables/`. The crate embeds the JSON at build time. The `.yml` extension keeps these source-only tables outside the legacy Python oracle’s `.yaml` provenance scan. Run the parity test after editing either table.

```sh
nix develop -c python -m pytest -q mymill_feeds/profiles/intent/test_table_parity.py
```
