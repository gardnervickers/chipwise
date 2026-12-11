# Load, force and deflection model

This describes how `evaluate_cut` estimates power, torque, cutting force and tool deflection, and which constants are assumptions. Recommendations from earlier versions were sized against a lighter model; expect shallower or slower deflection-limited cuts, and revisit catalog `max_deflection_mm` values that were tuned against the old numbers.

## Specific cutting energy

`unit_power_kw_per_cm3_min` is interpreted at a mean undeformed chip thickness of 0.1 mm (`REFERENCE_CHIP_THICKNESS_MM`). Thinner chips cost more energy per unit volume, following the Kienzle law:

    k(hm) = k(0.1) * (0.1 / hm) ^ mc

`mc` is the material's `chip_thickness_exponent` (default 0.25). The correction never reduces energy for chips thicker than the reference, and below 0.02 mm (`MIN_KIENZLE_CHIP_THICKNESS_MM`) it is capped: the edge rubs rather than cuts and the power law no longer applies. Those cuts produce a rubbing warning instead.

Mean chip thickness for peripheral milling is `fz_actual * (1 - cos phi) / phi` for engagement angle `phi`; for drilling it is `feed_per_rev / lips * sin(point_angle / 2)`.

A tool-wear factor of 1.25 (`TOOL_WEAR_POWER_FACTOR`; Machinery's Handbook W is about 1.1-1.3) is applied to power, so machine limits are checked for a tool part-way through its life. A machine's measured `energy_factors` multiply each material's energy on top of this (see [calibration](calibration.md)). The existing helix heuristic still applies to milling, but no longer to drills. A tool with no helix angle takes its family's default (see [tool types](tool-types.md)).

Material values from kc1/mc tables (Abellán-Nebot et al. 2025, compiling Sandvik data, via Wikipedia's "Cutting force (machining)") convert as `k(0.1) = kc1 * 0.1^-mc`, `unit power = k(0.1) / 60000`. The bundled stainless profile was corrected from 0.055 to 0.0757 on this basis.

## Peak force

Power gives the rotation-averaged tangential force `F = 60000 P / Vc`, reported as `cutting_force_n` and still used for workholding force budgets. At light radial engagement with few flutes, teeth cut only part of the time, so the instantaneous force is much higher. Each helical tooth spans the helix lag `2 ap tan(helix) / D`; its force is the exact integral of the `sin(phi)` chip load over the part of that span inside the engaged window, and the engine takes peak / mean over a revolution. Examples: a straight three-flute slot is about 1.05; three flutes at 36 degrees engagement with no helix about 6.4; the same at 20 mm depth on a 1/4in 30-degree cutter (208 degrees of lag) about 1.15.

The peak resultant `peak_cutting_force_n` adds a radial component of 40% of tangential (`RADIAL_TO_TANGENTIAL_FORCE_RATIO`; typically 30-50%).

The engine sums tooth contributions over a single pitch as two sine segments. It checks both contact edges and interior extrema of the helical moving average. Full pitches within the lag contribute their mean. This avoids phase sampling and angular bins. The result is the peak of this scalar model. Directional forces and varying contact along a flute require the [band evaluator](command-evaluator.md).

For overlapping spindle ranges the calculator selects the largest usable power at the requested RPM, taking the lesser of the scaled power limit and scaled torque times angular speed. A manual belt change requires an explicit stop between runs.

STEP's estimated entry feed can exceed the plunge reference only for a confirmed ramp-capable tool at a positive angle up to 3 degrees. Set `cutting_data_overrides.ramp_capable` to true only for a tool known to support the entry. Unknown capability or a steeper angle retains the plunge reference subject to lower slot, cutting and machine ceilings. An explicitly authored entry is separate.

## Deflection

The tool is a stepped cantilever: from the tip, the flute length at 80% of the cutting diameter (`FLUTED_CORE_DIAMETER_RATIO`), the cutting diameter up to the shoulder length, then the shank diameter (Fusion `SFDM`, `shoulder-length`) to the stickout. The peak force acts at the centroid of the engaged flute length (DOC / 2 from the tip), and tip deflection is

    delta = (F / E) * integral_0^a (a - x)(L - x) / I(x) dx,  a = L - DOC/2

with x measured from the holder. The holder and spindle are rigid in this model unless the machine sets a measured `holder_compliance_um_per_n`, which adds `F x compliance` (see [calibration](calibration.md)).

## Roughing and finishing limits

Each strategy has a deflection policy:

- `limit` (finishing): the tool's `max_deflection_mm` (default 0.0254 mm) is a hard constraint, because deflection becomes wall error. `deflection_scale` multiplies it; an explicit request limit is never scaled.
- `report` (roughing): the hard limit is tool breakage: peak bending stress `M c / I` at the fluted root, shoulder and holder face must stay below 25% of a typical transverse rupture strength (`ALLOWABLE_BENDING_STRESS_MPA`: carbide 875 MPa, HSS 750 MPa), or an explicit `max_bending_stress_mpa`. Deflection is held to a loose cap, the tool's `max_deflection_mm` times the strategy's `deflection_scale`: 4 for the built-in roughing profiles, and for any `report` profile that leaves the scale out (`ROUGHING_DEFLECTION_SCALE`). A result above twice the tool's limit (`ROUGHING_DEFLECTION_WARNING_SCALE`) warns that the walls will be left that far out, so finishing needs at least that much stock. For example, a 1/8 in two-flute HSS end mill roughing A36 at 3 mm by 0.4 mm is held to 0.102 mm (4 x 0.0254 mm) at 56 mm/min instead of 0.128 mm at 71. `CutConstraints` built directly with `report` and no `max_deflection_mm` keep bending stress as their only load limit.

Bundled `standard`, `adaptive_roughing`, `slotting` and `facing` use `report`; the finishing strategies use `limit`. A profile without the field infers `limit` when its name contains "finishing" and `report` otherwise, so older external profiles need no change.

In the Fusion palette, adaptive operations in roughing modes keep the operation's own stepdown and optimal load (capped by Max stepdown and Max engagement) and calculate only RPM and feed. Without those values, adaptive engagement is searched within 5-25% of the cutter diameter.

## Engaged geometry

Ball and corner-radius cutters engage a smaller diameter below their radius `r`: `D - 2r + 2 sqrt(r^2 - (r - ap)^2)`, with chip thickness reduced by the local lead angle. Chamfer mills with `included_angle_deg` (and optional `tip_diameter_mm`) cut on a cone: diameter `tip + 2 ap tan(angle / 2)` and chip thickness reduced by `cos(angle / 2)`, since the edge sits at half the included angle from the axis and the feed is sideways (0.87 for a 60° tool, 0.71 for 90°, 0.5 for 120°). A chamfer tool without the angle falls back to the full diameter.

## Additional constraints and diagnostics

- **Spindle ranges.** `speed_ranges` on a machine lists belt or gear ranges (`name`, `min_rpm`, `max_rpm`, `peak_torque_rpm`, optional `spindle_power_kw`). Torque at an RPM comes from the best range covering it; an RPM between ranges is a `rpm_range_gap` violation. The chosen range is reported as `spindle_range`.
- **Acceleration.** With `max_accel_mm_s2`, `surface_diagnostics.min_full_feed_arc_radius_mm = v^2 / a` reports the smallest arc the machine can hold the feed on, with a warning when it exceeds the cutter diameter.
- **Cusp height.** `surface_diagnostics` reports the feed-mark height `fz^2 / (4 D)` and, for ball and corner-radius cutters, the stepover scallop `r - sqrt(r^2 - (gap/2)^2)` where gap is the positive part of spacing minus the flat land width (zero land for a ball). The steady approximation treats WOC as pass spacing and includes the diameter endpoint. `max_cusp_height_mm` turns the larger into a constraint. Runout and vibration usually dominate real finish.
- **Tool life.** `relative_tool_life` uses Taylor's `V T^n = C` with n = 0.125 (HSS) or 0.25 (carbide) relative to the bottom of the speed range. `min_relative_tool_life` (for example 0.5) caps speed so tool life is at least that fraction; otherwise the optimizer maximizes removal rate and usually runs at the top of the speed range.
- **Drill thrust.** `thrust_force_n` uses Sandvik's estimate `0.5 kc (D/2) fn sin(kappa)`. A machine `max_thrust_n` makes it a constraint. A drill opening a pilot hole of diameter d (`pilot_diameter_mm`) removes the ring `pi (D^2 - d^2) / 4` per unit feed and its lips cut from d/2 out, so torque and power scale with `1 - (d/D)^2` and thrust with `(D - d) / D` (see [hole making](holemaking.md)).

## Speed bounds on slow spindles

When a profile's milling speed range starts above what the spindle can reach (carbide in aluminum on a 4,000 rpm mill), `calculate` now lowers the range to the reachable maximum and warns, keeping chipload within its profile range. The Fusion palette already did this; the command-line and agent tools now match it.

Lowering the range to the reachable maximum pins the speed at the top RPM. A torque- or power-bound cut that fails there (a 3/8 in cutter at 2xD in 6061 on mymill, for example) gets one more try with the range reaching down to the spindle's peak-torque RPM (`slowed_surface_speed`): in the constant-power band the spindle has more torque as it slows, so the same chip fits at a slightly lower feed. Below the peak-torque RPM slowing adds no torque, so the range stops there; with belt ranges it stops at the lowest range's peak-torque RPM, and a spindle without a constant-power band gets no retry. The retry runs only after the pinned range has failed (in the palette, after the lighter stepdown and engagement fallbacks too), so every cut that already solves keeps its result. The card says when it happened. That 3/8 in example goes from no valid cut to 3,500 rpm and 1,142 mm/min at intensity 50.
